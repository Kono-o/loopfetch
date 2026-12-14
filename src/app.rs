//! The katatui app, plus the pieces `--once` and `--check` share with it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use katatui::crossterm::event::{
   Event, KeyEventKind, MouseButton, MouseEvent as CtMouse, MouseEventKind,
};
use katatui::konfig::mlua::{Function, Value as LuaValue};
use katatui::konfig::{Konfig, KonfigBuilder, Table, Value};
use katatui::ratatui::Frame;
use katatui::ratatui::buffer::Buffer;
use katatui::ratatui::layout::Rect;
use katatui::ratatui::style::Style;
use katatui::ratatui::text::{Line, Span};
use katatui::ratatui::widgets::{BorderType, Clear, Widget};
use katatui::{App, AppResult, Context, Settings as LoopSettings};

use crate::canvas::Canvas;
use crate::fetch::{Engine, MediaCommand, Module};
use crate::keys;
use crate::lua_api::{self, Live, MouseEvent, Request, Shared, lock};
use crate::settings::{Align, Resolved, Settings, merge, set_path};
use crate::style::parse_color;
use crate::view::{Build, Content, Frame as BoxFrame, Hit, Node, Paint, Row, Scene, Tooltip};

pub const DEFAULT_CONFIG: &str = include_str!("../lua/default_config.lua");
const NOTIFY_LIMIT: usize = 4;
const ERROR_REPEAT: Duration = Duration::from_secs(5);

/// Process-wide state the static `App` hooks need.
pub struct Globals {
   pub shared: Shared,
   pub engine: Engine,
   /// Values from the command line, merged over the config.
   pub cli: Table,
   pub config_path: Option<PathBuf>,
}

pub static GLOBALS: OnceLock<Globals> = OnceLock::new();

/// The config loader: `config.lua` (written on first run), or the file given with
/// `--config`, with the loopfetch Lua API installed.
pub fn builder(g: &Globals) -> KonfigBuilder {
   let (shared, engine) = (g.shared.clone(), g.engine.clone());
   let b = match &g.config_path {
      Some(p) => {
         let dir = p
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), PathBuf::from);
         Konfig::builder("loopfetch").dir(dir).file(
            p.file_name()
               .map(|f| f.to_string_lossy().into_owned())
               .unwrap_or_default(),
         )
      }
      None => Konfig::builder("loopfetch").default_file("config.lua", DEFAULT_CONFIG),
   };
   b.capture_print(true)
      .lua_setup(move |lua| lua_api::install(lua, &shared, &engine))
}

/// Settings from the config, the command line and live overrides.
pub fn resolve(cfg: Option<&Konfig>, cli: &Table, overrides: &Table) -> Result<Resolved, String> {
   let mut over = cli.clone();
   merge(&mut over, overrides);
   let base = cfg.map(|c| c.table().clone()).unwrap_or_default();
   Settings::resolve(&base, &over)
}

/// Apply the refresh intervals to the engine.
pub fn apply_refresh(engine: &Engine, r: &Resolved) {
   engine.reset_intervals();
   for (m, secs) in &r.refresh {
      engine.set_interval(*m, *secs);
   }
}

/// Run `panels()` (or the built-in default) and build the scene.
pub fn build(cfg: &Konfig, r: &Resolved, engine: &Engine, live: &Live) -> Result<Scene, String> {
   let lua = cfg.lua().ok_or("panels need a Lua config")?;
   let value = match lua_api::panels(cfg) {
      Some(LuaValue::Function(f)) => {
         let ctx = lua_api::ctx_table(lua, live).map_err(|e| e.to_string())?;
         f.call::<LuaValue>(ctx)
            .map_err(|e| format!("panels(): {e}"))?
      }
      Some(v) => v,
      None => {
         let lf: katatui::konfig::mlua::Table =
            lua.globals().get("lf").map_err(|e| e.to_string())?;
         let f: Function = lf.get("default_panels").map_err(|e| e.to_string())?;
         f.call::<LuaValue>(())
            .map_err(|e| format!("default panels: {e}"))?
      }
   };
   engine.want(Module::Os);
   let auto = engine
      .get(Module::Os)
      .and_then(|s| {
         s.value
            .get("logo")
            .and_then(Value::as_str)
            .map(str::to_string)
      })
      .unwrap_or_else(|| "linux".into());
   let s = &r.settings;
   let b = Rc::new(Build {
      styles: r.styles.clone(),
      logo: s.logo.clone(),
      auto_logo: auto,
      config_dir: cfg.dir().map(PathBuf::from),
      screen: (live.width, live.height),
      time: live.time,
      lua: lua.weak(),
      floats: RefCell::default(),
   });
   b.root(
      &value,
      s.layout.direction,
      s.layout.gap,
      s.layout.cross,
      s.layout.reverse,
   )
}

