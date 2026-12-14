//! The fetch engine: every piece of system info is a [`Module`] with its own probe, refresh
//! interval and worker lane.
//!
//! * Probes run on background threads ("lanes"), never on the UI thread. Fast procfs/sysfs
//!   reads share one lane; things that may block (NVML, subprocesses, D-Bus, network mounts)
//!   get their own, so a slow `rpm -qa` never delays the CPU graph.
//! * Fetching is demand-driven: a module is only probed while something reads it (the Lua
//!   config, `--json`). A config that never shows the GPU never loads NVML.
//! * Static modules (OS, kernel, CPU model, ...) are probed once; live ones are refreshed on
//!   their interval, which the config can override.
//! * Results are plain [`Value`] trees with a generation counter, so readers can cache their
//!   own conversions until something changes.

mod battery;
mod cpu;
mod desktop;
mod disks;
mod gpu;
mod media;
mod memory;
mod network;
mod packages;
mod shell;
mod system;
pub mod util;

use std::collections::{HashMap, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use katatui::konfig::{Table, Value};

pub use media::Command as MediaCommand;

/// How long a module keeps being refreshed after its last read.
const WANT_TTL: Duration = Duration::from_secs(10);
/// Longest a lane sleeps without re-checking demand.
const MAX_SLEEP: Duration = Duration::from_secs(1);

macro_rules! modules {
   ($($variant:ident = $name:literal, $lane:ident, $every:expr, $about:literal;)*) => {
      /// A group of related facts, probed together.
      #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
      pub enum Module { $($variant),* }

      impl Module {
         /// Every module.
         pub const ALL: &[Module] = &[$(Module::$variant),*];

         /// The name used in Lua (`fetch.<name>`) and on the command line.
         pub fn name(self) -> &'static str {
            match self { $(Module::$variant => $name),* }
         }

         /// One line about what the module reports.
         pub fn about(self) -> &'static str {
            match self { $(Module::$variant => $about),* }
         }

         fn lane(self) -> Lane {
            match self { $(Module::$variant => Lane::$lane),* }
         }

         /// Default refresh interval in seconds; `None` = probe once.
         pub fn default_interval(self) -> Option<f64> {
            match self { $(Module::$variant => $every),* }
         }

         /// Look a module up by name.
         pub fn from_name(name: &str) -> Option<Module> {
            match name { $($name => Some(Module::$variant),)* _ => None }
         }
      }
   };
}

modules! {
   User = "user", Fast, None, "user name, uid, home, login shell, editor";
   Host = "host", Fast, None, "host name";
   Os = "os", Fast, None, "distribution (os-release), base distro, init system, arch";
   Kernel = "kernel", Fast, None, "kernel name, release, version, arch";
   Machine = "machine", Fast, None, "vendor, model, board, BIOS/firmware, chassis";
   Uptime = "uptime", Fast, Some(1.0), "seconds since boot, boot time";
   Load = "load", Fast, Some(2.0), "load averages, processes, threads";
   Cpu = "cpu", Fast, Some(1.0), "model, cores, frequency, usage (total and per core), temperature";
   Memory = "memory", Fast, Some(1.0), "RAM used/available/total";
   Swap = "swap", Fast, Some(2.0), "swap used/free/total";
   Gpu = "gpu", Gpu, Some(2.0), "GPUs: name, driver, usage, VRAM, temperature, clocks, power";
   Disks = "disks", Disk, Some(5.0), "mounted filesystems: usage, kind, label, I/O rates";
   Network = "network", Fast, Some(1.0), "interfaces, primary IP, traffic rates";
   Battery = "battery", Fast, Some(10.0), "batteries: charge, status, time left, AC";
   Packages = "packages", Slow, Some(300.0), "installed packages per package manager";
   Shell = "shell", Slow, None, "running shell and its version";
   Terminal = "terminal", Slow, None, "terminal emulator (and multiplexer) and version";
   Desktop = "desktop", Fast, Some(10.0), "desktop environment, window manager, session type";
   Display = "display", Slow, Some(10.0), "monitors: resolution and refresh rate";
   Theme = "theme", Slow, Some(30.0), "GTK theme, icons, font, cursor";
   Locale = "locale", Fast, None, "language, timezone";
   Media = "media", Media, Some(1.0), "MPRIS player: track, artist, album, position, status";
}

