//! The `lf`, `fetch` and `mpris` Lua globals.
//!
//! * `fetch` reads the fetch engine. Reading `fetch.cpu` marks the module as wanted, so it
//!   gets probed and kept fresh; modules nobody reads are never probed. Values are cached
//!   per probe generation, so reading the same module many times per tick is cheap.
//! * `lf` is the app API (layout helpers, formatting, settings, notifications), built from
//!   the Rust functions here plus `lua/lf.lua`.
//! * `mpris` sends commands to the media player (`fetch.media` reads it).
//!
//! All three are read-only: a config can use them but not break them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};

use katatui::konfig::lua::{from_toml, readonly, to_toml};
use katatui::konfig::mlua::{self, Function, Lua, Table as LuaTable, Value as LuaValue};
use katatui::konfig::{Konfig, Table, Value};

use crate::fetch::{Engine, MediaCommand, Module};
use crate::logos;
use crate::settings::{get_path, merge, set_path};

const LF_LUA: &str = include_str!("../lua/lf.lua");

/// Requests from Lua to the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
   Quit,
   Reload,
   ToggleDebug,
   /// Text, seconds, is-error.
   Notify(String, f64, bool),
   Action(String),
}

/// What Lua can read about the running app.
#[derive(Clone, Debug, Default)]
pub struct Live {
   pub width: u16,
   pub height: u16,
   pub time: f64,
   pub frame: u64,
   pub tick: u64,
   pub fps: f32,
   /// Last known mouse cell.
   pub mouse: Option<(u16, u16)>,
   /// The button held down, if any ("left", "right", "middle").
   pub button: Option<String>,
}

/// State shared between the app and the Lua API.
#[derive(Default)]
pub struct Bridge {
   /// Live overrides from `lf.set`, merged over the config.
   pub overrides: Table,
   pub dirty: bool,
   /// The settings in effect, as a table (for `lf.get`).
   pub effective: Table,
   pub requests: Vec<Request>,
   pub live: Live,
   /// Ids under the mouse in the last drawn frame.
   pub hovered: Vec<String>,
   /// Where each id was drawn: `(x, y, w, h)`.
   pub rects: HashMap<String, (u16, u16, u16, u16)>,
   /// The `state` table, kept across reloads.
   pub state: Table,
}

pub type Shared = Arc<Mutex<Bridge>>;

pub fn lock(shared: &Shared) -> MutexGuard<'_, Bridge> {
   shared.lock().unwrap_or_else(|e| e.into_inner())
}

/// Register the globals. Runs before every config load.
pub fn install(lua: &Lua, shared: &Shared, engine: &Engine) -> mlua::Result<()> {
   let raw = lf_raw(lua, shared)?;
   let lf: LuaTable = lua.load(LF_LUA).set_name("@lf.lua").call(raw)?;
   lua.globals().set("lf", readonly(lua, lf, "lf")?)?;
   lua.globals().set("fetch", fetch_proxy(lua, engine)?)?;
   let mpris = mpris_raw(lua, engine)?;
   lua.globals().set("mpris", readonly(lua, mpris, "mpris")?)?;
   // `state` survives reloads: the app saves it after Lua runs and restores it here.
   let saved = lock(shared).state.clone();
   lua.globals()
      .set("state", from_toml(lua, &Value::Table(saved))?)?;
   Ok(())
}

/// Save the `state` table (values only; functions are dropped).
pub fn save_state(cfg: &Konfig, shared: &Shared) {
   let get =
      |t: Option<&LuaTable>| t.and_then(|t| t.raw_get::<Option<LuaTable>>("state").ok().flatten());
   let Some(lua) = cfg.lua() else { return };
   let state = get(cfg.lua_env()).or_else(|| {
      lua.globals()
         .get::<Option<LuaTable>>("state")
         .ok()
         .flatten()
   });
   if let Some(t) = state {
      lock(shared).state = state_table(&t, &mut Vec::new());
   }
}

