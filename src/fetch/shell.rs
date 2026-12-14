//! The running shell and terminal, found by walking up the process tree from loopfetch
//! (not just `$SHELL`, which is only the login shell).

use std::path::PathBuf;
use std::time::Duration;

use katatui::konfig::{self as toml_value, Value};
use serde::Serialize;

use super::util::{pids, proc_exe_name, proc_parent, read, run, version_in};
use super::{Probe, to_value};

const VERSION_TIMEOUT: Duration = Duration::from_secs(3);

const SHELLS: [&str; 14] = [
   "bash", "zsh", "fish", "sh", "dash", "ksh", "mksh", "tcsh", "csh", "nu", "elvish", "xonsh",
   "ion", "oil",
];

/// Processes between a shell and its terminal that aren't the terminal.
const WRAPPERS: [&str; 12] = [
   "sudo",
   "doas",
   "su",
   "login",
   "script",
   "nohup",
   "env",
   "time",
   "strace",
   "flatpak-spawn",
   "systemd-run",
   "run0",
];

fn is_shell(name: &str) -> bool {
   SHELLS.contains(&name.trim_start_matches('-'))
}

/// `(pid, exe name)` for each ancestor of `pid`, nearest first, stopping before init.
fn ancestors(mut pid: u32) -> Vec<(u32, String)> {
   let mut out = Vec::new();
   for _ in 0..64 {
      let Some((ppid, _)) = proc_parent(pid) else {
         break;
      };
      if ppid <= 1 {
         break;
      }
      let name = proc_exe_name(ppid).unwrap_or_default();
      out.push((ppid, name));
      pid = ppid;
   }
   out
}

pub struct Shell;

#[derive(Serialize)]
struct ShellInfo {
   /// "zsh"
   name: String,
   path: Option<String>,
   version: Option<String>,
   /// `$SHELL`, the login shell.
   login: Option<String>,
}

fn shell_version(name: &str, path: &str) -> Option<String> {
   match name {
      "dash" | "sh" | "csh" => None,
      "ksh" | "mksh" => run(path, &["-c", "echo $KSH_VERSION"], VERSION_TIMEOUT)
         .and_then(|s| version_in(&s).or(Some(s))),
      _ => run(path, &["--version"], VERSION_TIMEOUT)
         .and_then(|s| version_in(s.lines().next().unwrap_or(""))),
   }
}

impl Probe for Shell {
   fn probe(&mut self) -> Value {
      let login = std::env::var("SHELL").ok().filter(|s| !s.is_empty());
      let found = ancestors(std::process::id())
         .into_iter()
         .find(|(_, n)| is_shell(n));
      let (name, path) = match found {
         Some((pid, name)) => (
            name,
            std::fs::read_link(format!("/proc/{pid}/exe"))
               .ok()
               .map(|p| p.to_string_lossy().into_owned()),
         ),
         None => {
            let l = login.clone().unwrap_or_else(|| "sh".into());
            let name = l.rsplit('/').next().unwrap_or(&l).to_string();
            (name, Some(l))
         }
      };
      let name = name.trim_start_matches('-').to_string();
      let version = path.as_deref().and_then(|p| shell_version(&name, p));
      to_value(&ShellInfo {
         name,
         path,
         version,
         login,
      })
   }
}

pub struct Terminal;

#[derive(Serialize, Default)]
struct TermInfo {
   /// "kitty", "gnome-terminal", "tty", ...
   name: String,
   version: Option<String>,
   /// "tmux" or "screen" when running inside one.
   multiplexer: Option<String>,
   /// `$TERM`
   term: Option<String>,
   truecolor: bool,
   ssh: bool,
   font: Option<String>,
}

/// Friendlier names for terminal binaries.
fn pretty(exe: &str) -> String {
   match exe {
      "gnome-terminal-server" | "gnome-terminal-" => "gnome-terminal",
      "wezterm-gui" => "wezterm",
      "kgx" => "gnome-console",
      "konsole" => "konsole",
      "xfce4-terminal" => "xfce4-terminal",
      "code" | "code-oss" | "codium" => "vscode",
      "ptyxis-agent" => "ptyxis",
      s => s,
   }
   .to_string()
}