/// Draw a scene (or an error) onto a fresh screen of `area`, then let the config's
/// `draw(c)` hook paint over it. Returns the screen, its click regions and a hook error.
pub fn compose(
   cfg: Option<&Konfig>,
   scene: Option<&Scene>,
   error: Option<&str>,
   s: &Settings,
   area: Rect,
   mouse: Option<(u16, u16)>,
) -> (Buffer, Vec<Hit>, Option<String>) {
   let mut buf = Buffer::empty(area);
   let bg = match scene {
      Some(sc) => sc.build.styles.color(&s.background),
      None => parse_color(&s.background),
   };
   if let Some(bg) = bg.filter(|_| !s.background.is_empty()) {
      buf.set_style(area, Style::default().bg(bg));
   }
   let mut paint = Paint {
      mouse,
      hits: Vec::new(),
   };
   let Some(scene) = scene else {
      let msg = error.unwrap_or("loading…");
      let rows = msg
         .lines()
         .map(|l| Row::plain(Line::raw(l.to_string())))
         .collect();
      let node = Node::new(
         BoxFrame {
            border: Some(BorderType::Rounded),
            title: Some(Line::raw(" loopfetch ")),
            padding: [0, 1, 0, 1],
            ..BoxFrame::default()
         },
         Content::Lines(rows),
      );
      node.render(place(&node, area, s), &mut buf, &mut paint);
      return (buf, paint.hits, None);
   };
   scene
      .root
      .render(place(&scene.root, area, s), &mut buf, &mut paint);
   for f in &scene.floats {
      f.node.render(f.rect(area), &mut buf, &mut paint);
   }
   let mut hook_error = None;
   if let Some(cfg) = cfg
      && let Some(f) = lua_api::hook(cfg, "draw")
      && let Some(lua) = cfg.lua()
   {
      let canvas = Canvas::new(buf.clone(), scene.build.clone());
      match canvas.run(lua, &f) {
         Ok((drawn, hits)) => {
            buf = drawn;
            for mut h in hits {
               h.rect.x += area.x;
               h.rect.y += area.y;
               if let Some(st) = h.handler.hover.filter(|_| paint.over(h.rect)) {
                  buf.set_style(h.rect, st);
               }
               paint.hits.push(h);
            }
         }
         Err(e) => hook_error = Some(format!("draw(): {e}")),
      }
   }
   if let Some(err) = draw_tooltip(&scene.build, &paint, area, &mut buf) {
      hook_error.get_or_insert(err);
   }
   (buf, paint.hits, hook_error)
}

