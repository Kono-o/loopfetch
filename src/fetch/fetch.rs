use katatui::mlua;
use katatui::mlua::prelude::{LuaResult, LuaTable};
use katatui::mlua::ObjectLike;
use katatui::*;
use libmacchina::traits::PackageManager;
use libmacchina::{
   traits::{
      GeneralReadout as _, NetworkReadout as _, PackageReadout as _, ProductReadout as _,
      ShellFormat, ShellKind,
   }, GeneralReadout, NetworkReadout, PackageReadout,
   ProductReadout,
};
use mpris::PlayerFinder;
use nvml_wrapper::{
   enum_wrappers::device::{Clock, TemperatureSensor},
   Nvml,
};
use std::path::Path;
use std::time::Duration;
use sysinfo::{DiskKind, Disks, ProcessesToUpdate, System};

const NOTFOUND: &str = "not-found";

#[derive(Debug, Default)]
pub struct Disk {
   pub mnt: String,  //media/bob/DRIVE
   pub name: String, //SANDISK USB
   pub mem: Mem,     //spaces
   pub kind: String, //hdd, ssd, unknown
   pub fmt: String,  //ext4, ntfs, fat32
   pub is_usb: bool,
}

#[derive(Debug, Default)]
pub struct CPU {
   pub name: String,    //AMD Ryzen 5 1600
   pub cores: u32,      //12 cores
   pub real_cores: u32, //6 cores
   pub freq: u64,       //1.44 GHz
   pub usage: u32,      //32%
   pub temp: f32,       //70°C
   pub ram: Mem,        //ram
}

use CPU as GPU;

#[derive(Debug, Default)]
pub struct Mem {
   pub avail: u64,
   pub total: u64,
}

impl Mem {
   fn from(avail: u64, total: u64) -> Self {
      Self { avail, total }
   }
}

#[derive(Debug)]
pub struct Media {
   pub name: String,    //spotify
   pub song: String,    //vicarious
   pub artist: String,  //Tool
   pub album: String,   //10000 days
   pub art_url: String, //link to album art
   pub elapsed: Duration,
   pub length: Duration,
   pub paused: bool,
}

pub struct INFO {
   pub gen_read: GeneralReadout,
   pub prod_read: ProductReadout,
   pub net_read: NetworkReadout,
   pub pkg_read: PackageReadout,
   pub sys: System,
   pub sys_disks: Disks,
   pub players: Option<PlayerFinder>,

   //fetch vars
   pub user: String,             //bob
   pub host: String,             //bobs_pc
   pub os: (String, String),     //Linux Mint 21.3
   pub arch: String,             //x86_64
   pub device: String,           //A320M-S2H
   pub bios: (String, String),   //bios type (UEFI, etc), F23 (5.13)
   pub kern: String,             //5.1.4-generic
   pub uptime: u64,              //23034034 secs
   pub procs: u32,               //no. of processes
   pub pkgs: Vec<(String, u32)>, //(dpkg), 29 (flatpak)
   pub pkgs_total: u32,          //no. of packages
   pub shell: (String, String),  //fish 3.43
   //pub text_e: (String, String), //nvim 0.1.0
   pub resolution: String,
   //boot_m: String            //grub
   //pub init: String,         //systemd
   //pub log_m: String,          //lightdm
   pub win_m: String, //awesome
   //pub win_p: String,          //X11 etc
   pub desk_e: String,         //cinnamon
   pub term: (String, String), //kitty 3.14.1
   //pub font: (String, u32),    //font name, size
   pub cpu: CPU,
   pub swap: Mem,
   pub gpu: GPU,
   pub disks: Vec<Disk>,
   pub media: Vec<Media>,
}

pub trait VecMedia {
   fn active(&self) -> Option<usize>;
}

impl VecMedia for Vec<Media> {
   fn active(&self) -> Option<usize> {
      if self.is_empty() {
         return None;
      }
      let precedence = ["spotify", "vlc", "mpv", "rhythmbox", "firefox", "chrome"];
      let mut best_idx = 0;
      let mut best_priority = precedence.len();

      for (i, media) in self.iter().enumerate() {
         let player_name = &media.name;
         for (p_idx, &pref) in precedence.iter().enumerate() {
            if player_name.contains(pref) && p_idx < best_priority {
               best_idx = i;
               best_priority = p_idx;
               break;
            }
         }
      }
      Some(best_idx)
   }
}

