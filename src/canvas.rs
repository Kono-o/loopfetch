//! `c`, the canvas handed to `canvas = function(c)` panels and the `draw(c)` hook.
//!
//! Coordinates are cells, 0-based from the canvas's top-left; anything outside is clipped.
//! Styles are anything a style can be (a style name, a color, a table).
//!
//! | method | |
//! |---|---|
//! | `c.width`, `c.height` | size |
//! | `c:set(x, y, ch, style)` | one cell |
//! | `c:get(x, y)` | `{ char, fg, bg, bold, ... }` of a cell, or nil |
//! | `c:print(x, y, text, style)` | text with markup, or a span/line table; returns the x after it |
//! | `c:fill(x, y, w, h, ch, style)` | fill a rectangle (default: spaces) |
//! | `c:paint(x, y, w, h, style)` | restyle cells, keeping their characters |
//! | `c:box(x, y, w, h, { border, style, title, fill })` | a bordered box |
//! | `c:line(x1, y1, x2, y2, ch, style)` | a straight line |
//! | `c:clear()` | blank everything |
//! | `c:draw(x, y, node)` | lay out any panel node here; returns its width, height |
//! | `c:region(x, y, w, h, handler)` | make an area clickable: a function, or `{ on_click, on_scroll, hover, id }` |
//! | `c:each(function(x, y, ch) return ch2, style end)` | transform every cell |

use std::rc::Rc;

use katatui::konfig::mlua::{
   self, Function, Lua, Table as LuaTable, UserData, UserDataFields, UserDataMethods,
   Value as LuaValue,
};
use katatui::ratatui::buffer::Buffer;
use katatui::ratatui::layout::Rect;
use katatui::ratatui::style::{Color, Modifier, Style};
use katatui::ratatui::widgets::{Block, Borders, Widget};

use crate::view::{Build, Handler, Hit, Paint, border_kind, get, lua_str, union_hits};

pub struct Canvas {
   buf: Buffer,
   hits: Vec<Hit>,
   build: Rc<Build>,
}

fn err(e: String) -> mlua::Error {
   mlua::Error::runtime(e)
}

/// A coordinate (any Lua number), floored.
fn coord(v: f64) -> i64 {
   v.floor() as i64
}

fn hex(c: Color) -> Option<String> {
   match c {
      Color::Rgb(r, g, b) => Some(format!("#{r:02x}{g:02x}{b:02x}")),
      Color::Reset => None,
      other => Some(format!("{other}").to_lowercase()),
   }
}

impl Canvas {
   pub fn new(buf: Buffer, build: Rc<Build>) -> Canvas {
      Canvas {
         buf,
         hits: Vec::new(),
         build,
      }
   }

   /// Call `f(c)` and hand back the drawn buffer and click regions.
   pub fn run(self, lua: &Lua, f: &Function) -> mlua::Result<(Buffer, Vec<Hit>)> {
      let ud = lua.create_userdata(self)?;
      f.call::<()>(&ud)?;
      let c: Canvas = ud.take()?;
      Ok((c.buf, c.hits))
   }

   /// The rectangle `(x, y, w, h)` clipped to the canvas, in buffer coordinates.
   fn rect(&self, x: f64, y: f64, w: f64, h: f64) -> Rect {
      let a = self.buf.area;
      let (x, y, w, h) = (coord(x), coord(y), coord(w).max(0), coord(h).max(0));
      let x0 = x.max(0);
      let y0 = y.max(0);
      let x1 = (x + w).min(a.width as i64);
      let y1 = (y + h).min(a.height as i64);
      if x1 <= x0 || y1 <= y0 {
         return Rect::new(a.x, a.y, 0, 0);
      }
      Rect::new(
         a.x + x0 as u16,
         a.y + y0 as u16,
         (x1 - x0) as u16,
         (y1 - y0) as u16,
      )
   }

   fn cell_at(&self, x: f64, y: f64) -> Option<(u16, u16)> {
      let a = self.buf.area;
      let (x, y) = (coord(x), coord(y));
      (x >= 0 && y >= 0 && x < a.width as i64 && y < a.height as i64)
         .then(|| (a.x + x as u16, a.y + y as u16))
   }

   fn style(&self, v: LuaValue) -> mlua::Result<Style> {
      self.build.style_value(v).map_err(err)
   }