/// Draw the tooltip of the topmost hovered element that has one, next to the mouse.
fn draw_tooltip(build: &Build, paint: &Paint, area: Rect, buf: &mut Buffer) -> Option<String> {
   let (mx, my) = paint.mouse?;
   let hit = paint
      .hits
      .iter()
      .rev()
      .find(|h| h.handler.tooltip.is_some() && paint.over(h.rect))?;
   let (rows, err) = match hit.handler.tooltip.as_ref()? {
      Tooltip::Rows(rows) => (rows.clone(), None),
      Tooltip::Func(f) => match f
         .call::<LuaValue>(hit.handler.id.clone())
         .map_err(|e| e.to_string())
         .and_then(|v| build.rows(&v))
      {
         Ok(rows) => (rows, None),
         Err(e) => {
            let e = format!("tooltip: {e}");
            (vec![Row::plain(Line::raw("⚠ tooltip error"))], Some(e))
         }
      },
   };
   if rows.is_empty() {
      return err;
   }
   let style = |k: &str| build.styles.get(k).unwrap_or_default();
   let node = Node::new(
      BoxFrame {
         border: Some(BorderType::Rounded),
         border_style: style("tooltip_border"),
         style: style("tooltip"),
         padding: [0, 1, 0, 1],
         ..BoxFrame::default()
      },
      Content::Lines(rows),
   );
   let (w, h) = (node.width.min(area.width), node.height.min(area.height));
   // Below-right of the pointer; flipped to the other side where it would leave the screen.
   let x = if mx + 2 + w <= area.right() {
      mx + 2
   } else {
      mx.saturating_sub(w + 1).max(area.x)
   };
   let y = if my + 1 + h <= area.bottom() {
      my + 1
   } else {
      my.saturating_sub(h).max(area.y)
   };
   let rect = Rect::new(x, y, w, h).intersection(area);
   Clear.render(rect, buf);
   node.render(rect, buf, &mut Paint::default());
   err
}

/// Run `panels()` until the modules it reads have values (or `timeout` passes), so the
/// first frame isn't full of placeholders. Conditional code can reveal more modules once
/// others arrive, hence a few rounds.
pub fn prime(cfg: &Konfig, r: &Resolved, engine: &Engine, live: &Live, timeout: Duration) {
   let deadline = Instant::now() + timeout;
   for _ in 0..4 {
      let _ = build(cfg, r, engine, live);
      let wanted = engine.wanted();
      let left = deadline.saturating_duration_since(Instant::now());
      if wanted.iter().all(|m| engine.generation(*m) > 0) || left.is_zero() {
         return;
      }
      engine.wait(&wanted, 1, left);
   }
}

/// Where the tree goes on a screen of `area`.
pub fn place(node: &Node, area: Rect, s: &Settings) -> Rect {
   let m = s.layout.margin;
   let inner = Rect {
      x: area.x.saturating_add(m),
      y: area.y.saturating_add(m.div_ceil(2)),
      width: area.width.saturating_sub(m * 2),
      height: area.height.saturating_sub(m.div_ceil(2) * 2),
   };
   let w = node.width.min(inner.width);
   let h = node.height.min(inner.height);
   Rect {
      x: inner.x + s.layout.align.offset(inner.width, w),
      y: inner.y + s.layout.valign.offset(inner.height, h),
      width: w,
      height: h,
   }
}

struct Notice {
   text: String,
   until: Instant,
   error: bool,
}

pub struct LoopFetch {
   g: &'static Globals,
   resolved: Resolved,
   good_overrides: Table,
   scene: Option<Scene>,
   /// The composed screen and its click regions.
   screen: Buffer,
   hits: Vec<Hit>,
   last_error: Option<String>,
   notices: Vec<Notice>,
   errors: HashMap<String, Instant>,
   help: bool,
   start: Instant,
   /// The last rejected reload, so auto-reload retries don't repeat it.
   reload_error: Option<String>,
   /// The `on_click` handler a held mouse button went down on: drags go to it.
   pressed: Option<(Function, Rect, Option<String>)>,
   /// Modules `rebuild` already waited for: one that never arrives mustn't stall every tick.
   waited: Vec<Module>,
}

impl LoopFetch {
   fn notify(&mut self, text: impl Into<String>, secs: f64, error: bool) {
      if !self.resolved.settings.notifications.enabled {
         return;
      }
      let secs = if secs > 0.0 {
         secs
      } else {
         self.resolved.settings.notifications.duration
      };
      self.notices.push(Notice {
         text: text.into(),
         until: Instant::now() + Duration::from_secs_f64(secs.clamp(0.1, 600.0)),
         error,
      });
      let n = self.notices.len();
      if n > NOTIFY_LIMIT {
         self.notices.drain(..n - NOTIFY_LIMIT);
      }
   }

