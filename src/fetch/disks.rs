//! Mounted block-device filesystems from `/proc/self/mountinfo`, with sizes from `statvfs`,
//! labels from `/dev/disk/by-label`, SSD/HDD/removable from sysfs and I/O rates from
//! `/proc/diskstats`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use katatui::konfig::Value;
use serde::Serialize;

use super::util::{dir_names, read};
use super::{Probe, to_value};

#[derive(Serialize, Clone)]
struct DiskInfo {
   /// "root" for `/`, else the label or the mount point's last part.
   name: String,
   mount: String,
   device: String,
   label: Option<String>,
   fs: String,
   /// "ssd", "hdd", "nvme", "usb", "mmc", "network" or "unknown".
   kind: String,
   removable: bool,
   read_only: bool,
   /// Mounted under /boot, /efi and the like.
   system: bool,
   total: u64,
   used: u64,
   free: u64,
   available: u64,
   percent: f64,
   /// Bytes per second, averaged since the last probe.
   read_rate: f64,
   write_rate: f64,
}

#[derive(Serialize, Default)]
struct DiskList {
   /// The root filesystem's fields, so `fetch.disks.percent` works.
   #[serde(flatten)]
   root: Option<DiskInfo>,
   count: usize,
   list: Vec<DiskInfo>,
   /// Sums over every listed filesystem (each device counted once).
   total: u64,
   used: u64,
}

