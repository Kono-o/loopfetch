//! Identity and static facts: user, host, OS, kernel, machine, plus uptime, load and locale.

use std::path::Path;

use katatui::konfig::Value;
use serde::Serialize;

use super::util::{key_values, read, read_num, squash};
use super::{Probe, to_value};

pub struct User;

#[derive(Serialize)]
struct UserInfo {
   name: String,
   uid: u32,
   home: Option<String>,
   /// Full name from the passwd GECOS field.
   real_name: Option<String>,
   /// Login shell from passwd.
   login_shell: Option<String>,
   editor: Option<String>,
   root: bool,
}

impl Probe for User {
   fn probe(&mut self) -> Value {
      let uid = rustix::process::getuid().as_raw();
      let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
      let entry = passwd
         .lines()
         .map(|l| l.split(':').collect::<Vec<_>>())
         .find(|f| f.len() >= 7 && f[2] == uid.to_string());
      let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
      let name = entry
         .as_ref()
         .map(|f| f[0].to_string())
         .or_else(|| env("USER"))
         .or_else(|| env("LOGNAME"))
         .unwrap_or_else(|| uid.to_string());
      let real_name = entry
         .as_ref()
         .map(|f| f[4].split(',').next().unwrap_or("").to_string())
         .filter(|s| !s.is_empty());
      let editor = env("VISUAL").or_else(|| env("EDITOR")).map(|e| {
         let first = e.split_whitespace().next().unwrap_or(&e);
         Path::new(first)
            .file_name()
            .map_or(first.to_string(), |f| f.to_string_lossy().into_owned())
      });
      to_value(&UserInfo {
         home: env("HOME").or_else(|| entry.as_ref().map(|f| f[5].to_string())),
         login_shell: entry
            .as_ref()
            .map(|f| f[6].to_string())
            .filter(|s| !s.is_empty()),
         name,
         uid,
         real_name,
         editor,
         root: uid == 0,
      })
   }
}

pub struct Host;

#[derive(Serialize)]
struct HostInfo {
   name: String,
   domain: Option<String>,
}

impl Probe for Host {
   fn probe(&mut self) -> Value {
      let name = read("/proc/sys/kernel/hostname")
         .or_else(|| read("/etc/hostname"))
         .unwrap_or_else(|| {
            rustix::system::uname()
               .nodename()
               .to_string_lossy()
               .into_owned()
         });
      let domain = read("/proc/sys/kernel/domainname").filter(|d| d != "(none)");
      to_value(&HostInfo { name, domain })
   }
}

pub struct Os;

#[derive(Serialize, Default)]
struct OsInfo {
   /// "Linux Mint"
   name: String,
   /// "Linux Mint 21.3"
   pretty: String,
   /// "21.3 (Virginia)"
   version: Option<String>,
   /// "21.3"
   version_id: Option<String>,
   /// "linuxmint"
   id: String,
   /// ["ubuntu", "debian"]
   id_like: Vec<String>,
   codename: Option<String>,
   build_id: Option<String>,
   variant: Option<String>,
   /// The distro this one is built on, if it says so (Mint → "Ubuntu 22.04").
   base: Option<String>,
   /// Logo name for the built-in logos (see `loopfetch --list logos`).
   logo: String,
   /// PID 1: systemd, openrc, runit, ...
   init: Option<String>,
   arch: String,
}

impl Probe for Os {
   fn probe(&mut self) -> Value {
      let text = read("/etc/os-release")
         .or_else(|| read("/usr/lib/os-release"))
         .unwrap_or_default();
      let kv = key_values(&text);
      let get = |k: &str| {
         kv.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
            .filter(|v| !v.is_empty())
      };
      let name = get("NAME").unwrap_or_else(|| "Linux".into());
      let id = get("ID").unwrap_or_else(|| "linux".into()).to_lowercase();
      let id_like: Vec<String> = get("ID_LIKE")
         .map(|s| s.split_whitespace().map(str::to_lowercase).collect())
         .unwrap_or_default();
      let base = ["/etc/upstream-release/lsb-release", "/etc/lsb-release"]
         .iter()
         .find_map(|p| {
            let kv = key_values(&read(p)?);
            let get = |k: &str| kv.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
            let base = get("DISTRIB_DESCRIPTION").or_else(|| {
               Some(format!(
                  "{} {}",
                  get("DISTRIB_ID")?,
                  get("DISTRIB_RELEASE")?
               ))
            })?;
            // Only a base if it differs from this distro.
            (!base.to_lowercase().contains(&name.to_lowercase())).then_some(base)
         });
      let logo = crate::logos::for_os(&id, &id_like).to_string();
      let init = read("/proc/1/comm").map(|c| match c.as_str() {
         "init" => {
            // sysvinit, openrc, runit and s6 all call PID 1 "init"; look for their traces.
            if Path::new("/run/openrc").exists() {
               "openrc".into()
            } else if Path::new("/run/runit").exists() || Path::new("/etc/runit").exists() {
               "runit".into()
            } else if Path::new("/run/s6").exists() {
               "s6".into()
            } else {
               "sysvinit".into()
            }
         }
         _ => c,
      });
      to_value(&OsInfo {
         pretty: get("PRETTY_NAME").unwrap_or_else(|| name.clone()),
         version: get("VERSION"),
         version_id: get("VERSION_ID"),
         codename: get("VERSION_CODENAME").or_else(|| get("UBUNTU_CODENAME")),
         build_id: get("BUILD_ID"),
         variant: get("VARIANT"),
         name,
         id,
         id_like,
         base,
         logo,
         init,
         arch: machine_arch(),
      })
   }
}