/// Worker threads. Modules on the same lane are probed one after another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Lane {
   Fast,
   Gpu,
   /// `statvfs` on a network mount whose server went away can block for a long time;
   /// only the disk list waits on it.
   Disk,
   Slow,
   Media,
}

impl Lane {
   const ALL: [Lane; 5] = [Lane::Fast, Lane::Gpu, Lane::Disk, Lane::Slow, Lane::Media];
}

/// Something that can produce a module's value. Probes live on their lane's thread and may
/// keep state between runs (previous counters for rates, an NVML handle, a D-Bus player).
trait Probe {
   fn probe(&mut self) -> Value;
   fn command(&mut self, _cmd: &MediaCommand) {}
   /// Rate probes (CPU usage, traffic) need a previous sample. Called before the first
   /// probe; the lane then waits [`BASELINE_WAIT`] once for all of them together.
   fn baseline(&mut self) -> bool {
      false
   }
}

/// Gap between a rate probe's baseline sample and its first real one.
const BASELINE_WAIT: Duration = Duration::from_millis(150);

fn make_probe(m: Module) -> Box<dyn Probe> {
   match m {
      Module::User => Box::new(system::User),
      Module::Host => Box::new(system::Host),
      Module::Os => Box::new(system::Os),
      Module::Kernel => Box::new(system::Kernel),
      Module::Machine => Box::new(system::Machine),
      Module::Uptime => Box::new(system::Uptime),
      Module::Load => Box::new(system::Load),
      Module::Locale => Box::new(system::Locale),
      Module::Cpu => Box::new(cpu::Cpu::default()),
      Module::Memory => Box::new(memory::Memory),
      Module::Swap => Box::new(memory::Swap),
      Module::Gpu => Box::new(gpu::Gpu::default()),
      Module::Disks => Box::new(disks::Disks::default()),
      Module::Network => Box::new(network::Network::default()),
      Module::Battery => Box::new(battery::Battery),
      Module::Packages => Box::new(packages::Packages),
      Module::Shell => Box::new(shell::Shell),
      Module::Terminal => Box::new(shell::Terminal),
      Module::Desktop => Box::new(desktop::Desktop),
      Module::Display => Box::new(desktop::Display),
      Module::Theme => Box::new(desktop::Theme),
      Module::Media => Box::new(media::Media::default()),
   }
}

#[derive(Default)]
struct Slot {
   value: Option<Value>,
   generation: u64,
   updated: Option<Instant>,
   /// Probe time of the last run.
   took: Duration,
   last_want: Option<Instant>,
   force: bool,
   /// Overrides [`Module::default_interval`]; `Some(None)` = once.
   interval: Option<Option<Duration>>,
   /// Numbers inside the value recorded on every probe, by path ("usage", "cores.1.usage").
   history: HashMap<String, History>,
}

/// The longest history kept for one number.
pub const HISTORY_MAX: usize = 4096;
/// A history nobody asked for in this long stops being recorded.
const HISTORY_TTL: Duration = Duration::from_secs(120);

struct History {
   cap: usize,
   values: VecDeque<f64>,
   last_use: Instant,
}

/// The number at a dotted path in a value; list indices are 1-based like Lua's.
pub fn number_at(v: &Value, path: &str) -> Option<f64> {
   let mut cur = v;
   for seg in path.split('.').filter(|s| !s.is_empty()) {
      cur = match cur {
         Value::Table(t) => t.get(seg)?,
         Value::Array(a) => a.get(seg.parse::<usize>().ok()?.checked_sub(1)?)?,
         _ => return None,
      };
   }
   match cur {
      Value::Integer(i) => Some(*i as f64),
      Value::Float(f) => Some(*f),
      Value::Boolean(b) => Some(f64::from(u8::from(*b))),
      _ => None,
   }
}

