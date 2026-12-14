//! Colors and text styles from config values.
//!
//! A style is either a string — the name of a style in `styles`, or a color for the
//! foreground — or a table: `{ fg, bg, bold, italic, underline, dim, reverse, strike, blink,
//! style = "base" }`. Colors are hex (`"#ff8800"`, `"#f80"`) or kolor palette names
//! (`"crimson"`).

use std::collections::HashMap;

use katatui::ToColor;
use katatui::konfig::{Table, Value};
use katatui::ratatui::style::{Color, Modifier, Style};
use kolor::RGB;

/// Parse a color string.
pub fn parse_color(c: &str) -> Option<Color> {
   let c = c.trim();
   if c.eq_ignore_ascii_case("reset")
      || c.eq_ignore_ascii_case("default")
      || c.eq_ignore_ascii_case("none")
   {
      return Some(Color::Reset);
   }
   kolor::palette::by_name(c)
      .map(|c| c.to_color())
      .or_else(|| RGB::from_hex(c).ok().map(|c| c.to_color()))
}

const MODIFIERS: [(&str, Modifier); 8] = [
   ("bold", Modifier::BOLD),
   ("italic", Modifier::ITALIC),
   ("underline", Modifier::UNDERLINED),
   ("dim", Modifier::DIM),
   ("reverse", Modifier::REVERSED),
   ("strike", Modifier::CROSSED_OUT),
   ("blink", Modifier::SLOW_BLINK),
   ("hidden", Modifier::HIDDEN),
];

/// Every key a style table may use.
pub const STYLE_KEYS: [&str; 11] = [
   "fg",
   "bg",
   "color",
   "style",
   "bold",
   "italic",
   "underline",
   "dim",
   "reverse",
   "strike",
   "blink",
];

/// Named colors and styles, resolved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Styles {
   styles: HashMap<String, Style>,
   /// The theme's named colors (`colors` section): these win over kolor's names.
   colors: HashMap<String, Color>,
}

impl Styles {
   #[cfg(test)]
   /// Resolve the `styles` table. Styles may refer to each other (`{ style = "key", bold = true }`).
   pub fn new(table: &Table) -> Result<Styles, String> {
      Styles::with_colors(&Table::new(), table)
   }

   /// Resolve `colors` (name → color, which may name another color) then `styles`.
   pub fn with_colors(colors: &Table, table: &Table) -> Result<Styles, String> {
      let mut done = Styles::default();
      let mut pending: Vec<(&String, &Value)> = colors.iter().collect();
      for _ in 0..=colors.len() {
         let before = pending.len();
         pending.retain(|(name, v)| {
            // A color naming another color in this table waits until that one is done.
            let waits = v.as_str().is_some_and(|c| {
               let c = c.trim().to_ascii_lowercase();
               c != name.to_ascii_lowercase()
                  && colors.keys().any(|k| k.eq_ignore_ascii_case(&c))
                  && !done.colors.contains_key(&c)
            });
            if waits {
               return true;
            }
            match v.as_str().and_then(|c| done.color(c)) {
               Some(c) => {
                  done.colors.insert(name.to_ascii_lowercase(), c);
                  false
               }
               None => true,
            }
         });
         if pending.is_empty() || pending.len() == before {
            break;
         }
      }
      if let Some((name, v)) = pending.first() {
         return Err(format!("colors.{name}: bad color {v}"));
      }
      let mut pending: Vec<(&String, &Value)> = table.iter().collect();
      // Resolve in passes so order doesn't matter; leftovers refer to unknown names or loop.
      for _ in 0..=table.len() {
         let before = pending.len();
         pending.retain(|(name, v)| match done.parse(v) {
            Ok(s) => {
               done.styles.insert((*name).clone(), s);
               false
            }
            Err(_) => true,
         });
         if pending.is_empty() || pending.len() == before {
            break;
         }
      }
      if let Some((name, v)) = pending.first() {
         return Err(format!(
            "styles.{name}: {}",
            done.parse(v).err().unwrap_or_default()
         ));
      }
      Ok(done)
   }

