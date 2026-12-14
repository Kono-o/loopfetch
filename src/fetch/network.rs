//! Network interfaces from sysfs and procfs: state, kind, addresses (IPv4 from
//! `/proc/net/fib_trie`, IPv6 from `/proc/net/if_inet6`), Wi-Fi signal and traffic rates.
//! Nothing is sent over the network.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::time::Instant;

use katatui::konfig::Value;
use serde::Serialize;

use super::util::{dir_names, read, read_num};
use super::{Probe, to_value};

#[derive(Serialize, Clone)]
struct Interface {
   name: String,
   /// "up", "down", "dormant", "unknown"
   state: String,
   up: bool,
   /// "ethernet", "wifi", "virtual" or "loopback"
   kind: String,
   mac: Option<String>,
   mtu: Option<u32>,
   /// Link speed, Mb/s.
   speed: Option<u32>,
   /// Wi-Fi signal, dBm.
   signal: Option<f64>,
   ipv4: Vec<String>,
   ipv6: Vec<String>,
   rx_bytes: u64,
   tx_bytes: u64,
   /// Bytes per second since the last probe.
   rx_rate: f64,
   tx_rate: f64,
   /// Carries the default route.
   default: bool,
}

#[derive(Serialize, Default)]
struct NetInfo {
   /// The default-route interface's name.
   interface: Option<String>,
   /// Its first IPv4 address.
   ip: Option<String>,
   ipv6: Option<String>,
   gateway: Option<String>,
   /// Sums over physical interfaces.
   rx_rate: f64,
   tx_rate: f64,
   rx_bytes: u64,
   tx_bytes: u64,
   online: bool,
   list: Vec<Interface>,
}

struct Route {
   iface: String,
   dest: u32,
   mask: u32,
   gateway: u32,
}

/// `/proc/net/route` stores addresses as little-endian hex.
fn hex_ip(s: &str) -> Option<u32> {
   u32::from_str_radix(s, 16).ok().map(u32::from_be)
}

fn routes() -> Vec<Route> {
   std::fs::read_to_string("/proc/net/route")
      .unwrap_or_default()
      .lines()
      .skip(1)
      .filter_map(|l| {
         let f: Vec<&str> = l.split_whitespace().collect();
         Some(Route {
            iface: f.first()?.to_string(),
            dest: hex_ip(f.get(1)?)?,
            gateway: hex_ip(f.get(2)?)?,
            mask: hex_ip(f.get(7)?)?,
         })
      })
      .collect()
}

/// Local IPv4 addresses: entries followed by "/32 host LOCAL" in the fib trie.
pub fn local_ipv4(fib_trie: &str) -> Vec<Ipv4Addr> {
   let mut out = Vec::new();
   let mut last: Option<Ipv4Addr> = None;
   for line in fib_trie.lines() {
      let t = line.trim_start();
      if let Some(ip) = t.strip_prefix("|-- ") {
         last = ip.trim().parse().ok();
      } else if t.starts_with("/32 host LOCAL")
         && let Some(ip) = last
         && !ip.is_loopback()
         && !out.contains(&ip)
      {
         out.push(ip);
      }
   }
   out
}

/// The interface whose most specific route contains `ip`.
fn iface_for(ip: Ipv4Addr, routes: &[Route]) -> Option<String> {
   let n = u32::from(ip);
   routes
      .iter()
      .filter(|r| r.mask != 0 && n & r.mask == r.dest & r.mask)
      .max_by_key(|r| r.mask.count_ones())
      .map(|r| r.iface.clone())
}

fn ipv6_by_iface() -> HashMap<String, Vec<String>> {
   let mut map: HashMap<String, Vec<String>> = HashMap::new();
   for l in std::fs::read_to_string("/proc/net/if_inet6")
      .unwrap_or_default()
      .lines()
   {
      let f: Vec<&str> = l.split_whitespace().collect();
      let (Some(hex), Some(scope), Some(name)) = (f.first(), f.get(3), f.get(5)) else {
         continue;
      };
      // Global scope only; link-local addresses are noise.
      if *scope != "00" || hex.len() != 32 {
         continue;
      }
      let Ok(n) = u128::from_str_radix(hex, 16) else {
         continue;
      };
      map.entry(name.to_string())
         .or_default()
         .push(Ipv6Addr::from(n).to_string());
   }
   map
}

fn wifi_signal() -> HashMap<String, f64> {
   // Inter-| sta-|   Quality        |   Discarded packets
   //  face | tus | link level noise |  nwid  crypt   frag ...
   //  wlan0: 0000   54.  -56.  -256 ...
   std::fs::read_to_string("/proc/net/wireless")
      .unwrap_or_default()
      .lines()
      .skip(2)
      .filter_map(|l| {
         let (name, rest) = l.split_once(':')?;
         let level: f64 = rest
            .split_whitespace()
            .nth(2)?
            .trim_end_matches('.')
            .parse()
            .ok()?;
         Some((name.trim().to_string(), level))
      })
      .collect()
}

fn counters() -> HashMap<String, (u64, u64)> {
   std::fs::read_to_string("/proc/net/dev")
      .unwrap_or_default()
      .lines()
      .skip(2)
      .filter_map(|l| {
         let (name, rest) = l.split_once(':')?;
         let f: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect();
         Some((name.trim().to_string(), (*f.first()?, *f.get(8)?)))
      })
      .collect()
}

/// Byte (or sector) counters per device, read and written.
type Counters = HashMap<String, (u64, u64)>;

#[derive(Default)]
pub struct Network {
   prev: Option<(Instant, Counters)>,
}