   /// Show an error (first line on screen, all of it in the debug log), at most once every
   /// few seconds per message.
   fn error(&mut self, ctx: &mut Context, msg: String) {
      let now = Instant::now();
      if self
         .errors
         .get(&msg)
         .is_some_and(|t| now.duration_since(*t) < ERROR_REPEAT)
      {
         return;
      }
      self.errors.insert(msg.clone(), now);
      self
         .errors
         .retain(|_, t| now.duration_since(*t) < ERROR_REPEAT * 4);
      self.notify(short(&msg), 5.0, true);
      ctx.error(msg);
   }

   fn live(&self, ctx: &Context) -> Live {
      let rt = ctx.runtime();
      let b = lock(&self.g.shared);
      Live {
         mouse: b.live.mouse,
         button: b.live.button.clone(),
         width: ctx.area().width,
         height: ctx.area().height,
         time: self.start.elapsed().as_secs_f64(),
         frame: rt.frame(),
         tick: rt.tick(),
         fps: rt.fps(),
      }
   }

   fn set(&self, path: &str, value: Option<Value>) {
      let mut b = lock(&self.g.shared);
      set_path(&mut b.overrides, path, value);
      b.dirty = true;
   }

   /// Re-read settings after a reload or `lf.set`. A bad override is dropped.
   fn resettle(&mut self, ctx: &mut Context) {
      let overrides = lock(&self.g.shared).overrides.clone();
      match resolve(ctx.config(), &self.g.cli, &overrides) {
         Ok(r) => {
            self.resolved = r;
            self.good_overrides = overrides;
         }
         Err(e) => {
            lock(&self.g.shared).overrides = self.good_overrides.clone();
            self.error(ctx, e);
            if let Ok(r) = resolve(ctx.config(), &self.g.cli, &self.good_overrides) {
               self.resolved = r;
            }
         }
      }
      let s = &self.resolved.settings;
      ctx.runtime_mut().set_fps(s.fps);
      ctx.runtime_mut().set_tps(s.tps);
      apply_refresh(&self.g.engine, &self.resolved);
      let mut b = lock(&self.g.shared);
      b.effective = self.resolved.table.clone();
      b.dirty = false;
   }

   fn rebuild(&mut self, ctx: &mut Context) {
      let live = self.live(ctx);
      lock(&self.g.shared).live = live.clone();
      let Some(cfg) = ctx.config() else { return };
      let engine = &self.g.engine;
      let mut result = build(cfg, &self.resolved, engine, &live);
      if result.is_err() {
         // A module read for the first time is still `{ pending = true }`, which code like
         // `"x" .. fetch.kernel.release` can't handle. Give new modules a moment, then retry.
         let pending: Vec<Module> = engine
            .wanted()
            .into_iter()
            .filter(|m| engine.generation(*m) == 0 && !self.waited.contains(m))
            .collect();
         if !pending.is_empty() {
            self.waited.extend(&pending);
            engine.wait(&pending, 1, Duration::from_millis(500));
            result = build(cfg, &self.resolved, engine, &live);
         }
      }
      lua_api::save_state(cfg, &self.g.shared);
      for line in cfg.take_log() {
         ctx.info(line);
      }
      match result {
         Ok(n) => {
            self.scene = Some(n);
            self.last_error = None;
         }
         Err(e) => {
            self.last_error = Some(e.clone());
            self.error(ctx, e);
         }
      }
   }

   fn action(&mut self, ctx: &mut Context, name: &str) {
      let s = &self.resolved.settings;
      let e = &self.g.engine;
      match name {
         "quit" => ctx.exit(),
         "reload" => ctx.reload(),
         "help" => self.help = !self.help,
         "toggle_debug" => ctx.toggle_debug(),
         "swap_direction" => {
            let d = s.layout.direction.flip();
            self.set("layout.direction", Value::try_from(d).ok());
         }
         "reverse" => {
            let r = !s.layout.reverse;
            self.set("layout.reverse", Some(Value::Boolean(r)));
         }
         "refresh" => {
            e.refresh(None);
            self.notify("refreshing", 0.0, false);
         }
         "pause" => {
            let p = !e.paused();
            e.set_paused(p);
            self.notify(if p { "paused" } else { "resumed" }, 0.0, false);
         }
         "play_pause" => e.media(MediaCommand::PlayPause),
         "next_track" => e.media(MediaCommand::Next),
         "previous_track" => e.media(MediaCommand::Previous),
         "stop" => e.media(MediaCommand::Stop),
         "seek_forward" => e.media(MediaCommand::Seek(5.0)),
         "seek_backward" => e.media(MediaCommand::Seek(-5.0)),
         _ => {}
      }
   }

