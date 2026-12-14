//! The panel tree `panels()` returns: conversion from Lua, measuring, drawing (with hover
//! styles and click regions), and printing a buffer as ANSI text (for `--once`).
//!
//! A node is a table. What it shows depends on its keys:
//!
//! * `children = { node, ... }` — a group, laid out along `direction` with `gap`,
//!   `justify` (start, center, end, between, around, evenly) and `cross` (start, center,
//!   end, stretch); children with `grow = n` share leftover space;
//! * `logo = "auto" | "<name>" | true` — a built-in or custom logo;
//! * `canvas = function(c) ... end` with `width`/`height` — free per-cell drawing;
//! * `lines = { line, ... }` or `text = "multi\nline"` — text;
//! * otherwise the table's own list part is its lines.
//!
//! Any node can have a box: `border` (true, "rounded", "plain", "double", "thick"),
//! `border_style`, `title`, `title_align`, `padding`, `margin`, `style` (fill), `width`,
//! `height` (cells or `"50%"` of the screen), `min_/max_width`, `min_/max_height`, `align`
//! and `valign` of the content. `x`/`y`/`anchor` take a node out of the flow and place it
//! on the screen (`anchor = "top_right"`, `"center"`, ...; `x`/`y` offset from that edge).
//!
//! Interaction, on any node, line or span: `on_click = function(e)`, `on_scroll =
//! function(e)`, `hover = <style>` (applied while the mouse is over it) and `id` (for
//! `lf.hovered(id)` / `lf.rect(id)`).
//!
//! A line is a string (with markup, see `markup.rs`), a span (`{ text = ..., fg = ... }`,
//! text shown as-is; `{ markup = "..." }` for markup) or a list of those (nested lists are
//! flattened); `nil` and `false` entries are skipped, so `cond and line` works. A line table
//! may set `align` and a base `style`.

use std::cell::RefCell;
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use katatui::konfig::lua::to_toml;
use katatui::konfig::mlua::{Function, Table as LuaTable, Value as LuaValue, WeakLua};
use katatui::konfig::{Table, Value};
use katatui::ratatui::buffer::Buffer;
use katatui::ratatui::layout::{Alignment, Rect};
use katatui::ratatui::style::{Color, Modifier, Style};
use katatui::ratatui::text::{Line, Span};
use katatui::ratatui::widgets::{Block, BorderType, Borders, Widget};

use crate::canvas::Canvas;
use crate::logos;
use crate::markup;
use crate::settings::{Align, Direction, LogoSettings};
use crate::style::{STYLE_KEYS, Styles};

/// What happens when the mouse meets an element.
#[derive(Default)]
pub struct Handler {
   pub id: Option<String>,
   pub on_click: Option<Function>,
   pub on_scroll: Option<Function>,
   pub hover: Option<Style>,
   pub tooltip: Option<Tooltip>,
}

/// What a hovered handler shows next to the mouse.
pub enum Tooltip {
   Rows(Vec<Row>),
   /// Called when shown; returns what to show (a string or lines).
   Func(Function),
}

impl fmt::Debug for Handler {
   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      f.debug_struct("Handler")
         .field("id", &self.id)
         .field("on_click", &self.on_click.is_some())
         .field("on_scroll", &self.on_scroll.is_some())
         .field("hover", &self.hover)
         .field("tooltip", &self.tooltip.is_some())
         .finish()
   }
}

/// A screen region with a handler, recorded while drawing.
#[derive(Clone, Debug)]
pub struct Hit {
   pub rect: Rect,
   pub handler: Rc<Handler>,
}

/// Per-draw state: where the mouse is, and the regions drawn so far (later = on top).
#[derive(Default)]
pub struct Paint {
   pub mouse: Option<(u16, u16)>,
   pub hits: Vec<Hit>,
}

impl Paint {
   pub fn over(&self, r: Rect) -> bool {
      self
         .mouse
         .is_some_and(|(x, y)| x >= r.x && x < r.right() && y >= r.y && y < r.bottom())
   }

   /// Record `h` for `rect`; returns its hover style if the mouse is over it.
   pub fn hit(&mut self, rect: Rect, h: &Rc<Handler>) -> Option<Style> {
      if rect.is_empty() {
         return None;
      }
      self.hits.push(Hit {
         rect,
         handler: h.clone(),
      });
      h.hover.filter(|_| self.over(rect))
   }
}

/// Everything a conversion needs besides the Lua value.
pub struct Build {
   pub styles: Styles,
   pub logo: LogoSettings,
   /// The built-in logo for this distro.
   pub auto_logo: String,
   pub config_dir: Option<PathBuf>,
   /// Screen size, for `"50%"` sizes.
   pub screen: (u16, u16),
   /// Seconds since start, for animated markup.
   pub time: f64,
   pub lua: WeakLua,
   /// Nodes placed with `x`/`y`/`anchor`, collected while converting.
   pub floats: RefCell<Vec<Float>>,
}

/// A line of text plus the handlers on it.
#[derive(Clone, Debug, Default)]
pub struct Row {
   pub line: Line<'static>,
   /// `(span index, handler)`.
   pub spans: Vec<(usize, Rc<Handler>)>,
   pub handler: Option<Rc<Handler>>,
}

