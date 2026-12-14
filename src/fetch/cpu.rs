//! CPU: model and topology (read once), frequency, usage from `/proc/stat` deltas, and the
//! package temperature from hwmon.

use std::collections::HashSet;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use katatui::konfig::Value;
use serde::Serialize;

use super::util::{dir_names, read, read_num, squash};
use super::{Probe, to_value};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Times {
   busy: u64,
   total: u64,
}

impl Times {
   fn usage_since(self, prev: Times) -> f64 {
      let total = self.total.saturating_sub(prev.total);
      if total == 0 {
         return 0.0;
      }
      (self.busy.saturating_sub(prev.busy) as f64 / total as f64 * 100.0).clamp(0.0, 100.0)
   }
}

/// Aggregate and per-core times from `/proc/stat`.
fn stat_times(text: &str) -> (Times, Vec<Times>) {
   let mut all = Times::default();
   let mut cores = Vec::new();
   for line in text.lines() {
      let Some(rest) = line.strip_prefix("cpu") else {
         break;
      };
      // "cpu  1 2 3" is the total, "cpu0 1 2 3" a core.
      let (label, nums) = rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len()));
      let n: Vec<u64> = nums
         .split_whitespace()
         .map(|x| x.parse().unwrap_or(0))
         .collect();
      // user nice system idle iowait irq softirq steal (guest time is already in user/nice)
      let get = |i: usize| n.get(i).copied().unwrap_or(0);
      let idle = get(3) + get(4);
      let total: u64 = (0..8).map(get).sum();
      let t = Times {
         busy: total.saturating_sub(idle),
         total,
      };
      if label.chars().all(|c| c.is_ascii_digit()) && !label.is_empty() {
         cores.push(t);
      } else {
         all = t;
      }
   }
   (all, cores)
}

/// "AMD Ryzen 5 1600 Six-Core Processor" → "AMD Ryzen 5 1600";
/// "Intel(R) Core(TM) i7-8550U CPU @ 1.80GHz" → "Intel Core i7-8550U".
pub fn clean_name(name: &str) -> String {
   let mut s = name
      .replace("(R)", "")
      .replace("(r)", "")
      .replace("(TM)", "")
      .replace("(tm)", "");
   if let Some(i) = s.find(" @ ") {
      s.truncate(i);
   }
   for junk in [
      " CPU",
      " Processor",
      " with Radeon Graphics",
      " with Radeon Vega Mobile Gfx",
      " with Radeon Vega Graphics",
   ] {
      s = s.replace(junk, "");
   }
   let words: Vec<&str> = s
      .split_whitespace()
      .filter(|w| {
         let l = w.to_lowercase();
         !(l.ends_with("-core") || l.ends_with("-cores") || l == "w/")
      })
      .collect();
   squash(&words.join(" "))
}

#[derive(Default)]
struct Static {
   name: String,
   full_name: String,
   vendor: Option<String>,
   cores: usize,
   physical: usize,
   sockets: usize,
   max_freq: Option<f64>,
   min_freq: Option<f64>,
   cache: Option<String>,
   flags_avx2: bool,
   temp_input: Option<PathBuf>,
}