impl Slot {
   fn record(&mut self, now: Instant) {
      let Some(value) = &self.value else { return };
      self
         .history
         .retain(|_, h| now.duration_since(h.last_use) < HISTORY_TTL);
      for (path, h) in &mut self.history {
         if let Some(n) = number_at(value, path) {
            if h.values.len() >= h.cap {
               h.values.pop_front();
            }
            h.values.push_back(n);
         }
      }
   }
}

impl Slot {
   fn wanted(&self, now: Instant) -> bool {
      self
         .last_want
         .is_some_and(|t| now.duration_since(t) < WANT_TTL)
   }

   /// A forced refresh that a lane can act on (one for a module that was never read and
   /// has no value can't run, and must not keep the lane awake).
   fn forced(&self, now: Instant) -> bool {
      self.force && (self.value.is_some() || self.wanted(now))
   }
}

struct State {
   slots: HashMap<Module, Slot>,
   commands: Vec<MediaCommand>,
   paused: bool,
   stop: bool,
}

struct Inner {
   state: Mutex<State>,
   changed: Condvar,
}

/// A module's latest value.
#[derive(Clone, Debug)]
pub struct Snapshot {
   pub value: Value,
   /// Bumps on every probe; use it to cache conversions.
   pub generation: u64,
   /// Seconds since the probe ran.
   pub age: f64,
   /// How long the probe took, in seconds.
   pub took: f64,
}

/// Handle to the fetch engine. Cheap to clone; the lanes stop when the last handle is dropped.
#[derive(Clone)]
pub struct Engine {
   inner: Arc<Inner>,
   _stop: Arc<StopOnDrop>,
}

struct StopOnDrop(Arc<Inner>);

impl Drop for StopOnDrop {
   fn drop(&mut self) {
      lock(&self.0).stop = true;
      self.0.changed.notify_all();
   }
}

fn lock(inner: &Inner) -> MutexGuard<'_, State> {
   inner.state.lock().unwrap_or_else(|e| e.into_inner())
}

impl Engine {
   /// Start the lanes. Nothing is probed until a module is [wanted](Engine::want).
   pub fn start() -> Engine {
      let slots = Module::ALL.iter().map(|m| (*m, Slot::default())).collect();
      let inner = Arc::new(Inner {
         state: Mutex::new(State {
            slots,
            commands: Vec::new(),
            paused: false,
            stop: false,
         }),
         changed: Condvar::new(),
      });
      for lane in Lane::ALL {
         let inner = inner.clone();
         let _ = thread::Builder::new()
            .name(format!("loopfetch-{lane:?}").to_lowercase())
            .spawn(move || run_lane(&inner, lane));
      }
      Engine {
         _stop: Arc::new(StopOnDrop(inner.clone())),
         inner,
      }
   }

