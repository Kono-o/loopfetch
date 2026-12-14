//! Settings: the config's known sections, merged over the defaults, plus live overrides.

use std::collections::BTreeMap;

use katatui::konfig::{Table, Value};
use serde::{Deserialize, Serialize};

use crate::fetch::Module;
use crate::keys;
use crate::style::Styles;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
   #[default]
   #[serde(alias = "h", alias = "row")]
   Horizontal,
   #[serde(alias = "v", alias = "column", alias = "col")]
   Vertical,
}

impl Direction {
   pub fn parse(s: &str) -> Option<Direction> {
      match s.to_lowercase().as_str() {
         "horizontal" | "h" | "row" => Some(Direction::Horizontal),
         "vertical" | "v" | "column" | "col" => Some(Direction::Vertical),
         _ => None,
      }
   }

   pub fn flip(self) -> Direction {
      match self {
         Direction::Horizontal => Direction::Vertical,
         Direction::Vertical => Direction::Horizontal,
      }
   }
}

/// Where something sits along an axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Align {
   #[default]
   #[serde(alias = "left", alias = "top")]
   Start,
   #[serde(alias = "middle")]
   Center,
   #[serde(alias = "right", alias = "bottom")]
   End,
}

impl Align {
   pub fn parse(s: &str) -> Option<Align> {
      match s.to_lowercase().as_str() {
         "start" | "left" | "top" => Some(Align::Start),
         "center" | "middle" => Some(Align::Center),
         "end" | "right" | "bottom" => Some(Align::End),
         _ => None,
      }
   }