fn read_static() -> Static {
   let info = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
   let mut name = None;
   let mut vendor = None;
   let mut cache = None;
   let mut avx2 = false;
   let mut processors = 0;
   let mut cores = HashSet::new();
   let mut sockets = HashSet::new();
   let mut phys = String::from("0");
   for line in info.lines() {
      let Some((k, v)) = line.split_once(':') else {
         continue;
      };
      let (k, v) = (k.trim(), v.trim());
      match k {
         "processor" => processors += 1,
         "model name" | "Model" | "Hardware" | "cpu model" if name.is_none() => {
            name = Some(v.to_string())
         }
         "vendor_id" if vendor.is_none() => vendor = Some(v.to_string()),
         "cache size" if cache.is_none() => cache = Some(v.to_string()),
         "flags" if !avx2 => avx2 = v.split_whitespace().any(|f| f == "avx2"),
         "physical id" => {
            phys = v.to_string();
            sockets.insert(v.to_string());
         }
         "core id" => {
            cores.insert((phys.clone(), v.to_string()));
         }
         _ => {}
      }
   }
   let logical =
      std::thread::available_parallelism().map_or(processors.max(1), |n| n.get().max(processors));
   let full_name = name.unwrap_or_else(|| "unknown".into());
   let vendor = vendor.map(|v| match v.as_str() {
      "AuthenticAMD" => "AMD".to_string(),
      "GenuineIntel" => "Intel".to_string(),
      _ => v,
   });
   let khz = |f: &str| {
      read_num::<f64>(format!("/sys/devices/system/cpu/cpu0/cpufreq/{f}")).map(|k| k / 1000.0)
   };
   Static {
      name: clean_name(&full_name),
      full_name,
      vendor,
      cores: logical,
      physical: if cores.is_empty() {
         logical
      } else {
         cores.len()
      },
      sockets: sockets.len().max(1),
      max_freq: khz("cpuinfo_max_freq"),
      min_freq: khz("cpuinfo_min_freq"),
      cache,
      flags_avx2: avx2,
      temp_input: find_temp_input(),
   }
}

/// The hwmon (or thermal zone) file with the CPU package temperature.
fn find_temp_input() -> Option<PathBuf> {
   // Most specific drivers first.
   const DRIVERS: [&str; 7] = [
      "zenpower",
      "k10temp",
      "coretemp",
      "cpu_thermal",
      "soc_thermal",
      "cpu",
      "acpitz",
   ];
   let base = PathBuf::from("/sys/class/hwmon");
   let mons: Vec<(String, PathBuf)> = dir_names(&base)
      .into_iter()
      .filter_map(|d| Some((read(base.join(&d).join("name"))?, base.join(d))))
      .collect();
   for driver in DRIVERS {
      for (name, dir) in &mons {
         if name != driver {
            continue;
         }
         // Prefer the labelled package/die sensor; fall back to temp1.
         let mut inputs: Vec<String> = dir_names(dir)
            .into_iter()
            .filter(|f| f.starts_with("temp") && f.ends_with("_input"))
            .collect();
         inputs.sort();
         let labelled = inputs.iter().find(|f| {
            let label = read(dir.join(f.replace("_input", "_label")))
               .unwrap_or_default()
               .to_lowercase();
            ["tdie", "tctl", "package", "physical"]
               .iter()
               .any(|p| label.contains(p))
         });
         if let Some(f) = labelled.or(inputs.first()) {
            return Some(dir.join(f));
         }
      }
   }
   let zones = PathBuf::from("/sys/class/thermal");
   for z in dir_names(&zones) {
      let t = read(zones.join(&z).join("type")).unwrap_or_default();
      if t == "x86_pkg_temp" || t.contains("cpu") {
         return Some(zones.join(z).join("temp"));
      }
   }
   None
}

#[derive(Default)]
pub struct Cpu {
   info: Option<Static>,
   prev: Option<(Times, Vec<Times>)>,
}

#[derive(Serialize)]
struct CpuInfo {
   /// "AMD Ryzen 5 1600"
   name: String,
   /// The raw model name.
   full_name: String,
   vendor: Option<String>,
   /// Logical CPUs (threads).
   cores: usize,
   /// Physical cores.
   physical_cores: usize,
   sockets: usize,
   /// Current average frequency, MHz.
   freq: Option<f64>,
   max_freq: Option<f64>,
   min_freq: Option<f64>,
   /// Total usage, percent.
   usage: f64,
   /// Per logical core, percent.
   per_core: Vec<f64>,
   /// Package temperature, °C.
   temp: Option<f64>,
   governor: Option<String>,
   cache: Option<String>,
   avx2: bool,
}

