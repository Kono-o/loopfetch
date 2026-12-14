//! Desktop session: DE, window manager and compositor (from running processes), monitors
//! (xrandr or DRM), and the GTK/KDE theme.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use katatui::konfig::Value;
use serde::Serialize;

use super::util::{dir_names, pids, read, run, which};
use super::{Probe, to_value};

const TOOL_TIMEOUT: Duration = Duration::from_secs(3);

/// Process name → window manager name.
const WMS: &[(&str, &str)] = &[
   ("awesome", "awesome"),
   ("i3", "i3"),
   ("sway", "sway"),
   ("Hyprland", "Hyprland"),
   ("hyprland", "Hyprland"),
   ("bspwm", "bspwm"),
   ("openbox", "Openbox"),
   ("fluxbox", "Fluxbox"),
   ("dwm", "dwm"),
   ("dwl", "dwl"),
   ("qtile", "Qtile"),
   ("herbstluftwm", "herbstluftwm"),
   ("icewm", "IceWM"),
   ("jwm", "JWM"),
   ("fvwm", "FVWM"),
   ("fvwm3", "FVWM3"),
   ("enlightenment", "Enlightenment"),
   ("xfwm4", "Xfwm4"),
   ("kwin_x11", "KWin"),
   ("kwin_wayland", "KWin"),
   ("gnome-shell", "Mutter"),
   ("mutter", "Mutter"),
   ("cinnamon", "Muffin"),
   ("muffin", "Muffin"),
   ("marco", "Marco"),
   ("metacity", "Metacity"),
   ("compiz", "Compiz"),
   ("budgie-wm", "Budgie WM"),
   ("gala", "Gala"),
   ("river", "river"),
   ("niri", "niri"),
   ("wayfire", "Wayfire"),
   ("labwc", "labwc"),
   ("leftwm", "LeftWM"),
   ("spectrwm", "spectrwm"),
   ("cwm", "cwm"),
   ("pekwm", "PekWM"),
   ("weston", "Weston"),
   ("cage", "Cage"),
   ("gamescope", "Gamescope"),
   ("xmonad", "xmonad"),
];

const COMPOSITORS: &[(&str, &str)] = &[
   ("picom", "picom"),
   ("compton", "compton"),
   ("xcompmgr", "xcompmgr"),
   ("fastcompmgr", "fastcompmgr"),
];

fn process_names() -> HashSet<String> {
   let me = rustix::process::getuid().as_raw();
   pids()
      .filter(|pid| {
         // Only this user's session.
         std::fs::metadata(format!("/proc/{pid}"))
            .is_ok_and(|m| std::os::unix::fs::MetadataExt::uid(&m) == me)
      })
      .filter_map(|pid| read(format!("/proc/{pid}/comm")))
      .collect()
}

fn lookup(procs: &HashSet<String>, table: &[(&str, &str)]) -> Option<String> {
   table
      .iter()
      .find(|(p, _)| procs.contains(*p) || procs.iter().any(|q| q.starts_with(&format!("{p}-"))))
      .map(|(_, n)| n.to_string())
}

/// "X-Cinnamon" → "Cinnamon", "ubuntu:GNOME" → "GNOME".
pub fn clean_de(raw: &str) -> String {
   let last = raw.split(':').next_back().unwrap_or(raw);
   let s = last.trim_start_matches("X-");
   match s.to_lowercase().as_str() {
      "kde" => "KDE Plasma".into(),
      "xfce" => "Xfce".into(),
      "lxqt" => "LXQt".into(),
      "lxde" => "LXDE".into(),
      "mate" => "MATE".into(),
      "gnome" => "GNOME".into(),
      "unity" => "Unity".into(),
      "budgie" | "budgie-desktop" => "Budgie".into(),
      "pantheon" => "Pantheon".into(),
      "cosmic" => "COSMIC".into(),
      _ => s.to_string(),
   }
}

