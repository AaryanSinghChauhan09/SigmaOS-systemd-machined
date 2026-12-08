#![forbid(unsafe_code)]
//! SigmaOS-systemd-machined — machined/machinectl-style CLI.
//!
//! Commands:
//!   list                 all known machines (containers + registered)
//!   virt                  virtualization of this host
//!   host                  host machine record
//!   show <name>           machine details
//!   register <name> [--container]  write registration file
//!   os-release <path>     parse os-release at path
//!
//! Env: SIGMAOS_DETECT_VERT, SIGMAOS_MACHINED_DIR, SIGMAOS_MACHINES_DIR.

use std::path::Path;
use std::process::ExitCode;

use systemd_machined::{
    host_machine, list_machines, render_machine_record, rootfs_os_release, virtualization,
    MachineRecord,
};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-systemd-machined: {msg}");
    ExitCode::from(1)
}

fn usage() -> ExitCode {
    eprintln!("usage: sigmaos-systemd-machined <list|virt|host|show|register|os-release> ...");
    ExitCode::from(2)
}

fn print_machine(m: &MachineRecord) {
    println!("name: {}", m.name);
    println!("container: {}", m.container);
    println!("os: {}", m.os_pretty.as_deref().unwrap_or("(unknown)"));
    if let Some(id) = &m.os_id {
        println!("os-id: {id}");
    }
    if let Some(k) = &m.kernel {
        println!("kernel: {k}");
    }
    if let Some(a) = &m.architecture {
        println!("architecture: {a}");
    }
    if let Some(r) = &m.rootfs {
        println!("rootfs: {}", r.display());
    }
    if let Some(r) = &m.registered_at {
        println!("registered: {}", r.display());
    }
    println!("running: {}", m.running);
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        return usage();
    };
    match cmd.as_str() {
        "list" => {
            let machines = list_machines();
            if machines.is_empty() {
                println!("no machines registered");
            }
            for m in &machines {
                println!(
                    "{:<20} {:<10} {:<30} {}",
                    m.name,
                    if m.container { "container" } else { "vm" },
                    m.os_pretty.as_deref().unwrap_or("-"),
                    m.rootfs
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                );
            }
            ExitCode::SUCCESS
        }
        "virt" => match virtualization() {
            Some(v) => {
                println!("{v}");
                ExitCode::SUCCESS
            }
            None => fail("virtualization unknown"),
        },
        "host" => {
            print_machine(&host_machine());
            ExitCode::SUCCESS
        }
        "show" => {
            let Some(name) = args.get(1) else {
                return usage();
            };
            if name == "host" {
                print_machine(&host_machine());
                return ExitCode::SUCCESS;
            }
            match list_machines().into_iter().find(|m| &m.name == name) {
                Some(m) => {
                    print_machine(&m);
                    ExitCode::SUCCESS
                }
                None => fail(format!("machine not found: {name}")),
            }
        }
        "register" => {
            let Some(name) = args.get(1) else {
                return usage();
            };
            if name.contains('/') || name.contains("..") {
                return fail("invalid machine name");
            }
            let container = args.iter().any(|a| a == "--container");
            let m = MachineRecord {
                name: name.clone(),
                container,
                ..Default::default()
            };
            let dir = std::env::var("SIGMAOS_MACHINED_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|_| std::path::PathBuf::from("/var/lib/machined"));
            if let Err(e) = std::fs::create_dir_all(&dir) {
                return fail(format!("cannot create {}: {e}", dir.display()));
            }
            let path = dir.join(format!("{name}.machine"));
            match std::fs::write(&path, render_machine_record(&m)) {
                Ok(()) => {
                    println!("registered {} -> {}", name, path.display());
                    ExitCode::SUCCESS
                }
                Err(e) => fail(format!("cannot write {}: {e}", path.display())),
            }
        }
        "os-release" => {
            let Some(p) = args.get(1).map(Path::new) else {
                return usage();
            };
            let root = if p.is_dir() {
                p.to_path_buf()
            } else {
                p.parent().map(Path::to_path_buf).unwrap_or_default()
            };
            match rootfs_os_release(&root) {
                Some(m) => {
                    for (k, v) in m {
                        println!("{k}={v}");
                    }
                    ExitCode::SUCCESS
                }
                None => fail(format!("no os-release under {}", root.display())),
            }
        }
        _ => usage(),
    }
}