/// `state` as data, entry by entry: what can't be kept (functions, userdata, a table inside
/// itself) is dropped instead of losing the whole table.
fn state_table(t: &LuaTable, path: &mut Vec<*const std::ffi::c_void>) -> Table {
   let mut out = Table::new();
   path.push(t.to_pointer());
   for pair in t.pairs::<LuaValue, LuaValue>() {
      let Ok((k, v)) = pair else { continue };
      let key = match &k {
         LuaValue::String(s) => s.to_string_lossy(),
         LuaValue::Integer(i) => i.to_string(),
         _ => continue,
      };
      if let Some(v) = state_value(v, path) {
         out.insert(key, v);
      }
   }
   path.pop();
   out
}

fn state_value(v: LuaValue, path: &mut Vec<*const std::ffi::c_void>) -> Option<Value> {
   match v {
      LuaValue::Table(t) if path.contains(&t.to_pointer()) => None,
      LuaValue::Table(t) => {
         // A list stays a list; anything else becomes a table.
         let n = t.raw_len();
         let is_list = n > 0 && t.pairs::<LuaValue, LuaValue>().count() == n;
         if is_list {
            let items = (1..=n)
               .filter_map(|i| t.raw_get::<LuaValue>(i).ok())
               .filter_map(|v| state_value(v, path))
               .collect();
            Some(Value::Array(items))
         } else {
            Some(Value::Table(state_table(&t, path)))
         }
      }
      LuaValue::Function(_) | LuaValue::UserData(_) | LuaValue::Thread(_) => None,
      other => to_toml(other).ok().flatten(),
   }
}

/// A mouse event for `on_mouse`, `on_click` and `on_scroll`.
#[derive(Clone, Debug, Default)]
pub struct MouseEvent {
   /// "down", "up", "drag", "move" or "scroll".
   pub kind: &'static str,
   pub button: Option<&'static str>,
   pub x: u16,
   pub y: u16,
   /// Scroll steps: +1 up, -1 down (and `dx` for sideways).
   pub delta: i32,
   pub dx: i32,
}

pub fn mouse_table(
   lua: &Lua,
   e: &MouseEvent,
   target: Option<(&katatui::ratatui::layout::Rect, Option<&str>)>,
) -> mlua::Result<LuaTable> {
   let t = lua.create_table()?;
   t.set("kind", e.kind)?;
   t.set("button", e.button)?;
   t.set("x", e.x)?;
   t.set("y", e.y)?;
   t.set("delta", e.delta)?;
   t.set("dx", e.dx)?;
   if let Some((r, id)) = target {
      // Position inside the element (clamped: a drag can leave it), its size, and the
      // position as 0..1 fractions: enough for sliders and seek bars.
      let rx = e.x.saturating_sub(r.x).min(r.width.saturating_sub(1));
      let ry = e.y.saturating_sub(r.y).min(r.height.saturating_sub(1));
      let frac = |p: u16, size: u16| {
         if size > 1 {
            p as f64 / (size - 1) as f64
         } else {
            0.0
         }
      };
      t.set("rx", rx)?;
      t.set("ry", ry)?;
      t.set("w", r.width)?;
      t.set("h", r.height)?;
      t.set("fx", frac(rx, r.width))?;
      t.set("fy", frac(ry, r.height))?;
      t.set("id", id)?;
   }
   Ok(t)
}

fn request(shared: &Shared, r: Request) {
   lock(shared).requests.push(r);
}