impl Row {
   pub fn plain(line: Line<'static>) -> Row {
      Row {
         line,
         ..Row::default()
      }
   }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Cross {
   #[default]
   Start,
   Center,
   End,
   Stretch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Justify {
   #[default]
   Start,
   Center,
   End,
   Between,
   Around,
   Evenly,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
   pub border: Option<BorderType>,
   pub border_style: Style,
   /// Border colors from top to bottom (`border_gradient = { "green", "blue" }`).
   pub border_gradient: Vec<Color>,
   pub title: Option<Line<'static>>,
   pub padding: [u16; 4],
   pub margin: [u16; 4],
   pub style: Style,
   pub width: Option<u16>,
   pub min_width: u16,
   pub max_width: Option<u16>,
   pub height: Option<u16>,
   pub min_height: u16,
   pub max_height: Option<u16>,
   pub align: Align,
   pub valign: Align,
   /// Share of a group's leftover space.
   pub grow: u16,
   pub handler: Option<Rc<Handler>>,
}

#[derive(Clone, Debug)]
pub enum Content {
   Lines(Vec<Row>),
   Group {
      direction: Direction,
      gap: u16,
      cross: Cross,
      justify: Justify,
      children: Vec<Node>,
   },
   /// A canvas: drawn cells plus click regions relative to its top-left corner.
   Grid {
      buf: Buffer,
      hits: Vec<Hit>,
   },
}

#[derive(Clone, Debug)]
pub struct Node {
   pub frame: Frame,
   pub content: Content,
   /// Outer size (margin included), computed once.
   pub width: u16,
   pub height: u16,
}

/// A node placed on the screen instead of in the flow.
#[derive(Clone, Debug)]
pub struct Float {
   pub node: Node,
   pub x: i32,
   pub y: i32,
   pub anchor: (Align, Align),
}

impl Float {
   /// Its rectangle on a screen of `area`.
   pub fn rect(&self, area: Rect) -> Rect {
      let place = |a: Align, space: u16, size: u16, off: i32| -> i32 {
         let base = a.offset(space, size) as i32;
         if a == Align::End {
            base - off
         } else {
            base + off
         }
      };
      let x = place(self.anchor.0, area.width, self.node.width, self.x).max(0) as u16;
      let y = place(self.anchor.1, area.height, self.node.height, self.y).max(0) as u16;
      Rect {
         x: area.x + x,
         y: area.y + y,
         width: self.node.width,
         height: self.node.height,
      }
      .intersection(area)
   }
}

/// What `panels()` produced.
pub struct Scene {
   pub root: Node,
   pub floats: Vec<Float>,
   pub build: Rc<Build>,
}

pub type R<T> = Result<T, String>;

pub fn get(t: &LuaTable, k: &str) -> LuaValue {
   t.raw_get::<LuaValue>(k).unwrap_or(LuaValue::Nil)
}

pub fn lua_str(v: &LuaValue) -> Option<String> {
   match v {
      LuaValue::String(s) => Some(s.to_string_lossy()),
      LuaValue::Integer(i) => Some(i.to_string()),
      LuaValue::Number(n) => Some(fmt_number(*n)),
      LuaValue::Boolean(b) => Some(b.to_string()),
      _ => None,
   }
}

/// Lua-like number formatting: integers without ".0".
fn fmt_number(n: f64) -> String {
   if n.fract() == 0.0 && n.abs() < 1e15 {
      format!("{}", n as i64)
   } else {
      format!("{n}")
   }
}

/// The table's list part, in order, skipping holes.
/// Keys a box (node) table may use.
const NODE_KEYS: &[&str] = &[
   "align",
   "anchor",
   "bold",
   "border",
   "border_gradient",
   "border_style",
   "canvas",
   "children",
   "colors",
   "cross",
   "direction",
   "file",
   "gap",
   "grow",
   "height",
   "hover",
   "id",
   "justify",
   "lines",
   "logo",
   "margin",
   "markup",
   "max_height",
   "max_width",
   "min_height",
   "min_width",
   "on_click",
   "on_scroll",
   "overflow",
   "padding",
   "style",
   "text",
   "title",
   "title_align",
   "tooltip",
   "valign",
   "width",
   "wrap",
   "x",
   "y",
];

/// Keys a span or line table may use, besides the style keys (`align` is for lines).
const SPAN_KEYS: &[&str] = &[
   "text",
   "markup",
   "align",
   "id",
   "on_click",
   "on_scroll",
   "hover",
   "tooltip",
];

fn edit_distance(a: &str, b: &str) -> usize {
   let b: Vec<char> = b.chars().collect();
   let mut prev: Vec<usize> = (0..=b.len()).collect();
   for (i, ca) in a.chars().enumerate() {
      let mut cur = vec![i + 1];
      for (j, cb) in b.iter().enumerate() {
         let sub = prev[j] + usize::from(ca != *cb);
         cur.push(sub.min(prev[j + 1] + 1).min(cur[j] + 1));
      }
      prev = cur;
   }
   prev[b.len()]
}

/// The closest of `known` to `key`, if it's close enough to be a typo.
pub fn suggest<'a>(key: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
   known
      .into_iter()
      .map(|k| (edit_distance(key, k), k))
      .filter(|(d, k)| *d <= (k.len().max(key.len()) / 3).max(1))
      .min_by_key(|(d, _)| *d)
      .map(|(_, k)| k)
}

/// Reject string keys nobody reads, which are almost always typos. Keys starting with `_`
/// are left alone for the config's own data; `n` is what `table.pack` adds.
fn check_keys(t: &LuaTable, known: &[&str], also: &[&str]) -> R<()> {
   for pair in t.pairs::<LuaValue, LuaValue>() {
      let Ok((LuaValue::String(k), _)) = pair else {
         continue;
      };
      let k = k.to_string_lossy();
      if k == "n" || k.starts_with('_') || known.contains(&k.as_str()) || also.contains(&k.as_str())
      {
         continue;
      }
      let hint = suggest(&k, known.iter().chain(also).copied())
         .map(|s| format!(" (did you mean {s:?}?)"))
         .unwrap_or_default();
      return Err(format!("unknown key {k:?}{hint}"));
   }
   Ok(())
}

pub fn sequence(t: &LuaTable) -> Vec<LuaValue> {
   let mut items: Vec<(i64, LuaValue)> = t
      .clone()
      .pairs::<LuaValue, LuaValue>()
      .filter_map(|kv| match kv.ok()? {
         (LuaValue::Integer(i), v) if i >= 1 => Some((i, v)),
         (LuaValue::Number(n), v) if n >= 1.0 && n.fract() == 0.0 => Some((n as i64, v)),
         _ => None,
      })
      .collect();
   items.sort_by_key(|(i, _)| *i);
   items.into_iter().map(|(_, v)| v).collect()
}

fn is_skip(v: &LuaValue) -> bool {
   matches!(v, LuaValue::Nil | LuaValue::Boolean(false))
}

fn to_alignment(a: Align) -> Alignment {
   match a {
      Align::Start => Alignment::Left,
      Align::Center => Alignment::Center,
      Align::End => Alignment::Right,
   }
}

/// One line's worth of spans plus their handlers, while converting.
#[derive(Default)]
struct Spans {
   spans: Vec<Span<'static>>,
   hits: Vec<(usize, Rc<Handler>)>,
}

impl Build {
   /// A size: cells, or `"N%"` of the screen dimension `of`.
   fn size(&self, t: &LuaTable, k: &str, of: u16) -> R<Option<u16>> {
      let cells = |n: f64| -> R<Option<u16>> {
         if !n.is_finite() || n < 0.0 {
            return Err(format!("{k}: expected a size of 0 or more, got {n}"));
         }
         Ok(Some(n.round().min(u16::MAX as f64) as u16))
      };
      match get(t, k) {
         LuaValue::Nil => Ok(None),
         LuaValue::Integer(i) => cells(i as f64),
         LuaValue::Number(n) => cells(n),
         LuaValue::String(s) => {
            let s = s.to_string_lossy();
            let pct: f64 = s
               .trim()
               .strip_suffix('%')
               .and_then(|p| p.trim().parse().ok())
               .ok_or_else(|| format!("{k}: expected a number or \"N%\", got {s:?}"))?;
            cells(of as f64 * pct / 100.0)
         }
         other => Err(format!("{k}: expected a number, got {}", other.type_name())),
      }
   }

   fn num(&self, t: &LuaTable, k: &str) -> R<Option<i64>> {
      match get(t, k) {
         LuaValue::Nil => Ok(None),
         LuaValue::Integer(i) => Ok(Some(i)),
         LuaValue::Number(n) if n.is_finite() => Ok(Some(n.round() as i64)),
         LuaValue::Number(n) => Err(format!("{k}: expected a number, got {n}")),
         other => Err(format!("{k}: expected a number, got {}", other.type_name())),
      }
   }

   /// A style from a span/node table's style keys.
   pub fn style_of(&self, t: &LuaTable) -> R<Style> {
      let mut st = Table::new();
      for k in STYLE_KEYS {
         let v = get(t, k);
         if v.is_nil() {
            continue;
         }
         if let Some(v) = to_toml(v).map_err(|e| e.to_string())? {
            st.insert(k.to_string(), v);
         }
      }
      if st.is_empty() {
         return Ok(Style::default());
      }
      self.styles.parse(&Value::Table(st))
   }

   /// A style value on its own (`border_style = "accent"`, `hover = { bg = "#333" }`).
   pub fn style_value(&self, v: LuaValue) -> R<Style> {
      match to_toml(v).map_err(|e| e.to_string())? {
         None => Ok(Style::default()),
         Some(v) => self.styles.parse(&v),
      }
   }

   /// The interaction keys of a table, if it has any.
   pub fn handler(&self, t: &LuaTable) -> R<Option<Rc<Handler>>> {
      let func = |k: &str| -> R<Option<Function>> {
         match get(t, k) {
            LuaValue::Nil => Ok(None),
            LuaValue::Function(f) => Ok(Some(f)),
            other => Err(format!(
               "{k}: expected a function, got {}",
               other.type_name()
            )),
         }
      };
      let h = Handler {
         id: lua_str(&get(t, "id")),
         on_click: func("on_click")?,
         on_scroll: func("on_scroll")?,
         hover: match get(t, "hover") {
            LuaValue::Nil => None,
            v => Some(self.style_value(v).map_err(|e| format!("hover: {e}"))?),
         },
         tooltip: match get(t, "tooltip") {
            v if is_skip(&v) => None,
            LuaValue::Function(f) => Some(Tooltip::Func(f)),
            v => Some(Tooltip::Rows(
               self.rows(&v).map_err(|e| format!("tooltip: {e}"))?,
            )),
         },
      };
      let any = h.id.is_some()
         || h.on_click.is_some()
         || h.on_scroll.is_some()
         || h.hover.is_some()
         || h.tooltip.is_some();
      Ok(any.then(|| Rc::new(h)))
   }