fn machine_arch() -> String {
   rustix::system::uname()
      .machine()
      .to_string_lossy()
      .into_owned()
}

pub struct Kernel;

#[derive(Serialize)]
struct KernelInfo {
   /// "Linux"
   name: String,
   /// "5.15.0-208-generic"
   release: String,
   /// "#218-Ubuntu SMP Fri ..."
   version: String,
   arch: String,
   /// Number of loaded modules.
   modules: Option<usize>,
}

impl Probe for Kernel {
   fn probe(&mut self) -> Value {
      let u = rustix::system::uname();
      let lossy = |s: &std::ffi::CStr| s.to_string_lossy().into_owned();
      to_value(&KernelInfo {
         name: read("/proc/sys/kernel/ostype").unwrap_or_else(|| lossy(u.sysname())),
         release: read("/proc/sys/kernel/osrelease").unwrap_or_else(|| lossy(u.release())),
         version: read("/proc/sys/kernel/version").unwrap_or_else(|| lossy(u.version())),
         arch: lossy(u.machine()),
         modules: std::fs::read_to_string("/proc/modules")
            .ok()
            .map(|s| s.lines().count()),
      })
   }
}

pub struct Machine;

#[derive(Serialize, Default)]
struct MachineInfo {
   /// The best human name: product, or board when the product is a placeholder.
   model: Option<String>,
   vendor: Option<String>,
   product: Option<String>,
   product_version: Option<String>,
   family: Option<String>,
   board: Option<String>,
   board_vendor: Option<String>,
   chassis: Option<String>,
   bios: Bios,
}

#[derive(Serialize, Default)]
struct Bios {
   vendor: Option<String>,
   version: Option<String>,
   date: Option<String>,
   release: Option<String>,
   /// "UEFI" or "BIOS".
   firmware: String,
}

/// Values vendors leave in DMI fields instead of real data.
fn placeholder(s: &str) -> bool {
   let l = s.to_lowercase();
   [
      "to be filled",
      "default string",
      "system product name",
      "system manufacturer",
      "system version",
      "not applicable",
      "not specified",
      "none",
      "o.e.m",
      "oem",
      "123456789",
      "type1productconfigid",
      "unknown",
      "x.x",
   ]
   .iter()
   .any(|p| l.contains(p))
}

fn chassis_name(code: u32) -> &'static str {
   match code {
      3 | 4 | 6 | 7 | 24 | 35 => "desktop",
      5 => "pizza box",
      8 | 9 | 10 | 14 | 31 | 32 => "laptop",
      11 => "handheld",
      13 => "all-in-one",
      15 | 16 => "mini pc",
      17 | 23 | 28 | 29 => "server",
      30 => "tablet",
      34 | 36 => "embedded",
      _ => "other",
   }
}

impl Probe for Machine {
   fn probe(&mut self) -> Value {
      let dmi = |f: &str| {
         read(format!("/sys/devices/virtual/dmi/id/{f}"))
            .filter(|v| !placeholder(v))
            .map(|v| squash(&v))
      };
      let vendor = dmi("sys_vendor");
      let product = dmi("product_name");
      let board = dmi("board_name");
      // Device tree boards (Raspberry Pi, phones) have no DMI.
      let dt_model =
         read("/sys/firmware/devicetree/base/model").map(|s| s.trim_end_matches('\0').to_string());
      let product_version = dmi("product_version");
      let model = product
         .clone()
         .map(|p| match &product_version {
            // ThinkPads put the marketing name in product_version.
            Some(v) if v.to_lowercase().contains("think") => v.clone(),
            _ => p,
         })
         .or_else(|| board.clone())
         .or(dt_model);
      to_value(&MachineInfo {
         model,
         vendor,
         product,
         product_version,
         family: dmi("product_family"),
         board,
         board_vendor: dmi("board_vendor"),
         chassis: read_num::<u32>("/sys/devices/virtual/dmi/id/chassis_type")
            .map(|c| chassis_name(c).to_string()),
         bios: Bios {
            vendor: dmi("bios_vendor"),
            version: dmi("bios_version"),
            date: dmi("bios_date"),
            release: dmi("bios_release"),
            firmware: if Path::new("/sys/firmware/efi").exists() {
               "UEFI"
            } else {
               "BIOS"
            }
            .into(),
         },
      })
   }
}