   fn handle_requests(&mut self, ctx: &mut Context) {
      let requests = std::mem::take(&mut lock(&self.g.shared).requests);
      for r in requests {
         match r {
            Request::Quit => ctx.exit(),
            Request::Reload => ctx.reload(),
            Request::ToggleDebug => ctx.toggle_debug(),
            Request::Notify(text, secs, err) => self.notify(text, secs, err),
            Request::Action(a) => self.action(ctx, &a),
         }
      }
   }

   /// Draw the scene into `self.screen` and publish what's under the mouse.
   fn compose(&mut self, ctx: &mut Context) {
      let mouse = lock(&self.g.shared).live.mouse;
      let (buf, hits, err) = compose(
         ctx.config(),
         self.scene.as_ref(),
         self.last_error.as_deref(),
         &self.resolved.settings,
         ctx.area(),
         mouse,
      );
      self.screen = buf;
      self.hits = hits;
      if let Some(e) = err {
         self.error(ctx, e);
      }
      self.publish_hover();
   }

   /// Update `lf.hovered` / `lf.rect`. Returns `true` if the hovered ids changed.
   fn publish_hover(&mut self) -> bool {
      let mut b = lock(&self.g.shared);
      let mouse = b.live.mouse;
      let over = |r: &Rect| {
         mouse.is_some_and(|(x, y)| x >= r.x && x < r.right() && y >= r.y && y < r.bottom())
      };
      let mut hovered = Vec::new();
      b.rects.clear();
      for h in &self.hits {
         if let Some(id) = &h.handler.id {
            b.rects.insert(
               id.clone(),
               (h.rect.x, h.rect.y, h.rect.width, h.rect.height),
            );
            if over(&h.rect) && !hovered.contains(id) {
               hovered.push(id.clone());
            }
         }
      }
      let changed = b.hovered != hovered;
      b.hovered = hovered;
      changed
   }

   /// Run `panels()` and draw.
   fn refresh(&mut self, ctx: &mut Context) {
      self.rebuild(ctx);
      self.compose(ctx);
   }

   /// After Lua ran in response to input: apply what it asked for and redraw.
   fn after_input(&mut self, ctx: &mut Context) {
      self.handle_requests(ctx);
      if lock(&self.g.shared).dirty {
         self.resettle(ctx);
      }
      if let Some(cfg) = ctx.config() {
         lua_api::save_state(cfg, &self.g.shared);
      }
      self.refresh(ctx);
   }