   fn markup(&self, s: &str, base: Style) -> Vec<Span<'static>> {
      markup::parse(&s.replace(['\r', '\t'], " "), base, &self.styles, self.time)
   }

   fn spans(&self, v: &LuaValue, base: Style, out: &mut Spans) -> R<()> {
      match v {
         v if is_skip(v) => {}
         LuaValue::Table(t) => {
            check_keys(t, SPAN_KEYS, &STYLE_KEYS)?;
            let start = out.spans.len();
            if let Some(text) = lua_str(&get(t, "text")) {
               let style = base.patch(self.style_of(t)?);
               out.spans
                  .push(Span::styled(text.replace(['\n', '\r', '\t'], " "), style));
            } else if let Some(m) = lua_str(&get(t, "markup")) {
               let style = base.patch(self.style_of(t)?);
               out.spans.extend(self.markup(&m.replace('\n', " "), style));
            } else {
               let base = base.patch(self.style_of(t)?);
               for item in sequence(t) {
                  self.spans(&item, base, out)?;
               }
            }
            if let Some(h) = self.handler(t)? {
               for i in start..out.spans.len() {
                  out.hits.push((i, h.clone()));
               }
            }
         }
         LuaValue::String(s) => out.spans.extend(self.markup(&s.to_string_lossy(), base)),
         other => match lua_str(other) {
            Some(s) => out.spans.push(Span::styled(s, base)),
            None => return Err(format!("can't show a {} in a line", other.type_name())),
         },
      }
      Ok(())
   }

   /// One entry of a `lines` list; strings with newlines give several lines.
   fn lines_of(&self, v: &LuaValue, out: &mut Vec<Row>) -> R<()> {
      match v {
         v if is_skip(v) => {}
         LuaValue::String(s) => {
            for l in s.to_string_lossy().split('\n') {
               out.push(Row::plain(Line::from(self.markup(l, Style::default()))));
            }
         }
         LuaValue::Integer(_) | LuaValue::Number(_) => {
            out.push(Row::plain(Line::raw(lua_str(v).unwrap_or_default())))
         }
         LuaValue::Table(t) => {
            let mut spans = Spans::default();
            // The line's own handler covers the whole line, not each span.
            let handler = self.handler(t)?;
            if handler.is_some() {
               let base = self.style_of(t)?;
               match (lua_str(&get(t, "text")), lua_str(&get(t, "markup"))) {
                  (Some(text), _) => spans
                     .spans
                     .push(Span::styled(text.replace(['\n', '\r', '\t'], " "), base)),
                  (None, Some(m)) => spans.spans.extend(self.markup(&m, base)),
                  _ => {
                     for item in sequence(t) {
                        self.spans(&item, base, &mut spans)?;
                     }
                  }
               }
            } else {
               self.spans(v, Style::default(), &mut spans)?;
            }
            let mut line = Line::from(spans.spans);
            if let Some(a) = lua_str(&get(t, "align")) {
               let a = Align::parse(&a).ok_or_else(|| format!("align: unknown alignment {a:?}"))?;
               line = line.alignment(to_alignment(a));
            }
            out.push(Row {
               line,
               spans: spans.hits,
               handler,
            });
         }
         other => return Err(format!("can't show a {} as a line", other.type_name())),
      }
      Ok(())
   }

   /// A whole `lines`-style list.
   pub fn rows(&self, v: &LuaValue) -> R<Vec<Row>> {
      let mut rows = Vec::new();
      match v {
         LuaValue::Table(t)
            if lua_str(&get(t, "text")).is_none() && lua_str(&get(t, "markup")).is_none() =>
         {
            for (i, item) in sequence(t).iter().enumerate() {
               self
                  .lines_of(item, &mut rows)
                  .map_err(|e| format!("[{}]: {e}", i + 1))?;
            }
         }
         other => self.lines_of(other, &mut rows)?,
      }
      Ok(rows)
   }

   fn edges(&self, t: &LuaTable, k: &str) -> R<[u16; 4]> {
      match get(t, k) {
         LuaValue::Nil => Ok([0; 4]),
         LuaValue::Integer(_) | LuaValue::Number(_) => {
            let p = self.num(t, k)?.unwrap_or(0).clamp(0, u16::MAX as i64) as u16;
            Ok([p; 4])
         }
         LuaValue::Table(p) => {
            let n: Vec<u16> = sequence(&p)
               .iter()
               .map(|v| {
                  lua_str(v)
                     .and_then(|s| s.parse::<f64>().ok())
                     .unwrap_or(0.0)
                     .max(0.0) as u16
               })
               .collect();
            match n.as_slice() {
               [a] => Ok([*a; 4]),
               [y, x] => Ok([*y, *x, *y, *x]),
               [t, r, b, l] => Ok([*t, *r, *b, *l]),
               _ => Err(format!(
                  "{k}: use n, {{y, x}} or {{top, right, bottom, left}}"
               )),
            }
         }
         other => Err(format!(
            "{k}: expected a number or list, got {}",
            other.type_name()
         )),
      }
   }

   fn frame(&self, t: &LuaTable) -> R<Frame> {
      let border = match get(t, "border") {
         LuaValue::Nil | LuaValue::Boolean(false) => None,
         LuaValue::Boolean(true) => Some(BorderType::Rounded),
         LuaValue::String(s) => border_kind(&s.to_string_lossy())?,
         other => {
            return Err(format!(
               "border: expected true or a kind, got {}",
               other.type_name()
            ));
         }
      };
      let title = match get(t, "title") {
         v if is_skip(&v) => None,
         v => {
            let mut rows = Vec::new();
            self.lines_of(&v, &mut rows)?;
            let mut line = rows.into_iter().next().map(|r| r.line).unwrap_or_default();
            // Unstyled title text gets the theme's "title" style.
            line.style = self
               .styles
               .get("title")
               .unwrap_or_default()
               .patch(line.style);
            if let Some(a) = lua_str(&get(t, "title_align")).and_then(|a| Align::parse(&a)) {
               line = line.alignment(to_alignment(a));
            }
            Some(line)
         }
      };
      let align = |k: &str| -> R<Align> {
         match lua_str(&get(t, k)) {
            None => Ok(Align::Start),
            Some(s) => Align::parse(&s).ok_or_else(|| format!("{k}: unknown alignment {s:?}")),
         }
      };
      let (sw, sh) = self.screen;
      Ok(Frame {
         border,
         border_style: match get(t, "border_style") {
            LuaValue::Nil => self.styles.get("border").unwrap_or_default(),
            v => self.style_value(v)?,
         },
         border_gradient: match get(t, "border_gradient") {
            LuaValue::Nil => Vec::new(),
            LuaValue::Table(list) => sequence(&list)
               .iter()
               .map(|c| {
                  let name = lua_str(c).unwrap_or_default();
                  self
                     .styles
                     .color(&name)
                     .ok_or_else(|| format!("border_gradient: bad color {name:?}"))
               })
               .collect::<R<_>>()?,
            other => {
               return Err(format!(
                  "border_gradient: expected a list of colors, got {}",
                  other.type_name()
               ));
            }
         },
         title,
         padding: self.edges(t, "padding")?,
         margin: self.edges(t, "margin")?,
         style: match get(t, "style") {
            LuaValue::Nil => Style::default(),
            v => self.style_value(v)?,
         },
         width: self.size(t, "width", sw)?,
         min_width: self.size(t, "min_width", sw)?.unwrap_or(0),
         max_width: self.size(t, "max_width", sw)?,
         height: self.size(t, "height", sh)?,
         min_height: self.size(t, "min_height", sh)?.unwrap_or(0),
         max_height: self.size(t, "max_height", sh)?,
         align: align("align")?,
         valign: align("valign")?,
         grow: match get(t, "grow") {
            LuaValue::Boolean(true) => 1,
            _ => self.num(t, "grow")?.unwrap_or(0).clamp(0, 1000) as u16,
         },
         handler: self.handler(t)?,
      })
   }