fn lf_raw(lua: &Lua, shared: &Shared) -> mlua::Result<LuaTable> {
   let t = lua.create_table()?;
   macro_rules! func {
      ($name:literal, |$sh:ident, $lua:ident, $args:tt : $ty:ty| $body:expr) => {{
         let $sh = shared.clone();
         t.set(
            $name,
            lua.create_function(move |$lua, $args: $ty| {
               #[allow(unused_variables)]
               let $sh = &$sh;
               $body
            })?,
         )?;
      }};
   }
   func!("set", |shared, _lua, (path, value): (String, LuaValue)| {
      let value = to_toml(value)?;
      let mut b = lock(shared);
      set_path(&mut b.overrides, &path, value);
      b.dirty = true;
      Ok(())
   });
   func!("apply", |shared, _lua, value: LuaTable| {
      let Some(Value::Table(v)) = to_toml(LuaValue::Table(value))? else {
         return Ok(());
      };
      let mut b = lock(shared);
      merge(&mut b.overrides, &v);
      b.dirty = true;
      Ok(())
   });
   func!("reset", |shared, _lua, path: Option<String>| {
      let mut b = lock(shared);
      match path {
         Some(p) => set_path(&mut b.overrides, &p, None),
         None => b.overrides.clear(),
      }
      b.dirty = true;
      Ok(())
   });
   func!("get", |shared, lua, path: Option<String>| {
      let b = lock(shared);
      match path {
         None => from_toml(lua, &Value::Table(b.effective.clone())),
         Some(p) => match get_path(&b.effective, &p) {
            Some(v) => from_toml(lua, v),
            None => Ok(LuaValue::Nil),
         },
      }
   });
   func!("quit", |shared, _lua, (): ()| {
      request(shared, Request::Quit);
      Ok(())
   });
   func!("reload", |shared, _lua, (): ()| {
      request(shared, Request::Reload);
      Ok(())
   });
   func!("toggle_debug", |shared, _lua, (): ()| {
      request(shared, Request::ToggleDebug);
      Ok(())
   });
   func!(
      "notify",
      |shared, _lua, (text, secs): (String, Option<f64>)| {
         request(shared, Request::Notify(text, secs.unwrap_or(0.0), false));
         Ok(())
      }
   );
   func!(
      "warn",
      |shared, _lua, (text, secs): (String, Option<f64>)| {
         request(shared, Request::Notify(text, secs.unwrap_or(0.0), true));
         Ok(())
      }
   );
   func!("action", |shared, _lua, name: String| {
      if !crate::keys::is_action(&name) {
         return Err(mlua::Error::runtime(format!(
            "unknown action {name:?} (see `loopfetch --list actions`)"
         )));
      }
      request(shared, Request::Action(name));
      Ok(())
   });
   func!("size", |shared, _lua, (): ()| {
      let b = lock(shared);
      Ok((b.live.width, b.live.height))
   });
   func!("time", |shared, _lua, (): ()| Ok(lock(shared).live.time));
   func!("frame", |shared, _lua, (): ()| Ok(lock(shared).live.frame));
   func!("tick", |shared, _lua, (): ()| Ok(lock(shared).live.tick));
   func!("fps", |shared, _lua, (): ()| Ok(lock(shared).live.fps));
   t.set(
      "width",
      lua.create_function(|_, s: LuaValue| {
         let s = match s {
            LuaValue::String(s) => s.to_string_lossy(),
            LuaValue::Nil => return Ok(0),
            other => other.to_string()?,
         };
         Ok(unicode_width::UnicodeWidthStr::width(s.as_str()))
      })?,
   )?;
   func!("mouse", |shared, lua, (): ()| {
      let b = lock(shared);
      let t = lua.create_table()?;
      if let Some((x, y)) = b.live.mouse {
         t.set("x", x)?;
         t.set("y", y)?;
      }
      t.set("down", b.live.button.is_some())?;
      t.set("button", b.live.button.clone())?;
      Ok(t)
   });
   func!("hovered", |shared, _lua, id: String| Ok(lock(shared)
      .hovered
      .contains(&id)));
   func!(
      "rect",
      |shared, lua, id: String| match lock(shared).rects.get(&id) {
         None => Ok(LuaValue::Nil),
         Some(&(x, y, w, h)) => {
            let t = lua.create_table()?;
            t.set("x", x)?;
            t.set("y", y)?;
            t.set("w", w)?;
            t.set("h", h)?;
            Ok(LuaValue::Table(t))
         }
      }
   );
   t.set(
      "escape",
      lua.create_function(|_, s: String| Ok(crate::markup::escape(&s)))?,
   )?;
   t.set("version", env!("CARGO_PKG_VERSION"))?;
   t.set(
      "logo_names",
      lua.create_function(|lua, ()| lua.create_sequence_from(logos::names()))?,
   )?;
   t.set(
      "logo_data",
      lua.create_function(|lua, name: String| match logos::get(&name) {
         None => Ok(LuaValue::Nil),
         Some(l) => {
            let t = lua.create_table()?;
            t.set("name", l.name)?;
            t.set(
               "colors",
               lua.create_sequence_from(l.colors.iter().copied())?,
            )?;
            t.set("lines", lua.create_sequence_from(l.lines.iter().copied())?)?;
            Ok(LuaValue::Table(t))
         }
      })?,
   )?;
   t.set(
      "themes",
      lua.create_function(|lua, ()| {
         lua.create_sequence_from(crate::settings::THEMES.iter().map(|(n, _)| *n))
      })?,
   )?;
   t.set(
      "theme_colors",
      lua.create_function(|lua, name: String| match crate::settings::theme(&name) {
         None => Ok(LuaValue::Nil),
         Some((colors, _)) => from_toml(lua, &Value::Table(colors)),
      })?,
   )?;
   t.set(
      "actions",
      lua.create_function(|lua, ()| {
         lua.create_sequence_from(crate::keys::ACTIONS.iter().map(|(a, _)| *a))
      })?,
   )?;
   Ok(t)
}