/// Undo mountinfo's octal escapes (`\040` = space).
fn unescape(s: &str) -> String {
   let b = s.as_bytes();
   let mut out = Vec::with_capacity(b.len());
   let mut i = 0;
   while i < b.len() {
      if b[i] == b'\\'
         && i + 3 < b.len()
         && b[i + 1..=i + 3].iter().all(|c| (b'0'..=b'7').contains(c))
      {
         let n = (b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0');
         out.push(n);
         i += 4;
      } else {
         out.push(b[i]);
         i += 1;
      }
   }
   String::from_utf8_lossy(&out).into_owned()
}

struct Mount {
   major_minor: String,
   mount: String,
   fs: String,
   source: String,
   read_only: bool,
}

fn mounts() -> Vec<Mount> {
   let text = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
   text
      .lines()
      .filter_map(|l| {
         // id parent major:minor root mount opts [optional...] - fstype source superopts
         let (left, right) = l.split_once(" - ")?;
         let lf: Vec<&str> = left.split_whitespace().collect();
         let rf: Vec<&str> = right.split_whitespace().collect();
         Some(Mount {
            major_minor: lf.get(2)?.to_string(),
            mount: unescape(lf.get(4)?),
            read_only: lf.get(5)?.split(',').any(|o| o == "ro"),
            fs: rf.first()?.to_string(),
            source: unescape(rf.get(1).unwrap_or(&"")),
         })
      })
      .collect()
}

const NETWORK_FS: [&str; 6] = ["nfs", "nfs4", "cifs", "smb3", "sshfs", "fuse.sshfs"];

fn is_real(m: &Mount) -> bool {
   if NETWORK_FS.contains(&m.fs.as_str()) {
      return true;
   }
   if matches!(
      m.fs.as_str(),
      "squashfs" | "overlay" | "tmpfs" | "devtmpfs" | "ramfs"
   ) {
      return false;
   }
   (m.source.starts_with("/dev/") && !m.source.starts_with("/dev/loop"))
      || m.fs == "zfs"
      || m.fs == "fuseblk"
}

/// The whole-disk sysfs name for a partition or device-mapper node ("sda1" → "sda",
/// "dm-0" → its first slave's disk).
fn parent_disk(dev: &str) -> String {
   let block = Path::new("/sys/class/block").join(dev);
   if dev.starts_with("dm-")
      && let Some(slave) = dir_names(block.join("slaves")).into_iter().next()
   {
      return parent_disk(&slave);
   }
   if block.join("partition").exists()
      && let Some(parent) = std::fs::canonicalize(&block).ok().and_then(|p| {
         p.parent()
            .and_then(|p| p.file_name())
            .map(|f| f.to_string_lossy().into_owned())
      })
   {
      return parent;
   }
   dev.to_string()
}

fn kind_of(disk: &str, fs: &str) -> (String, bool) {
   if NETWORK_FS.contains(&fs) {
      return ("network".into(), false);
   }
   let sys = Path::new("/sys/block").join(disk);
   let path = std::fs::canonicalize(&sys)
      .map(|p| p.to_string_lossy().into_owned())
      .unwrap_or_default();
   let removable = read(sys.join("removable")).as_deref() == Some("1") || path.contains("/usb");
   let kind = if path.contains("/usb") {
      "usb"
   } else if disk.starts_with("nvme") {
      "nvme"
   } else if disk.starts_with("mmcblk") {
      "mmc"
   } else {
      match read(sys.join("queue/rotational")).as_deref() {
         Some("0") => "ssd",
         Some("1") => "hdd",
         _ => "unknown",
      }
   };
   (kind.into(), removable)
}

fn labels() -> HashMap<PathBuf, String> {
   let dir = Path::new("/dev/disk/by-label");
   dir_names(dir)
      .into_iter()
      .filter_map(|l| {
         Some((
            std::fs::canonicalize(dir.join(&l)).ok()?,
            unescape(&l.replace("\\x20", " ")),
         ))
      })
      .collect()
}

/// Sectors read and written per block device.
fn diskstats() -> HashMap<String, (u64, u64)> {
   std::fs::read_to_string("/proc/diskstats")
      .unwrap_or_default()
      .lines()
      .filter_map(|l| {
         let f: Vec<&str> = l.split_whitespace().collect();
         Some((
            f.get(2)?.to_string(),
            (f.get(5)?.parse().ok()?, f.get(9)?.parse().ok()?),
         ))
      })
      .collect()
}

/// Byte (or sector) counters per device, read and written.
type Counters = HashMap<String, (u64, u64)>;

#[derive(Default)]
pub struct Disks {
   prev: Option<(Instant, Counters)>,
}

impl Probe for Disks {
   fn baseline(&mut self) -> bool {
      if self.prev.is_some() {
         return false;
      }
      self.prev = Some((Instant::now(), diskstats()));
      true
   }

   fn probe(&mut self) -> Value {
      let labels = labels();
      let stats = diskstats();
      let now = Instant::now();
      let dt = self
         .prev
         .as_ref()
         .map(|(t, _)| now.duration_since(*t).as_secs_f64())
         .filter(|d| *d > 0.0);
      let mut seen_dev: HashMap<String, usize> = HashMap::new();
      let mut list: Vec<DiskInfo> = Vec::new();
      let mut mounts: Vec<Mount> = mounts().into_iter().filter(is_real).collect();
      // Shortest mount point first, so bind mounts and btrfs subvolumes collapse onto it.
      mounts.sort_by_key(|m| m.mount.len());
      for m in mounts {
         if seen_dev.contains_key(&m.major_minor) && !NETWORK_FS.contains(&m.fs.as_str()) {
            continue;
         }
         let Ok(st) = rustix::fs::statvfs(m.mount.as_str()) else {
            continue;
         };
         let bs = st.f_frsize.max(1);
         let total = st.f_blocks * bs;
         if total == 0 {
            continue;
         }
         let free = st.f_bfree * bs;
         let available = st.f_bavail * bs;
         let used = total.saturating_sub(free);
         let real_dev =
            std::fs::canonicalize(&m.source).unwrap_or_else(|_| PathBuf::from(&m.source));
         let dev_name = real_dev
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
         let disk = parent_disk(&dev_name);
         let (kind, removable) = kind_of(&disk, &m.fs);
         let label = labels.get(&real_dev).cloned();
         let name = if m.mount == "/" {
            "root".to_string()
         } else {
            label.clone().unwrap_or_else(|| {
               Path::new(&m.mount)
                  .file_name()
                  .map_or(m.mount.clone(), |f| f.to_string_lossy().into_owned())
            })
         };
         let (read_rate, write_rate) = match (dt, &self.prev, stats.get(&dev_name)) {
            (Some(dt), Some((_, prev)), Some(&(r, w))) => match prev.get(&dev_name) {
               Some(&(pr, pw)) => (
                  r.saturating_sub(pr) as f64 * 512.0 / dt,
                  w.saturating_sub(pw) as f64 * 512.0 / dt,
               ),
               None => (0.0, 0.0),
            },
            _ => (0.0, 0.0),
         };
         let system = ["/boot", "/efi", "/recovery"]
            .iter()
            .any(|p| m.mount == *p || m.mount.starts_with(&format!("{p}/")));
         seen_dev.insert(m.major_minor.clone(), list.len());
         list.push(DiskInfo {
            name,
            mount: m.mount,
            device: m.source,
            label,
            fs: m.fs,
            kind,
            removable,
            read_only: m.read_only,
            system,
            total,
            used,
            free,
            available,
            percent: if total > 0 {
               ((used as f64 / (used + available).max(1) as f64) * 1000.0).round() / 10.0
            } else {
               0.0
            },
            read_rate: read_rate.round(),
            write_rate: write_rate.round(),
         });
      }
      // Root first, then by mount point.
      list.sort_by(|a, b| (a.mount != "/", &a.mount).cmp(&(b.mount != "/", &b.mount)));
      self.prev = Some((now, stats));
      let (total, used) = list
         .iter()
         .filter(|d| d.kind != "network")
         .fold((0, 0), |(t, u), d| (t + d.total, u + d.used));
      to_value(&DiskList {
         root: list.iter().find(|d| d.mount == "/").cloned(),
         count: list.len(),
         list,
         total,
         used,
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn escapes() {
      assert_eq!(unescape("/media/a\\040b"), "/media/a b");
      assert_eq!(unescape("plain"), "plain");
      assert_eq!(unescape("end\\"), "end\\");
   }

   #[test]
   fn finds_root() {
      let v = Disks::default().probe();
      assert!(v["count"].as_integer().unwrap() >= 1, "{v:?}");
   }
}