   fn logo_lines(&self, t: &LuaTable) -> R<Vec<Line<'static>>> {
      let name = match get(t, "logo") {
         LuaValue::Boolean(true) => self.logo.name.clone(),
         v => lua_str(&v).unwrap_or_else(|| self.logo.name.clone()),
      };
      let custom_lines: Vec<String> = match get(t, "lines") {
         LuaValue::Table(l) => sequence(&l).iter().filter_map(lua_str).collect(),
         _ => Vec::new(),
      };
      let file = lua_str(&get(t, "file")).unwrap_or_default();
      let colors: Vec<String> = match get(t, "colors") {
         LuaValue::Table(c) => sequence(&c).iter().filter_map(lua_str).collect(),
         _ => self.logo.colors.clone(),
      };
      let bold = match get(t, "bold") {
         LuaValue::Boolean(b) => b,
         _ => self.logo.bold,
      };
      self.logo_from(&name, custom_lines, &file, &colors, bold)
   }

   /// Logo lines: custom lines, else a file, else a built-in by name.
   pub fn logo_from(
      &self,
      name: &str,
      lines: Vec<String>,
      file: &str,
      colors: &[String],
      bold: bool,
   ) -> R<Vec<Line<'static>>> {
      let (lines, builtin_colors): (Vec<String>, &[&str]) = if !lines.is_empty() {
         (lines, &[])
      } else if !file.is_empty() {
         let path = expand(file, self.config_dir.as_deref());
         let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("logo file {}: {e}", path.display()))?;
         (text.lines().map(str::to_string).collect(), &[])
      } else {
         let name = if name == "auto" || name.is_empty() {
            self.auto_logo.as_str()
         } else {
            name
         };
         if name == "none" {
            return Ok(Vec::new());
         }
         let logo = logos::get(name)
            .ok_or_else(|| format!("unknown logo {name:?} (see `loopfetch --list logos`)"))?;
         (
            logo.lines.iter().map(|s| s.to_string()).collect(),
            logo.colors,
         )
      };
      let palette: Vec<Color> = if colors.is_empty() {
         builtin_colors
            .iter()
            .filter_map(|c| self.styles.color(c))
            .collect()
      } else {
         colors
            .iter()
            .map(|c| {
               self
                  .styles
                  .color(c)
                  .ok_or_else(|| format!("logo colors: bad color {c:?}"))
            })
            .collect::<R<_>>()?
      };
      let base = if bold {
         Style::default().add_modifier(Modifier::BOLD)
      } else {
         Style::default()
      };
      let mut color = 0;
      Ok(lines
         .iter()
         .map(|l| {
            let runs = logos::parse_line(l, &mut color);
            Line::from(
               runs
                  .into_iter()
                  .map(|r| {
                     let st = match r.color.checked_sub(1).and_then(|i| palette.get(i)) {
                        Some(c) => base.fg(*c),
                        None => base,
                     };
                     Span::styled(r.text, st)
                  })
                  .collect::<Vec<_>>(),
            )
         })
         .collect())
   }

   /// Run a node's `canvas` function on a fresh canvas.
   fn canvas(self: &Rc<Self>, f: Function, frame: &Frame) -> R<Content> {
      let (Some(w), Some(h)) = (frame.width, frame.height) else {
         return Err("a canvas needs a width and a height".into());
      };
      let [pt, pr, pb, pl] = frame.padding;
      let b = if frame.border.is_some() { 2 } else { 0 };
      let (w, h) = (w.saturating_sub(pl + pr + b), h.saturating_sub(pt + pb + b));
      let canvas = Canvas::new(Buffer::empty(Rect::new(0, 0, w, h)), self.clone());
      let (buf, hits) = canvas
         .run(&self.lua.upgrade(), &f)
         .map_err(|e| format!("canvas: {e}"))?;
      Ok(Content::Grid { buf, hits })
   }

   /// Convert one node. `None` for nil/false, and for floating nodes (collected in
   /// `floats` instead).
   pub fn node(self: &Rc<Self>, v: &LuaValue) -> R<Option<Node>> {
      let t = match v {
         v if is_skip(v) => return Ok(None),
         LuaValue::Table(t) => t,
         other => {
            let mut rows = Vec::new();
            self.lines_of(other, &mut rows)?;
            return Ok(Some(Node::new(Frame::default(), Content::Lines(rows))));
         }
      };
      check_keys(t, NODE_KEYS, &[])?;
      let mut frame = self.frame(t)?;
      let content = if let LuaValue::Table(children) = get(t, "children") {
         let direction = match lua_str(&get(t, "direction")) {
            None => Direction::Vertical,
            Some(d) => Direction::parse(&d)
               .ok_or_else(|| format!("direction: unknown {d:?} (horizontal, vertical)"))?,
         };
         let cross = match lua_str(&get(t, "cross")).as_deref() {
            None => Cross::Start,
            Some("stretch") => Cross::Stretch,
            Some(a) => match Align::parse(a) {
               Some(Align::Start) => Cross::Start,
               Some(Align::Center) => Cross::Center,
               Some(Align::End) => Cross::End,
               None => return Err(format!("cross: unknown alignment {a:?}")),
            },
         };
         let justify = match lua_str(&get(t, "justify")).as_deref() {
            None | Some("start") | Some("left") | Some("top") => Justify::Start,
            Some("center") => Justify::Center,
            Some("end") | Some("right") | Some("bottom") => Justify::End,
            Some("between") | Some("space_between") => Justify::Between,
            Some("around") | Some("space_around") => Justify::Around,
            Some("evenly") | Some("space_evenly") => Justify::Evenly,
            Some(j) => {
               return Err(format!(
                  "justify: unknown {j:?} (start, center, end, between, around, evenly)"
               ));
            }
         };
         let mut kids = Vec::new();
         for (i, c) in sequence(&children).iter().enumerate() {
            if let Some(n) = self
               .node(c)
               .map_err(|e| format!("children[{}]: {e}", i + 1))?
            {
               kids.push(n);
            }
         }
         let gap = self.num(t, "gap")?.unwrap_or(1).clamp(0, u16::MAX as i64) as u16;
         Content::Group {
            direction,
            gap,
            cross,
            justify,
            children: kids,
         }
      } else if let LuaValue::Function(f) = get(t, "canvas") {
         self.canvas(f, &frame)?
      } else if !is_skip(&get(t, "logo")) {
         Content::Lines(self.logo_lines(t)?.into_iter().map(Row::plain).collect())
      } else {
         match get(t, "lines") {
            LuaValue::Table(l) => Content::Lines(
               self
                  .rows(&LuaValue::Table(l))
                  .map_err(|e| format!("lines{e}"))?,
            ),
            LuaValue::Nil => match Some(get(t, "text"))
               .filter(|v| !v.is_nil())
               .unwrap_or_else(|| get(t, "markup"))
            {
               LuaValue::Nil => {
                  let mut rows = Vec::new();
                  for (i, item) in sequence(t).iter().enumerate() {
                     self
                        .lines_of(item, &mut rows)
                        .map_err(|e| format!("[{}]: {e}", i + 1))?;
                  }
                  Content::Lines(rows)
               }
               text => {
                  let mut rows = Vec::new();
                  self.lines_of(&text, &mut rows)?;
                  Content::Lines(rows)
               }
            },
            other => return Err(format!("lines: expected a list, got {}", other.type_name())),
         }
      };
      let content = self.reflow(t, &frame, content)?;
      // Floating?
      let (x, y) = (self.num(t, "x")?, self.num(t, "y")?);
      let anchor = lua_str(&get(t, "anchor"));
      if x.is_some() || y.is_some() || anchor.is_some() {
         let anchor = match anchor.as_deref() {
            None => (Align::Start, Align::Start),
            Some(a) => parse_anchor(a).ok_or_else(|| format!("anchor: unknown {a:?} (top_left, top, top_right, left, center, right, bottom_left, bottom, bottom_right)"))?,
         };
         frame.grow = 0;
         let node = Node::new(frame, content);
         self.floats.borrow_mut().push(Float {
            node,
            x: x.unwrap_or(0) as i32,
            y: y.unwrap_or(0) as i32,
            anchor,
         });
         return Ok(None);
      }
      Ok(Some(Node::new(frame, content)))
   }

   /// `wrap = true` / `overflow = "ellipsis"`: fit text to the box's width (its `width`,
   /// else `max_width`, else the screen).
   fn reflow(&self, t: &LuaTable, frame: &Frame, content: Content) -> R<Content> {
      let wrap = match get(t, "wrap") {
         LuaValue::Nil | LuaValue::Boolean(false) => false,
         LuaValue::Boolean(true) => true,
         other => {
            return Err(format!(
               "wrap: expected true or false, got {}",
               other.type_name()
            ));
         }
      };
      let ellipsis = match lua_str(&get(t, "overflow")).as_deref() {
         None | Some("clip") => None,
         Some("ellipsis") => Some("…".to_string()),
         Some(o) => return Err(format!("overflow: unknown {o:?} (clip, ellipsis)")),
      };
      let Content::Lines(rows) = content else {
         return Ok(content);
      };
      if !wrap && ellipsis.is_none() {
         return Ok(Content::Lines(rows));
      }
      let chrome = if frame.border.is_some() { 2 } else { 0 } + frame.padding[1] + frame.padding[3];
      let outer = frame.width.or(frame.max_width).unwrap_or(self.screen.0);
      let width = outer.saturating_sub(chrome).max(1) as usize;
      Ok(Content::Lines(
         rows
            .into_iter()
            .flat_map(|r| fit_row(r, width, wrap, ellipsis.as_deref()))
            .collect(),
      ))
   }

   /// The top level: `panels()`'s list, arranged per the layout settings.
   pub fn root(
      self: &Rc<Self>,
      v: &LuaValue,
      direction: Direction,
      gap: u16,
      cross: Align,
      reverse: bool,
   ) -> R<Scene> {
      let items = match v {
         LuaValue::Table(t)
            if ["children", "lines", "logo", "text", "canvas", "markup"]
               .iter()
               .all(|k| get(t, k).is_nil()) =>
         {
            sequence(t)
         }
         other => vec![other.clone()],
      };
      let mut children = Vec::new();
      for (i, item) in items.iter().enumerate() {
         if let Some(n) = self
            .node(item)
            .map_err(|e| format!("panel {}: {e}", i + 1))?
         {
            children.push(n);
         }
      }
      if reverse {
         children.reverse();
      }
      let cross = match cross {
         Align::Start => Cross::Start,
         Align::Center => Cross::Center,
         Align::End => Cross::End,
      };
      let root = Node::new(
         Frame::default(),
         Content::Group {
            direction,
            gap,
            cross,
            justify: Justify::Start,
            children,
         },
      );
      let floats = std::mem::take(&mut *self.floats.borrow_mut());
      Ok(Scene {
         root,
         floats,
         build: self.clone(),
      })
   }
}

