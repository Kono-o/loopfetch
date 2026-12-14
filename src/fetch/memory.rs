//! RAM and swap from `/proc/meminfo`. "Used" follows `free`: total minus available, so page
//! cache that the kernel can drop doesn't count.

use katatui::konfig::Value;
use serde::Serialize;

use super::{Probe, to_value};

/// `/proc/meminfo` values in bytes.
fn meminfo() -> Vec<(String, u64)> {
   std::fs::read_to_string("/proc/meminfo")
      .unwrap_or_default()
      .lines()
      .filter_map(|l| {
         let (k, v) = l.split_once(':')?;
         let kb: u64 = v.split_whitespace().next()?.parse().ok()?;
         Some((k.to_string(), kb * 1024))
      })
      .collect()
}

fn percent(part: u64, total: u64) -> f64 {
   if total == 0 {
      0.0
   } else {
      (part as f64 / total as f64 * 1000.0).round() / 10.0
   }
}

pub struct Memory;

#[derive(Serialize)]
struct MemInfo {
   total: u64,
   used: u64,
   available: u64,
   free: u64,
   buffers: u64,
   cached: u64,
   shared: u64,
   percent: f64,
}

impl Probe for Memory {
   fn probe(&mut self) -> Value {
      let m = meminfo();
      let get = |k: &str| m.iter().find(|(key, _)| key == k).map_or(0, |(_, v)| *v);
      let total = get("MemTotal");
      let free = get("MemFree");
      let cached = get("Cached") + get("SReclaimable");
      let buffers = get("Buffers");
      // Kernels before 3.14 have no MemAvailable.
      let available = match m.iter().find(|(k, _)| k == "MemAvailable") {
         Some((_, v)) => *v,
         None => free + buffers + cached,
      };
      let used = total.saturating_sub(available);
      to_value(&MemInfo {
         total,
         used,
         available,
         free,
         buffers,
         cached,
         shared: get("Shmem"),
         percent: percent(used, total),
      })
   }
}

pub struct Swap;

#[derive(Serialize)]
struct SwapInfo {
   total: u64,
   used: u64,
   free: u64,
   percent: f64,
   /// Compressed RAM swap (zram) in use.
   zram: bool,
}

impl Probe for Swap {
   fn probe(&mut self) -> Value {
      let m = meminfo();
      let get = |k: &str| m.iter().find(|(key, _)| key == k).map_or(0, |(_, v)| *v);
      let total = get("SwapTotal");
      let free = get("SwapFree");
      let used = total.saturating_sub(free);
      let zram = std::fs::read_to_string("/proc/swaps").is_ok_and(|s| s.contains("/dev/zram"));
      to_value(&SwapInfo {
         total,
         used,
         free,
         percent: percent(used, total),
         zram,
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn memory() {
      let v = Memory.probe();
      let total = v["total"].as_integer().unwrap();
      let used = v["used"].as_integer().unwrap();
      assert!(total > 0 && used <= total);
      assert!(Swap.probe().is_table());
      assert_eq!(percent(1, 3), 33.3);
      assert_eq!(percent(1, 0), 0.0);
   }
}