   pub fn get(&self, name: &str) -> Option<Style> {
      self.styles.get(name).copied()
   }

   /// A color: a theme color name, a kolor name or hex.
   pub fn color(&self, c: &str) -> Option<Color> {
      let c = c.trim();
      if !self.colors.is_empty()
         && let Some(col) = self.colors.get(&c.to_ascii_lowercase())
      {
         return Some(*col);
      }
      parse_color(c)
   }

   /// Parse a style value against these named styles.
   pub fn parse(&self, v: &Value) -> Result<Style, String> {
      match v {
         Value::String(s) => self
            .get(s)
            .or_else(|| self.color(s).map(|c| Style::default().fg(c)))
            .ok_or_else(|| format!("{s:?} is neither a style name nor a color")),
         Value::Table(t) => self.parse_table(t),
         other => Err(format!(
            "a style must be a name, a color or a table, not {}",
            other.type_str()
         )),
      }
   }

   fn parse_table(&self, t: &Table) -> Result<Style, String> {
      let mut style = match t.get("style") {
         Some(base) => self.parse(base)?,
         None => Style::default(),
      };
      let color = |k: &str| -> Result<Option<Color>, String> {
         match t.get(k) {
            None => Ok(None),
            Some(Value::String(s)) => self
               .color(s)
               .map(Some)
               .ok_or_else(|| format!("{k}: bad color {s:?}")),
            Some(other) => Err(format!(
               "{k}: expected a color string, got {}",
               other.type_str()
            )),
         }
      };
      if let Some(c) = color("fg")?.or(color("color")?) {
         style = style.fg(c);
      }
      if let Some(c) = color("bg")? {
         style = style.bg(c);
      }
      for (k, m) in MODIFIERS {
         match t.get(k).and_then(Value::as_bool) {
            Some(true) => style = style.add_modifier(m),
            Some(false) => style = style.remove_modifier(m),
            None => {}
         }
      }
      Ok(style)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn table(src: &str) -> Table {
      src.parse().unwrap()
   }

   #[test]
   fn colors() {
      assert_eq!(parse_color("#ff8800"), Some(Color::Rgb(255, 136, 0)));
      assert_eq!(parse_color("#f80"), Some(Color::Rgb(255, 136, 0)));
      assert!(parse_color("crimson").is_some());
      assert_eq!(parse_color("reset"), Some(Color::Reset));
      assert_eq!(parse_color("nope"), None);
   }

   #[test]
   fn named_styles_resolve_in_any_order() {
      let s = Styles::new(&table(
         "b = { style = \"a\", bold = true }\na = \"#ff0000\"\n",
      ))
      .unwrap();
      let b = s.get("b").unwrap();
      assert_eq!(b.fg, Some(Color::Rgb(255, 0, 0)));
      assert!(b.add_modifier.contains(Modifier::BOLD));
      assert!(Styles::new(&table("x = { style = \"y\" }\ny = { style = \"x\" }\n")).is_err());
      assert!(Styles::new(&table("x = \"notacolor\"\n")).is_err());
   }

   #[test]
   fn theme_colors() {
      let s = Styles::with_colors(
         &table("red = \"#ff0000\"\nwarn_c = \"red\"\n"),
         &table("bad = \"warn_c\"\n"),
      )
      .unwrap();
      assert_eq!(s.get("bad").unwrap().fg, Some(Color::Rgb(255, 0, 0)));
      assert_eq!(s.color("RED"), Some(Color::Rgb(255, 0, 0)));
      assert!(s.color("crimson").is_some());
      assert!(Styles::with_colors(&table("x = \"nope\"\n"), &Table::new()).is_err());
   }

   #[test]
   fn tables() {
      let s = Styles::default();
      let st = s
         .parse(&Value::Table(table(
            "fg = \"#000000\"\nbg = \"white\"\nitalic = true\n",
         )))
         .unwrap();
      assert_eq!(st.fg, Some(Color::Rgb(0, 0, 0)));
      assert!(st.bg.is_some());
      assert!(st.add_modifier.contains(Modifier::ITALIC));
      assert!(s.parse(&Value::Integer(3)).is_err());
   }
}