fn session_type() -> String {
   let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
   env("XDG_SESSION_TYPE").unwrap_or_else(|| {
      if env("WAYLAND_DISPLAY").is_some() {
         "wayland".into()
      } else if env("DISPLAY").is_some() {
         "x11".into()
      } else {
         "tty".into()
      }
   })
}

pub struct Desktop;

#[derive(Serialize)]
struct DesktopInfo {
   /// Desktop environment, if any.
   de: Option<String>,
   wm: Option<String>,
   compositor: Option<String>,
   /// "x11", "wayland" or "tty"
   session: String,
   /// `$DESKTOP_SESSION`
   session_name: Option<String>,
   /// The display manager that started the session.
   display_manager: Option<String>,
}

const DMS: &[(&str, &str)] = &[
   ("lightdm", "LightDM"),
   ("gdm", "GDM"),
   ("gdm3", "GDM"),
   ("sddm", "SDDM"),
   ("lxdm", "LXDM"),
   ("ly", "Ly"),
   ("greetd", "greetd"),
   ("xdm", "XDM"),
   ("slim", "SLiM"),
];

impl Probe for Desktop {
   fn probe(&mut self) -> Value {
      let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
      let procs = process_names();
      let de = env("XDG_CURRENT_DESKTOP")
         .or_else(|| env("DESKTOP_SESSION"))
         .map(|d| clean_de(&d));
      let mut wm = lookup(&procs, WMS);
      // A DE's own name is not its window manager.
      if wm.is_none()
         && de
            .as_deref()
            .is_some_and(|d| d.eq_ignore_ascii_case("cinnamon"))
      {
         wm = Some("Muffin".into());
      }
      // The display manager runs as root; look at every process for it.
      let all: HashSet<String> = pids()
         .filter_map(|p| read(format!("/proc/{p}/comm")))
         .collect();
      to_value(&DesktopInfo {
         de: de.filter(|d| Some(d) != wm.as_ref()),
         compositor: lookup(&procs, COMPOSITORS).or_else(|| {
            // Wayland compositors are the WM.
            (session_type() == "wayland").then(|| wm.clone()).flatten()
         }),
         wm,
         session: session_type(),
         session_name: env("DESKTOP_SESSION"),
         display_manager: lookup(&all, DMS),
      })
   }
}

pub struct Display;

#[derive(Serialize, Clone)]
struct Monitor {
   name: String,
   width: u32,
   height: u32,
   /// Hz; missing when only the DRM preferred mode is known.
   refresh: Option<f64>,
   primary: bool,
   /// "1920x1080@60"
   text: String,
}

#[derive(Serialize, Default)]
struct DisplayInfo {
   /// The primary monitor's resolution, "1920x1080".
   resolution: Option<String>,
   refresh: Option<f64>,
   /// Every monitor, "1920x1080@60, 1280x1024@75".
   text: String,
   count: usize,
   list: Vec<Monitor>,
   /// "xrandr" or "drm"
   source: String,
}

fn monitor(name: String, width: u32, height: u32, refresh: Option<f64>, primary: bool) -> Monitor {
   let text = match refresh {
      Some(r) => format!("{width}x{height}@{}", r.round()),
      None => format!("{width}x{height}"),
   };
   Monitor {
      name,
      width,
      height,
      refresh,
      primary,
      text,
   }
}

/// Parse `xrandr --current`.
pub fn parse_xrandr(out: &str) -> Vec<(String, u32, u32, Option<f64>, bool)> {
   let mut list = Vec::new();
   let mut current: Option<(String, bool)> = None;
   for line in out.lines() {
      if !line.starts_with(' ') {
         let f: Vec<&str> = line.split_whitespace().collect();
         current =
            (f.get(1) == Some(&"connected")).then(|| (f[0].to_string(), f.contains(&"primary")));
         continue;
      }
      let Some((name, primary)) = &current else {
         continue;
      };
      if !line.contains('*') {
         continue;
      }
      let f: Vec<&str> = line.split_whitespace().collect();
      let Some((w, h)) = f.first().and_then(|m| m.split_once('x')) else {
         continue;
      };
      let h: String = h.chars().take_while(char::is_ascii_digit).collect();
      let refresh = f
         .iter()
         .find(|t| t.contains('*'))
         .and_then(|t| t.trim_end_matches(['*', '+']).parse().ok());
      if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
         list.push((name.clone(), w, h, refresh, *primary));
      }
      current = None;
   }
   list
}