   fn lock(&self) -> MutexGuard<'_, State> {
      lock(&self.inner)
   }

   /// Mark `m` as read now: it gets probed (if it never was) and kept fresh while reads keep
   /// coming.
   pub fn want(&self, m: Module) {
      let mut st = self.lock();
      let now = Instant::now();
      let slot = st.slots.get_mut(&m).expect("every module has a slot");
      let wake = !slot.wanted(now);
      slot.last_want = Some(now);
      drop(st);
      if wake {
         self.inner.changed.notify_all();
      }
   }

   /// The last `n` values (oldest first) of the number at `path` in `m`, one per probe.
   /// Asking counts as a read, and starts recording if this path wasn't recorded yet.
   pub fn history(&self, m: Module, path: &str, n: usize) -> Vec<f64> {
      self.want(m);
      let n = n.clamp(1, HISTORY_MAX);
      let now = Instant::now();
      let mut st = self.lock();
      let slot = st.slots.get_mut(&m).expect("every module has a slot");
      let seed = slot.value.as_ref().and_then(|v| number_at(v, path));
      let h = slot
         .history
         .entry(path.to_string())
         .or_insert_with(|| History {
            cap: n,
            values: seed.into_iter().collect(),
            last_use: now,
         });
      h.cap = h.cap.max(n);
      h.last_use = now;
      h.values
         .iter()
         .skip(h.values.len().saturating_sub(n))
         .copied()
         .collect()
   }

   /// The latest value of `m`, if it has been probed. Does not count as a read.
   pub fn get(&self, m: Module) -> Option<Snapshot> {
      let st = self.lock();
      let slot = &st.slots[&m];
      let mut value = slot.value.clone()?;
      let age = slot.updated.map_or(0.0, |t| t.elapsed().as_secs_f64());
      let (generation, took) = (slot.generation, slot.took.as_secs_f64());
      drop(st);
      if m == Module::Media {
         media::extrapolate(&mut value, age);
      }
      Some(Snapshot {
         value,
         generation,
         age,
         took,
      })
   }

   /// Generation of `m` (0 = never probed).
   pub fn generation(&self, m: Module) -> u64 {
      self.lock().slots[&m].generation
   }

   /// Probe `m` (or every module that has a value) again as soon as possible. A module
   /// nobody has read yet is left alone: it gets probed when something reads it.
   pub fn refresh(&self, m: Option<Module>) {
      let mut st = self.lock();
      let now = Instant::now();
      for (k, slot) in st.slots.iter_mut() {
         if m.is_none_or(|m| m == *k) && (slot.value.is_some() || slot.wanted(now)) {
            slot.force = true;
         }
      }
      drop(st);
      self.inner.changed.notify_all();
   }

   /// Override the refresh interval (`None` = probe once). Non-finite or non-positive
   /// values mean "once" too.
   pub fn set_interval(&self, m: Module, secs: Option<f64>) {
      let d = secs
         .filter(|s| s.is_finite() && *s > 0.0)
         .map(|s| Duration::from_secs_f64(s.max(0.05)));
      self.lock().slots.get_mut(&m).expect("slot").interval = Some(d);
      self.inner.changed.notify_all();
   }

   /// Back to the default intervals.
   pub fn reset_intervals(&self) {
      for slot in self.lock().slots.values_mut() {
         slot.interval = None;
      }
      self.inner.changed.notify_all();
   }

   /// Stop (or resume) refreshing. Modules that were never probed still get their first value.
   pub fn set_paused(&self, paused: bool) {
      self.lock().paused = paused;
      self.inner.changed.notify_all();
   }

   /// `true` while refreshing is paused.
   pub fn paused(&self) -> bool {
      self.lock().paused
   }

   /// Send a command to the media player.
   pub fn media(&self, cmd: MediaCommand) {
      self.lock().commands.push(cmd);
      self.want(Module::Media);
      self.inner.changed.notify_all();
   }

   /// Block until every module in `ms` has a value at least at `min_generation`, or until
   /// `timeout`. Marks them wanted. Returns `true` if all arrived.
   pub fn wait(&self, ms: &[Module], min_generation: u64, timeout: Duration) -> bool {
      for m in ms {
         self.want(*m);
      }
      let deadline = Instant::now() + timeout;
      let mut st = self.lock();
      loop {
         if ms
            .iter()
            .all(|m| st.slots[m].generation >= min_generation.max(1))
         {
            return true;
         }
         let now = Instant::now();
         if now >= deadline {
            return false;
         }
         st = self
            .inner
            .changed
            .wait_timeout(st, deadline - now)
            .unwrap_or_else(|e| e.into_inner())
            .0;
      }
   }

   /// Modules read within the last few seconds.
   pub fn wanted(&self) -> Vec<Module> {
      let now = Instant::now();
      let st = self.lock();
      let mut v: Vec<Module> = st
         .slots
         .iter()
         .filter(|(_, s)| s.wanted(now))
         .map(|(m, _)| *m)
         .collect();
      v.sort();
      v
   }
}

fn interval(m: Module, slot: &Slot) -> Option<Duration> {
   match slot.interval {
      Some(i) => i,
      None => m.default_interval().map(Duration::from_secs_f64),
   }
}