   fn mouse(&mut self, ctx: &mut Context, m: CtMouse) {
      let button = |b: MouseButton| match b {
         MouseButton::Left => "left",
         MouseButton::Right => "right",
         MouseButton::Middle => "middle",
      };
      let mut e = MouseEvent {
         x: m.column,
         y: m.row,
         ..MouseEvent::default()
      };
      match m.kind {
         MouseEventKind::Down(b) => (e.kind, e.button) = ("down", Some(button(b))),
         MouseEventKind::Up(b) => (e.kind, e.button) = ("up", Some(button(b))),
         MouseEventKind::Drag(b) => (e.kind, e.button) = ("drag", Some(button(b))),
         MouseEventKind::Moved => e.kind = "move",
         MouseEventKind::ScrollUp => (e.kind, e.delta) = ("scroll", 1),
         MouseEventKind::ScrollDown => (e.kind, e.delta) = ("scroll", -1),
         MouseEventKind::ScrollLeft => (e.kind, e.dx) = ("scroll", -1),
         MouseEventKind::ScrollRight => (e.kind, e.dx) = ("scroll", 1),
      }
      {
         let mut b = lock(&self.g.shared);
         b.live.mouse = Some((e.x, e.y));
         match e.kind {
            "down" | "drag" => b.live.button = e.button.map(str::to_string),
            "up" => b.live.button = None,
            _ => {}
         }
      }
      let Some(lua) = ctx.config().and_then(|c| c.lua()) else {
         return;
      };
      let mut acted = false;
      let mut errors = Vec::new();
      if let Some(f) = ctx.config().and_then(|c| lua_api::hook(c, "on_mouse")) {
         acted = true;
         match lua_api::mouse_table(lua, &e, None).and_then(|t| f.call::<Option<bool>>(t)) {
            Ok(Some(true)) => {
               self.after_input(ctx);
               return;
            }
            Ok(_) => {}
            Err(err) => errors.push(format!("on_mouse: {err}")),
         }
      }
      // The topmost region under the mouse that handles this kind of event.
      let pick = |want: fn(&crate::view::Handler) -> Option<&Function>| {
         self.hits.iter().rev().find_map(|h| {
            let r = h.rect;
            let inside = e.x >= r.x && e.x < r.right() && e.y >= r.y && e.y < r.bottom();
            inside
               .then(|| want(&h.handler).map(|f| (f.clone(), r, h.handler.id.clone())))
               .flatten()
         })
      };
      let target = match e.kind {
         "down" => pick(|h| h.on_click.as_ref()),
         "scroll" => pick(|h| h.on_scroll.as_ref()),
         // A drag belongs to what the button went down on, even outside it.
         "drag" => self.pressed.clone(),
         _ => None,
      };
      match e.kind {
         "down" => self.pressed = target.clone(),
         "up" => self.pressed = None,
         _ => {}
      }
      if let Some((f, rect, id)) = target {
         acted = true;
         let name = if e.kind == "scroll" {
            "on_scroll"
         } else {
            "on_click"
         };
         if let Err(err) = lua_api::mouse_table(lua, &e, Some((&rect, id.as_deref())))
            .and_then(|t| f.call::<()>(t))
         {
            errors.push(format!("{name}: {err}"));
         }
      }
      for err in errors {
         self.error(ctx, err);
      }
      if acted && e.kind != "move" {
         self.after_input(ctx);
      } else {
         // Only the mouse moved: redraw for hover styles, and re-run panels() if what's
         // hovered changed (configs can read `lf.hovered`).
         self.compose(ctx);
         if self.publish_hover() || acted {
            self.refresh(ctx);
         }
      }
   }

   fn key(&mut self, ctx: &mut Context, name: &str) {
      if self.help && name == "esc" {
         self.help = false;
         return;
      }
      let (on_key, bound) = match ctx.config() {
         Some(cfg) => (
            lua_api::hook(cfg, "on_key"),
            lua_api::key_function(cfg, name),
         ),
         None => (None, None),
      };
      // on_key(name) returning true swallows the key.
      if let Some(f) = on_key {
         match f.call::<Option<bool>>(name) {
            Ok(Some(true)) => return,
            Ok(_) => {}
            Err(e) => self.error(ctx, format!("on_key: {e}")),
         }
      }
      if let Some(f) = bound {
         if let Err(e) = f.call::<()>(()) {
            self.error(ctx, format!("keys[\"{name}\"]: {e}"));
         }
         return;
      }
      let action = match self.resolved.settings.keys.get(name) {
         Some(Value::String(a)) => Some(a.clone()),
         Some(Value::Boolean(false)) => None,
         _ => keys::default_action(name).map(str::to_string),
      };
      if let Some(a) = action {
         self.action(ctx, &a);
      }
   }