   fn handler(&self, v: LuaValue) -> mlua::Result<Option<Rc<Handler>>> {
      match v {
         LuaValue::Function(f) => Ok(Some(Rc::new(Handler {
            on_click: Some(f),
            ..Handler::default()
         }))),
         LuaValue::Table(t) => self.build.handler(&t).map_err(err),
         other => Err(err(format!(
            "region: expected a function or a handler table, got {}",
            other.type_name()
         ))),
      }
   }
}

fn style_table(lua: &Lua, ch: &str, s: Style) -> mlua::Result<LuaTable> {
   let t = lua.create_table()?;
   t.set("char", ch)?;
   if let Some(fg) = s.fg.and_then(hex) {
      t.set("fg", fg)?;
   }
   if let Some(bg) = s.bg.and_then(hex) {
      t.set("bg", bg)?;
   }
   for (k, m) in [
      ("bold", Modifier::BOLD),
      ("italic", Modifier::ITALIC),
      ("underline", Modifier::UNDERLINED),
      ("dim", Modifier::DIM),
      ("reverse", Modifier::REVERSED),
      ("strike", Modifier::CROSSED_OUT),
   ] {
      if s.add_modifier.contains(m) {
         t.set(k, true)?;
      }
   }
   Ok(t)
}

impl UserData for Canvas {
   fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
      fields.add_field_method_get("width", |_, c| Ok(c.buf.area.width));
      fields.add_field_method_get("height", |_, c| Ok(c.buf.area.height));
   }

   fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
      methods.add_method_mut(
         "set",
         |_, c, (x, y, ch, style): (f64, f64, String, LuaValue)| {
            let st = c.style(style)?;
            if let Some(p) = c.cell_at(x, y) {
               let cell = &mut c.buf[p];
               cell.set_symbol(
                  ch.chars()
                     .next()
                     .map_or(" ".to_string(), |ch| ch.to_string())
                     .as_str(),
               );
               cell.set_style(st);
            }
            Ok(())
         },
      );
      methods.add_method("get", |lua, c, (x, y): (f64, f64)| match c.cell_at(x, y) {
         Some(p) => {
            let cell = &c.buf[p];
            Ok(LuaValue::Table(style_table(
               lua,
               cell.symbol(),
               cell.style(),
            )?))
         }
         None => Ok(LuaValue::Nil),
      });
      methods.add_method_mut(
         "print",
         |_, c, (x, y, text, style): (f64, f64, LuaValue, LuaValue)| {
            let base = c.style(style)?;
            let rows = c.build.rows(&text).map_err(err)?;
            let Some(row) = rows.into_iter().next() else {
               return Ok(coord(x));
            };
            let Some((px, py)) = c.cell_at(x.max(0.0), y) else {
               return Ok(coord(x));
            };
            let area = c.buf.area;
            // Text starting left of the canvas: skip the cut-off part.
            let mut skip = (-coord(x)).max(0) as usize;
            let mut cx = px;
            let mut cells = Vec::new();
            for (si, span) in row.line.spans.iter().enumerate() {
               let style = base.patch(row.line.style).patch(span.style);
               let mut content: String = span.content.to_string();
               if skip > 0 {
                  let w = unicode_width::UnicodeWidthStr::width(content.as_str());
                  if w <= skip {
                     skip -= w;
                     continue;
                  }
                  content = content.chars().skip(skip).collect();
                  skip = 0;
               }
               if cx >= area.right() {
                  break;
               }
               let start = cx;
               let (nx, _) =
                  c.buf
                     .set_stringn(cx, py, &content, (area.right() - cx) as usize, style);
               cx = nx;
               for (_, h) in row.spans.iter().filter(|(i, _)| *i == si) {
                  cells.push((
                     Rect::new(start - area.x, py - area.y, cx - start, 1),
                     h.clone(),
                  ));
               }
            }
            for (rect, handler) in union_hits(&cells) {
               c.hits.push(Hit { rect, handler });
            }
            if let Some(h) = &row.handler {
               c.hits.push(Hit {
                  rect: Rect::new(px - area.x, py - area.y, cx - px, 1),
                  handler: h.clone(),
               });
            }
            Ok((cx - area.x) as i64)
         },
      );
      methods.add_method_mut(
         "fill",
         |_, c, (x, y, w, h, ch, style): (f64, f64, f64, f64, Option<String>, LuaValue)| {
            let st = c.style(style)?;
            let r = c.rect(x, y, w, h);
            let sym = ch.and_then(|s| s.chars().next()).unwrap_or(' ').to_string();
            for py in r.top()..r.bottom() {
               for px in r.left()..r.right() {
                  let cell = &mut c.buf[(px, py)];
                  cell.reset();
                  cell.set_symbol(&sym);
                  cell.set_style(st);
               }
            }
            Ok(())
         },
      );
      methods.add_method_mut(
         "paint",
         |_, c, (x, y, w, h, style): (f64, f64, f64, f64, LuaValue)| {
            let st = c.style(style)?;
            let r = c.rect(x, y, w, h);
            c.buf.set_style(r, st);
            Ok(())
         },
      );
      methods.add_method_mut(
         "box",
         |_, c, (x, y, w, h, opts): (f64, f64, f64, f64, Option<LuaTable>)| {
            let r = c.rect(x, y, w, h);
            let mut block = Block::new().borders(Borders::ALL);
            if let Some(o) = &opts {
               let kind = match get(o, "border") {
                  LuaValue::String(s) => border_kind(&s.to_string_lossy()).map_err(err)?,
                  _ => Some(katatui::ratatui::widgets::BorderType::Rounded),
               };
               match kind {
                  Some(k) => block = block.border_type(k),
                  None => block = block.borders(Borders::NONE),
               }
               block = block.border_style(c.style(get(o, "style"))?);
               if let LuaValue::Nil = get(o, "fill") {
               } else {
                  let fill = c.style(get(o, "fill"))?;
                  c.buf.set_style(r, fill);
               }
               if let Some(t) = lua_str(&get(o, "title")) {
                  block = block.title(format!(" {t} "));
               }
            } else {
               block = block.border_type(katatui::ratatui::widgets::BorderType::Rounded);
            }
            block.render(r, &mut c.buf);
            Ok(())
         },
      );
      methods.add_method_mut(
         "line",
         |_, c, (x1, y1, x2, y2, ch, style): (f64, f64, f64, f64, Option<String>, LuaValue)| {
            let st = c.style(style)?;
            let sym = ch.and_then(|s| s.chars().next()).unwrap_or('•').to_string();
            // Bresenham.
            let (mut x, mut y, x2, y2) = (coord(x1), coord(y1), coord(x2), coord(y2));
            let (dx, dy) = ((x2 - x).abs(), -(y2 - y).abs());
            let (sx, sy) = (if x < x2 { 1 } else { -1 }, if y < y2 { 1 } else { -1 });
            let mut e = dx + dy;
            for _ in 0..10_000 {
               if let Some(p) = c.cell_at(x as f64, y as f64) {
                  let cell = &mut c.buf[p];
                  cell.set_symbol(&sym);
                  cell.set_style(st);
               }
               if x == x2 && y == y2 {
                  break;
               }
               let e2 = 2 * e;
               if e2 >= dy {
                  e += dy;
                  x += sx;
               }
               if e2 <= dx {
                  e += dx;
                  y += sy;
               }
            }
            Ok(())
         },
      );
      methods.add_method_mut("clear", |_, c, ()| {
         c.buf.reset();
         c.hits.clear();
         Ok(())
      });
      methods.add_method_mut("draw", |_, c, (x, y, node): (f64, f64, LuaValue)| {
         let build = c.build.clone();
         let before = build.floats.borrow().len();
         let Some(n) = build.node(&node).map_err(err)? else {
            return Ok((0, 0));
         };
         build.floats.borrow_mut().truncate(before);
         let r = c.rect(x, y, n.width as f64, n.height as f64);
         // Clipped on the left/top: draw into a scratch buffer and copy the visible part.
         let mut paint = Paint::default();
         let full = Rect::new(0, 0, n.width, n.height);
         let mut scratch = Buffer::empty(full);
         n.render(full, &mut scratch, &mut paint);
         let (ox, oy) = ((-coord(x)).max(0) as u16, (-coord(y)).max(0) as u16);
         for py in 0..r.height {
            for px in 0..r.width {
               if let Some(cell) = scratch.cell((px + ox, py + oy)) {
                  c.buf[(r.x + px, r.y + py)] = cell.clone();
               }
            }
         }
         let area = c.buf.area;
         for h in paint.hits {
            let hr = Rect {
               x: (h.rect.x + r.x).saturating_sub(ox),
               y: (h.rect.y + r.y).saturating_sub(oy),
               ..h.rect
            }
            .intersection(r);
            c.hits.push(Hit {
               rect: Rect {
                  x: hr.x - area.x,
                  y: hr.y - area.y,
                  ..hr
               },
               handler: h.handler,
            });
         }
         Ok((n.width, n.height))
      });
      methods.add_method_mut(
         "region",
         |_, c, (x, y, w, h, handler): (f64, f64, f64, f64, LuaValue)| {
            let r = c.rect(x, y, w, h);
            if let Some(h) = c.handler(handler)? {
               let a = c.buf.area;
               c.hits.push(Hit {
                  rect: Rect {
                     x: r.x - a.x,
                     y: r.y - a.y,
                     ..r
                  },
                  handler: h,
               });
            }
            Ok(())
         },
      );
      methods.add_method_mut("each", |lua, c, f: Function| {
         let a = c.buf.area;
         for y in 0..a.height {
            for x in 0..a.width {
               let p = (a.x + x, a.y + y);
               let sym = c.buf[p].symbol().to_string();
               let (ch, st): (LuaValue, LuaValue) = f.call((x, y, sym.as_str()))?;
               if let Some(ch) = lua_str(&ch) {
                  c.buf[p].set_symbol(
                     ch.chars()
                        .next()
                        .map_or(" ".to_string(), |c| c.to_string())
                        .as_str(),
                  );
               }
               if !st.is_nil() {
                  let st = c.build.style_value(st).map_err(err)?;
                  let cell = &mut c.buf[p];
                  cell.set_style(st);
               }
            }
         }
         let _ = lua;
         Ok(())
      });
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::view::{tests::build, to_ansi};

   fn run(src: &str, w: u16, h: u16) -> (String, Vec<Hit>) {
      let lua = Lua::new();
      let f: Function = lua.load(src).eval().unwrap();
      let c = Canvas::new(Buffer::empty(Rect::new(0, 0, w, h)), build(&lua));
      let (buf, hits) = c.run(&lua, &f).unwrap();
      (to_ansi(&buf, false), hits)
   }

   #[test]
   fn drawing() {
      let (text, _) = run(
         r#"return function(c)
            c:fill(0, 0, c.width, 1, "-")
            c:set(2, 1, "x")
            local x = c:print(4, 1, "{key}ab{/}c")
            c:set(x, 1, "!")
            c:line(0, 2, 3, 2, "=")
            c:print(-1, 3, "hello")
            c:set(99, 99, "?")
         end"#,
         8,
         4,
      );
      assert_eq!(text, "--------\n  x abc!\n====\nello\n");
   }

   #[test]
   fn boxes_nodes_and_regions() {
      let (text, hits) = run(
         r#"return function(c)
            c:box(0, 0, 5, 3, { border = "plain" })
            local w, h = c:draw(6, 0, { lines = { { text = "ok", on_click = function() end } } })
            c:region(0, 0, 2, 2, function() end)
            assert(w == 2 and h == 1)
            local cell = c:get(6, 0)
            assert(cell.char == "o")
            c:each(function(x, y, ch) if ch == "o" then return "0" end end)
         end"#,
         9,
         3,
      );
      assert_eq!(text, "┌───┐ 0k\n│   │\n└───┘\n");
      assert_eq!(hits.len(), 2);
      assert_eq!(hits[0].rect, Rect::new(6, 0, 2, 1));
      assert_eq!(hits[1].rect, Rect::new(0, 0, 2, 2));
   }

   #[test]
   fn canvas_is_gone_after_the_call() {
      let lua = Lua::new();
      let f: Function = lua.load("return function(c) saved = c end").eval().unwrap();
      Canvas::new(Buffer::empty(Rect::new(0, 0, 2, 2)), build(&lua))
         .run(&lua, &f)
         .unwrap();
      assert!(lua.load("saved:set(0, 0, 'x')").exec().is_err());
   }
}