fn run_lane(inner: &Inner, lane: Lane) {
   let mine: Vec<Module> = Module::ALL
      .iter()
      .copied()
      .filter(|m| m.lane() == lane)
      .collect();
   let mut probes: HashMap<Module, Box<dyn Probe>> = HashMap::new();
   loop {
      // Pick what is due.
      let (mut due, commands) = {
         let mut st = lock(inner);
         if st.stop {
            return;
         }
         let commands = if lane == Lane::Media {
            std::mem::take(&mut st.commands)
         } else {
            Vec::new()
         };
         let now = Instant::now();
         let paused = st.paused;
         let due: Vec<Module> = mine
            .iter()
            .copied()
            .filter(|m| {
               let s = &st.slots[m];
               if !(s.wanted(now) || s.forced(now)) {
                  return false;
               }
               match s.updated {
                  None => true,
                  Some(_) if s.force => true,
                  Some(_) if paused => false,
                  Some(at) => interval(*m, s).is_some_and(|i| now.duration_since(at) >= i),
               }
            })
            .collect();
         for m in &due {
            st.slots.get_mut(m).expect("slot").force = false;
         }
         (due, commands)
      };

      if !commands.is_empty() {
         let p = probes
            .entry(Module::Media)
            .or_insert_with(|| make_probe(Module::Media));
         for c in &commands {
            p.command(c);
         }
         // Show the result right away instead of at the next poll; players apply commands
         // asynchronously, so give them a moment first.
         if !due.contains(&Module::Media) {
            thread::sleep(Duration::from_millis(60));
            due.push(Module::Media);
         }
      }

      // New rate probes take their baseline together, then wait once.
      let mut waited = false;
      for m in &due {
         let p = probes.entry(*m).or_insert_with(|| make_probe(*m));
         waited |= p.baseline();
      }
      if waited {
         thread::sleep(BASELINE_WAIT);
      }

      for m in due {
         let p = probes.entry(m).or_insert_with(|| make_probe(m));
         let started = Instant::now();
         // A probe that panics loses this reading, not the lane: its module keeps its last
         // value and is tried again next interval.
         let value = panic::catch_unwind(AssertUnwindSafe(|| p.probe())).ok();
         let took = started.elapsed();
         let mut st = lock(inner);
         let slot = st.slots.get_mut(&m).expect("slot");
         slot.updated = Some(Instant::now());
         slot.took = took;
         if let Some(value) = value {
            slot.value = Some(value);
            slot.generation += 1;
            slot.record(Instant::now());
         } else {
            probes.remove(&m);
         }
         drop(st);
         inner.changed.notify_all();
      }

      // Sleep until the next module is due or demand changes.
      let st = lock(inner);
      if st.stop {
         return;
      }
      let now = Instant::now();
      let mut sleep = MAX_SLEEP;
      for m in &mine {
         let s = &st.slots[m];
         if s.forced(now)
            || (s.wanted(now) && s.updated.is_none())
            || (lane == Lane::Media && !st.commands.is_empty())
         {
            sleep = Duration::ZERO;
            break;
         }
         if s.wanted(now)
            && !st.paused
            && let (Some(at), Some(i)) = (s.updated, interval(*m, s))
         {
            sleep = sleep.min((at + i).saturating_duration_since(now));
         }
      }
      if !sleep.is_zero() {
         drop(
            inner
               .changed
               .wait_timeout(st, sleep)
               .unwrap_or_else(|e| e.into_inner()),
         );
      }
   }
}

