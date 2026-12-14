//! GPUs from `/sys/class/drm`, named via `pci.ids`, with live stats from NVML (NVIDIA, loaded
//! at runtime only if present) or amdgpu/i915 sysfs files.

use std::path::{Path, PathBuf};

use katatui::konfig::Value;
use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};
use serde::Serialize;

use super::util::{dir_names, read, read_num};
use super::{Probe, to_value};

const PCI_IDS: [&str; 3] = [
   "/usr/share/hwdata/pci.ids",
   "/usr/share/misc/pci.ids",
   "/usr/share/pci.ids",
];

fn vendor_name(id: &str) -> &'static str {
   match id {
      "10de" => "NVIDIA",
      "1002" | "1022" => "AMD",
      "8086" => "Intel",
      "1af4" => "Virtio",
      "15ad" => "VMware",
      "1234" => "QEMU",
      "80ee" => "VirtualBox",
      "1414" => "Microsoft",
      "5143" => "Qualcomm",
      _ => "",
   }
}

/// The device's name from `pci.ids`: the marketing name in brackets if there is one
/// ("GP108 [GeForce GT 1030]" → "GeForce GT 1030").
pub fn pci_name(ids: &str, vendor: &str, device: &str) -> Option<String> {
   let mut in_vendor = false;
   for line in ids.lines() {
      if line.starts_with('#') || line.is_empty() {
         continue;
      }
      if !line.starts_with('\t') {
         if in_vendor {
            return None;
         }
         in_vendor = line
            .get(..4)
            .is_some_and(|v| v.eq_ignore_ascii_case(vendor));
         continue;
      }
      if in_vendor && !line.starts_with("\t\t") {
         let l = line.trim_start();
         if l.get(..4).is_some_and(|d| d.eq_ignore_ascii_case(device)) {
            let name = l[4..].trim();
            let name = match (name.find('['), name.rfind(']')) {
               (Some(a), Some(b)) if b > a => &name[a + 1..b],
               _ => name,
            };
            return Some(name.trim().to_string());
         }
      }
   }
   None
}

#[derive(Serialize, Default, Clone)]
struct GpuInfo {
   name: String,
   vendor: String,
   driver: Option<String>,
   /// PCI address, "0000:01:00.0".
   pci: Option<String>,
   integrated: bool,
   /// Busy percent.
   usage: Option<f64>,
   /// °C.
   temp: Option<f64>,
   /// Core clock, MHz.
   freq: Option<f64>,
   max_freq: Option<f64>,
   /// Watts.
   power: Option<f64>,
   /// Percent.
   fan: Option<f64>,
   vram: Option<Vram>,
   driver_version: Option<String>,
}

#[derive(Serialize, Default, Clone)]
struct Vram {
   used: u64,
   total: u64,
   percent: f64,
}

impl Vram {
   fn new(used: u64, total: u64) -> Option<Vram> {
      (total > 0).then(|| Vram {
         used,
         total,
         percent: (used as f64 / total as f64 * 1000.0).round() / 10.0,
      })
   }
}

#[derive(Serialize, Default)]
struct GpuList {
   /// The primary GPU's fields are repeated here, so `fetch.gpu.name` works.
   #[serde(flatten)]
   primary: Option<GpuInfo>,
   count: usize,
   list: Vec<GpuInfo>,
}

struct Card {
   dir: PathBuf,
   info: GpuInfo,
   vendor_id: String,
}

#[derive(Default)]
pub struct Gpu {
   cards: Option<Vec<Card>>,
   nvml: Option<Option<Nvml>>,
}

fn find_cards() -> Vec<Card> {
   let ids = PCI_IDS
      .iter()
      .find_map(|p| std::fs::read_to_string(p).ok())
      .unwrap_or_default();
   let mut names = dir_names("/sys/class/drm");
   names.sort();
   let mut seen = Vec::new();
   let mut cards = Vec::new();
   for n in names {
      let Some(num) = n.strip_prefix("card") else {
         continue;
      };
      if !num.chars().all(|c| c.is_ascii_digit()) {
         continue; // connectors like card0-HDMI-A-1
      }
      let dev = Path::new("/sys/class/drm").join(&n).join("device");
      let pci = std::fs::canonicalize(&dev)
         .ok()
         .and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()));
      if pci.as_ref().is_some_and(|p| seen.contains(p)) {
         continue;
      }
      let id = |f: &str| read(dev.join(f)).map(|s| s.trim_start_matches("0x").to_lowercase());
      let (Some(vendor_id), Some(device_id)) = (id("vendor"), id("device")) else {
         continue;
      };
      let vendor = vendor_name(&vendor_id).to_string();
      let model = pci_name(&ids, &vendor_id, &device_id)
         .unwrap_or_else(|| format!("{vendor_id}:{device_id}"));
      let name = if vendor.is_empty() || model.to_lowercase().starts_with(&vendor.to_lowercase()) {
         model
      } else {
         format!("{vendor} {model}")
      };
      let driver = std::fs::read_link(dev.join("driver"))
         .ok()
         .and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()));
      let vram_total = read_num::<u64>(dev.join("mem_info_vram_total"));
      let integrated =
         vendor_id == "8086" || (vendor_id == "1002" && vram_total.is_some_and(|t| t <= 1 << 30));
      if let Some(p) = &pci {
         seen.push(p.clone());
      }
      cards.push(Card {
         dir: Path::new("/sys/class/drm").join(&n),
         vendor_id,
         info: GpuInfo {
            name,
            vendor,
            driver,
            pci,
            integrated,
            ..GpuInfo::default()
         },
      });
   }
   // Discrete cards first.
   cards.sort_by_key(|c| c.info.integrated);
   cards
}

