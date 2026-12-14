//! Small, allocation-light helpers for reading procfs/sysfs and running commands.

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// A file's contents, trimmed; `None` if missing, unreadable or empty.
pub fn read(path: impl AsRef<Path>) -> Option<String> {
   let s = fs::read_to_string(path).ok()?;
   let t = s.trim();
   (!t.is_empty()).then(|| t.to_string())
}

/// A file parsed as a number.
pub fn read_num<T: std::str::FromStr>(path: impl AsRef<Path>) -> Option<T> {
   read(path)?.parse().ok()
}

/// `KEY=value` lines (os-release style), with quotes removed.
pub fn key_values(text: &str) -> Vec<(String, String)> {
   text
      .lines()
      .filter_map(|l| {
         let l = l.trim();
         if l.starts_with('#') {
            return None;
         }
         let (k, v) = l.split_once('=')?;
         let v = v.trim();
         let v = v
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(v);
         let v = v
            .strip_prefix('\'')
            .and_then(|v| v.strip_suffix('\''))
            .unwrap_or(v);
         Some((k.trim().to_string(), v.to_string()))
      })
      .collect()
}

/// Names of the entries in a directory (empty if it doesn't exist).
pub fn dir_names(path: impl AsRef<Path>) -> Vec<String> {
   fs::read_dir(path)
      .map(|rd| {
         rd.filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
      })
      .unwrap_or_default()
}

/// Run a program and return its stdout (or stderr, if stdout is empty), trimmed. Gives up
/// (and kills it) after `timeout`. Never inherits the terminal.
pub fn run(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
   let mut child = Command::new(program)
      .args(args)
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped())
      .env("LC_ALL", "C")
      .spawn()
      .ok()?;
   // Drain both pipes on threads so a chatty program can't fill one and block. Output is
   // decoded lossily: one bad byte shouldn't lose the whole answer.
   let (tx, rx) = mpsc::channel::<(bool, String)>();
   for (is_out, mut pipe) in [
      (true, Box::new(child.stdout.take()?) as Box<dyn Read + Send>),
      (false, Box::new(child.stderr.take()?)),
   ] {
      let tx = tx.clone();
      thread::spawn(move || {
         let mut buf = Vec::new();
         let _ = pipe.read_to_end(&mut buf);
         let _ = tx.send((is_out, String::from_utf8_lossy(&buf).into_owned()));
      });
   }
   drop(tx);
   let deadline = Instant::now() + timeout;
   loop {
      match child.try_wait() {
         Ok(Some(_)) => break,
         Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
         _ => {
            let _ = child.kill();
            let _ = child.wait();
            return None;
         }
      }
   }
   // A background grandchild can hold the pipes open after the program exits; don't wait
   // for it past the deadline.
   let (mut out, mut err) = (String::new(), String::new());
   for _ in 0..2 {
      let left = deadline
         .saturating_duration_since(Instant::now())
         .max(Duration::from_millis(50));
      match rx.recv_timeout(left) {
         Ok((true, s)) => out = s,
         Ok((false, s)) => err = s,
         Err(_) => break,
      }
   }
   let s = if out.trim().is_empty() { err } else { out };
   let t = s.trim();
   (!t.is_empty()).then(|| t.to_string())
}

/// `true` if `program` is on `$PATH`.
pub fn which(program: &str) -> bool {
   if program.contains('/') {
      return Path::new(program).is_file();
   }
   std::env::var_os("PATH")
      .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// The first version-looking token (`5.2.15`, `3.7`, `0.21.2`) in `text`.
pub fn version_in(text: &str) -> Option<String> {
   text
      .split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')')
      .map(|w| w.trim_start_matches(['v', 'V']))
      .find(|w| {
         let mut parts = w.split('.');
         let first = parts.next().unwrap_or("");
         !first.is_empty()
            && first.chars().all(|c| c.is_ascii_digit())
            && w.contains('.')
            && w.chars().next().is_some_and(|c| c.is_ascii_digit())
      })
      .map(|w| {
         // Keep the dotted number, drop suffixes like "(1)-release" or "+git".
         w.chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '.')
            .collect::<String>()
            .trim_end_matches('.')
            .to_string()
      })
}

