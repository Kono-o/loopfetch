//! Batteries and AC adapters from `/sys/class/power_supply`.

use std::path::Path;

use katatui::konfig::Value;
use serde::Serialize;

use super::util::{dir_names, read, read_num};
use super::{Probe, to_value};

#[derive(Serialize, Clone)]
struct Bat {
   name: String,
   /// Percent.
   percent: f64,
   /// "charging", "discharging", "full", "not charging", "unknown"
   status: String,
   charging: bool,
   /// Seconds until empty (discharging) or full (charging), if the battery reports power.
   time_left: Option<u64>,
   /// Watts.
   power: Option<f64>,
   /// Wear: full capacity relative to design, percent.
   health: Option<f64>,
   cycles: Option<u64>,
   model: Option<String>,
   vendor: Option<String>,
   technology: Option<String>,
}

#[derive(Serialize, Default)]
struct BatInfo {
   /// The first battery's fields, so `fetch.battery.percent` works.
   #[serde(flatten)]
   main: Option<Bat>,
   present: bool,
   /// On AC power (or no battery at all).
   plugged: bool,
   count: usize,
   list: Vec<Bat>,
}

pub struct Battery;

fn battery(dir: &Path, name: String) -> Bat {
   // Some report energy (µWh, µW), others charge (µAh, µA).
   let num = |f: &str| read_num::<f64>(dir.join(f));
   let (now, full, design, rate) = match num("energy_now") {
      Some(e) => (
         Some(e),
         num("energy_full"),
         num("energy_full_design"),
         num("power_now"),
      ),
      None => (
         num("charge_now"),
         num("charge_full"),
         num("charge_full_design"),
         num("current_now"),
      ),
   };
   let percent = num("capacity")
      .or_else(|| Some(now? / full? * 100.0))
      .unwrap_or(0.0)
      .clamp(0.0, 100.0);
   let status = read(dir.join("status"))
      .unwrap_or_else(|| "unknown".into())
      .to_lowercase();
   let charging = status == "charging";
   let time_left = match (now, full, rate) {
      (Some(n), Some(f), Some(r)) if r > 0.0 => {
         let hours = if charging {
            (f - n).max(0.0) / r
         } else {
            n / r
         };
         Some((hours * 3600.0) as u64)
      }
      _ => None,
   };
   let power = num("power_now")
      .or_else(|| Some(num("current_now")? * num("voltage_now")? / 1e6))
      .map(|uw| (uw / 1e5).round() / 10.0)
      .filter(|w| *w > 0.0);
   Bat {
      name,
      percent: percent.round(),
      charging,
      status,
      time_left,
      power,
      health: match (full, design) {
         (Some(f), Some(d)) if d > 0.0 => Some((f / d * 1000.0).round() / 10.0),
         _ => None,
      },
      cycles: read_num(dir.join("cycle_count")).filter(|c| *c > 0),
      model: read(dir.join("model_name")),
      vendor: read(dir.join("manufacturer")),
      technology: read(dir.join("technology")),
   }
}

impl Probe for Battery {
   fn probe(&mut self) -> Value {
      let base = Path::new("/sys/class/power_supply");
      let mut names = dir_names(base);
      names.sort();
      let mut list = Vec::new();
      let mut ac = None;
      for n in names {
         let dir = base.join(&n);
         match read(dir.join("type")).as_deref() {
            Some("Battery") if read(dir.join("scope")).as_deref() != Some("Device") => {
               list.push(battery(&dir, n))
            }
            Some("Mains") | Some("USB") => {
               if read(dir.join("online")).as_deref() == Some("1") {
                  ac = Some(true);
               } else if ac.is_none() {
                  ac = Some(false);
               }
            }
            _ => {}
         }
      }
      let plugged = ac.unwrap_or(list.is_empty()) || list.iter().any(|b| b.charging);
      to_value(&BatInfo {
         main: list.first().cloned(),
         present: !list.is_empty(),
         plugged,
         count: list.len(),
         list,
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn probe_runs() {
      let v = Battery.probe();
      assert!(v["present"].as_bool().is_some());
   }
}