fn unknown_module(name: &str) -> mlua::Error {
   let names: Vec<&str> = Module::ALL.iter().map(|m| m.name()).collect();
   mlua::Error::runtime(format!(
      "unknown fetch module {name:?} (modules: {})",
      names.join(", ")
   ))
}

fn module_arg(name: &str) -> mlua::Result<Module> {
   Module::from_name(name).ok_or_else(|| unknown_module(name))
}

type Cache = Rc<RefCell<HashMap<Module, (u64, LuaTable)>>>;

/// A module's value as a read-only Lua table, converted once per probe generation.
/// Not probed yet: `{ pending = true }`.
fn module_table(lua: &Lua, engine: &Engine, cache: &Cache, m: Module) -> mlua::Result<LuaTable> {
   engine.want(m);
   // Cheap check first: configs read fields many times a tick, and a hit must not copy the
   // value out of the engine. The media position moves between probes, so it is converted
   // on every read.
   let generation = engine.generation(m);
   if m != Module::Media
      && generation > 0
      && let Some((g, t)) = cache.borrow().get(&m)
      && *g == generation
   {
      return Ok(t.clone());
   }
   let Some(snap) = engine.get(m) else {
      let t = lua.create_table()?;
      t.set("pending", true)?;
      return readonly(lua, t, &format!("fetch.{}", m.name()));
   };
   let LuaValue::Table(t) = from_toml(lua, &snap.value)? else {
      return lua.create_table();
   };
   let t = readonly(lua, t, &format!("fetch.{}", m.name()))?;
   cache.borrow_mut().insert(m, (snap.generation, t.clone()));
   Ok(t)
}