   /// Offset of something `size` long inside `space`.
   pub fn offset(self, space: u16, size: u16) -> u16 {
      let free = space.saturating_sub(size);
      match self {
         Align::Start => 0,
         Align::Center => free / 2,
         Align::End => free,
      }
   }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Layout {
   /// How the panels returned by `panels()` are arranged.
   pub direction: Direction,
   /// Cells between panels.
   pub gap: u16,
   /// Where the whole block sits on screen.
   pub align: Align,
   pub valign: Align,
   /// How panels line up across the direction (top/center/bottom for horizontal).
   pub cross: Align,
   /// Cells kept free around the screen edge.
   pub margin: u16,
   /// Reverse the panel order.
   pub reverse: bool,
}

impl Default for Layout {
   fn default() -> Self {
      Layout {
         direction: Direction::Horizontal,
         gap: 3,
         align: Align::Center,
         valign: Align::Center,
         cross: Align::Center,
         margin: 1,
         reverse: false,
      }
   }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogoSettings {
   /// "auto" (from the distro), a built-in name, or "none".
   pub name: String,
   /// Override the logo's colors (`$1`, `$2`, ...).
   #[serde(deserialize_with = "list")]
   pub colors: Vec<String>,
   /// Use these lines instead of a built-in logo.
   #[serde(deserialize_with = "list")]
   pub lines: Vec<String>,
   /// Or read the lines from a file (`~` is expanded, relative paths start at the config
   /// directory).
   pub file: String,
   pub bold: bool,
}

impl Default for LogoSettings {
   fn default() -> Self {
      LogoSettings {
         name: "auto".into(),
         colors: Vec::new(),
         lines: Vec::new(),
         file: String::new(),
         bold: true,
      }
   }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Notifications {
   pub enabled: bool,
   /// Seconds a notification stays.
   pub duration: f64,
   pub style: String,
   pub error_style: String,
}

impl Default for Notifications {
   fn default() -> Self {
      Notifications {
         enabled: true,
         duration: 3.0,
         style: "#cdd6f4".into(),
         error_style: "#f38ba8".into(),
      }
   }
}

/// Everything loopfetch reads from the config (besides `panels()` and the other hooks).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
   /// Redraws per second.
   pub fps: u32,
   /// `panels()` calls per second.
   pub tps: u32,
   pub debug: bool,
   /// Whole-screen background color ("" = terminal default).
   pub background: String,
   pub layout: Layout,
   pub logo: LogoSettings,
   /// Built-in theme: its colors and the base styles (see `--list themes`).
   pub theme: String,
   /// Named colors (the theme's, plus your own), usable anywhere a color goes.
   pub colors: BTreeMap<String, Value>,
   /// Named styles, usable anywhere a style goes.
   pub styles: BTreeMap<String, Value>,
   /// Refresh interval per fetch module, seconds (`false` = once).
   pub refresh: BTreeMap<String, Value>,
   /// Key → action name (functions in `keys` are called from Lua directly).
   pub keys: BTreeMap<String, Value>,
   pub notifications: Notifications,
}

impl Default for Settings {
   fn default() -> Self {
      Settings {
         fps: 30,
         tps: 10,
         debug: false,
         background: String::new(),
         layout: Layout::default(),
         logo: LogoSettings::default(),
         theme: "catppuccin".into(),
         colors: BTreeMap::new(),
         styles: BTreeMap::new(),
         refresh: BTreeMap::new(),
         keys: BTreeMap::new(),
         notifications: Notifications::default(),
      }
   }
}

/// The top-level keys loopfetch understands. Everything else in a config is the user's own.
pub const SECTIONS: [&str; 12] = [
   "fps",
   "tps",
   "debug",
   "background",
   "layout",
   "logo",
   "theme",
   "colors",
   "styles",
   "refresh",
   "keys",
   "notifications",
];

/// Styles every config can use, in terms of the theme's colors; a config's `styles` add to
/// and override these.
const BASE_STYLES: &str = r##"
title = { fg = "purple", bold = true }
key = { fg = "blue", bold = true }
value = "fg"
dim = "muted"
accent = "pink"
good = "green"
warn = "yellow"
bad = "red"
border = "overlay"
button = { fg = "fg", bg = "surface" }
button_hover = { fg = "bg", bg = "purple", bold = true }
link = { fg = "blue", underline = true }
tooltip = { fg = "fg", bg = "surface" }
tooltip_border = "purple"
"##;

/// Built-in themes: name and colors bg, fg, surface, overlay, muted, red, orange, yellow,
/// green, cyan, blue, purple, pink.
pub const THEMES: [(&str, [&str; 13]); 9] = [
   (
      "catppuccin",
      [
         "#1e1e2e", "#cdd6f4", "#313244", "#585b70", "#6c7086", "#f38ba8", "#fab387", "#f9e2af",
         "#a6e3a1", "#89dceb", "#89b4fa", "#cba6f7", "#f5c2e7",
      ],
   ),
   (
      "catppuccin-latte",
      [
         "#eff1f5", "#4c4f69", "#ccd0da", "#9ca0b0", "#8c8fa1", "#d20f39", "#fe640b", "#df8e1d",
         "#40a02b", "#04a5e5", "#1e66f5", "#8839ef", "#ea76cb",
      ],
   ),
   (
      "gruvbox",
      [
         "#282828", "#ebdbb2", "#3c3836", "#665c54", "#928374", "#fb4934", "#fe8019", "#fabd2f",
         "#b8bb26", "#8ec07c", "#83a598", "#d3869b", "#e396b0",
      ],
   ),
   (
      "nord",
      [
         "#2e3440", "#eceff4", "#3b4252", "#4c566a", "#7b88a1", "#bf616a", "#d08770", "#ebcb8b",
         "#a3be8c", "#88c0d0", "#81a1c1", "#b48ead", "#c895bf",
      ],
   ),
   (
      "tokyonight",
      [
         "#1a1b26", "#c0caf5", "#292e42", "#414868", "#565f89", "#f7768e", "#ff9e64", "#e0af68",
         "#9ece6a", "#7dcfff", "#7aa2f7", "#bb9af7", "#ff79c6",
      ],
   ),
   (
      "dracula",
      [
         "#282a36", "#f8f8f2", "#44475a", "#6272a4", "#7a84ad", "#ff5555", "#ffb86c", "#f1fa8c",
         "#50fa7b", "#8be9fd", "#82aaff", "#bd93f9", "#ff79c6",
      ],
   ),
   (
      "rose-pine",
      [
         "#191724", "#e0def4", "#26233a", "#524f67", "#6e6a86", "#eb6f92", "#ea9a97", "#f6c177",
         "#9ccfd8", "#9ccfd8", "#31748f", "#c4a7e7", "#ebbcba",
      ],
   ),
   (
      "everforest",
      [
         "#2d353b", "#d3c6aa", "#343f44", "#475258", "#859289", "#e67e80", "#e69875", "#dbbc7f",
         "#a7c080", "#83c092", "#7fbbb3", "#d699b6", "#e5a3c4",
      ],
   ),
   (
      "mono",
      [
         "#101010", "#d0d0d0", "#262626", "#4a4a4a", "#767676", "#ffffff", "#e4e4e4", "#d0d0d0",
         "#bcbcbc", "#c6c6c6", "#b2b2b2", "#eeeeee", "#dadada",
      ],
   ),
];

/// The color names every theme defines, in `THEMES` order.
pub const COLOR_NAMES: [&str; 13] = [
   "bg", "fg", "surface", "overlay", "muted", "red", "orange", "yellow", "green", "cyan", "blue",
   "purple", "pink",
];

/// A theme's `colors` and `styles` tables.
pub fn theme(name: &str) -> Option<(Table, Table)> {
   let (_, cols) = THEMES.iter().find(|(n, _)| n.eq_ignore_ascii_case(name))?;
   let colors = COLOR_NAMES
      .iter()
      .zip(cols)
      .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
      .collect();
   let styles: Table = BASE_STYLES.parse().expect("base styles parse");
   Some((colors, styles))
}

/// A list that also accepts `{}`: an empty Lua table can't tell list from map.
fn list<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
   #[derive(Deserialize)]
   #[serde(untagged)]
   enum ListOrEmpty<T> {
      List(Vec<T>),
      Empty(BTreeMap<String, Value>),
   }
   match ListOrEmpty::<T>::deserialize(d)? {
      ListOrEmpty::List(v) => Ok(v),
      ListOrEmpty::Empty(m) if m.is_empty() => Ok(Vec::new()),
      ListOrEmpty::Empty(_) => Err(serde::de::Error::custom("expected a list")),
   }
}

/// Deep-merge `over` into `base`.
pub fn merge(base: &mut Table, over: &Table) {
   for (k, v) in over {
      match (base.get_mut(k), v) {
         (Some(Value::Table(b)), Value::Table(o)) => merge(b, o),
         _ => {
            base.insert(k.clone(), v.clone());
         }
      }
   }
}

fn split(path: &str) -> Vec<&str> {
   path
      .split('.')
      .map(str::trim)
      .filter(|p| !p.is_empty())
      .collect()
}

/// Set (or with `None`, remove) a dotted path in a table.
pub fn set_path(table: &mut Table, path: &str, value: Option<Value>) {
   let parts = split(path);
   let Some((last, parents)) = parts.split_last() else {
      if let Some(Value::Table(t)) = value {
         merge(table, &t);
      }
      return;
   };
   let mut t = table;
   for p in parents {
      let entry = t
         .entry(p.to_string())
         .or_insert_with(|| Value::Table(Table::new()));
      if !entry.is_table() {
         *entry = Value::Table(Table::new());
      }
      let Value::Table(next) = entry else {
         unreachable!()
      };
      t = next;
   }
   match value {
      Some(v) => {
         t.insert(last.to_string(), v);
      }
      None => {
         t.remove(*last);
      }
   }
}

/// A dotted path in a table.
pub fn get_path<'a>(table: &'a Table, path: &str) -> Option<&'a Value> {
   let mut parts = split(path).into_iter();
   let mut v = table.get(parts.next()?)?;
   for p in parts {
      v = v.as_table()?.get(p)?;
   }
   Some(v)
}