   fn help_node(&self) -> Node {
      let mut bindings: Vec<(String, String)> = Vec::new();
      for (k, a) in keys::DEFAULTS {
         bindings.push((k.to_string(), a.to_string()));
      }
      for (k, v) in &self.resolved.settings.keys {
         bindings.retain(|(b, _)| b != k);
         if let Value::String(a) = v {
            bindings.push((k.clone(), a.clone()));
         }
      }
      bindings.retain(|(_, a)| a != "none");
      bindings.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
      let w = bindings.iter().map(|(k, _)| k.len()).max().unwrap_or(0);
      let key = self.resolved.styles.get("key").unwrap_or_default();
      let lines: Vec<Line<'static>> = bindings
         .into_iter()
         .map(|(k, a)| {
            let about = keys::ACTIONS
               .iter()
               .find(|(n, _)| *n == a)
               .map_or(a.as_str(), |(_, d)| d)
               .to_string();
            Line::from(vec![
               Span::styled(format!("{k:>w$}  "), key),
               Span::raw(about),
            ])
         })
         .collect();
      let frame = BoxFrame {
         border: Some(BorderType::Rounded),
         border_style: self.resolved.styles.get("border").unwrap_or_default(),
         title: Some(
            Line::from(" keys ").style(self.resolved.styles.get("title").unwrap_or_default()),
         ),
         padding: [0, 1, 0, 1],
         style: Style::default(),
         ..BoxFrame::default()
      };
      Node::new(
         frame,
         Content::Lines(lines.into_iter().map(Row::plain).collect()),
      )
   }

   fn render_notices(&self, buf: &mut Buffer) {
      let area = buf.area;
      let n = &self.resolved.settings.notifications;
      let styles = &self.resolved.styles;
      let style_of = |s: &str| {
         styles
            .get(s)
            .or_else(|| styles.color(s).map(|c| Style::default().fg(c)))
            .unwrap_or_default()
      };
      let mut y = area.bottom().saturating_sub(1);
      for notice in self.notices.iter().rev() {
         let st = if notice.error {
            style_of(&n.error_style)
         } else {
            style_of(&n.style)
         };
         let text = format!(" {} ", notice.text);
         let w =
            unicode_width::UnicodeWidthStr::width(text.as_str()).min(area.width as usize) as u16;
         let x = area.right().saturating_sub(w);
         let rect = Rect::new(x, y, w, 1).intersection(area);
         Clear.render(rect, buf);
         buf.set_stringn(
            x,
            y,
            &text,
            w as usize,
            st.add_modifier(katatui::ratatui::style::Modifier::REVERSED),
         );
         if y == area.top() {
            break;
         }
         y -= 1;
      }
   }
}

/// Replace paths to `.lua` files with their file names.
fn trim_paths(s: &str) -> String {
   let mut out = String::with_capacity(s.len());
   let mut rest = s;
   while let Some(i) = rest.find(".lua") {
      let (head, tail) = rest.split_at(i);
      // The path starts after the last space, quote or bracket.
      let start = head.rfind([' ', '"', '[', '(']).map_or(0, |p| p + 1);
      let path = &head[start..];
      out.push_str(&head[..start]);
      out.push_str(path.rsplit('/').next().unwrap_or(path));
      out.push_str(".lua");
      rest = &tail[4..];
   }
   out.push_str(rest);
   out
}

/// The first line of an error, shortened for a one-line notification.
pub fn short(msg: &str) -> String {
   let first = msg
      .lines()
      .find(|l| !l.trim().is_empty())
      .unwrap_or(msg)
      .trim();
   let first = trim_paths(first.strip_prefix("runtime error: ").unwrap_or(first));
   let first = first.replace("runtime error: ", "");
   let mut s: String = first.chars().take(100).collect();
   if first.chars().count() > 100 {
      s.push('…');
   }
   s
}

impl App for LoopFetch {
   const NAME: &'static str = "loopfetch";

   fn settings() -> LoopSettings {
      let g = GLOBALS
         .get()
         .expect("globals are set before the app starts");
      let debug = g.cli.get("debug").and_then(Value::as_bool).unwrap_or(false);
      let mouse = !g
         .cli
         .get("no_mouse")
         .and_then(Value::as_bool)
         .unwrap_or(false);
      LoopSettings::default()
         .fps(30)
         .tps(10)
         .auto_reload(true)
         .debug(debug)
         .mouse(mouse)
   }

   fn config() -> Option<KonfigBuilder> {
      GLOBALS.get().map(builder)
   }