fn hwmon_dir(dev: &Path) -> Option<PathBuf> {
   let h = dev.join("hwmon");
   dir_names(&h).into_iter().next().map(|d| h.join(d))
}

/// amdgpu exposes everything in sysfs.
fn amd_stats(card: &Path, g: &mut GpuInfo) {
   let dev = card.join("device");
   g.usage = read_num(dev.join("gpu_busy_percent"));
   if let (Some(u), Some(t)) = (
      read_num(dev.join("mem_info_vram_used")),
      read_num(dev.join("mem_info_vram_total")),
   ) {
      g.vram = Vram::new(u, t);
   }
   if let Some(h) = hwmon_dir(&dev) {
      g.temp = read_num::<f64>(h.join("temp1_input")).map(|m| m / 1000.0);
      g.power = read_num::<f64>(h.join("power1_average"))
         .or_else(|| read_num(h.join("power1_input")))
         .map(|uw| (uw / 1e5).round() / 10.0);
      g.freq = read_num::<f64>(h.join("freq1_input")).map(|hz| (hz / 1e6).round());
      if let (Some(pwm), Some(max)) = (
         read_num::<f64>(h.join("pwm1")),
         read_num::<f64>(h.join("pwm1_max")),
      ) && max > 0.0
      {
         g.fan = Some((pwm / max * 100.0).round());
      }
   }
   if g.freq.is_none() {
      // "1: 1340Mhz *" marks the active level.
      g.freq = read(dev.join("pp_dpm_sclk")).and_then(|s| {
         s.lines()
            .find(|l| l.ends_with('*'))?
            .split_whitespace()
            .nth(1)?
            .trim_end_matches("Mhz")
            .parse()
            .ok()
      });
   }
}

/// i915/xe: only clocks are cheap to read.
fn intel_stats(card: &Path, g: &mut GpuInfo) {
   g.freq = read_num(card.join("gt_cur_freq_mhz"))
      .or_else(|| read_num(card.join("gt/gt0/rps_cur_freq_mhz")));
   g.max_freq = read_num(card.join("gt_max_freq_mhz"))
      .or_else(|| read_num(card.join("gt/gt0/rps_max_freq_mhz")));
}

fn nvml_stats(nvml: &Nvml, g: &mut GpuInfo) {
   let Ok(count) = nvml.device_count() else {
      return;
   };
   for i in 0..count {
      let Ok(d) = nvml.device_by_index(i) else {
         continue;
      };
      // Match the sysfs card by PCI address ("00000000:01:00.0" vs "0000:01:00.0").
      let bus = d
         .pci_info()
         .map(|p| p.bus_id.to_lowercase())
         .unwrap_or_default();
      if let Some(pci) = &g.pci
         && !bus.ends_with(&pci.to_lowercase())
      {
         continue;
      }
      if let Ok(n) = d.name() {
         g.name = n;
      }
      g.usage = d.utilization_rates().ok().map(|u| u.gpu as f64);
      g.temp = d.temperature(TemperatureSensor::Gpu).ok().map(|t| t as f64);
      g.freq = d.clock_info(Clock::Graphics).ok().map(|c| c as f64);
      g.max_freq = d.max_clock_info(Clock::Graphics).ok().map(|c| c as f64);
      g.power = d
         .power_usage()
         .ok()
         .map(|mw| (mw as f64 / 100.0).round() / 10.0);
      g.fan = d.fan_speed(0).ok().map(|f| f as f64);
      g.vram = d
         .memory_info()
         .ok()
         .and_then(|m| Vram::new(m.used, m.total));
      g.driver_version = nvml.sys_driver_version().ok();
      return;
   }
}

impl Probe for Gpu {
   fn probe(&mut self) -> Value {
      let cards = self.cards.get_or_insert_with(find_cards);
      let mut list = Vec::with_capacity(cards.len());
      for c in cards.iter() {
         let mut g = c.info.clone();
         match c.vendor_id.as_str() {
            "10de" => {
               // NVML is loaded on first use, and only if an NVIDIA card exists.
               let nvml = self.nvml.get_or_insert_with(|| Nvml::init().ok());
               if let Some(n) = nvml {
                  nvml_stats(n, &mut g);
               }
            }
            "1002" => amd_stats(&c.dir, &mut g),
            "8086" => intel_stats(&c.dir, &mut g),
            _ => {}
         }
         list.push(g);
      }
      to_value(&GpuList {
         primary: list.first().cloned(),
         count: list.len(),
         list,
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const IDS: &str = "# comment\n10de  NVIDIA Corporation\n\t1d01  GP108 [GeForce GT 1030]\n\t\t1043 85f4  GP108\n\t1d02  Plain\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t67df  Ellesmere [Radeon RX 470/480/570/570X/580/580X/590]\n";

   #[test]
   fn pci_names() {
      assert_eq!(
         pci_name(IDS, "10de", "1d01").as_deref(),
         Some("GeForce GT 1030")
      );
      assert_eq!(pci_name(IDS, "10de", "1d02").as_deref(), Some("Plain"));
      assert_eq!(
         pci_name(IDS, "1002", "67df").as_deref(),
         Some("Radeon RX 470/480/570/570X/580/580X/590")
      );
      assert_eq!(pci_name(IDS, "10de", "67df"), None);
      assert_eq!(pci_name(IDS, "ffff", "0000"), None);
   }

   #[test]
   fn probe_runs() {
      let v = Gpu::default().probe();
      assert!(v.get("count").is_some());
   }
}
