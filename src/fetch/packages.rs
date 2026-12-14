//! Installed packages per manager. Databases are read directly where the format is simple
//! (dpkg, pacman, apk, portage, flatpak, snap, brew, cargo); only rpm, xbps and nix need
//! their tools, with a timeout.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use katatui::konfig::Value;
use serde::Serialize;

use super::util::{dir_names, run, which};
use super::{Probe, to_value};

const TOOL_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Serialize)]
struct Manager {
   name: String,
   count: u64,
}

#[derive(Serialize, Default)]
struct PackageInfo {
   total: u64,
   /// "2134 (dpkg), 17 (flatpak)"
   text: String,
   /// `counts.dpkg`, `counts.flatpak`, ...
   counts: BTreeMap<String, u64>,
   list: Vec<Manager>,
}

fn subdirs(p: &Path) -> Vec<PathBuf> {
   dir_names(p)
      .into_iter()
      .map(|n| p.join(n))
      .filter(|p| p.is_dir())
      .collect()
}

/// Installed entries in dpkg's status database.
pub fn count_dpkg(status: &str) -> u64 {
   status
      .split("\n\n")
      .filter(|para| {
         para
            .lines()
            .any(|l| l.starts_with("Status:") && l.ends_with(" installed"))
      })
      .count() as u64
}

fn dpkg() -> Option<u64> {
   std::fs::read_to_string("/var/lib/dpkg/status")
      .ok()
      .map(|s| count_dpkg(&s))
}

fn pacman() -> Option<u64> {
   let p = Path::new("/var/lib/pacman/local");
   p.is_dir().then(|| subdirs(p).len() as u64)
}

fn apk() -> Option<u64> {
   let s = std::fs::read_to_string("/lib/apk/db/installed").ok()?;
   Some(s.lines().filter(|l| l.starts_with("P:")).count() as u64)
}

fn portage() -> Option<u64> {
   let p = Path::new("/var/db/pkg");
   p.is_dir()
      .then(|| subdirs(p).iter().map(|c| subdirs(c).len() as u64).sum())
}

fn opkg() -> Option<u64> {
   let p = Path::new("/usr/lib/opkg/info");
   p.is_dir().then(|| {
      dir_names(p)
         .iter()
         .filter(|n| n.ends_with(".control"))
         .count() as u64
   })
}

fn lines_of(program: &str, args: &[&str]) -> Option<u64> {
   if !which(program) {
      return None;
   }
   run(program, args, TOOL_TIMEOUT)
      .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count() as u64)
}

fn rpm() -> Option<u64> {
   // dpkg-based systems sometimes ship rpm too; only count a real rpm database.
   if !Path::new("/var/lib/rpm").is_dir() && !Path::new("/usr/lib/sysimage/rpm").is_dir() {
      return None;
   }
   lines_of("rpm", &["-qa", "--nodigest", "--nosignature"])
}

fn xbps() -> Option<u64> {
   Path::new("/var/db/xbps")
      .is_dir()
      .then(|| lines_of("xbps-query", &["-l"]))
      .flatten()
}

fn nix(home: &Path) -> Option<u64> {
   if !Path::new("/nix/store").is_dir() {
      return None;
   }
   let mut total = 0;
   for profile in [
      PathBuf::from("/run/current-system/sw"),
      home.join(".nix-profile"),
      PathBuf::from("/nix/var/nix/profiles/default"),
   ] {
      if profile.exists()
         && let Some(n) = lines_of(
            "nix-store",
            &["-q", "--requisites", &profile.to_string_lossy()],
         )
      {
         total += n;
      }
   }
   (total > 0).then_some(total)
}

/// Apps and runtimes, like `flatpak list`: one per `<id>/<arch>/<branch>`.
fn flatpak(home: &Path) -> Option<u64> {
   let roots = [
      PathBuf::from("/var/lib/flatpak"),
      home.join(".local/share/flatpak"),
   ];
   let mut n = 0;
   let mut any = false;
   for root in roots {
      for kind in ["app", "runtime"] {
         let dir = root.join(kind);
         if !dir.is_dir() {
            continue;
         }
         any = true;
         for id in subdirs(&dir) {
            for arch in subdirs(&id) {
               if arch.file_name().is_some_and(|f| f == "current") {
                  continue;
               }
               n += subdirs(&arch).len() as u64;
            }
         }
      }
   }
   any.then_some(n)
}

fn snap() -> Option<u64> {
   let p = Path::new("/snap");
   if !p.is_dir() || !Path::new("/var/lib/snapd").is_dir() {
      return None;
   }
   Some(
      subdirs(p)
         .iter()
         .filter(|d| d.file_name().is_some_and(|f| f != "bin"))
         .count() as u64,
   )
}

fn brew(home: &Path) -> Option<u64> {
   let prefixes = [
      PathBuf::from("/home/linuxbrew/.linuxbrew"),
      home.join(".linuxbrew"),
      PathBuf::from("/opt/homebrew"),
      PathBuf::from("/usr/local"),
   ];
   let prefix = prefixes.iter().find(|p| p.join("Cellar").is_dir())?;
   Some(
      subdirs(&prefix.join("Cellar")).len() as u64 + subdirs(&prefix.join("Caskroom")).len() as u64,
   )
}

fn cargo(home: &Path) -> Option<u64> {
   let cargo_home = std::env::var_os("CARGO_HOME")
      .map(PathBuf::from)
      .unwrap_or_else(|| home.join(".cargo"));
   let s = std::fs::read_to_string(cargo_home.join(".crates2.json")).ok()?;
   let v: serde_json::Value = serde_json::from_str(&s).ok()?;
   Some(v.get("installs")?.as_object()?.len() as u64)
}

fn appimage(home: &Path) -> Option<u64> {
   let n = dir_names(home.join("Applications"))
      .iter()
      .filter(|f| f.to_lowercase().ends_with(".appimage"))
      .count() as u64;
   (n > 0).then_some(n)
}

pub struct Packages;

impl Probe for Packages {
   fn probe(&mut self) -> Value {
      let home = std::env::var_os("HOME")
         .map(PathBuf::from)
         .unwrap_or_default();
      let found: Vec<(&str, Option<u64>)> = vec![
         ("dpkg", dpkg()),
         ("pacman", pacman()),
         ("rpm", rpm()),
         ("xbps", xbps()),
         ("apk", apk()),
         ("emerge", portage()),
         ("opkg", opkg()),
         ("nix", nix(&home)),
         ("brew", brew(&home)),
         ("flatpak", flatpak(&home)),
         ("snap", snap()),
         ("cargo", cargo(&home)),
         ("appimage", appimage(&home)),
      ];
      let list: Vec<Manager> = found
         .into_iter()
         .filter_map(|(name, n)| {
            Some(Manager {
               name: name.into(),
               count: n.filter(|n| *n > 0)?,
            })
         })
         .collect();
      let total = list.iter().map(|m| m.count).sum();
      let text = list
         .iter()
         .map(|m| format!("{} ({})", m.count, m.name))
         .collect::<Vec<_>>()
         .join(", ");
      let counts = list.iter().map(|m| (m.name.clone(), m.count)).collect();
      to_value(&PackageInfo {
         total,
         text,
         counts,
         list,
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn dpkg_status() {
      let s = "Package: a\nStatus: install ok installed\n\nPackage: b\nStatus: deinstall ok config-files\n\nPackage: c\nStatus: install ok installed\n";
      assert_eq!(count_dpkg(s), 2);
   }

   #[test]
   fn probe_runs() {
      let v = Packages.probe();
      assert!(v["total"].as_integer().is_some());
   }
}