impl Probe for Network {
   fn baseline(&mut self) -> bool {
      if self.prev.is_some() {
         return false;
      }
      self.prev = Some((Instant::now(), counters()));
      true
   }

   fn probe(&mut self) -> Value {
      let routes = routes();
      let default_route = routes
         .iter()
         .filter(|r| r.dest == 0 && r.mask == 0)
         .min_by_key(|r| r.iface == "lo");
      let mut v4: HashMap<String, Vec<String>> = HashMap::new();
      for ip in local_ipv4(&std::fs::read_to_string("/proc/net/fib_trie").unwrap_or_default()) {
         if let Some(i) = iface_for(ip, &routes) {
            v4.entry(i).or_default().push(ip.to_string());
         }
      }
      let mut v6 = ipv6_by_iface();
      let signal = wifi_signal();
      let now = Instant::now();
      let counters = counters();
      let dt = self
         .prev
         .as_ref()
         .map(|(t, _)| now.duration_since(*t).as_secs_f64())
         .filter(|d| *d > 0.0);

      let mut names = dir_names("/sys/class/net");
      names.sort();
      let mut list = Vec::new();
      for name in names {
         let dir = Path::new("/sys/class/net").join(&name);
         let kind = if name == "lo" {
            "loopback"
         } else if dir.join("wireless").exists() || dir.join("phy80211").exists() {
            "wifi"
         } else if dir.join("device").exists() {
            "ethernet"
         } else {
            "virtual"
         };
         let state = read(dir.join("operstate")).unwrap_or_else(|| "unknown".into());
         let (rx, tx) = counters.get(&name).copied().unwrap_or((0, 0));
         let (rx_rate, tx_rate) = match (dt, &self.prev) {
            (Some(dt), Some((_, prev))) => match prev.get(&name) {
               Some(&(prx, ptx)) => (
                  (rx.saturating_sub(prx) as f64 / dt).round(),
                  (tx.saturating_sub(ptx) as f64 / dt).round(),
               ),
               None => (0.0, 0.0),
            },
            _ => (0.0, 0.0),
         };
         let mac = read(dir.join("address")).filter(|m| m != "00:00:00:00:00:00");
         list.push(Interface {
            up: state == "up"
               || (state == "unknown" && read(dir.join("carrier")).as_deref() == Some("1")),
            default: default_route.is_some_and(|r| r.iface == name),
            speed: read_num::<i64>(dir.join("speed"))
               .filter(|s| *s > 0)
               .map(|s| s as u32),
            mtu: read_num(dir.join("mtu")),
            signal: signal.get(&name).copied(),
            ipv4: v4.remove(&name).unwrap_or_default(),
            ipv6: v6.remove(&name).unwrap_or_default(),
            kind: kind.into(),
            name,
            state,
            mac,
            rx_bytes: rx,
            tx_bytes: tx,
            rx_rate,
            tx_rate,
         });
      }
      self.prev = Some((now, counters));
      let physical = list
         .iter()
         .filter(|i| i.kind == "ethernet" || i.kind == "wifi");
      let (rx_rate, tx_rate, rx_bytes, tx_bytes) = physical
         .fold((0.0, 0.0, 0, 0), |(a, b, c, d), i| {
            (a + i.rx_rate, b + i.tx_rate, c + i.rx_bytes, d + i.tx_bytes)
         });
      let primary = list.iter().find(|i| i.default).or_else(|| {
         list
            .iter()
            .find(|i| i.up && !i.ipv4.is_empty() && i.kind != "loopback")
      });
      to_value(&NetInfo {
         interface: primary.map(|i| i.name.clone()),
         ip: primary.and_then(|i| i.ipv4.first().cloned()),
         ipv6: primary.and_then(|i| i.ipv6.first().cloned()),
         gateway: default_route.map(|r| Ipv4Addr::from(r.gateway).to_string()),
         online: default_route.is_some(),
         rx_rate,
         tx_rate,
         rx_bytes,
         tx_bytes,
         list: list.into_iter().filter(|i| i.kind != "loopback").collect(),
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const TRIE: &str = "Main:\n  +-- 0.0.0.0/0 3 0 5\n     |-- 0.0.0.0\n        /0 universe UNICAST\n     +-- 192.168.1.0/24 2 0 2\n        |-- 192.168.1.0\n           /24 link UNICAST\n        |-- 192.168.1.5\n           /32 host LOCAL\n  |-- 127.0.0.1\n     /32 host LOCAL\nLocal:\n        |-- 192.168.1.5\n           /32 host LOCAL\n";

   #[test]
   fn addresses() {
      assert_eq!(local_ipv4(TRIE), vec![Ipv4Addr::new(192, 168, 1, 5)]);
      assert_eq!(
         hex_ip("0101A8C0"),
         Some(u32::from(Ipv4Addr::new(192, 168, 1, 1)))
      );
      let routes = vec![
         Route {
            iface: "wlan0".into(),
            dest: u32::from(Ipv4Addr::new(192, 168, 1, 0)),
            mask: 0xffff_ff00,
            gateway: 0,
         },
         Route {
            iface: "wide".into(),
            dest: u32::from(Ipv4Addr::new(192, 168, 0, 0)),
            mask: 0xffff_0000,
            gateway: 0,
         },
      ];
      assert_eq!(
         iface_for(Ipv4Addr::new(192, 168, 1, 5), &routes).as_deref(),
         Some("wlan0")
      );
      assert_eq!(iface_for(Ipv4Addr::new(10, 0, 0, 1), &routes), None);
   }

   #[test]
   fn probe_runs() {
      let mut n = Network::default();
      assert!(n.probe().is_table());
      assert!(n.probe()["list"].is_array());
   }
}
