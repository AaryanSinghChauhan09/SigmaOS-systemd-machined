#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-systemd-machined: machined machine-registration model.
//!
//! - Virtualization detection via `systemd-detect-virt` (and the
//!   `/sys/class/dmi/id/product_name` fallback heuristics for common
//!   hypervisors when the binary is absent).
//! - Machine registration records (name, OS, kernel release,
//!   architecture, virtualization) stored as INI-ish files under
//!   `/var/lib/machined` (or `SIGMAOS_MACHINED_DIR`).
//! - Machine listing combining registered machines, `/var/lib/machines`
//!   containers, and nspawn configs.
//! - os-release(5) parsing for container OS detection.
//!
//! Env: `SIGMAOS_DETECT_VERT`, `SIGMAOS_MACHINED_DIR`,
//! `SIGMAOS_MACHINES_DIR`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

fn detect_virt_bin() -> String {
    std::env::var("SIGMAOS_DETECT_VERT").unwrap_or_else(|_| "systemd-detect-virt".into())
}

fn machined_dir() -> PathBuf {
    std::env::var("SIGMAOS_MACHINED_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/var/lib/machined"))
}

fn machines_dir() -> PathBuf {
    std::env::var("SIGMAOS_MACHINES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/var/lib/machines"))
}

/// Detected virtualization (`none` on bare metal).
///
/// `systemd-detect-virt` prints `none` and exits 1 on bare metal, a
/// hypervisor name and exits 0 inside a VM — accept stdout either way.
pub fn detect_virt() -> Option<String> {
    let out = Command::new(detect_virt_bin()).output().ok()?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

/// Fallback DMI-based virtualization guess when systemd-detect-virt
/// is unavailable.
pub fn dmi_virt_hint() -> Option<String> {
    let product = std::fs::read_to_string("/sys/class/dmi/id/product_name").ok()?;
    let p = product.trim().to_lowercase();
    let hint = if p.contains("virtualbox") {
        "oracle"
    } else if p.contains("vmware") {
        "vmware"
    } else if p.contains("kvm") || p.contains("qemu") {
        "kvm"
    } else if p.contains("virtual machine") {
        "microsoft"
    } else if p.contains("parallels") {
        "parallels"
    } else if p.contains("xen") {
        "xen"
    } else if p.contains("bochs") {
        "bochs"
    } else {
        return None;
    };
    Some(hint.to_string())
}

/// Best-known virtualization: detect-virt, then DMI hint.
pub fn virtualization() -> Option<String> {
    detect_virt().or_else(dmi_virt_hint)
}

/// A registered machine (container or VM) record.
#[derive(Debug, Clone, Default)]
pub struct MachineRecord {
    /// Machine name (== filename stem).
    pub name: String,
    /// Whether it's a container (vs full VM).
    pub container: bool,
    /// OS pretty name (from os-release inside rootfs).
    pub os_pretty: Option<String>,
    /// OS id (e.g. debian, ubuntu).
    pub os_id: Option<String>,
    /// Kernel release string.
    pub kernel: Option<String>,
    /// Architecture.
    pub architecture: Option<String>,
    /// Rootfs path.
    pub rootfs: Option<PathBuf>,
    /// Registration file path (if registered).
    pub registered_at: Option<PathBuf>,
    /// Whether currently running (has live cgroup/processes).
    pub running: bool,
}

/// Parse an os-release file into key→value (shell-style, comments).
pub fn parse_os_release(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let s = line.trim();
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        let Some(eq) = s.find('=') else { continue };
        let k = s[..eq].trim().to_string();
        let mut v = s[eq + 1..].trim().to_string();
        // strip surrounding quotes
        if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
            v = v[1..v.len() - 1].to_string();
        }
        map.insert(k, v);
    }
    map
}

/// Read os-release from a rootfs path.
pub fn rootfs_os_release(rootfs: &Path) -> Option<BTreeMap<String, String>> {
    for p in [
        rootfs.join("etc/os-release"),
        rootfs.join("usr/lib/os-release"),
    ] {
        if let Ok(t) = std::fs::read_to_string(&p) {
            return Some(parse_os_release(&t));
        }
    }
    None
}

/// Parse a machined registration file (simple `key=value` lines).
pub fn parse_machine_record(name: &str, text: &str) -> MachineRecord {
    let mut m = MachineRecord {
        name: name.to_string(),
        ..Default::default()
    };
    for line in text.lines() {
        let s = line.trim();
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        let Some(eq) = s.find('=') else { continue };
        let k = s[..eq].trim();
        let v = s[eq + 1..].trim();
        match k {
            "Container" => m.container = matches!(v, "yes" | "true" | "1"),
            "OSPretty" => m.os_pretty = Some(v.to_string()),
            "OSId" => m.os_id = Some(v.to_string()),
            "Kernel" => m.kernel = Some(v.to_string()),
            "Architecture" => m.architecture = Some(v.to_string()),
            "Rootfs" => m.rootfs = Some(PathBuf::from(v)),
            "Running" => m.running = matches!(v, "yes" | "true" | "1"),
            _ => {}
        }
    }
    m
}