fn drm_monitors() -> Vec<Monitor> {
   let base = Path::new("/sys/class/drm");
   let mut names = dir_names(base);
   names.sort();
   names
      .into_iter()
      .filter(|n| n.contains('-'))
      .filter_map(|n| {
         let dir = base.join(&n);
         if read(dir.join("status")).as_deref() != Some("connected") {
            return None;
         }
         let mode = read(dir.join("modes"))?;
         let first = mode.lines().next()?;
         let (w, h) = first.split_once('x')?;
         let h: String = h.chars().take_while(char::is_ascii_digit).collect();
         let name = n.split_once('-').map_or(n.clone(), |(_, c)| c.to_string());
         Some(monitor(name, w.parse().ok()?, h.parse().ok()?, None, false))
      })
      .collect()
}

impl Probe for Display {
   fn probe(&mut self) -> Value {
      let mut source = "drm";
      let mut list = Vec::new();
      if std::env::var_os("DISPLAY").is_some()
         && which("xrandr")
         && let Some(out) = run("xrandr", &["--current"], TOOL_TIMEOUT)
      {
         list = parse_xrandr(&out)
            .into_iter()
            .map(|(n, w, h, r, p)| monitor(n, w, h, r, p))
            .collect();
         source = "xrandr";
      }
      if list.is_empty() {
         list = drm_monitors();
         source = "drm";
      }
      if !list.iter().any(|m| m.primary)
         && let Some(m) = list.first_mut()
      {
         m.primary = true;
      }
      let primary = list.iter().find(|m| m.primary);
      to_value(&DisplayInfo {
         resolution: primary.map(|m| format!("{}x{}", m.width, m.height)),
         refresh: primary.and_then(|m| m.refresh),
         text: list
            .iter()
            .map(|m| m.text.clone())
            .collect::<Vec<_>>()
            .join(", "),
         count: list.len(),
         list,
         source: source.into(),
      })
   }
}

pub struct Theme;

#[derive(Serialize, Default)]
struct ThemeInfo {
   gtk: Option<String>,
   icons: Option<String>,
   font: Option<String>,
   cursor: Option<String>,
   /// "dark", "light" or "default", where the desktop says.
   color_scheme: Option<String>,
   /// KDE color scheme / widget style.
   qt: Option<String>,
}