fn fetch_proxy(lua: &Lua, engine: &Engine) -> mlua::Result<LuaTable> {
   let cache: Cache = Rc::default();
   let funcs = lua.create_table()?;
   {
      let e = engine.clone();
      funcs.set(
         "ready",
         lua.create_function(move |_, name: String| {
            let m = module_arg(&name)?;
            e.want(m);
            Ok(e.generation(m) > 0)
         })?,
      )?;
   }
   {
      let e = engine.clone();
      funcs.set(
         "refresh",
         lua.create_function(move |_, name: Option<String>| {
            let m = name.map(|n| module_arg(&n)).transpose()?;
            e.refresh(m);
            Ok(())
         })?,
      )?;
   }
   {
      let e = engine.clone();
      funcs.set(
         "age",
         lua.create_function(move |_, name: String| Ok(e.get(module_arg(&name)?).map(|s| s.age)))?,
      )?;
   }
   {
      let e = engine.clone();
      funcs.set(
         "took",
         lua.create_function(move |_, name: String| Ok(e.get(module_arg(&name)?).map(|s| s.took)))?,
      )?;
   }
   {
      let e = engine.clone();
      funcs.set(
         "interval",
         lua.create_function(move |_, (name, secs): (String, LuaValue)| {
            let m = module_arg(&name)?;
            let secs = match secs {
               LuaValue::Integer(i) => Some(i as f64),
               LuaValue::Number(n) => Some(n),
               LuaValue::Boolean(false) | LuaValue::Nil => None,
               other => {
                  return Err(mlua::Error::runtime(format!(
                     "interval: expected seconds or false, got {}",
                     other.type_name()
                  )));
               }
            };
            e.set_interval(m, secs);
            Ok(())
         })?,
      )?;
   }
   {
      let e = engine.clone();
      funcs.set(
         "pause",
         lua.create_function(move |_, on: Option<bool>| {
            e.set_paused(on.unwrap_or(true));
            Ok(())
         })?,
      )?;
   }
   {
      let e = engine.clone();
      funcs.set("paused", lua.create_function(move |_, ()| Ok(e.paused()))?)?;
   }
   {
      let e = engine.clone();
      funcs.set(
         "history",
         lua.create_function(move |lua, (path, n): (String, Option<usize>)| {
            let (module, rest) = path.split_once('.').unwrap_or((&path, ""));
            let m = module_arg(module)?;
            if rest.is_empty() {
               return Err(mlua::Error::runtime(format!(
                  "history({path:?}): name a number inside the module, like \"cpu.usage\""
               )));
            }
            lua.create_sequence_from(e.history(m, rest, n.unwrap_or(60)))
         })?,
      )?;
   }
   funcs.set(
      "modules",
      lua.create_function(|lua, ()| {
         lua.create_sequence_from(Module::ALL.iter().map(|m| m.name()))
      })?,
   )?;
   {
      let (e, c) = (engine.clone(), cache.clone());
      funcs.set(
         "all",
         lua.create_function(move |lua, ()| {
            let out = lua.create_table()?;
            for m in Module::ALL {
               out.set(m.name(), module_table(lua, &e, &c, *m)?)?;
            }
            Ok(out)
         })?,
      )?;
   }

   let proxy = lua.create_table()?;
   let meta = lua.create_table()?;
   {
      let e = engine.clone();
      meta.set(
         "__index",
         lua.create_function(move |lua, (_, key): (LuaValue, String)| {
            if let Ok(f @ LuaValue::Function(_)) = funcs.raw_get::<LuaValue>(key.as_str()) {
               return Ok(f);
            }
            let m = Module::from_name(&key).ok_or_else(|| unknown_module(&key))?;
            Ok(LuaValue::Table(module_table(lua, &e, &cache, m)?))
         })?,
      )?;
   }
   meta.set(
      "__newindex",
      lua.create_function(|_, (_, k): (LuaValue, LuaValue)| -> mlua::Result<()> {
         Err(mlua::Error::runtime(format!(
            "fetch is read-only (tried to set {})",
            k.to_string().unwrap_or_default()
         )))
      })?,
   )?;
   meta.set("__metatable", "fetch")?;
   proxy.set_metatable(Some(meta))?;
   Ok(proxy)
}