pub fn border_kind(s: &str) -> R<Option<BorderType>> {
   Ok(match s {
      "rounded" => Some(BorderType::Rounded),
      "plain" | "single" => Some(BorderType::Plain),
      "double" => Some(BorderType::Double),
      "thick" | "heavy" => Some(BorderType::Thick),
      "none" => None,
      other => {
         return Err(format!(
            "border: unknown kind {other:?} (rounded, plain, double, thick, none)"
         ));
      }
   })
}

fn parse_anchor(a: &str) -> Option<(Align, Align)> {
   use Align::*;
   Some(match a.replace('-', "_").as_str() {
      "top_left" => (Start, Start),
      "top" => (Center, Start),
      "top_right" => (End, Start),
      "left" => (Start, Center),
      "center" => (Center, Center),
      "right" => (End, Center),
      "bottom_left" => (Start, End),
      "bottom" => (Center, End),
      "bottom_right" => (End, End),
      _ => return None,
   })
}

/// `~/x` and paths relative to the config directory.
pub fn expand(path: &str, config_dir: Option<&Path>) -> PathBuf {
   if let Some(rest) = path.strip_prefix("~/")
      && let Some(home) = std::env::var_os("HOME")
   {
      return Path::new(&home).join(rest);
   }
   let p = Path::new(path);
   match config_dir {
      Some(d) if p.is_relative() => d.join(p),
      _ => p.to_path_buf(),
   }
}

/// Recolor the line-drawing cells around `area` row by row along `colors`; the title text
/// keeps its own style.
fn gradient_border(area: Rect, colors: &[Color], buf: &mut Buffer) {
   let rows = markup::spread(colors, area.height as usize);
   for (dy, color) in rows.into_iter().enumerate() {
      let y = area.y + dy as u16;
      let edge = dy == 0 || dy + 1 == area.height as usize;
      for x in area.left()..area.right() {
         if !edge && x != area.left() && x + 1 != area.right() {
            continue;
         }
         let cell = &mut buf[(x, y)];
         if cell
            .symbol()
            .chars()
            .next()
            .is_some_and(|c| ('\u{2500}'..='\u{257f}').contains(&c))
         {
            cell.set_fg(color);
         }
      }
   }
}

/// Split (wrap) or cut (ellipsis) a row to `width` cells, keeping its handlers and styles.
/// Wrapping breaks after the last space that fits, or mid-word when a word is too long.
fn fit_row(row: Row, width: usize, wrap: bool, ellipsis: Option<&str>) -> Vec<Row> {
   use unicode_width::UnicodeWidthChar;
   if line_width(&row.line) as usize <= width {
      return vec![row];
   }
   // (char, cell width, span index)
   let cells: Vec<(char, usize, usize)> = row
      .line
      .spans
      .iter()
      .enumerate()
      .flat_map(|(i, s)| {
         s.content
            .chars()
            .map(move |c| (c, c.width().unwrap_or(0), i))
      })
      .collect();
   let mut pieces: Vec<&[(char, usize, usize)]> = Vec::new();
   if wrap {
      let mut start = 0;
      while start < cells.len() {
         let (mut end, mut w, mut space) = (start, 0, None);
         while end < cells.len() && w + cells[end].1 <= width {
            if cells[end].0 == ' ' {
               space = Some(end);
            }
            w += cells[end].1;
            end += 1;
         }
         if end == start {
            end += 1; // a character wider than the box
         } else if end < cells.len()
            && let Some(sp) = space.filter(|&sp| sp > start && cells[end].0 != ' ')
         {
            end = sp + 1;
         }
         pieces.push(&cells[start..end]);
         start = end;
         // A line doesn't start with the space it broke on.
         while start < cells.len() && cells[start].0 == ' ' && start > 0 {
            start += 1;
         }
      }
   } else {
      pieces.push(&cells[..]);
   }
   let ell_w = ellipsis.map_or(0, unicode_width::UnicodeWidthStr::width);
   pieces
      .into_iter()
      .map(|piece| {
         let mut piece = piece.to_vec();
         let mut tail = None;
         let total: usize = piece.iter().map(|c| c.1).sum();
         if let Some(e) = ellipsis.filter(|_| total > width) {
            let mut w = 0;
            let keep = piece
               .iter()
               .take_while(|c| {
                  w += c.1;
                  w + ell_w <= width
               })
               .count();
            let last = piece.get(keep.saturating_sub(1)).map_or(0, |c| c.2);
            piece.truncate(keep);
            tail = Some((e.to_string(), last));
         }
         // Regroup characters into spans by where they came from.
         let mut spans: Vec<Span<'static>> = Vec::new();
         let mut origin: Vec<usize> = Vec::new();
         for (c, _, i) in piece {
            if origin.last() == Some(&i) {
               let last = spans.last_mut().expect("span");
               last.content.to_mut().push(c);
            } else {
               spans.push(Span::styled(c.to_string(), row.line.spans[i].style));
               origin.push(i);
            }
         }
         if let Some((e, i)) = tail {
            spans.push(Span::styled(
               e,
               row.line.spans.get(i).map(|s| s.style).unwrap_or_default(),
            ));
            origin.push(i);
         }
         let handlers = origin
            .iter()
            .enumerate()
            .flat_map(|(new, old)| {
               row.spans
                  .iter()
                  .filter(move |(i, _)| i == old)
                  .map(move |(_, h)| (new, h.clone()))
            })
            .collect();
         let mut line = Line::from(spans).style(row.line.style);
         line.alignment = row.line.alignment;
         Row {
            line,
            spans: handlers,
            handler: row.handler.clone(),
         }
      })
      .collect()
}

