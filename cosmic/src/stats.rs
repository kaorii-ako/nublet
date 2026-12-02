//! The Stats tab's readings from /proc and /sys. Port of `stats.js`; read once a second only
//! while the tab is open.

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::parse::{parse_cpu, parse_mem, parse_net, Cpu};

const CPU_SENSORS: [&str; 3] = ["k10temp", "zenpower", "coretemp"];

fn is_pci_address(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 12
        && b[4] == b':'
        && b[7] == b':'
        && b[10] == b'.'
        && s.chars().enumerate().all(|(i, c)| [4, 7, 10].contains(&i) || c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn read(path: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn list(path: impl AsRef<Path>) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(path)
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sensors {
    pub cpu: Option<PathBuf>,
    pub nvme: Option<PathBuf>,
    pub gpu: Option<PathBuf>,
    pub gpu_device: Option<PathBuf>,
    pub pinned: String,
}

fn find_gpu(pinned: &str) -> Option<PathBuf> {
    let pinned = pinned.trim().to_lowercase();
    if is_pci_address(&pinned) {
        return Some(PathBuf::from(format!("/sys/bus/pci/devices/{pinned}")));
    }
    let mut best = None;
    let mut best_vram: i128 = -1;
    for card in list("/sys/class/drm") {
        if !card.strip_prefix("card").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        let Ok(target) = std::fs::read_link(format!("/sys/class/drm/{card}/device")) else { continue };
        let address = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !is_pci_address(&address) {
            continue;
        }
        let device = PathBuf::from(format!("/sys/bus/pci/devices/{address}"));
        let vram = read(device.join("mem_info_vram_total")).and_then(|v| v.trim().parse::<i128>().ok()).unwrap_or(0);
        if vram > best_vram {
            best = Some(device);
            best_vram = vram;
        }
    }
    best
}

impl Sensors {
    pub fn find(pinned: &str) -> Self {
        let mut sensors = Sensors { gpu_device: find_gpu(pinned), pinned: pinned.to_string(), ..Default::default() };
        for dir in list("/sys/class/hwmon") {
            let base = PathBuf::from(format!("/sys/class/hwmon/{dir}"));
            let name = read(base.join("name")).unwrap_or_default().trim().to_string();
            if CPU_SENSORS.contains(&name.as_str()) && sensors.cpu.is_none() {
                sensors.cpu = Some(base.join("temp1_input"));
            } else if name == "nvme" && sensors.nvme.is_none() {
                sensors.nvme = Some(base.join("temp1_input"));
            }
        }
        if let Some(device) = &sensors.gpu_device {
            if let Some(hwmon) = list(device.join("hwmon")).first() {
                sensors.gpu = Some(device.join("hwmon").join(hwmon).join("temp1_input"));
            }
        }
        sensors
    }
}

#[derive(Clone, Debug)]
pub struct Sample {
    pub cpu: Cpu,
    pub net: (u64, u64),
    pub at: Instant,
    pub gpu_busy: Option<u32>,
    pub cpu_temp: Option<i64>,
    pub gpu_temp: Option<i64>,
    pub nvme_temp: Option<i64>,
    pub mem_used: u64,
    pub mem_total: u64,
}

fn temp(path: &Option<PathBuf>) -> Option<i64> {
    let millis: f64 = read(path.as_ref()?)?.trim().parse().ok()?;
    Some((millis / 1000.0).round() as i64)
}

pub fn poll(sensors: &Sensors) -> Sample {
    let mem = parse_mem(&read("/proc/meminfo").unwrap_or_default());
    Sample {
        cpu: parse_cpu(&read("/proc/stat").unwrap_or_default()),
        net: parse_net(&read("/proc/net/dev").unwrap_or_default()),
        at: Instant::now(),
        gpu_busy: sensors
            .gpu_device
            .as_ref()
            .and_then(|d| read(d.join("gpu_busy_percent")))
            .and_then(|v| v.trim().parse().ok()),
        cpu_temp: temp(&sensors.cpu),
        gpu_temp: temp(&sensors.gpu),
        nvme_temp: temp(&sensors.nvme),
        mem_used: mem.used,
        mem_total: mem.total,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pci() {
        assert!(super::is_pci_address("0000:03:00.0"));
        assert!(!super::is_pci_address("0000:03:00"));
        assert!(!super::is_pci_address("0000:0G:00.0"));
    }
}
