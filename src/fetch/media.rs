//! MPRIS media players over D-Bus. Runs on its own lane, since D-Bus calls can block.

use std::time::{Duration, Instant};

use katatui::konfig::{Table, Value};
use mpris::{LoopStatus, PlaybackStatus, Player, PlayerFinder};
use serde::Serialize;

use super::{Probe, to_value};

/// How often to look for a different (more active) player.
const RESCAN: Duration = Duration::from_secs(3);

/// Player commands from Lua or key bindings.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
   PlayPause,
   Play,
   Pause,
   Stop,
   Next,
   Previous,
   /// Relative, seconds.
   Seek(f64),
   /// Absolute, seconds.
   SetPosition(f64),
   /// 0..1
   SetVolume(f64),
   SetShuffle(bool),
   /// "none", "track", "playlist"
   SetLoop(String),
   /// Prefer players whose name contains this; empty = the most active one.
   Select(String),
}

#[derive(Serialize, Default)]
struct MediaInfo {
   /// A player is running.
   available: bool,
   player: String,
   /// "playing", "paused" or "stopped"
   status: String,
   playing: bool,
   title: String,
   /// All artists, comma separated.
   artist: String,
   artists: Vec<String>,
   album: String,
   album_artist: String,
   art_url: String,
   url: String,
   track_number: Option<i32>,
   /// Seconds.
   position: f64,
   length: f64,
   /// 0..1
   progress: f64,
   percent: f64,
   /// "1:23"
   position_text: String,
   length_text: String,
   volume: Option<f64>,
   shuffle: Option<bool>,
   loop_status: Option<String>,
   rate: f64,
   /// Every player on the bus.
   players: Vec<String>,
   error: Option<String>,
}

/// Seconds as "m:ss" or "h:mm:ss".
pub fn clock(secs: f64) -> String {
   let s = secs.max(0.0) as u64;
   let (h, m, s) = (s / 3600, s % 3600 / 60, s % 60);
   if h > 0 {
      format!("{h}:{m:02}:{s:02}")
   } else {
      format!("{m}:{s:02}")
   }
}

#[derive(Default)]
pub struct Media {
   finder: Option<PlayerFinder>,
   player: Option<Player>,
   prefer: String,
   last_scan: Option<Instant>,
   /// Player names from the last scan.
   names: Vec<String>,
   error: Option<String>,
   /// The last command's failure, shown once.
   command_error: Option<String>,
}

impl Media {
   fn finder(&mut self) -> Option<&PlayerFinder> {
      if self.finder.is_none() {
         match PlayerFinder::new() {
            Ok(f) => {
               self.finder = Some(f);
               self.error = None;
            }
            Err(e) => self.error = Some(format!("D-Bus: {e}")),
         }
      }
      self.finder.as_ref()
   }

   /// Pick the preferred player, or the most active one, and list the players.
   fn rescan(&mut self) {
      self.last_scan = Some(Instant::now());
      let prefer = self.prefer.to_lowercase();
      if self.finder().is_none() {
         self.names.clear();
         return;
      }
      let Some(f) = self.finder.as_ref() else {
         return;
      };
      let all = f.find_all().unwrap_or_default();
      self.names = all.iter().map(|p| p.identity().to_string()).collect();
      let chosen = if prefer.is_empty() {
         None
      } else {
         all.into_iter().find(|p| {
            p.identity().to_lowercase().contains(&prefer)
               || p.bus_name().to_lowercase().contains(&prefer)
         })
      };
      let chosen = chosen.or_else(|| f.find_active().ok());
      let same = match (&self.player, &chosen) {
         (Some(a), Some(b)) => a.unique_name() == b.unique_name(),
         _ => false,
      };
      if !same {
         self.player = chosen;
      }
   }
}