/// Serialize a record to registration-file format.
pub fn render_machine_record(m: &MachineRecord) -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "Container={}\n",
        if m.container { "yes" } else { "no" }
    ));
    if let Some(v) = &m.os_pretty {
        s.push_str(&format!("OSPretty={v}\n"));
    }
    if let Some(v) = &m.os_id {
        s.push_str(&format!("OSId={v}\n"));
    }
    if let Some(v) = &m.kernel {
        s.push_str(&format!("Kernel={v}\n"));
    }
    if let Some(v) = &m.architecture {
        s.push_str(&format!("Architecture={v}\n"));
    }
    if let Some(v) = &m.rootfs {
        s.push_str(&format!("Rootfs={}\n", v.display()));
    }
    s.push_str(&format!(
        "Running={}\n",
        if m.running { "yes" } else { "no" }
    ));
    s
}

/// List registered machines from machined dir.
pub fn list_registered() -> Vec<MachineRecord> {
    let mut out = Vec::new();
    let dir = machined_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "machine") || p.is_file() {
            if let Ok(text) = std::fs::read_to_string(&p) {
                let name = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("?")
                    .to_string();
                let mut m = parse_machine_record(&name, &text);
                m.registered_at = Some(p.clone());
                out.push(m);
            }
        }
    }
    out
}

/// Discover container machines under machines dir: dir entries +
/// matching .nspawn files + os-release detection.
pub fn list_containers() -> Vec<MachineRecord> {
    let mut out = Vec::new();
    let dir = machines_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        let mut m = MachineRecord {
            name: name.clone(),
            container: true,
            rootfs: Some(p.clone()),
            ..Default::default()
        };
        if let Some(osr) = rootfs_os_release(&p) {
            m.os_pretty = osr.get("PRETTY_NAME").cloned();
            m.os_id = osr.get("ID").cloned();
        }
        // .nspawn file presence.
        if PathBuf::from("/etc/systemd/nspawn")
            .join(format!("{name}.nspawn"))
            .exists()
            || PathBuf::from("/run/systemd/nspawn")
                .join(format!("{name}.nspawn"))
                .exists()
        {
            m.registered_at = Some(PathBuf::from(format!("/etc/systemd/nspawn/{name}.nspawn")));
        }
        out.push(m);
    }
    out
}

/// All known machines: registered + containers (dedup by name).
pub fn list_machines() -> Vec<MachineRecord> {
    let mut map: BTreeMap<String, MachineRecord> = BTreeMap::new();
    for m in list_containers() {
        map.insert(m.name.clone(), m);
    }
    for m in list_registered() {
        map.entry(m.name.clone()).or_insert_with(|| {
            let mut r = m.clone();
            r.container = true; // machined entries here are containers/VMs
            r
        });
    }
    map.into_values().collect()
}

/// Host machine record (this system).
pub fn host_machine() -> MachineRecord {
    let osr = parse_os_release(&std::fs::read_to_string("/etc/os-release").unwrap_or_default());
    MachineRecord {
        name: "host".into(),
        container: false,
        os_pretty: osr.get("PRETTY_NAME").cloned(),
        os_id: osr.get("ID").cloned(),
        kernel: Some(
            String::from_utf8_lossy(
                &std::fs::read("/proc/sys/kernel/osrelease").unwrap_or_default(),
            )
            .trim()
            .to_string(),
        ),
        architecture: Some(
            String::from_utf8_lossy(&std::fs::read("/proc/sys/kernel/ostype").unwrap_or_default())
                .trim()
                .to_string(),
        ),
        rootfs: Some(PathBuf::from("/")),
        running: true,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_release_parse() {
        let text = "PRETTY_NAME=\"Ubuntu 24.04\"\nID=ubuntu\n# comment\nNAME=Ubuntu\n";
        let m = parse_os_release(text);
        assert_eq!(m.get("PRETTY_NAME").unwrap(), "Ubuntu 24.04");
        assert_eq!(m.get("ID").unwrap(), "ubuntu");
    }

    #[test]
    fn record_roundtrip() {
        let m = MachineRecord {
            name: "test".into(),
            container: true,
            os_pretty: Some("Debian".into()),
            os_id: Some("debian".into()),
            kernel: Some("6.1".into()),
            architecture: Some("x86-64".into()),
            rootfs: Some(PathBuf::from("/var/lib/machines/test")),
            running: false,
            registered_at: None,
        };
        let text = render_machine_record(&m);
        let back = parse_machine_record("test", &text);
        assert_eq!(back.os_pretty.as_deref(), Some("Debian"));
        assert!(back.container);
        assert_eq!(back.kernel.as_deref(), Some("6.1"));
    }

    #[test]
    fn detect_virt_runs() {
        let v = virtualization();
        eprintln!("virtualization: {v:?}");
        // none or a hypervisor name — either is valid.
        assert!(v.is_none() || !v.as_deref().unwrap().is_empty());
    }

    #[test]
    fn list_machines_live() {
        let machines = list_machines();
        eprintln!("{} machines", machines.len());
        for m in machines.iter().take(10) {
            eprintln!(
                "  {} container={} os={:?}",
                m.name, m.container, m.os_pretty
            );
        }
        let host = host_machine();
        eprintln!(
            "host: {} kernel={:?}",
            host.os_pretty.unwrap_or_default(),
            host.kernel
        );
    }
}