impl INFO {
   pub fn fetch() -> Self {
      let gen_read = GeneralReadout::new();
      let prod_read = ProductReadout::new();
      let net_read = NetworkReadout::new();
      let pkg_read = PackageReadout::new();
      let mut sys = System::new_all();
      let mut sys_disks = Disks::new_with_refreshed_list();
      let players = match PlayerFinder::new() {
         Ok(pf) => Some(pf),
         _ => None,
      };
      let v = "0.0.0".to_string();
      let (user, host) = get_user_host(&gen_read);
      let os = get_os();
      let arch = get_arch();
      let device = get_device(&prod_read);
      let bios = (get_bios(), v.clone());
      let kern = get_kern();
      let uptime = get_uptime(&gen_read);
      let procs = get_procs(&mut sys);
      let (pkgs, pkgs_total) = get_pkgs(&pkg_read);
      let shell = (get_shell(&gen_read), v.clone());
      let resolution = get_resolution(&gen_read);
      let win_m = get_wm(&gen_read);
      let desk_e = get_de(&gen_read);
      let term = (get_term(&gen_read), v.clone());
      let cpu = get_cpu(&gen_read, &mut sys);
      let swap = get_swap(&sys);
      let gpu = get_gpu();
      let disks = get_disks(&mut sys_disks);
      let media = get_media(players.as_ref());

      Self {
         gen_read,
         prod_read,
         net_read,
         pkg_read,
         sys,
         sys_disks,
         players,
         //vars
         user,
         host,
         os,
         arch,
         device,
         bios,
         kern,
         uptime,
         procs,
         pkgs,
         pkgs_total,
         shell,
         resolution,
         win_m,
         desk_e,
         term,
         cpu,
         swap,
         gpu,
         disks,
         media,
      }
   }

   pub fn refresh(&mut self) {
      self.uptime = get_uptime(&self.gen_read);
      self.cpu = get_cpu(&self.gen_read, &mut self.sys);
      self.swap = get_swap(&self.sys);
      self.gpu = get_gpu();
      self.disks = get_disks(&mut self.sys_disks);
      self.media = get_media(self.players.as_ref());
   }

   pub fn to_lua(&self, lua: &mlua::Lua) -> LuaResult<LuaTable> {
      let table = lua.create_table()?;
      table.set("user", &*self.user)?;
      table.set("host", &*self.host)?;

      let os = lua.create_table()?;
      os.set("name", &*self.os.0)?;
      os.set("version", &*self.os.1)?;
      table.set("os", os)?;

      table.set("arch", &*self.arch)?;
      table.set("device", &*self.device)?;

      let bios = lua.create_table()?;
      bios.set("name", &*self.bios.0)?;
      bios.set("version", &*self.bios.1)?;
      table.set("bios", bios)?;

      table.set("kern", &*self.kern)?;
      table.set("uptime", self.uptime)?;
      table.set("procs", self.procs)?;

      let pkgs = lua.create_table()?;
      for (i, pac) in self.pkgs.iter().enumerate() {
         let pkg = lua.create_table()?;
         pkg.set("name", &*pac.0)?;
         pkg.set("count", pac.1)?;
         pkgs.set(i + 1, pkg)?;
      }
      pkgs.set("total", self.pkgs_total)?;
      table.set("pkgs", pkgs)?;

      let shell = lua.create_table()?;
      shell.set("name", &*self.shell.0)?;
      shell.set("version", &*self.shell.1)?;
      table.set("shell", shell)?;

      table.set("resolution", &*self.resolution)?;

      table.set("win_m", &*self.win_m)?;
      table.set("desk_e", &*self.desk_e)?;

      let term = lua.create_table()?;
      term.set("name", &*self.term.0)?;
      term.set("version", &*self.term.1)?;
      table.set("term", term)?;

      let cpu = lua.create_table()?;
      cpu.set("name", &*self.cpu.name)?;
      cpu.set("cores", self.cpu.cores)?;
      cpu.set("real_cores", self.cpu.real_cores)?;
      cpu.set("freq", self.cpu.freq)?;
      cpu.set("usage", self.cpu.usage)?;
      cpu.set("temp", self.cpu.temp)?;
      table.set("cpu", cpu)?;

      let ram = lua.create_table()?;
      ram.set("avail", self.cpu.ram.avail)?;
      ram.set("total", self.cpu.ram.total)?;
      table.set("ram", ram)?;

      let swap = lua.create_table()?;
      swap.set("avail", self.swap.avail)?;
      swap.set("total", self.swap.total)?;
      table.set("swap", swap)?;

      let gpu = lua.create_table()?;
      gpu.set("name", &*self.gpu.name)?;
      gpu.set("cores", self.gpu.cores)?;
      gpu.set("freq", self.gpu.freq)?;
      gpu.set("usage", self.gpu.usage)?;
      gpu.set("temp", self.gpu.temp)?;
      table.set("gpu", gpu)?;

      let vram = lua.create_table()?;
      vram.set("avail", self.gpu.ram.avail)?;
      vram.set("total", self.gpu.ram.total)?;
      table.set("vram", vram)?;

      let disks = lua.create_table()?;
      for (i, d) in self.disks.iter().enumerate() {
         let disk = lua.create_table()?;
         disk.set("mount", &*d.mnt)?;
         disk.set("name", &*d.name)?;
         disk.set("avail", d.mem.avail)?;
         disk.set("total", d.mem.total)?;
         disk.set("format", &*d.fmt)?;
         disk.set("removable", d.is_usb)?;
         disk.set("kind", &*d.kind)?;
         disks.set(i + 1, disk)?;
      }
      table.set("disks", disks)?;

      let media_list = lua.create_table()?;
      for (i, m) in self.media.iter().enumerate() {
         let media = lua.create_table()?;
         media.set("player", &*m.name)?;
         media.set("song", &*m.song)?;
         media.set("artist", &*m.artist)?;
         media.set("album", &*m.album)?;
         media.set("art", &*m.art_url)?;
         media.set("elapsed", m.elapsed.as_secs())?;
         media.set("length", m.length.as_secs())?;
         media.set("paused", m.paused)?;
         media_list.set(i + 1, media)?;
      }
      table.set("media", media_list)?;
      Ok(table)
   }
}