   fn init(ctx: &mut Context) -> AppResult<Self> {
      // The terminal is up now, with its restore-on-panic hook; wrap that.
      crate::fetch::quiet_lane_panics();
      let g = GLOBALS.get().ok_or("globals not set")?;
      let resolved = resolve(ctx.config(), &g.cli, &Table::new())?;
      let mut app = LoopFetch {
         g,
         resolved,
         good_overrides: Table::new(),
         scene: None,
         screen: Buffer::empty(Rect::default()),
         hits: Vec::new(),
         last_error: None,
         notices: Vec::new(),
         errors: HashMap::new(),
         help: false,
         start: Instant::now(),
         reload_error: None,
         pressed: None,
         waited: Vec::new(),
      };
      app.resettle(ctx);
      if app.resolved.settings.debug {
         ctx.runtime_mut().set_debug(true);
      }
      let live = app.live(ctx);
      if let Some(cfg) = ctx.config() {
         prime(
            cfg,
            &app.resolved,
            &g.engine,
            &live,
            Duration::from_millis(700),
         );
      }
      app.refresh(ctx);
      Ok(app)
   }

   fn event(&mut self, ctx: &mut Context, event: Event) {
      match event {
         Event::Key(k) if k.kind != KeyEventKind::Release => {
            if let Some(name) = keys::name(&k) {
               self.key(ctx, &name);
               self.after_input(ctx);
            }
         }
         Event::Mouse(m) => self.mouse(ctx, m),
         Event::Resize(..) => self.refresh(ctx),
         _ => {}
      }
   }

   fn tick(&mut self, ctx: &mut Context) {
      for msg in crate::fetch::take_panics() {
         self.error(ctx, msg);
      }
      self.handle_requests(ctx);
      if lock(&self.g.shared).dirty {
         self.resettle(ctx);
      }
      self.refresh(ctx);
      let now = Instant::now();
      self.notices.retain(|n| n.until > now);
   }

   fn reloaded(&mut self, ctx: &mut Context) {
      self.reload_error = None;
      self.resettle(ctx);
      let live = self.live(ctx);
      if let Some(cfg) = ctx.config() {
         prime(
            cfg,
            &self.resolved,
            &self.g.engine,
            &live,
            Duration::from_millis(500),
         );
      }
      self.refresh(ctx);
      if self.last_error.is_none() {
         self.notify("config reloaded", 0.0, false);
      }
   }

   fn reload_failed(&mut self, _ctx: &mut Context, error: &str) {
      if self.reload_error.as_deref() == Some(error) {
         return;
      }
      self.reload_error = Some(error.to_string());
      self.notify(format!("reload failed: {}", short(error)), 6.0, true);
   }

   fn render(&self, _ctx: &Context, frame: &mut Frame) {
      let area = frame.area();
      let buf = frame.buffer_mut();
      // The composed screen; after a resize it may be a frame behind, so copy what fits.
      let fit = area.intersection(self.screen.area);
      for y in fit.top()..fit.bottom() {
         for x in fit.left()..fit.right() {
            buf[(x, y)] = self.screen[(x, y)].clone();
         }
      }
      if self.help {
         let node = self.help_node();
         let rect = Rect {
            x: area.x + Align::Center.offset(area.width, node.width),
            y: area.y + Align::Center.offset(area.height, node.height),
            width: node.width.min(area.width),
            height: node.height.min(area.height),
         };
         Clear.render(rect, buf);
         node.render(rect, buf, &mut Paint::default());
      }
      self.render_notices(buf);
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn shortens() {
      assert_eq!(
         short("runtime error: [string]:1: boom\nstack traceback:\n..."),
         "[string]:1: boom"
      );
      assert_eq!(short(&"x".repeat(150)).chars().count(), 101);
      assert_eq!(
         short("panels(): runtime error: ...ab/cd/live.lua:1: boom"),
         "panels(): live.lua:1: boom"
      );
      assert_eq!(
         short("lua error in \"/home/u/.config/loopfetch/config.lua\": x"),
         "lua error in \"config.lua\": x"
      );
   }
}
