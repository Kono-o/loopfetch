//! Inline markup for line strings: `"{key}cpu{/} {#f38ba8 bold}hot{/}"`.
//!
//! * `{tokens}` opens a style, `{/}` closes the last one, `{/all}` closes everything,
//!   `{{` is a literal `{`.
//! * Tokens (space separated, any order): a style name from `styles`, a color (`#f80`,
//!   `crimson`) for the foreground, `fg:<color>`, `bg:<color>` / `on:<color>`, modifiers
//!   (`bold`/`b`, `italic`/`i`, `underline`/`u`, `dim`, `reverse`, `strike`/`s`, `blink`,
//!   `hidden`), and per-character effects: `rainbow`, `rainbow:<speed>`,
//!   `gradient:<c1>:<c2>[:<c3>...]`.
//! * A tag that doesn't parse is kept as plain text, so data like "{Live}" shows as-is.

use katatui::ToColor;
use katatui::ratatui::style::{Color, Modifier, Style};
use katatui::ratatui::text::Span;
use kolor::{Gradient, GradientColorSpace, HSV, ToRgba};

use crate::style::Styles;

#[derive(Clone, Debug, PartialEq)]
enum Effect {
   Rainbow(f64),
   Gradient(Vec<Color>),
}

fn modifier(token: &str) -> Option<Modifier> {
   Some(match token {
      "bold" | "b" => Modifier::BOLD,
      "italic" | "i" => Modifier::ITALIC,
      "underline" | "u" => Modifier::UNDERLINED,
      "dim" => Modifier::DIM,
      "reverse" => Modifier::REVERSED,
      "strike" | "s" => Modifier::CROSSED_OUT,
      "blink" => Modifier::SLOW_BLINK,
      "hidden" => Modifier::HIDDEN,
      _ => return None,
   })
}

/// Parse a tag's tokens into a style change and an optional effect.
fn parse_tag(tag: &str, styles: &Styles) -> Option<(Style, Option<Effect>)> {
   let mut style = Style::default();
   let mut effect = None;
   let mut any = false;
   for token in tag.split_whitespace() {
      any = true;
      if let Some(m) = modifier(token) {
         style = style.add_modifier(m);
      } else if let Some(s) = styles.get(token) {
         style = style.patch(s);
      } else if let Some((k, v)) = token.split_once(':') {
         match k {
            "fg" => style = style.fg(styles.color(v)?),
            "bg" | "on" => style = style.bg(styles.color(v)?),
            "rainbow" => effect = Some(Effect::Rainbow(v.parse().ok()?)),
            "gradient" => {
               let colors: Option<Vec<Color>> = v.split(':').map(|c| styles.color(c)).collect();
               let colors = colors?;
               if colors.is_empty() {
                  return None;
               }
               effect = Some(Effect::Gradient(colors));
            }
            _ => return None,
         }
      } else if token == "rainbow" {
         effect = Some(Effect::Rainbow(0.0));
      } else if let Some(c) = styles.color(token) {
         style = style.fg(c);
      } else {
         return None;
      }
   }
   any.then_some((style, effect))
}

fn rgb(c: Color) -> Option<kolor::RGBA> {
   match c {
      Color::Rgb(r, g, b) => Some(kolor::RGBA::from_bytes(r, g, b, 255)),
      _ => None,
   }
}

/// Colors for `n` characters under an effect at `time`.
fn effect_colors(e: &Effect, n: usize, time: f64) -> Vec<Color> {
   match e {
      Effect::Rainbow(speed) => (0..n)
         .map(|i| {
            let t = i as f64 / n.max(1) as f64 + time * speed;
            let hue = (t.rem_euclid(1.0) * 360.0) as f32;
            HSV::new(hue, 0.55, 1.0).to_rgba().to_color()
         })
         .collect(),
      Effect::Gradient(colors) => spread(colors, n),
   }
}

/// `n` colors evenly along a gradient through `colors` (in Oklab). Non-RGB stops (named
/// terminal colors) can't be blended, so the first one is used throughout.
pub fn spread(colors: &[Color], n: usize) -> Vec<Color> {
   let Some(first) = colors.first() else {
      return Vec::new();
   };
   let stops: Vec<kolor::RGBA> = colors.iter().filter_map(|c| rgb(*c)).collect();
   if stops.len() != colors.len() || stops.len() < 2 {
      return vec![*first; n];
   }
   let g = Gradient::from_colors(&stops).with_color_space(GradientColorSpace::Oklab);
   (0..n)
      .map(|i| {
         let t = if n > 1 {
            i as f32 / (n - 1) as f32
         } else {
            0.0
         };
         g.sample(t).to_color()
      })
      .collect()
}

struct Open {
   style: Style,
   effect: Option<Effect>,
   start: usize,
}

/// `true` if `s` contains anything markup would change.
pub fn has_markup(s: &str) -> bool {
   s.contains('{')
}