/// The parsed, checked settings plus what was derived from them.
#[derive(Clone, Debug)]
pub struct Resolved {
   pub settings: Settings,
   pub styles: Styles,
   /// Module → interval (None = once).
   pub refresh: Vec<(Module, Option<f64>)>,
   /// The merged table, for `lf.get`.
   pub table: Table,
}

impl Settings {
   pub fn to_table(&self) -> Table {
      match Value::try_from(self) {
         Ok(Value::Table(t)) => t,
         _ => Table::new(),
      }
   }

   /// Defaults ← config ← overrides, then parse and check.
   pub fn resolve(config: &Table, overrides: &Table) -> Result<Resolved, String> {
      let known = |src: &Table| -> Table {
         src.iter()
            .filter(|(k, _)| SECTIONS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
      };
      // The theme comes first; everything the config says goes on top of it.
      let theme_name = [overrides, config]
         .iter()
         .find_map(|t| t.get("theme"))
         .map(|v| match v {
            Value::String(s) => Ok(s.clone()),
            other => Err(format!("theme: expected a name, got {}", other.type_str())),
         })
         .transpose()?
         .unwrap_or_else(|| "catppuccin".into());
      let (colors, styles) = theme(&theme_name).ok_or_else(|| {
         let names: Vec<&str> = THEMES.iter().map(|(n, _)| *n).collect();
         format!(
            "theme: unknown theme {theme_name:?} (one of {})",
            names.join(", ")
         )
      })?;
      let mut t = Settings::default().to_table();
      t.insert("colors".into(), Value::Table(colors));
      t.insert("styles".into(), Value::Table(styles));
      merge(&mut t, &known(config));
      merge(&mut t, &known(overrides));
      let settings = Settings::deserialize(Value::Table(t.clone()))
         .map_err(|e| format!("settings: {}", short_de_error(&e.to_string())))?;
      let to_table = |m: &BTreeMap<String, Value>| -> Table {
         m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
      };
      let styles = Styles::with_colors(&to_table(&settings.colors), &to_table(&settings.styles))?;
      let mut refresh = Vec::new();
      for (name, v) in &settings.refresh {
         let m = Module::from_name(name).ok_or_else(|| {
            format!("refresh.{name}: unknown module (see `loopfetch --list modules`)")
         })?;
         let secs = match v {
            Value::Boolean(false) => None,
            Value::Integer(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            other => {
               return Err(format!(
                  "refresh.{name}: expected seconds or false, got {}",
                  other.type_str()
               ));
            }
         };
         refresh.push((m, secs));
      }
      for (key, action) in &settings.keys {
         if let Value::String(a) = action
            && !keys::is_action(a)
         {
            return Err(format!(
               "keys[\"{key}\"]: unknown action {a:?} (see `loopfetch --list actions`)"
            ));
         }
      }
      Ok(Resolved {
         settings,
         styles,
         refresh,
         table: t,
      })
   }
}

fn short_de_error(e: &str) -> String {
   e.lines()
      .find(|l| !l.trim().is_empty())
      .unwrap_or(e)
      .trim()
      .to_string()
}

#[cfg(test)]
mod tests {
   use super::*;

   fn table(src: &str) -> Table {
      src.parse().unwrap()
   }

   #[test]
   fn defaults_and_merge() {
      let r = Settings::resolve(
         &table("fps = 60\nmine = 3\n[layout]\ngap = 5\n"),
         &Table::new(),
      )
      .unwrap();
      assert_eq!(r.settings.fps, 60);
      assert_eq!(r.settings.layout.gap, 5);
      // Nested defaults survive.
      assert_eq!(r.settings.layout.margin, 1);
      let over = table("[layout]\ndirection = \"vertical\"\n");
      let r = Settings::resolve(&table("[layout]\ngap = 5\n"), &over).unwrap();
      assert_eq!(r.settings.layout.direction, Direction::Vertical);
      assert_eq!(r.settings.layout.gap, 5);
   }

   #[test]
   fn themes() {
      let r = Settings::resolve(&Table::new(), &Table::new()).unwrap();
      let purple = r.styles.color("purple");
      assert_eq!(r.styles.get("title").unwrap().fg, purple);
      let r = Settings::resolve(
         &table("theme = \"nord\"\n[colors]\npurple = \"#010203\"\nmine = \"red\"\n"),
         &Table::new(),
      )
      .unwrap();
      use katatui::ratatui::style::Color;
      assert_eq!(r.styles.get("title").unwrap().fg, Some(Color::Rgb(1, 2, 3)));
      assert_eq!(r.styles.color("mine"), r.styles.color("red"));
      assert_eq!(r.styles.color("red"), Some(Color::Rgb(0xbf, 0x61, 0x6a)));
      for (name, _) in THEMES {
         assert!(theme(name).is_some());
         let t = table(&format!("theme = {name:?}\n"));
         assert!(Settings::resolve(&t, &Table::new()).is_ok(), "{name}");
      }
      assert!(Settings::resolve(&table("theme = \"nope\"\n"), &Table::new()).is_err());
   }

   #[test]
   fn errors() {
      assert!(Settings::resolve(&table("[layout]\ndirecton = \"v\"\n"), &Table::new()).is_err());
      assert!(Settings::resolve(&table("[refresh]\ncpux = 1\n"), &Table::new()).is_err());
      assert!(Settings::resolve(&table("[keys]\nq = \"explode\"\n"), &Table::new()).is_err());
      let r =
         Settings::resolve(&table("[logo]\ncolors = {}\nlines = []\n"), &Table::new()).unwrap();
      assert!(r.settings.logo.colors.is_empty());
      assert!(Settings::resolve(&table("[logo]\ncolors = { a = 1 }\n"), &Table::new()).is_err());
      let r =
         Settings::resolve(&table("[refresh]\ncpu = 0.5\nos = false\n"), &Table::new()).unwrap();
      assert!(r.refresh.contains(&(Module::Cpu, Some(0.5))));
      assert!(r.refresh.contains(&(Module::Os, None)));
   }

   #[test]
   fn paths() {
      let mut t = Table::new();
      set_path(&mut t, "layout.direction", Some(Value::String("v".into())));
      assert_eq!(
         get_path(&t, "layout.direction").and_then(Value::as_str),
         Some("v")
      );
      set_path(&mut t, "layout.direction", None);
      assert!(get_path(&t, "layout.direction").is_none());
      assert_eq!(Align::Center.offset(10, 4), 3);
      assert_eq!(Align::End.offset(10, 4), 6);
      assert_eq!(Align::End.offset(3, 4), 0);
   }
}