fn avg_freq(cores: usize) -> Option<f64> {
   let mut sum = 0.0;
   let mut n = 0;
   for i in 0..cores {
      if let Some(k) = read_num::<f64>(format!(
         "/sys/devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq"
      )) {
         sum += k / 1000.0;
         n += 1;
      }
   }
   if n > 0 {
      return Some((sum / n as f64).round());
   }
   // No cpufreq (VMs): cpuinfo's MHz lines.
   let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
   let mhz: Vec<f64> = info
      .lines()
      .filter(|l| l.starts_with("cpu MHz"))
      .filter_map(|l| l.split_once(':')?.1.trim().parse().ok())
      .collect();
   (!mhz.is_empty()).then(|| (mhz.iter().sum::<f64>() / mhz.len() as f64).round())
}

fn read_times() -> (Times, Vec<Times>) {
   stat_times(&std::fs::read_to_string("/proc/stat").unwrap_or_default())
}

impl Probe for Cpu {
   fn baseline(&mut self) -> bool {
      if self.prev.is_some() {
         return false;
      }
      self.prev = Some(read_times());
      true
   }

   fn probe(&mut self) -> Value {
      if self.prev.is_none() {
         // Called directly (tests): take the baseline here.
         self.baseline();
         thread::sleep(Duration::from_millis(120));
      }
      let prev = self.prev.take().unwrap_or_default();
      let info = self.info.get_or_insert_with(read_static);
      let now = read_times();
      let usage = (now.0.usage_since(prev.0) * 10.0).round() / 10.0;
      let per_core = now
         .1
         .iter()
         .zip(prev.1.iter().chain(std::iter::repeat(&Times::default())))
         .map(|(n, p)| n.usage_since(*p).round())
         .collect();
      self.prev = Some(now);
      let temp = info
         .temp_input
         .as_ref()
         .and_then(read_num::<f64>)
         .map(|m| (m / 100.0).round() / 10.0);
      to_value(&CpuInfo {
         name: info.name.clone(),
         full_name: info.full_name.clone(),
         vendor: info.vendor.clone(),
         cores: info.cores,
         physical_cores: info.physical,
         sockets: info.sockets,
         freq: avg_freq(info.cores),
         max_freq: info.max_freq,
         min_freq: info.min_freq,
         usage,
         per_core,
         temp,
         governor: read("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor"),
         cache: info.cache.clone(),
         avx2: info.flags_avx2,
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn names() {
      assert_eq!(
         clean_name("AMD Ryzen 5 1600 Six-Core Processor"),
         "AMD Ryzen 5 1600"
      );
      assert_eq!(
         clean_name("Intel(R) Core(TM) i7-8550U CPU @ 1.80GHz"),
         "Intel Core i7-8550U"
      );
      assert_eq!(
         clean_name("AMD Ryzen 7 5800H with Radeon Graphics"),
         "AMD Ryzen 7 5800H"
      );
      assert_eq!(
         clean_name("12th Gen Intel(R) Core(TM) i5-12400F"),
         "12th Gen Intel Core i5-12400F"
      );
   }

   #[test]
   fn usage_from_stat() {
      let a = "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 50 0 50 400 0 0 0 0 0 0\nintr 1";
      let b = "cpu  150 0 150 900 0 0 0 0 0 0\ncpu0 100 0 50 450 0 0 0 0 0 0\nintr 1";
      let (a, ac) = stat_times(a);
      let (b, bc) = stat_times(b);
      assert_eq!(ac.len(), 1);
      assert!((b.usage_since(a) - 50.0).abs() < 1e-9);
      assert!((bc[0].usage_since(ac[0]) - 50.0).abs() < 1e-9);
      assert_eq!(Times::default().usage_since(Times::default()), 0.0);
   }

   #[test]
   fn probe_runs() {
      let mut c = Cpu::default();
      let v = c.probe();
      assert!(v["cores"].as_integer().unwrap() >= 1);
      let u = v["usage"].as_float().unwrap();
      assert!((0.0..=100.0).contains(&u));
   }
}