fn mpris_raw(lua: &Lua, engine: &Engine) -> mlua::Result<LuaTable> {
   let t = lua.create_table()?;
   macro_rules! command {
      ($name:literal, $ty:ty, |$arg:pat_param| $cmd:expr) => {{
         let e = engine.clone();
         t.set(
            $name,
            lua.create_function(move |_, $arg: $ty| {
               e.media($cmd);
               Ok(())
            })?,
         )?;
      }};
   }
   command!("play_pause", (), |()| MediaCommand::PlayPause);
   command!("play", (), |()| MediaCommand::Play);
   command!("pause", (), |()| MediaCommand::Pause);
   command!("stop", (), |()| MediaCommand::Stop);
   command!("next", (), |()| MediaCommand::Next);
   command!("previous", (), |()| MediaCommand::Previous);
   command!("seek", f64, |s| MediaCommand::Seek(s));
   command!("set_position", f64, |s| MediaCommand::SetPosition(s));
   command!("set_volume", f64, |v| MediaCommand::SetVolume(v));
   command!("set_shuffle", bool, |on| MediaCommand::SetShuffle(on));
   command!("set_loop", String, |s| MediaCommand::SetLoop(s));
   command!("select", Option<String>, |p| MediaCommand::Select(
      p.unwrap_or_default()
   ));
   Ok(t)
}

/// A function the config defines (returned table first, then globals).
pub fn hook(cfg: &Konfig, name: &str) -> Option<Function> {
   let lookup =
      |t: Option<&LuaTable>| t.and_then(|t| t.get::<Option<Function>>(name).ok().flatten());
   lookup(cfg.lua_root()).or_else(|| lookup(cfg.lua_env()))
}

/// The config's `panels`: a function, or a plain table of panels.
pub fn panels(cfg: &Konfig) -> Option<LuaValue> {
   let lookup = |t: Option<&LuaTable>| {
      t.and_then(|t| t.get::<LuaValue>("panels").ok())
         .filter(|v| !v.is_nil())
   };
   lookup(cfg.lua_root()).or_else(|| lookup(cfg.lua_env()))
}

/// The `keys` entry for `key` when it is a function.
pub fn key_function(cfg: &Konfig, key: &str) -> Option<Function> {
   let keys =
      |t: Option<&LuaTable>| t.and_then(|t| t.get::<Option<LuaTable>>("keys").ok().flatten());
   let keys = keys(cfg.lua_root()).or_else(|| keys(cfg.lua_env()))?;
   keys.get::<Option<Function>>(key).ok().flatten()
}

/// The `ctx` argument of `panels(ctx)`.
pub fn ctx_table(lua: &Lua, live: &Live) -> mlua::Result<LuaTable> {
   let t = lua.create_table()?;
   t.set("width", live.width)?;
   t.set("height", live.height)?;
   t.set("time", live.time)?;
   t.set("frame", live.frame)?;
   t.set("tick", live.tick)?;
   t.set("fps", live.fps)?;
   if let Some((x, y)) = live.mouse {
      let m = lua.create_table()?;
      m.set("x", x)?;
      m.set("y", y)?;
      m.set("down", live.button.is_some())?;
      t.set("mouse", m)?;
   }
   Ok(t)
}

#[cfg(test)]
mod tests {
   use super::*;
   use std::time::Duration;

   fn lua_with_api() -> (Lua, Shared, Engine) {
      let lua = Lua::new();
      // konfig's helpers come from its own setup; tests only need ours.
      lua.globals()
         .set("konfig", lua.create_table().unwrap())
         .unwrap();
      let shared: Shared = Arc::default();
      let engine = Engine::start();
      install(&lua, &shared, &engine).unwrap();
      (lua, shared, engine)
   }

   #[test]
   fn fetch_is_demand_driven_and_read_only() {
      let (lua, _, engine) = lua_with_api();
      assert!(engine.get(Module::Host).is_none());
      // The first read marks the module wanted; until the probe lands it reads as pending.
      let ok: bool = lua
         .load("local h = fetch.host; return h.pending == true or h.name ~= nil")
         .eval()
         .unwrap();
      assert!(ok);
      assert!(engine.wanted().contains(&Module::Host));
      assert!(!engine.wanted().contains(&Module::Packages));
      assert!(engine.wait(&[Module::Host], 1, Duration::from_secs(5)));
      let name: String = lua.load("return fetch.host.name").eval().unwrap();
      assert!(!name.is_empty());
      // Same generation → same table.
      let same: bool = lua.load("return fetch.host == fetch.host").eval().unwrap();
      assert!(same);
      assert!(lua.load("fetch.host = 1").exec().is_err());
      assert!(lua.load("fetch.host.name = 'x'").exec().is_err());
      let err = lua
         .load("return fetch.nope")
         .eval::<LuaValue>()
         .unwrap_err()
         .to_string();
      assert!(err.contains("unknown fetch module"), "{err}");
      let n: usize = lua.load("return #fetch.modules()").eval().unwrap();
      assert_eq!(n, Module::ALL.len());
   }