/// Panics caught on the lanes since the last [`take_panics`], as messages.
static PANICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Route panics on the fetch lanes to [`take_panics`] instead of the current panic hook.
/// The TUI's hook restores the terminal, which must not happen for a panic the lane
/// survives. Call it after the terminal is set up (and again is fine).
pub fn quiet_lane_panics() {
   let prev = panic::take_hook();
   panic::set_hook(Box::new(move |info| {
      let lane = thread::current()
         .name()
         .and_then(|n| n.strip_prefix("loopfetch-"))
         .map(str::to_string);
      match lane {
         Some(lane) => {
            let msg = info
               .payload()
               .downcast_ref::<&str>()
               .map(|s| s.to_string())
               .or_else(|| info.payload().downcast_ref::<String>().cloned())
               .unwrap_or_else(|| "panic".into());
            let at = info
               .location()
               .map(|l| format!(" at {}:{}", l.file(), l.line()));
            let mut p = PANICS.lock().unwrap_or_else(|e| e.into_inner());
            if p.len() < 16 {
               p.push(format!(
                  "{lane} probe crashed: {msg}{}",
                  at.unwrap_or_default()
               ));
            }
         }
         None => prev(info),
      }
   }));
}

/// Probe crashes since the last call.
pub fn take_panics() -> Vec<String> {
   std::mem::take(&mut *PANICS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Serialize a probe result. Probes build plain structs; this turns them into the value tree.
fn to_value<T: serde::Serialize>(v: &T) -> Value {
   Value::try_from(v).unwrap_or_else(|_| Value::Table(Table::new()))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn names_round_trip() {
      for m in Module::ALL {
         assert_eq!(Module::from_name(m.name()), Some(*m));
         assert!(!m.about().is_empty());
      }
      assert_eq!(Module::from_name("nope"), None);
   }

   #[test]
   fn lane_panics_are_caught_quietly() {
      quiet_lane_panics();
      let r = thread::Builder::new()
         .name("loopfetch-test".into())
         .spawn(|| panic::catch_unwind(|| panic!("boom")).is_err())
         .unwrap()
         .join()
         .unwrap();
      assert!(r);
      assert!(
         take_panics()
            .iter()
            .any(|m| m.contains("test probe crashed: boom"))
      );
   }

   #[test]
   fn refresh_never_spins_on_unread_modules() {
      let e = Engine::start();
      e.refresh(None);
      let st = e.lock();
      assert!(st.slots.values().all(|s| !s.force));
   }

   #[test]
   fn number_paths_and_history() {
      let v: Value = "a = 1\nb = { c = [2.5, 3] }\nd = true\ne = \"x\"\n"
         .parse::<katatui::konfig::Table>()
         .map(Value::Table)
         .unwrap();
      assert_eq!(number_at(&v, "a"), Some(1.0));
      assert_eq!(number_at(&v, "b.c.1"), Some(2.5));
      assert_eq!(number_at(&v, "b.c.2"), Some(3.0));
      assert_eq!(number_at(&v, "b.c.3"), None);
      assert_eq!(number_at(&v, "d"), Some(1.0));
      assert_eq!(number_at(&v, "e"), None);

      let e = Engine::start();
      assert!(e.history(Module::Uptime, "seconds", 3).is_empty());
      e.set_interval(Module::Uptime, Some(0.05));
      assert!(e.wait(&[Module::Uptime], 4, Duration::from_secs(5)));
      let h = e.history(Module::Uptime, "seconds", 3);
      assert!(!h.is_empty() && h.len() <= 3, "{h:?}");
   }

   #[test]
   fn demand_driven() {
      let e = Engine::start();
      assert!(e.get(Module::Host).is_none());
      assert!(e.wait(&[Module::Host, Module::Uptime], 1, Duration::from_secs(5)));
      assert!(e.get(Module::Host).is_some());
      // Nobody asked for the kernel.
      std::thread::sleep(Duration::from_millis(50));
      assert!(e.get(Module::Kernel).is_none());
      // Static modules are probed once.
      let g = e.generation(Module::Host);
      std::thread::sleep(Duration::from_millis(1200));
      e.want(Module::Host);
      assert_eq!(e.generation(Module::Host), g);
      // Live ones refresh.
      assert!(e.generation(Module::Uptime) >= 2);
      e.refresh(Some(Module::Host));
      assert!(e.wait(&[Module::Host], g + 1, Duration::from_secs(5)));
   }
}