pub struct Uptime;

#[derive(Serialize)]
struct UptimeInfo {
   seconds: u64,
   /// "3d 4h 12m"
   text: String,
   /// Unix time of boot.
   boot_time: Option<u64>,
}

/// "3d 4h 12m", "4h 2m", "12m", "40s".
pub fn short_duration(secs: u64) -> String {
   let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
   match (d, h, m) {
      (0, 0, 0) => format!("{secs}s"),
      (0, 0, m) => format!("{m}m"),
      (0, h, m) => format!("{h}h {m}m"),
      (d, h, m) => format!("{d}d {h}h {m}m"),
   }
}

impl Probe for Uptime {
   fn probe(&mut self) -> Value {
      let seconds = read("/proc/uptime")
         .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
         .map_or(0, |s| s as u64);
      let boot_time = read("/proc/stat").and_then(|s| {
         s.lines()
            .find_map(|l| l.strip_prefix("btime ")?.trim().parse().ok())
      });
      to_value(&UptimeInfo {
         seconds,
         text: short_duration(seconds),
         boot_time,
      })
   }
}

pub struct Load;

#[derive(Serialize)]
struct LoadInfo {
   one: f64,
   five: f64,
   fifteen: f64,
   /// Runnable threads right now.
   running: u64,
   threads: u64,
   processes: usize,
}

impl Probe for Load {
   fn probe(&mut self) -> Value {
      let la = read("/proc/loadavg").unwrap_or_default();
      let f: Vec<&str> = la.split_whitespace().collect();
      let num = |i: usize| f.get(i).and_then(|s| s.parse().ok()).unwrap_or(0.0);
      let (running, threads) = f
         .get(3)
         .and_then(|s| s.split_once('/'))
         .map(|(a, b)| (a.parse().unwrap_or(0), b.parse().unwrap_or(0)))
         .unwrap_or((0, 0));
      to_value(&LoadInfo {
         one: num(0),
         five: num(1),
         fifteen: num(2),
         running,
         threads,
         processes: super::util::pids().count(),
      })
   }
}

pub struct Locale;

#[derive(Serialize)]
struct LocaleInfo {
   /// "en_US.UTF-8"
   lang: Option<String>,
   /// "en_US"
   language: Option<String>,
   encoding: Option<String>,
   /// "Europe/Berlin"
   timezone: Option<String>,
   keymap: Option<String>,
}

impl Probe for Locale {
   fn probe(&mut self) -> Value {
      let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
      let lang = env("LC_ALL")
         .or_else(|| env("LC_CTYPE"))
         .or_else(|| env("LANG"));
      let (language, encoding) = match &lang {
         Some(l) => match l.split_once('.') {
            Some((a, b)) => (Some(a.to_string()), Some(b.to_string())),
            None => (Some(l.clone()), None),
         },
         None => (None, None),
      };
      let timezone = env("TZ")
         .map(|t| t.trim_start_matches(':').to_string())
         .or_else(|| read("/etc/timezone"))
         .or_else(|| {
            let p = std::fs::read_link("/etc/localtime").ok()?;
            let s = p.to_string_lossy();
            s.split_once("zoneinfo/").map(|(_, z)| z.to_string())
         });
      let keymap = read("/etc/vconsole.conf")
         .and_then(|s| {
            key_values(&s)
               .into_iter()
               .find(|(k, _)| k == "KEYMAP")
               .map(|(_, v)| v)
         })
         .or_else(|| {
            read("/etc/default/keyboard").and_then(|s| {
               key_values(&s)
                  .into_iter()
                  .find(|(k, _)| k == "XKBLAYOUT")
                  .map(|(_, v)| v)
            })
         })
         .filter(|s| !s.is_empty());
      to_value(&LocaleInfo {
         lang,
         language,
         encoding,
         timezone,
         keymap,
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn durations() {
      assert_eq!(short_duration(40), "40s");
      assert_eq!(short_duration(60 * 12), "12m");
      assert_eq!(short_duration(3600 * 4 + 120), "4h 2m");
      assert_eq!(short_duration(86400 * 3 + 3600 * 4 + 60 * 12), "3d 4h 12m");
   }

   #[test]
   fn placeholders() {
      assert!(placeholder("To Be Filled By O.E.M."));
      assert!(placeholder("System Product Name"));
      assert!(!placeholder("A320M-S2H"));
   }

   #[test]
   fn probes_run() {
      for v in [
         User.probe(),
         Host.probe(),
         Os.probe(),
         Kernel.probe(),
         Machine.probe(),
         Uptime.probe(),
         Load.probe(),
         Locale.probe(),
      ] {
         assert!(v.is_table());
      }
      let os = Os.probe();
      assert!(!os["id"].as_str().unwrap().is_empty());
   }
}