fn get_user_host(gen_read: &GeneralReadout) -> (String, String) {
   //pub user: String, //bob
   //pub host: String, //bobs_pc
   let user = gen_read.username().unwrap_or("user".into());
   let host = gen_read.hostname().unwrap_or("device".into());
   (user, host)
}

fn get_os() -> (String, String) {
   //pub os: (String, String),   //Linux Mint, 21.3
   let os_n = System::name().unwrap_or(NOTFOUND.into());
   let os_v = System::os_version().unwrap_or(NOTFOUND.into());
   (os_n, os_v)
}

fn get_arch() -> String {
   //pub arch: String,   //x86_64
   System::cpu_arch()
}

fn get_device(prod_read: &ProductReadout) -> String {
   //pub device: String,   //machine
   prod_read.product().unwrap_or(NOTFOUND.into())
}

fn get_bios() -> String {
   //pub bios: (String, String),   //bios type (UEFI, etc), F23 (5.13)
   let bios = if Path::new("/sys/firmware/efi").exists() {
      "UEFI"
   } else {
      "BIOS"
   }
   .to_string();
   bios
}

fn get_kern() -> String {
   //pub kern: String, //5.1.4-generic
   System::kernel_version().unwrap_or(NOTFOUND.into())
}

fn get_uptime(gen_read: &GeneralReadout) -> u64 {
   //pub uptime: u64,              //23034034 secs
   gen_read.uptime().unwrap_or(0) as u64
}

fn get_pkgs(pkg_read: &PackageReadout) -> (Vec<(String, u32)>, u32) {
   //pub pkgs: Vec<(String, u32)>, //300 (dpkg), 29 (flatpak)
   //pub pkgs_total: u32,          //no. of packages
   let pacman = pkg_read.count_pkgs();
   let mut total = 0;
   let mut pkgs = Vec::new();
   for (pac, n) in pacman {
      let n = n as u32;
      let man = match pac {
         PackageManager::Homebrew => "brew",
         PackageManager::MacPorts => "port",
         PackageManager::Pacman => "pacman",
         PackageManager::Portage => "emerge",
         PackageManager::Dpkg => "dpkg",
         PackageManager::Opkg => "opkg",
         PackageManager::Xbps => "xbps-install",
         PackageManager::Pkgsrc => "pkgin",
         PackageManager::Apk => "apk",
         PackageManager::Eopkg => "eopkg",
         PackageManager::Rpm => "rpm",
         PackageManager::Cargo => "cargo",
         PackageManager::Flatpak => "flatpak",
         PackageManager::Snap => "snap",
         PackageManager::Android => "pm",
         PackageManager::Pkg => "pkg",
         PackageManager::Scoop => "scoop",
         PackageManager::Nix => "nix",
         PackageManager::Winget => "winget",
         PackageManager::Chocolatey => "choco",
      };
      pkgs.push((man.to_string(), n));
      total += n;
   }
   (pkgs, total)
}

fn get_shell(gen_read: &GeneralReadout) -> String {
   //pub shell: (String, String), //fish 3.3.1
   gen_read
      .shell(ShellFormat::Relative, ShellKind::Default)
      .unwrap_or(NOTFOUND.into())
}

fn get_term(gen_read: &GeneralReadout) -> String {
   //pub term: (String, String), //kitty 0.21.2
   gen_read.terminal().unwrap_or(NOTFOUND.into())
}

fn get_wm(gen_read: &GeneralReadout) -> String {
   //pub win_m: String,  //awesome
   gen_read.window_manager().unwrap_or(NOTFOUND.into())
}

fn get_de(gen_read: &GeneralReadout) -> String {
   //pub desk_e: String, //cinnamon
   gen_read.desktop_environment().unwrap_or(NOTFOUND.into())
}