fn line_width(l: &Line) -> u16 {
   l.width().min(u16::MAX as usize) as u16
}

fn shrink(r: Rect, [t, rt, b, l]: [u16; 4]) -> Rect {
   Rect {
      x: r.x.saturating_add(l),
      y: r.y.saturating_add(t),
      width: r.width.saturating_sub(l + rt),
      height: r.height.saturating_sub(t + b),
   }
}

impl Node {
   pub fn new(frame: Frame, content: Content) -> Node {
      let (cw, ch) = match &content {
         Content::Lines(rows) => (
            rows.iter().map(|r| line_width(&r.line)).max().unwrap_or(0),
            rows.len().min(u16::MAX as usize) as u16,
         ),
         Content::Grid { buf, .. } => (buf.area.width, buf.area.height),
         Content::Group {
            direction,
            gap,
            children,
            ..
         } => {
            let gaps = gap.saturating_mul(children.len().saturating_sub(1) as u16);
            match direction {
               Direction::Horizontal => (
                  children
                     .iter()
                     .fold(0u16, |a, c| a.saturating_add(c.width))
                     .saturating_add(gaps),
                  children.iter().map(|c| c.height).max().unwrap_or(0),
               ),
               Direction::Vertical => (
                  children.iter().map(|c| c.width).max().unwrap_or(0),
                  children
                     .iter()
                     .fold(0u16, |a, c| a.saturating_add(c.height))
                     .saturating_add(gaps),
               ),
            }
         }
      };
      let b = if frame.border.is_some() { 2 } else { 0 };
      let [pt, pr, pb, pl] = frame.padding;
      let [mt, mr, mb, ml] = frame.margin;
      let grid = matches!(content, Content::Grid { .. });
      // A canvas's width/height are its outer size; for other nodes they size the content.
      let (mut w, mut h) = if grid {
         (
            cw.saturating_add(pl + pr + b),
            ch.saturating_add(pt + pb + b),
         )
      } else {
         (
            frame.width.map_or(cw.saturating_add(pl + pr + b), |w| w),
            frame.height.map_or(ch.saturating_add(pt + pb + b), |h| h),
         )
      };
      if let (Some(t), Some(_)) = (&frame.title, frame.border) {
         w = w.max(line_width(t).saturating_add(2));
      }
      w = w.max(frame.min_width);
      h = h.max(frame.min_height);
      if let Some(m) = frame.max_width {
         w = w.min(m);
      }
      if let Some(m) = frame.max_height {
         h = h.min(m);
      }
      Node {
         width: w.saturating_add(ml + mr),
         height: h.saturating_add(mt + mb),
         frame,
         content,
      }
   }

   /// Size along a direction.
   fn main(&self, d: Direction) -> u16 {
      match d {
         Direction::Horizontal => self.width,
         Direction::Vertical => self.height,
      }
   }

   /// Draw into `area` (clipped to the buffer), recording click regions in `paint`.
   pub fn render(&self, area: Rect, buf: &mut Buffer, paint: &mut Paint) {
      let area = shrink(area, self.frame.margin).intersection(buf.area);
      if area.is_empty() {
         return;
      }
      let f = &self.frame;
      if f.style != Style::default() {
         buf.set_style(area, f.style);
      }
      // Recorded before the children so they end up on top of it.
      let hover = f.handler.as_ref().and_then(|h| paint.hit(area, h));
      let mut inner = area;
      if let Some(kind) = f.border {
         let mut block = Block::new()
            .borders(Borders::ALL)
            .border_type(kind)
            .border_style(f.border_style);
         if let Some(t) = &f.title {
            block = block.title(t.clone());
         }
         inner = block.inner(area);
         block.render(area, buf);
         if !f.border_gradient.is_empty() {
            gradient_border(area, &f.border_gradient, buf);
         }
      }
      inner = shrink(inner, f.padding);
      if !inner.is_empty() {
         match &self.content {
            Content::Lines(rows) => render_rows(rows, f, inner, buf, paint),
            Content::Grid { buf: grid, hits } => {
               for y in 0..grid.area.height.min(inner.height) {
                  for x in 0..grid.area.width.min(inner.width) {
                     buf[(inner.x + x, inner.y + y)] = grid[(x, y)].clone();
                  }
               }
               for h in hits {
                  let r = Rect {
                     x: h.rect.x + inner.x,
                     y: h.rect.y + inner.y,
                     ..h.rect
                  }
                  .intersection(inner);
                  if let Some(st) = paint.hit(r, &h.handler) {
                     buf.set_style(r, st);
                  }
               }
            }
            Content::Group {
               direction,
               gap,
               cross,
               justify,
               children,
            } => render_group(
               *direction, *gap, *cross, *justify, children, inner, buf, paint,
            ),
         }
      }
      if let Some(st) = hover {
         buf.set_style(area, st);
      }
   }
}

/// Merge the cells each handler covers into one rectangle per handler (a handler on a list
/// of spans covers the whole list, so a click on a bar knows where along the bar it was).
pub fn union_hits(cells: &[(Rect, Rc<Handler>)]) -> Vec<(Rect, Rc<Handler>)> {
   let mut out: Vec<(Rect, Rc<Handler>)> = Vec::new();
   for (r, h) in cells {
      match out.iter_mut().find(|(_, o)| Rc::ptr_eq(o, h)) {
         Some((u, _)) => *u = u.union(*r),
         None => out.push((*r, h.clone())),
      }
   }
   out
}

