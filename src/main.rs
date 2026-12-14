//! loopfetch: a live, Lua-scriptable system fetch.

mod app;
mod canvas;
mod fetch;
mod keys;
mod logos;
mod lua_api;
mod markup;
mod settings;
mod style;
mod view;

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::{Parser, ValueEnum};
use katatui::konfig::{Table, Value};
use katatui::ratatui::layout::Rect;
use katatui::ratatui::style::Color;

use crate::app::{GLOBALS, Globals};
use crate::fetch::{Engine, Module};
use crate::lua_api::Live;

#[derive(Parser, Debug)]
#[command(
   name = "loopfetch",
   version,
   about = "A live, Lua-scriptable system fetch"
)]
struct Cli {
   /// Config file. Default: ~/.config/loopfetch/config.lua, created on first run.
   #[arg(short, long, value_name = "PATH")]
   config: Option<PathBuf>,
   /// Print once and exit, like a classic fetch.
   #[arg(short, long)]
   once: bool,
   /// With --once: no colors (also when NO_COLOR is set).
   #[arg(long)]
   plain: bool,
   /// Print fetch data as JSON and exit (all modules, or the ones named).
   #[arg(long, value_name = "MODULE", num_args = 0.., value_delimiter = ',')]
   json: Option<Vec<String>>,
   /// Logo to show (see --list logos), "auto" or "none".
   #[arg(short, long)]
   logo: Option<String>,
   /// Stack the panels "horizontal" or "vertical".
   #[arg(long)]
   layout: Option<String>,
   /// Start with the debug bar.
   #[arg(long)]
   debug: bool,
   /// Don't capture the mouse (keeps the terminal's own text selection).
   #[arg(long)]
   no_mouse: bool,
   /// Print the default config and exit.
   #[arg(long)]
   print_config: bool,
   /// Load and check the config, then exit.
   #[arg(long)]
   check: bool,
   /// List something and exit.
   #[arg(long, value_enum, value_name = "WHAT")]
   list: Option<List>,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum List {
   Modules,
   Logos,
   Themes,
   Actions,
   Keys,
}

fn cli_table(cli: &Cli) -> Table {
   let mut t = Table::new();
   if let Some(l) = &cli.logo {
      settings::set_path(&mut t, "logo.name", Some(Value::String(l.clone())));
   }
   if let Some(l) = &cli.layout {
      settings::set_path(&mut t, "layout.direction", Some(Value::String(l.clone())));
   }
   if cli.debug {
      t.insert("debug".into(), Value::Boolean(true));
   }
   if cli.no_mouse {
      t.insert("no_mouse".into(), Value::Boolean(true));
   }
   t
}

/// Print without panicking when stdout is closed early (`loopfetch --json | head`).
macro_rules! out {
   ($($t:tt)*) => {{
      let _ = writeln!(std::io::stdout().lock(), $($t)*);
   }};
}

fn list(what: List) {
   match what {
      List::Modules => {
         for m in Module::ALL {
            let every = m
               .default_interval()
               .map_or("once".to_string(), |s| format!("{s}s"));
            out!("{:<10} {:>6}  {}", m.name(), every, m.about());
         }
      }
      List::Logos => {
         for l in logos::LOGOS {
            out!("{:<12} {}", l.name, l.ids.join(" "));
         }
      }
      List::Themes => {
         for (name, colors) in settings::THEMES {
            let swatch: String = colors[5..]
               .iter()
               .filter_map(|c| match style::parse_color(c) {
                  Some(Color::Rgb(r, g, b)) => Some(format!("\x1b[38;2;{r};{g};{b}m██")),
                  _ => None,
               })
               .collect();
            out!("{name:<17} {swatch}\x1b[0m");
         }
      }
      List::Actions => {
         for (a, d) in keys::ACTIONS {
            out!("{a:<15} {d}");
         }
      }
      List::Keys => {
         for (k, a) in keys::DEFAULTS {
            out!("{k:<6} {a}");
         }
      }
   }
}

fn json(engine: &Engine, names: &[String]) -> Result<(), String> {
   let modules: Vec<Module> = if names.is_empty() {
      Module::ALL.to_vec()
   } else {
      names
         .iter()
         .map(|n| {
            Module::from_name(n.trim())
               .ok_or_else(|| format!("unknown module {n:?} (see --list modules)"))
         })
         .collect::<Result<_, _>>()?
   };
   engine.wait(&modules, 1, Duration::from_secs(10));
   let mut out = serde_json::Map::new();
   for m in modules {
      let v = engine
         .get(m)
         .map(|s| s.value)
         .unwrap_or(Value::Table(Table::new()));
      out.insert(
         m.name().into(),
         serde_json::to_value(&v).map_err(|e| e.to_string())?,
      );
   }
   out!(
      "{}",
      serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?
   );
   Ok(())
}

/// Load the config outside the TUI (for --once and --check).
fn load(g: &Globals) -> Result<(katatui::konfig::Konfig, settings::Resolved), String> {
   let cfg = app::builder(g).load().map_err(|e| e.to_string())?;
   let r = app::resolve(Some(&cfg), &g.cli, &Table::new())?;
   app::apply_refresh(&g.engine, &r);
   lua_api::lock(&g.shared).effective = r.table.clone();
   Ok((cfg, r))
}

fn terminal_width() -> u16 {
   katatui::crossterm::terminal::size()
      .map(|(w, _)| w)
      .unwrap_or(200)
}

fn once(g: &Globals, plain: bool) -> Result<(), String> {
   let (cfg, r) = load(g)?;
   let live = Live {
      width: terminal_width(),
      height: 0,
      ..Live::default()
   };
   app::prime(&cfg, &r, &g.engine, &live, Duration::from_secs(4));
   let scene = app::build(&cfg, &r, &g.engine, &live)?;
   for line in cfg.take_log() {
      eprintln!("{line}");
   }
   // A screen just big enough for the layout, left-aligned, then the same compose step as
   // the live view (floating panels and `draw(c)` included).
   let mut s = r.settings.clone();
   s.layout.align = settings::Align::Start;
   s.layout.valign = settings::Align::Start;
   let m = s.layout.margin;
   let area = Rect::new(
      0,
      0,
      scene.root.width.saturating_add(m * 2),
      scene.root.height.saturating_add(m.div_ceil(2) * 2),
   );
   let (buf, _, err) = app::compose(Some(&cfg), Some(&scene), None, &s, area, None);
   if let Some(e) = err {
      return Err(e);
   }
   let text = view::to_ansi(&buf, !plain);
   let mut out = std::io::stdout().lock();
   let _ = writeln!(out);
   let _ = write!(out, "{}", text.trim_start_matches('\n'));
   let _ = writeln!(out);
   Ok(())
}

fn check(g: &Globals) -> Result<(), String> {
   let (cfg, r) = load(g)?;
   let live = Live {
      width: 120,
      height: 40,
      ..Live::default()
   };
   app::prime(&cfg, &r, &g.engine, &live, Duration::from_secs(3));
   let node = app::build(&cfg, &r, &g.engine, &live)?.root;
   let path = cfg
      .path()
      .map_or("<built-in>".to_string(), |p| p.display().to_string());
   let used: Vec<&str> = g.engine.wanted().iter().map(|m| m.name()).collect();
   out!(
      "{path}: ok ({}x{} cells; reads {})",
      node.width,
      node.height,
      used.join(", ")
   );
   Ok(())
}

fn main() -> ExitCode {
   let cli = Cli::parse();
   if cli.print_config {
      let _ = write!(std::io::stdout().lock(), "{}", app::DEFAULT_CONFIG);
      return ExitCode::SUCCESS;
   }
   if let Some(what) = cli.list {
      list(what);
      return ExitCode::SUCCESS;
   }
   fetch::quiet_lane_panics();
   let engine = Engine::start();
   if let Some(names) = &cli.json {
      return match json(&engine, names) {
         Ok(()) => ExitCode::SUCCESS,
         Err(e) => {
            eprintln!("loopfetch: {e}");
            ExitCode::FAILURE
         }
      };
   }
   let g = Globals {
      shared: Arc::default(),
      engine,
      cli: cli_table(&cli),
      config_path: cli.config.clone(),
   };
   let g = GLOBALS.get_or_init(|| g);
   let result = if cli.check {
      check(g)
   } else if cli.once {
      // https://no-color.org: any non-empty NO_COLOR means no color.
      let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
      once(g, cli.plain || no_color)
   } else {
      katatui::run::<app::LoopFetch>().map_err(|e| e.to_string())
   };
   match result {
      Ok(()) => ExitCode::SUCCESS,
      Err(e) => {
         eprintln!("loopfetch: {e}");
         ExitCode::FAILURE
      }
   }
}