fn get_resolution(gen_read: &GeneralReadout) -> String {
   //pub resolution: String, 1920x1080
   gen_read.resolution().unwrap_or(NOTFOUND.into())
}

fn get_cpu(gen_read: &GeneralReadout, sys: &mut System) -> CPU {
   sys.refresh_cpu_all();
   let cpu = &sys.cpus()[0];
   let name = cpu.brand().to_string();
   let freq = cpu.frequency();
   let cores = gen_read.cpu_cores().unwrap_or(0) as u32;
   let real_cores = gen_read.cpu_physical_cores().unwrap_or(0) as u32;
   let usage = gen_read.cpu_usage().unwrap_or(0) as u32;
   let ram = Mem::from(sys.used_memory(), sys.total_memory());
   CPU {
      name,
      cores,
      real_cores,
      freq,
      usage,
      temp: 0.0,
      ram,
   }
}

fn get_procs(sys: &mut System) -> u32 {
   sys.refresh_processes(ProcessesToUpdate::All, true);
   sys.processes().len() as u32
}
fn get_swap(sys: &System) -> Mem {
   Mem::from(sys.free_swap(), sys.total_swap())
}

fn get_gpu() -> GPU {
   let nvml = Nvml::init().unwrap();
   let gpu = nvml.device_by_index(0).unwrap();
   let name = gpu.name().unwrap_or(NOTFOUND.into());
   let freq = gpu.clock_info(Clock::Graphics).unwrap_or(0) as u64;
   let cores = gpu.num_cores().unwrap_or(0);
   let usage = match gpu.utilization_rates() {
      Ok(u) => u.gpu,
      Err(_) => 0,
   };
   let temp = gpu.temperature(TemperatureSensor::Gpu).unwrap_or(0) as f32;
   let vram = gpu.memory_info().unwrap();
   let ram = Mem::from(vram.used, vram.total);
   GPU {
      name,
      cores,
      real_cores: 0,
      freq,
      usage,
      temp,
      ram,
   }
}

fn get_disks(sys_disks: &mut Disks) -> Vec<Disk> {
   sys_disks.refresh(true);
   let mut disks = Vec::new();
   for disk in sys_disks {
      let mut mnt_p = disk.mount_point();
      let mnt = format!("{}", mnt_p.display());
      let skips = [
         "/run", "/boot", "/dev", "/proc", "/sys", "/tmp", "/var", "/snap",
      ];
      let mut plz_skip = false;
      for skip in skips {
         if mnt.starts_with(skip) {
            plz_skip = true;
         }
      }
      if plz_skip {
         continue;
      }
      let kind = match disk.kind() {
         DiskKind::HDD => "HDD",
         DiskKind::SSD => "SSD",
         DiskKind::Unknown(_) => NOTFOUND,
      }
      .to_string();
      let name = if mnt_p == Path::new("/") {
         "root".to_string()
      } else {
         format!(
            "{}",
            mnt_p.file_name().unwrap_or(NOTFOUND.as_ref()).display()
         )
      };
      disks.push(Disk {
         mnt,
         name,
         mem: Mem::from(disk.available_space(), disk.total_space()),
         fmt: disk.file_system().to_string_lossy().to_string(),
         is_usb: disk.is_removable(),
         kind,
      });
   }
   disks
}

fn get_media(pf: Option<&PlayerFinder>) -> Vec<Media> {
   let players = pf
      .as_ref()
      .and_then(|pf| pf.find_all().ok())
      .unwrap_or_default();

   players
      .into_iter()
      .filter_map(|player| {
         let m = player.get_metadata().ok()?;
         let name = player.identity().to_lowercase();
         let song = m.title().unwrap_or(NOTFOUND).to_string();
         let artist = m
            .artists()
            .filter(|a| !a.is_empty())
            .map(|a| a.join(", "))
            .unwrap_or_else(|| NOTFOUND.into());

         let album = m.album_name().unwrap_or(NOTFOUND).to_string();
         let art_url = m.art_url().unwrap_or(NOTFOUND).to_string();
         let length = m.length().unwrap_or(Duration::from_micros(0));
         let elapsed = player.get_position().unwrap_or(Duration::from_micros(0));
         let paused = player
            .get_playback_status()
            .map(|s| s == mpris::PlaybackStatus::Paused)
            .unwrap_or(true);

         Some(Media {
            name,
            song,
            artist,
            album,
            art_url,
            elapsed,
            length,
            paused,
         })
      })
      .collect()
}

//fetch vars
//pub procs: u32,               //no. of processes
//pub text_e: (String, String), //nvim 0.1.0
//boot_m: String                //grub
//pub init: String,             //systemd
//pub log_m: String,            //lightdm
//pub win_p: String,            //X11 etc
//pub font: (String, u32),      //font name, size