fn render_rows(rows: &[Row], f: &Frame, inner: Rect, buf: &mut Buffer, paint: &mut Paint) {
   let h = (rows.len() as u16).min(inner.height);
   let y0 = inner.y + f.valign.offset(inner.height, h);
   for (i, row) in rows.iter().take(inner.height as usize).enumerate() {
      let line = &row.line;
      let lw = line_width(line);
      let align = match line.alignment {
         Some(Alignment::Left) => Align::Start,
         Some(Alignment::Center) => Align::Center,
         Some(Alignment::Right) => Align::End,
         None => f.align,
      };
      let y = y0 + i as u16;
      let x0 = inner.x + align.offset(inner.width, lw);
      let row_rect = Rect::new(x0, y, lw.min(inner.right().saturating_sub(x0)), 1);
      let row_hover = row.handler.as_ref().and_then(|h| paint.hit(row_rect, h));
      let mut x = x0;
      let mut cells = Vec::new();
      for (si, span) in line.spans.iter().enumerate() {
         if x >= inner.right() {
            break;
         }
         let w = span.width().min(u16::MAX as usize) as u16;
         let rect = Rect::new(x, y, w.min(inner.right() - x), 1);
         let style = line.style.patch(span.style);
         for (_, h) in row.spans.iter().filter(|(i, _)| *i == si) {
            cells.push((rect, h.clone()));
         }
         let (nx, _) = buf.set_stringn(
            x,
            y,
            span.content.as_ref(),
            (inner.right() - x) as usize,
            style,
         );
         x = nx.max(x + w.min(inner.right() - x));
      }
      for (rect, h) in union_hits(&cells) {
         if let Some(st) = paint.hit(rect, &h) {
            buf.set_style(rect, st);
         }
      }
      if let Some(st) = row_hover {
         buf.set_style(row_rect, st);
      }
   }
}

#[allow(clippy::too_many_arguments)]
fn render_group(
   direction: Direction,
   gap: u16,
   cross: Cross,
   justify: Justify,
   children: &[Node],
   inner: Rect,
   buf: &mut Buffer,
   paint: &mut Paint,
) {
   let n = children.len() as u32;
   if n == 0 {
      return;
   }
   let space = match direction {
      Direction::Horizontal => inner.width,
      Direction::Vertical => inner.height,
   } as u32;
   let mut sizes: Vec<u32> = children.iter().map(|c| c.main(direction) as u32).collect();
   let used: u32 = sizes.iter().sum::<u32>() + gap as u32 * (n - 1);
   let extra = space.saturating_sub(used);
   let weights: u32 = children.iter().map(|c| c.frame.grow as u32).sum();
   // Leftover space: grown children take it, otherwise `justify` spreads it.
   let (mut lead, mut between) = (0u32, gap as u32);
   if extra > 0 && weights > 0 {
      let mut given = 0;
      let last_grow = children.iter().rposition(|c| c.frame.grow > 0).unwrap_or(0);
      for (i, c) in children.iter().enumerate() {
         if c.frame.grow > 0 {
            let share = if i == last_grow {
               extra - given
            } else {
               extra * c.frame.grow as u32 / weights
            };
            sizes[i] += share;
            given += share;
         }
      }
   } else if extra > 0 {
      match justify {
         Justify::Start => {}
         Justify::Center => lead = extra / 2,
         Justify::End => lead = extra,
         Justify::Between if n > 1 => between += extra / (n - 1),
         Justify::Between => {}
         Justify::Around => {
            let each = extra / n;
            lead = each / 2;
            between += each;
         }
         Justify::Evenly => {
            let each = extra / (n + 1);
            lead = each;
            between += each;
         }
      }
   }
   let mut pos = lead;
   for (c, size) in children.iter().zip(sizes) {
      let size = size.min(space.saturating_sub(pos)) as u16;
      let p = pos.min(u16::MAX as u32) as u16;
      let rect = match direction {
         Direction::Horizontal => {
            let h = if cross == Cross::Stretch {
               inner.height
            } else {
               c.height.min(inner.height)
            };
            let y = inner.y + cross_offset(cross, inner.height, h);
            Rect {
               x: inner.x + p,
               y,
               width: size,
               height: h,
            }
         }
         Direction::Vertical => {
            let w = if cross == Cross::Stretch {
               inner.width
            } else {
               c.width.min(inner.width)
            };
            let x = inner.x + cross_offset(cross, inner.width, w);
            Rect {
               x,
               y: inner.y + p,
               width: w,
               height: size,
            }
         }
      };
      c.render(rect, buf, paint);
      pos += size as u32 + between;
   }
}

fn cross_offset(c: Cross, space: u16, size: u16) -> u16 {
   match c {
      Cross::Start | Cross::Stretch => 0,
      Cross::Center => Align::Center.offset(space, size),
      Cross::End => Align::End.offset(space, size),
   }
}

fn sgr_color(c: Color, fg: bool) -> String {
   let base = if fg { 30 } else { 40 };
   match c {
      Color::Reset => format!("{}", base + 9),
      Color::Black => format!("{base}"),
      Color::Red => format!("{}", base + 1),
      Color::Green => format!("{}", base + 2),
      Color::Yellow => format!("{}", base + 3),
      Color::Blue => format!("{}", base + 4),
      Color::Magenta => format!("{}", base + 5),
      Color::Cyan => format!("{}", base + 6),
      Color::Gray => format!("{}", base + 7),
      Color::DarkGray => format!("{}", base + 60),
      Color::LightRed => format!("{}", base + 61),
      Color::LightGreen => format!("{}", base + 62),
      Color::LightYellow => format!("{}", base + 63),
      Color::LightBlue => format!("{}", base + 64),
      Color::LightMagenta => format!("{}", base + 65),
      Color::LightCyan => format!("{}", base + 66),
      Color::White => format!("{}", base + 67),
      Color::Rgb(r, g, b) => format!("{};2;{r};{g};{b}", base + 8),
      Color::Indexed(i) => format!("{};5;{i}", base + 8),
   }
}

fn sgr(fg: Color, bg: Color, m: Modifier) -> String {
   let mut codes = vec!["0".to_string()];
   for (flag, code) in [
      (Modifier::BOLD, "1"),
      (Modifier::DIM, "2"),
      (Modifier::ITALIC, "3"),
      (Modifier::UNDERLINED, "4"),
      (Modifier::SLOW_BLINK, "5"),
      (Modifier::REVERSED, "7"),
      (Modifier::HIDDEN, "8"),
      (Modifier::CROSSED_OUT, "9"),
   ] {
      if m.contains(flag) {
         codes.push(code.into());
      }
   }
   if fg != Color::Reset {
      codes.push(sgr_color(fg, true));
   }
   if bg != Color::Reset {
      codes.push(sgr_color(bg, false));
   }
   format!("\x1b[{}m", codes.join(";"))
}

/// The buffer as text with ANSI colors (or plain, with `color = false`), trailing blanks
/// trimmed.
pub fn to_ansi(buf: &Buffer, color: bool) -> String {
   let mut out = String::new();
   let a = buf.area;
   for y in a.top()..a.bottom() {
      let last = (a.left()..a.right())
         .rev()
         .find(|&x| {
            let c = &buf[(x, y)];
            c.symbol() != " "
               || c.bg != Color::Reset
               || c
                  .modifier
                  .intersects(Modifier::REVERSED | Modifier::UNDERLINED)
         })
         .map(|x| x + 1)
         .unwrap_or(a.left());
      let plain = (Color::Reset, Color::Reset, Modifier::empty());
      let mut cur = plain;
      let mut hidden = 0;
      for x in a.left()..last {
         let c = &buf[(x, y)];
         // The cells after a wide character are covered by it.
         if hidden > 0 {
            hidden -= 1;
            continue;
         }
         hidden = unicode_width::UnicodeWidthStr::width(c.symbol()).saturating_sub(1);
         if color {
            let s = (c.fg, c.bg, c.modifier);
            if cur != s {
               out.push_str(&sgr(s.0, s.1, s.2));
               cur = s;
            }
         }
         out.push_str(c.symbol());
      }
      if color && cur != plain {
         out.push_str("\x1b[0m");
      }
      out.push('\n');
   }
   while out.ends_with("\n\n") {
      out.pop();
   }
   out
}

#[cfg(test)]
pub mod tests {
   use super::*;
   use katatui::konfig::mlua::Lua;