/// How to ask a terminal for its version. Only these are ever executed.
fn version_args(name: &str) -> Option<(&'static str, &'static [&'static str])> {
   Some(match name {
      "kitty" => ("kitty", &["--version"]),
      "alacritty" => ("alacritty", &["--version"]),
      "wezterm" => ("wezterm", &["--version"]),
      "foot" => ("foot", &["--version"]),
      "konsole" => ("konsole", &["--version"]),
      "xterm" => ("xterm", &["-version"]),
      "gnome-terminal" => ("gnome-terminal", &["--version"]),
      "tilix" => ("tilix", &["--version"]),
      "xfce4-terminal" => ("xfce4-terminal", &["--version"]),
      "terminator" => ("terminator", &["--version"]),
      "st" => ("st", &["-v"]),
      "ghostty" => ("ghostty", &["--version"]),
      "rio" => ("rio", &["--version"]),
      "contour" => ("contour", &["version"]),
      _ => return None,
   })
}

fn term_version(name: &str) -> Option<String> {
   let (prog, args) = version_args(name)?;
   let out = run(prog, args, VERSION_TIMEOUT)?;
   let first = out.lines().find(|l| !l.trim().is_empty())?;
   if name == "wezterm" {
      // "wezterm 20240203-110809-5046fc22"
      return first.split_whitespace().nth(1).map(str::to_string);
   }
   version_in(first)
}

/// The terminal's font from its config, for the few terminals with simple configs.
fn term_font(name: &str) -> Option<String> {
   let cfg = std::env::var_os("XDG_CONFIG_HOME")
      .map(PathBuf::from)
      .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
   match name {
      "kitty" => {
         let s = read(cfg.join("kitty/kitty.conf"))?;
         let family = s
            .lines()
            .map(str::trim)
            .find_map(|l| l.strip_prefix("font_family"))?
            .trim()
            .to_string();
         let size = s
            .lines()
            .map(str::trim)
            .find_map(|l| l.strip_prefix("font_size"))
            .map(|v| v.trim().to_string());
         Some(match size {
            Some(sz) => format!("{family} ({sz}pt)"),
            None => family,
         })
      }
      "alacritty" => {
         let s = read(cfg.join("alacritty/alacritty.toml"))?;
         let v: toml_value::Table = s.parse().ok()?;
         let font = v.get("font")?.as_table()?;
         let family = font
            .get("normal")?
            .as_table()?
            .get("family")?
            .as_str()?
            .to_string();
         Some(
            match font
               .get("size")
               .and_then(|s| s.as_float().or(s.as_integer().map(|i| i as f64)))
            {
               Some(sz) => format!("{family} ({sz}pt)"),
               None => family,
            },
         )
      }
      "foot" => {
         let s = read(cfg.join("foot/foot.ini"))?;
         let v = s
            .lines()
            .map(str::trim)
            .find_map(|l| l.strip_prefix("font="))?;
         let first = v.split(',').next()?;
         Some(match first.split_once(":size=") {
            Some((f, sz)) => format!("{f} ({sz}pt)"),
            None => first.to_string(),
         })
      }
      _ => None,
   }
}

/// Walk up from `pid` and return the first process that isn't a shell or wrapper.
fn terminal_above(pid: u32) -> Option<(u32, String)> {
   ancestors(pid).into_iter().find(|(_, n)| {
      !is_shell(n) && !WRAPPERS.contains(&n.as_str()) && !n.is_empty() && n != "loopfetch"
   })
}

fn tmux_client_terminal() -> Option<String> {
   // The terminal tmux was attached from is an ancestor of a "tmux: client" process.
   let me = rustix::process::getuid().as_raw();
   pids().find_map(|pid| {
      let comm = read(format!("/proc/{pid}/comm"))?;
      if !comm.starts_with("tmux: client") {
         return None;
      }
      let status = read(format!("/proc/{pid}/status"))?;
      let uid: u32 = status
         .lines()
         .find_map(|l| l.strip_prefix("Uid:"))?
         .split_whitespace()
         .next()?
         .parse()
         .ok()?;
      if uid != me {
         return None;
      }
      terminal_above(pid).map(|(_, n)| pretty(&n))
   })
}

impl Probe for Terminal {
   fn probe(&mut self) -> Value {
      let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
      let ssh = env("SSH_CONNECTION").is_some() || env("SSH_TTY").is_some();
      let multiplexer = if env("TMUX").is_some() {
         Some("tmux".to_string())
      } else if env("STY").is_some() {
         Some("screen".to_string())
      } else if env("ZELLIJ").is_some() {
         Some("zellij".to_string())
      } else {
         None
      };
      let mut name = terminal_above(std::process::id()).map(|(_, n)| pretty(&n));
      // Inside a multiplexer or over ssh the parent chain ends at the server, not the terminal.
      if let Some(n) = &name
         && (n.starts_with("tmux")
            || n.starts_with("screen")
            || n.starts_with("zellij")
            || n == "sshd")
      {
         name = if n.starts_with("tmux") {
            tmux_client_terminal()
         } else {
            None
         };
      }
      let hint = || {
         if env("KITTY_WINDOW_ID").is_some() {
            Some("kitty".to_string())
         } else if env("ALACRITTY_WINDOW_ID").is_some() || env("ALACRITTY_SOCKET").is_some() {
            Some("alacritty".to_string())
         } else if env("WEZTERM_PANE").is_some() {
            Some("wezterm".to_string())
         } else if env("KONSOLE_VERSION").is_some() {
            Some("konsole".to_string())
         } else {
            env("TERM_PROGRAM")
               .filter(|t| t != "tmux")
               .map(|t| t.to_lowercase())
         }
      };
      let tty = env("TERM").as_deref() == Some("linux");
      let name = name.or_else(hint).unwrap_or_else(|| {
         if tty {
            "tty".into()
         } else if ssh {
            "ssh".into()
         } else {
            "unknown".into()
         }
      });
      to_value(&TermInfo {
         version: term_version(&name),
         font: term_font(&name),
         name,
         multiplexer,
         term: env("TERM"),
         truecolor: matches!(
            env("COLORTERM").as_deref(),
            Some("truecolor") | Some("24bit")
         ),
         ssh,
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn names() {
      assert!(is_shell("-zsh"));
      assert!(!is_shell("kitty"));
      assert_eq!(pretty("wezterm-gui"), "wezterm");
      assert!(version_args("rm").is_none());
   }

   #[test]
   fn probes_run() {
      assert!(Shell.probe()["name"].as_str().is_some());
      assert!(Terminal.probe()["name"].as_str().is_some());
   }
}