/// Parse `s` into spans on top of `base`. `time` drives animated effects.
pub fn parse(s: &str, base: Style, styles: &Styles, time: f64) -> Vec<Span<'static>> {
   if !has_markup(s) {
      return vec![Span::styled(s.to_string(), base)];
   }
   let mut cells: Vec<(char, Style)> = Vec::with_capacity(s.len());
   let mut stack: Vec<Open> = Vec::new();
   let close = |stack: &mut Vec<Open>, cells: &mut Vec<(char, Style)>| {
      if let Some(o) = stack.pop()
         && let Some(e) = &o.effect
      {
         let n = cells.len() - o.start;
         for (cell, c) in cells[o.start..].iter_mut().zip(effect_colors(e, n, time)) {
            cell.1 = cell.1.fg(c);
         }
      }
   };
   let mut rest = s;
   while let Some(i) = rest.find('{') {
      let cur = stack.last().map_or(base, |o| o.style);
      cells.extend(rest[..i].chars().map(|c| (c, cur)));
      let after = &rest[i + 1..];
      if let Some(stripped) = after.strip_prefix('{') {
         cells.push(('{', cur));
         rest = stripped;
         continue;
      }
      let Some(end) = after.find('}') else {
         cells.extend(rest[i..].chars().map(|c| (c, cur)));
         rest = "";
         break;
      };
      let tag = after[..end].trim();
      match tag {
         "/" if !stack.is_empty() => close(&mut stack, &mut cells),
         "/all" | "reset" => {
            while !stack.is_empty() {
               close(&mut stack, &mut cells);
            }
         }
         _ => match parse_tag(tag, styles) {
            Some((st, effect)) => stack.push(Open {
               style: cur.patch(st),
               effect,
               start: cells.len(),
            }),
            None => cells.extend(rest[i..i + end + 2].chars().map(|c| (c, cur))),
         },
      }
      rest = &after[end + 1..];
   }
   let cur = stack.last().map_or(base, |o| o.style);
   cells.extend(rest.chars().map(|c| (c, cur)));
   while !stack.is_empty() {
      close(&mut stack, &mut cells);
   }
   // Merge runs of the same style.
   let mut spans: Vec<Span<'static>> = Vec::new();
   let mut text = String::new();
   let mut style = None;
   for (c, st) in cells {
      if style.is_some_and(|s| s != st) {
         spans.push(Span::styled(
            std::mem::take(&mut text),
            style.unwrap_or_default(),
         ));
      }
      style = Some(st);
      text.push(c);
   }
   if !text.is_empty() || spans.is_empty() {
      spans.push(Span::styled(text, style.unwrap_or(base)));
   }
   spans
}

/// Escape text so markup shows it literally.
pub fn escape(s: &str) -> String {
   s.replace('{', "{{")
}

#[cfg(test)]
mod tests {
   use super::*;

   fn styles() -> Styles {
      Styles::new(&"key = { fg = \"#0000ff\", bold = true }\n".parse().unwrap()).unwrap()
   }

   fn text(spans: &[Span]) -> String {
      spans.iter().map(|s| s.content.as_ref()).collect()
   }

   #[test]
   fn tags() {
      let s = parse("{key}os{/} linux", Style::default(), &styles(), 0.0);
      assert_eq!(text(&s), "os linux");
      assert_eq!(s[0].style.fg, Some(Color::Rgb(0, 0, 255)));
      assert!(s[0].style.add_modifier.contains(Modifier::BOLD));
      assert_eq!(s[1].style, Style::default());
      let s = parse(
         "{#ff0000 on:#000000 u}x{/}",
         Style::default(),
         &styles(),
         0.0,
      );
      assert_eq!(s[0].style.fg, Some(Color::Rgb(255, 0, 0)));
      assert_eq!(s[0].style.bg, Some(Color::Rgb(0, 0, 0)));
      assert!(s[0].style.add_modifier.contains(Modifier::UNDERLINED));
   }

   #[test]
   fn nesting_and_literals() {
      let s = parse("{b}a{i}b{/}c{/}d", Style::default(), &styles(), 0.0);
      assert_eq!(text(&s), "abcd");
      assert!(
         s[1]
            .style
            .add_modifier
            .contains(Modifier::BOLD | Modifier::ITALIC)
      );
      assert!(!s[2].style.add_modifier.contains(Modifier::ITALIC));
      assert_eq!(
         text(&parse(
            "{{x}} {Live} {/} {",
            Style::default(),
            &styles(),
            0.0
         )),
         "{x}} {Live} {/} {"
      );
      assert_eq!(
         text(&parse(&escape("{b}"), Style::default(), &styles(), 0.0)),
         "{b}"
      );
   }

   #[test]
   fn effects() {
      let s = parse(
         "{gradient:#ff0000:#0000ff}abc{/}",
         Style::default(),
         &styles(),
         0.0,
      );
      assert_eq!(text(&s), "abc");
      assert_eq!(s.len(), 3);
      assert_eq!(s[0].style.fg, Some(Color::Rgb(255, 0, 0)));
      assert_eq!(s[2].style.fg, Some(Color::Rgb(0, 0, 255)));
      let r = parse("{rainbow:1}ab", Style::default(), &styles(), 0.0);
      assert_ne!(r[0].style.fg, r[1].style.fg);
   }
}