/// One process's parent pid and command name, from `/proc/<pid>/stat`.
pub fn proc_parent(pid: u32) -> Option<(u32, String)> {
   let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
   // The name is in parentheses and may itself contain spaces or parentheses.
   let open = stat.find('(')?;
   let close = stat.rfind(')')?;
   let name = stat[open + 1..close].to_string();
   let ppid = stat[close + 1..].split_whitespace().nth(1)?.parse().ok()?;
   Some((ppid, name))
}

/// A process's name: its `comm`, or the executable's file name when `comm` was cut at the
/// kernel's 15-character limit ("gnome-terminal-").
pub fn proc_exe_name(pid: u32) -> Option<String> {
   let exe = || {
      fs::read_link(format!("/proc/{pid}/exe"))
         .ok()
         .and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()))
   };
   match read(format!("/proc/{pid}/comm")) {
      Some(c) if c.len() >= 15 => exe().filter(|e| e.starts_with(&c)).or(Some(c)),
      Some(c) => Some(c),
      None => exe(),
   }
}

/// Every pid in `/proc`.
pub fn pids() -> impl Iterator<Item = u32> {
   fs::read_dir("/proc")
      .into_iter()
      .flatten()
      .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
}

/// Collapse runs of whitespace.
pub fn squash(s: &str) -> String {
   s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn versions() {
      assert_eq!(
         version_in("GNU bash, version 5.1.16(1)-release (x86_64-pc-linux-gnu)").as_deref(),
         Some("5.1.16")
      );
      assert_eq!(
         version_in("zsh 5.8.1 (x86_64-ubuntu-linux-gnu)").as_deref(),
         Some("5.8.1")
      );
      assert_eq!(version_in("fish, version 3.7.1").as_deref(), Some("3.7.1"));
      assert_eq!(
         version_in("kitty 0.35.2 created by Kovid Goyal").as_deref(),
         Some("0.35.2")
      );
      assert_eq!(
         version_in("alacritty 0.13.2 (bb8ea18)").as_deref(),
         Some("0.13.2")
      );
      assert_eq!(
         version_in("wezterm 20240203-110809-5046fc22").as_deref(),
         None
      );
      assert_eq!(version_in("no version here"), None);
   }

   #[test]
   fn os_release() {
      let kv = key_values("NAME=\"Linux Mint\"\n# c\nID=linuxmint\nX='a b'\n");
      assert_eq!(kv[0], ("NAME".into(), "Linux Mint".into()));
      assert_eq!(kv[1], ("ID".into(), "linuxmint".into()));
      assert_eq!(kv[2], ("X".into(), "a b".into()));
   }

   #[test]
   fn commands() {
      assert_eq!(
         run("echo", &["hi"], Duration::from_secs(2)).as_deref(),
         Some("hi")
      );
      assert_eq!(run("sleep", &["5"], Duration::from_millis(50)), None);
      assert_eq!(
         run("definitely-not-a-program", &[], Duration::from_secs(1)),
         None
      );
      // A background child holding the pipe open can't stall the caller.
      let t = Instant::now();
      let _ = run(
         "sh",
         &["-c", "echo hi; sleep 5 &"],
         Duration::from_millis(300),
      );
      assert!(t.elapsed() < Duration::from_secs(2));
      assert_eq!(
         run("printf", &["a\\377b"], Duration::from_secs(2)).as_deref(),
         Some("a\u{fffd}b")
      );
      assert!(which("sh"));
      let (ppid, name) = proc_parent(std::process::id()).unwrap();
      assert!(ppid > 0 && !name.is_empty());
   }
}