impl Probe for Media {
   fn probe(&mut self) -> Value {
      let stale = self.player.as_ref().is_none_or(|p| !p.is_running());
      if stale || self.last_scan.is_none_or(|t| t.elapsed() >= RESCAN) {
         self.rescan();
      }
      let players = self.names.clone();
      let command_error = self.command_error.take();
      let Some(p) = &self.player else {
         return to_value(&MediaInfo {
            status: "stopped".into(),
            players,
            error: self.error.clone().or(command_error),
            rate: 1.0,
            ..MediaInfo::default()
         });
      };
      let meta = p.get_metadata().ok();
      let status = match p.get_playback_status() {
         Ok(PlaybackStatus::Playing) => "playing",
         Ok(PlaybackStatus::Paused) => "paused",
         _ => "stopped",
      };
      let s = |f: fn(&mpris::Metadata) -> Option<&str>| {
         meta.as_ref().and_then(f).unwrap_or("").to_string()
      };
      let artists: Vec<String> = meta
         .as_ref()
         .and_then(|m| m.artists())
         .map(|a| a.into_iter().map(str::to_string).collect())
         .unwrap_or_default();
      let length = meta
         .as_ref()
         .and_then(|m| m.length())
         .map_or(0.0, |d| d.as_secs_f64());
      let position = p
         .checked_get_position()
         .ok()
         .flatten()
         .map_or(0.0, |d| d.as_secs_f64());
      let progress = if length > 0.0 {
         (position / length).clamp(0.0, 1.0)
      } else {
         0.0
      };
      to_value(&MediaInfo {
         available: true,
         player: p.identity().to_string(),
         playing: status == "playing",
         status: status.into(),
         title: s(|m| m.title()),
         artist: artists.join(", "),
         artists,
         album: s(|m| m.album_name()),
         album_artist: meta
            .as_ref()
            .and_then(|m| m.album_artists())
            .map(|a| a.join(", "))
            .unwrap_or_default(),
         art_url: s(|m| m.art_url()),
         url: s(|m| m.url()),
         track_number: meta.as_ref().and_then(|m| m.track_number()),
         position,
         length,
         progress,
         percent: (progress * 100.0).round(),
         position_text: clock(position),
         length_text: clock(length),
         volume: p.checked_get_volume().ok().flatten(),
         shuffle: p.checked_get_shuffle().ok().flatten(),
         loop_status: p.checked_get_loop_status().ok().flatten().map(|l| {
            match l {
               LoopStatus::None => "none",
               LoopStatus::Track => "track",
               LoopStatus::Playlist => "playlist",
            }
            .to_string()
         }),
         rate: p.checked_get_playback_rate().ok().flatten().unwrap_or(1.0),
         players,
         error: command_error,
      })
   }

   fn command(&mut self, cmd: &Command) {
      if let Command::Select(name) = cmd {
         self.prefer = name.clone();
         self.player = None;
         self.last_scan = None;
         return;
      }
      if self.player.is_none() {
         self.rescan();
      }
      let Some(p) = &self.player else { return };
      let secs = |s: f64| Duration::from_secs_f64(s.max(0.0));
      let result = match cmd {
         Command::PlayPause => p.play_pause(),
         Command::Play => p.play(),
         Command::Pause => p.pause(),
         Command::Stop => p.stop(),
         Command::Next => p.next(),
         Command::Previous => p.previous(),
         Command::Seek(s) => p.seek((s * 1e6) as i64),
         Command::SetPosition(s) => match p.get_metadata().ok().and_then(|m| m.track_id()) {
            Some(id) => p.set_position(id, &secs(*s)),
            None => Ok(()),
         },
         Command::SetVolume(v) => p.set_volume(v.clamp(0.0, 1.0)),
         Command::SetShuffle(on) => p.set_shuffle(*on),
         Command::SetLoop(l) => p.set_loop_status(match l.to_lowercase().as_str() {
            "track" => LoopStatus::Track,
            "playlist" => LoopStatus::Playlist,
            _ => LoopStatus::None,
         }),
         Command::Select(_) => Ok(()),
      };
      if let Err(e) = result {
         self.command_error = Some(format!("{}: {e}", p.identity()));
      }
   }
}

/// Move a snapshot's position forward by the time since it was taken, while playing.
pub fn extrapolate(v: &mut Value, age: f64) {
   let Some(t) = v.as_table_mut() else { return };
   if t.get("playing").and_then(Value::as_bool) != Some(true) {
      return;
   }
   let get = |t: &Table, k: &str| {
      t.get(k)
         .and_then(|v| v.as_float().or(v.as_integer().map(|i| i as f64)))
   };
   let (Some(pos), Some(len), rate) = (
      get(t, "position"),
      get(t, "length"),
      get(t, "rate").unwrap_or(1.0),
   ) else {
      return;
   };
   let mut p = pos + age * rate;
   if len > 0.0 {
      p = p.min(len);
   }
   let progress = if len > 0.0 {
      (p / len).clamp(0.0, 1.0)
   } else {
      0.0
   };
   t.insert("position".into(), Value::Float(p));
   t.insert("progress".into(), Value::Float(progress));
   t.insert("percent".into(), Value::Float((progress * 100.0).round()));
   t.insert("position_text".into(), Value::String(clock(p)));
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn clocks() {
      assert_eq!(clock(65.0), "1:05");
      assert_eq!(clock(3725.0), "1:02:05");
      assert_eq!(clock(-3.0), "0:00");
   }

   #[test]
   fn extrapolates() {
      let mut v = to_value(&MediaInfo {
         playing: true,
         position: 10.0,
         length: 20.0,
         rate: 1.0,
         ..MediaInfo::default()
      });
      extrapolate(&mut v, 5.0);
      assert_eq!(v["position"].as_float(), Some(15.0));
      assert_eq!(v["percent"].as_float(), Some(75.0));
      extrapolate(&mut v, 100.0);
      assert_eq!(v["position"].as_float(), Some(20.0));
      let mut paused = to_value(&MediaInfo {
         playing: false,
         position: 10.0,
         length: 20.0,
         ..MediaInfo::default()
      });
      extrapolate(&mut paused, 5.0);
      assert_eq!(paused["position"].as_float(), Some(10.0));
   }
}