   pub fn build(lua: &Lua) -> Rc<Build> {
      Rc::new(Build {
         styles: Styles::new(&"key = { fg = \"#ff0000\", bold = true }\n".parse().unwrap())
            .unwrap(),
         logo: LogoSettings::default(),
         auto_logo: "linux".into(),
         config_dir: None,
         screen: (100, 40),
         time: 0.0,
         lua: lua.weak(),
         floats: RefCell::default(),
      })
   }

   fn scene(lua: &Lua, src: &str) -> R<Scene> {
      let v: LuaValue = lua.load(src).eval().unwrap();
      build(lua).root(&v, Direction::Horizontal, 2, Align::Start, false)
   }

   fn draw(src: &str) -> (Node, String) {
      let lua = Lua::new();
      let s = scene(&lua, src).unwrap();
      let node = s.root;
      let mut buf = Buffer::empty(Rect::new(0, 0, node.width, node.height));
      node.render(buf.area, &mut buf, &mut Paint::default());
      (node, to_ansi(&buf, false))
   }

   #[test]
   fn lines_spans_and_markup() {
      let (n, text) = draw(
         r#"return { { lines = { "plain {key}k{/}", { { text = "{raw}", style = "key" }, " v" }, nil, false, { 1, 2.5 } } } }"#,
      );
      assert_eq!(n.height, 3);
      assert_eq!(text, "plain k\n{raw} v\n12.5\n");
   }

   #[test]
   fn groups_and_borders() {
      let (n, text) =
         draw(r#"return { { "a", "bb" }, { border = "plain", title = "t", lines = { "x" } } }"#);
      assert_eq!((n.width, n.height), (2 + 2 + 3, 3));
      assert_eq!(text, "a   ┌t┐\nbb  │x│\n    └─┘\n");
   }

   #[test]
   fn wrap_ellipsis_and_typos() {
      let (_, text) = draw(
         r#"return { { width = 9, wrap = true, lines = { "aaa bbb ccc", "{b}dddddddddddd{/}" } } }"#,
      );
      assert_eq!(text, "aaa bbb\nccc\nddddddddd\nddd\n");
      let (_, text) = draw(
         r#"return { { max_width = 6, overflow = "ellipsis", lines = { "abcdefgh", "ab" } } }"#,
      );
      assert_eq!(text, "abcde…\nab\n");
      let lua = Lua::new();
      let err = scene(&lua, r#"return { { bordr = true, lines = { "x" } } }"#)
         .err()
         .unwrap();
      assert!(err.contains("did you mean \"border\""), "{err}");
      let err = scene(
         &lua,
         r#"return { { lines = { { text = "x", fgg = "red" } } } }"#,
      )
      .err()
      .unwrap();
      assert!(err.contains("\"fg\""), "{err}");
      assert!(
         scene(
            &lua,
            r#"return { { _mine = 1, lines = { { "x", _data = {} } } } }"#
         )
         .is_ok()
      );
   }

   #[test]
   fn border_gradient() {
      let lua = Lua::new();
      let s = scene(
         &lua,
         r##"return { { border = true, border_gradient = { "#ff0000", "#0000ff" }, title = "t", lines = { "x", "y" } } }"##,
      )
      .unwrap();
      let node = s.root;
      let mut buf = Buffer::empty(Rect::new(0, 0, node.width, node.height));
      node.render(buf.area, &mut buf, &mut Paint::default());
      let bottom = node.height - 1;
      assert_eq!(buf[(0, 0)].fg, Color::Rgb(255, 0, 0));
      assert_eq!(buf[(0, bottom)].fg, Color::Rgb(0, 0, 255));
      // The title text isn't recolored.
      assert_eq!(buf[(1, 0)].symbol(), "t");
      assert_ne!(buf[(1, 0)].fg, Color::Rgb(255, 0, 0));
      assert!(
         scene(
            &lua,
            r#"return { { border_gradient = { "nope" }, lines = { "x" } } }"#
         )
         .is_err()
      );
   }

   #[test]
   fn alignment_padding_margin() {
      let (_, text) = draw(
         r#"return { { width = 6, align = "right", padding = {0, 1}, margin = {1, 0, 0, 0}, lines = { "ab", { "c", align = "center" } } } }"#,
      );
      assert_eq!(text, "\n   ab\n  c\n");
   }

   #[test]
   fn grow_justify_stretch() {
      let (_, text) = draw(
         r#"return { { direction = "horizontal", width = 10, gap = 0, children = { { "a" }, { "b", grow = 1, align = "right" } } } }"#,
      );
      assert_eq!(text, "a        b\n");
      let (_, text) = draw(
         r#"return { { direction = "horizontal", width = 7, gap = 0, justify = "between", children = { "a", "b", "c" } } }"#,
      );
      assert_eq!(text, "a  b  c\n");
      let (_, text) = draw(
         r#"return { { direction = "horizontal", width = 5, justify = "center", gap = 0, children = { "x" } } }"#,
      );
      assert_eq!(text, "  x\n");
      let (_, text) = draw(
         r##"return { { cross = "stretch", gap = 0, children = { { "ab" }, { "c", style = { bg = "#000000" } } } } }"##,
      );
      assert_eq!(text, "ab\nc \n");
   }

   #[test]
   fn floats_and_percent() {
      let lua = Lua::new();
      let s = scene(&lua, r#"return { "flow", { x = 1, y = 2, anchor = "bottom_right", lines = { "f" } }, { width = "10%", lines = { "p" } } }"#).unwrap();
      assert_eq!(s.floats.len(), 1);
      assert_eq!(s.root.width, 4 + 2 + 10);
      let r = s.floats[0].rect(Rect::new(0, 0, 20, 10));
      assert_eq!((r.x, r.y), (18, 7));
   }

   #[test]
   fn hover_and_hits() {
      let lua = Lua::new();
      let s = scene(&lua, r##"return { { lines = { { "x", { text = "btn", id = "b", on_click = function() end, hover = { bg = "#ffffff" } } } } } }"##).unwrap();
      let mut buf = Buffer::empty(Rect::new(0, 0, 10, 1));
      let mut p = Paint {
         mouse: Some((2, 0)),
         hits: Vec::new(),
      };
      s.root.render(buf.area, &mut buf, &mut p);
      assert_eq!(p.hits.len(), 1);
      assert_eq!(p.hits[0].rect, Rect::new(1, 0, 3, 1));
      assert_eq!(p.hits[0].handler.id.as_deref(), Some("b"));
      assert_eq!(buf[(1, 0)].bg, Color::Rgb(255, 255, 255));
      assert_eq!(buf[(0, 0)].bg, Color::Reset);
   }

   #[test]
   fn logos_and_errors() {
      let (n, _) = draw(r#"return { { logo = "arch" } }"#);
      assert_eq!(n.height, 7);
      let lua = Lua::new();
      for bad in [
         r#"return { { logo = "nope" } }"#,
         r#"return { { border = "wavy" } }"#,
         r#"return { { lines = { { text = "x", fg = "notacolor" } } } }"#,
         r#"return { { width = "lots", lines = {} } }"#,
         r#"return { { canvas = function() end } }"#,
         r#"return { { anchor = "middle_earth", lines = {} } }"#,
      ] {
         assert!(scene(&lua, bad).is_err(), "{bad}");
      }
   }

   #[test]
   fn wide_characters() {
      let mut buf = Buffer::empty(Rect::new(0, 0, 5, 1));
      buf.set_string(0, 0, "日x", Style::default());
      assert_eq!(to_ansi(&buf, false), "日x\n");
   }

   #[test]
   fn ansi_output() {
      let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
      buf.set_string(
         0,
         0,
         "hi",
         Style::default()
            .fg(Color::Rgb(1, 2, 3))
            .add_modifier(Modifier::BOLD),
      );
      assert_eq!(to_ansi(&buf, true), "\x1b[0;1;38;2;1;2;3mhi\x1b[0m\n");
   }
}