fn config_home() -> Option<PathBuf> {
   std::env::var_os("XDG_CONFIG_HOME")
      .map(PathBuf::from)
      .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

/// `key=value` from an ini file's section.
fn ini_get(text: &str, section: &str, key: &str) -> Option<String> {
   let mut in_section = false;
   for line in text.lines() {
      let l = line.trim();
      if l.starts_with('[') {
         in_section = l.trim_matches(['[', ']']) == section;
      } else if in_section
         && let Some((k, v)) = l.split_once('=')
         && k.trim() == key
      {
         let v = v.trim().trim_matches('"');
         return (!v.is_empty()).then(|| v.to_string());
      }
   }
   None
}

fn gsettings(schema: &str, key: &str) -> Option<String> {
   let v = run("gsettings", &["get", schema, key], TOOL_TIMEOUT)?;
   let v = v.trim().trim_matches('\'').to_string();
   (!v.is_empty()).then_some(v)
}

impl Probe for Theme {
   fn probe(&mut self) -> Value {
      let mut t = ThemeInfo::default();
      if let Some(cfg) = config_home() {
         for f in ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"] {
            if let Some(s) = read(cfg.join(f)) {
               let get = |k: &str| ini_get(&s, "Settings", k);
               t.gtk = t.gtk.or_else(|| get("gtk-theme-name"));
               t.icons = t.icons.or_else(|| get("gtk-icon-theme-name"));
               t.font = t.font.or_else(|| get("gtk-font-name"));
               t.cursor = t.cursor.or_else(|| get("gtk-cursor-theme-name"));
               if t.color_scheme.is_none() {
                  t.color_scheme = get("gtk-application-prefer-dark-theme").map(|v| {
                     if v == "1" || v == "true" {
                        "dark"
                     } else {
                        "default"
                     }
                     .into()
                  });
               }
            }
         }
         if let Some(s) = read(cfg.join("kdeglobals")) {
            t.qt =
               ini_get(&s, "General", "ColorScheme").or_else(|| ini_get(&s, "KDE", "widgetStyle"));
            t.icons = t.icons.or_else(|| ini_get(&s, "Icons", "Theme"));
         }
      }
      // GNOME-family desktops keep the real values in dconf; settings.ini can be stale.
      let de = std::env::var("XDG_CURRENT_DESKTOP")
         .unwrap_or_default()
         .to_lowercase();
      let schema = if de.contains("cinnamon") {
         Some("org.cinnamon.desktop.interface")
      } else if de.contains("mate") {
         Some("org.mate.interface")
      } else if ["gnome", "budgie", "pantheon", "unity"]
         .iter()
         .any(|d| de.contains(d))
      {
         Some("org.gnome.desktop.interface")
      } else {
         None
      };
      if let Some(schema) = schema
         && which("gsettings")
      {
         t.gtk = gsettings(schema, "gtk-theme").or(t.gtk);
         t.icons = gsettings(schema, "icon-theme").or(t.icons);
         t.font = gsettings(schema, "font-name").or(t.font);
         t.cursor = gsettings(schema, "cursor-theme").or(t.cursor);
         if let Some(cs) = gsettings("org.gnome.desktop.interface", "color-scheme") {
            t.color_scheme = Some(cs.trim_start_matches("prefer-").to_string());
         }
      }
      to_value(&t)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn de_names() {
      assert_eq!(clean_de("X-Cinnamon"), "Cinnamon");
      assert_eq!(clean_de("ubuntu:GNOME"), "GNOME");
      assert_eq!(clean_de("KDE"), "KDE Plasma");
   }

   #[test]
   fn xrandr() {
      let out = "Screen 0: minimum 8 x 8, current 3200 x 1080, maximum 16384 x 16384\nDVI-D-0 connected 1280x1024+1920+0 (normal) 376mm x 301mm\n   1280x1024     60.02 +  75.02*\n   1024x768      60.00\nHDMI-0 connected primary 1920x1080+0+0 (normal) 527mm x 296mm\n   1920x1080     60.00*+  50.00\nDP-0 disconnected (normal)\n   1920x1080i    60.00*\n";
      let m = parse_xrandr(out);
      assert_eq!(m.len(), 2);
      assert_eq!(m[0], ("DVI-D-0".into(), 1280, 1024, Some(75.02), false));
      assert_eq!(m[1], ("HDMI-0".into(), 1920, 1080, Some(60.0), true));
   }

   #[test]
   fn ini() {
      let s = "[Settings]\ngtk-theme-name=Mint-Y\n[Other]\ngtk-theme-name=No\n";
      assert_eq!(
         ini_get(s, "Settings", "gtk-theme-name").as_deref(),
         Some("Mint-Y")
      );
      assert_eq!(ini_get(s, "Settings", "missing"), None);
   }

   #[test]
   fn probes_run() {
      assert!(Desktop.probe()["session"].as_str().is_some());
      assert!(Display.probe()["count"].as_integer().is_some());
   }
}