   #[test]
   fn templates_and_helpers() {
      let (lua, _, _) = lua_with_api();
      let eval = |src: &str| -> String { lua.load(src).eval().unwrap() };
      assert_eq!(
         eval(
            r#"return lf.f("{b}${a}{/} ${n|bytes} ${p|percent:1} ${x|default:none}", { a = "{hi}", n = 3 * 1024 ^ 3, p = 42.25 })"#
         ),
         "{b}{{hi}{/} 3.0 GiB 42.2% none"
      );
      assert_eq!(
         eval(
            r#"return lf.f("${s|upper|pad:6}|${s|lpad:6}|${big|sep}|${f|round:2}|${t|yesno:on:off}", { s = "ab", big = 1234567, f = 1, t = false })"#
         ),
         "AB    |    ab|1,234,567|1.00|off"
      );
      assert_eq!(
         eval(r#"return lf.f("${m|raw}", { m = "{b}x{/}" })"#),
         "{b}x{/}"
      );
      assert_eq!(
         eval(r#"return lf.f("${long|trunc:4}", { long = "abcdef" })"#),
         "abc…"
      );
      assert!(
         lua.load(r#"return lf.f("${a|nope}", { a = 1 })"#)
            .eval::<String>()
            .is_err()
      );
      lua.load(r#"lf.filter("shout", function(v) return v:upper() .. "!" end)"#)
         .exec()
         .unwrap();
      assert_eq!(eval(r#"return lf.f("${w|shout}", { w = "hey" })"#), "HEY!");
      // Fetch data and state are reachable by path.
      lua.load("state.count = 3").exec().unwrap();
      assert_eq!(eval(r#"return lf.f("${state.count}")"#), "3");
      let n: usize = lua
         .load(r#"return #lf.chars("abc", function(i) return i == 2 and "key" or nil end)"#)
         .eval()
         .unwrap();
      assert_eq!(n, 3);
      let ok: bool = lua.load(r#"local b = lf.button("go", function() end); return b.markup == " go " and b.on_click ~= nil and b.hover == "button_hover""#).eval().unwrap();
      assert!(ok);
      let ok: bool = lua.load(r#"local n = lf.at(1, 2, { "x" }, "center"); return n.x == 1 and n.anchor == "center" and n.lines[1] == "x""#).eval().unwrap();
      assert!(ok);
   }

   #[test]
   fn heat_charts_and_colors() {
      let (lua, shared, _) = lua_with_api();
      let eval = |src: &str| -> String { lua.load(src).eval().unwrap() };
      assert_eq!(
         eval(
            r#"return lf.f("${a|heat} ${b|percent|heat:50:90} ${c|heat:30:15} ${a|style:accent}", { a = 20, b = 60, c = 10 })"#
         ),
         "{good}20{/} {warn}60%{/} {bad}10{/} {accent}20{/}"
      );
      assert_eq!(eval("return lf.heat(95)"), "bad");
      assert_eq!(eval("return lf.heat(50, 30, 15)"), "good");
      // A spark is one character per value, padded on the left.
      assert_eq!(
         eval(
            r#"local s = lf.spark({ 0, 50, 100 }, 4, { min = 0, max = 100 }); local o = {} for i, x in ipairs(s) do o[i] = type(x) == "table" and x.text or x end return table.concat(o)"#
         ),
         " ▁▄█"
      );
      // A braille graph: rows top to bottom, two values per cell.
      assert_eq!(
         eval(
            r#"local g = lf.graph({ 0, 100, 100, 0 }, 2, 2, { min = 0, max = 100 }); return g[1][1].text .. "|" .. g[2][1].text"#
         ),
         "⢸⡇|⢸⡇"
      );
      // Theme colors resolve through the effective settings.
      lock(&shared).effective = "colors = { red = \"#ff0000\" }\n".parse().unwrap();
      assert_eq!(
         eval(r##"return lf.color("red") .. lf.color("#123456")"##),
         "#ff0000#123456"
      );
   }

   #[test]
   fn effects() {
      let (lua, shared, _) = lua_with_api();
      // konfig's color helpers come from konfig's own setup; stand-ins are enough here.
      lua.load(r##"konfig = { color = { mix = function(a, b, t) return "#000000" end } }"##)
         .exec()
         .unwrap();
      lock(&shared).effective =
         "[colors]\ngreen = \"#00ff00\"\nbg = \"#111111\"\n[styles]\ngood = \"green\"\nok = { style = \"good\", fg = \"good\" }\n"
            .parse()
            .unwrap();
      let eval = |src: &str| -> String { lua.load(src).eval().unwrap() };
      // Style names resolve to their color.
      assert_eq!(
         eval(r#"return lf.color("good") .. lf.color("ok")"#),
         "#00ff00#00ff00"
      );
      // A text bar splits its text at the fraction.
      assert_eq!(
         eval(
            r#"local t = lf.textbar("abcd", 0.5, { color = "green" }); return t[1].text .. "|" .. t[2].text .. "|" .. t[1].bg"#
         ),
         "ab|cd|#00ff00"
      );
      assert_eq!(
         eval(r#"local t = lf.textbar("abcd", 1, { color = "green" }); return #t .. t[1].text"#),
         "1abcd"
      );
      assert_eq!(eval(r#"return lf.marquee("hi", 4).text"#), "hi  ");
      assert_eq!(
         lf_width(&lua, r#"return lf.marquee("a long line of text", 6).text"#),
         6
      );
      assert!(eval(r#"return lf.spinner("ab")"#).len() == 1);
      assert_eq!(
         eval(
            r#"local s = lf.segments({ { "a", "green" }, { nil, "bg" }, { "b", "bg" } }, { blend = 2 }); return #s .. s[1].text .. s[4].text"#
         ),
         "4 a  b "
      );
   }

   fn lf_width(lua: &Lua, src: &str) -> usize {
      let s: String = lua.load(src).eval().unwrap();
      s.chars().count()
   }

   #[test]
   fn state_keeps_what_it_can() {
      let (lua, shared, _) = lua_with_api();
      let t: LuaTable = lua
         .load("local s = { n = 3, f = function() end, list = { 1, 2 }, deep = { x = 'y' } }; s.self = s; return s")
         .eval()
         .unwrap();
      let v = state_table(&t, &mut Vec::new());
      assert_eq!(v.get("n").and_then(Value::as_integer), Some(3));
      assert!(v.get("f").is_none());
      assert_eq!(v["list"].as_array().map(Vec::len), Some(2));
      assert_eq!(v["deep"]["x"].as_str(), Some("y"));
      assert!(v.get("self").is_none());
      drop(shared);
   }

   #[test]
   fn settings_and_requests() {
      let (lua, shared, _) = lua_with_api();
      lua.load("lf.set('layout.gap', 7); lf.notify('hi'); lf.quit()")
         .exec()
         .unwrap();
      let b = lock(&shared);
      assert!(b.dirty);
      assert_eq!(
         get_path(&b.overrides, "layout.gap").and_then(Value::as_integer),
         Some(7)
      );
      assert_eq!(b.requests.len(), 2);
      drop(b);
      assert!(lua.load("lf.action('explode')").exec().is_err());
      assert!(lua.load("lf.bar = nil").exec().is_err());
      let w: usize = lua.load("return lf.width('日本')").eval().unwrap();
      assert_eq!(w, 4);
   }
}
