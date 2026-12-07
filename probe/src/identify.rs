//! `identify`: the USB identity of every vendor-091e device, its interface strings, whether
//! mtp-rs recognises it, and whether another program holds it. Check 1 and 12.

use crate::watch::{
    is_mtp_interface_string, mask, GARMIN_VID, HELD_HELP, NO_WATCH_HELP, PERMISSION_HELP,
};
use anyhow::{bail, Result};
use mtp_rs::mtp::MtpDevice;
use nusb::MaybeFuture;
use std::time::Instant;

pub fn run() -> Result<()> {
    let start = Instant::now();
    let all: Vec<nusb::DeviceInfo> = nusb::list_devices().wait()?.collect();
    let garmin: Vec<&nusb::DeviceInfo> =
        all.iter().filter(|d| d.vendor_id() == GARMIN_VID).collect();
    println!(
        "  [{:>10}] ok    list USB devices ({} total, {} with vendor 091e)",
        crate::watch::secs(start.elapsed()),
        all.len(),
        garmin.len()
    );
    if garmin.is_empty() {
        bail!("{NO_WATCH_HELP}");
    }

    let seen_by_mtp_rs = MtpDevice::list_devices().unwrap_or_default();

    for d in &garmin {
        println!();
        println!("device 091e:{:04x}", d.product_id());
        println!(
            "  manufacturer:  {}",
            d.manufacturer_string().unwrap_or("-")
        );
        println!("  product:       {}", d.product_string().unwrap_or("-"));
        println!("  serial:        {}", mask(d.serial_number().unwrap_or("")));
        println!(
            "  device class:  {:02x}/{:02x}/{:02x}",
            d.class(),
            d.subclass(),
            d.protocol()
        );
        println!(
            "  usb version:   {:04x}, device version {:04x}",
            d.usb_version(),
            d.device_version()
        );
        println!("  speed:         {:?}", d.speed());
        #[cfg(target_os = "linux")]
        println!(
            "  bus/address:   {:03}/{:03}",
            d.busnum(),
            d.device_address()
        );
        let mut mtp_iface = None;
        for i in d.interfaces() {
            let is_mtp = is_mtp_interface_string(i.interface_string());
            if is_mtp && mtp_iface.is_none() {
                mtp_iface = Some(i.interface_number());
            }
            println!(
                "  interface {}:   class {:02x}/{:02x}/{:02x}, string {:?}{}",
                i.interface_number(),
                i.class(),
                i.subclass(),
                i.protocol(),
                i.interface_string().unwrap_or("(none)"),
                if is_mtp { "   <- MTP" } else { "" }
            );
        }
        match seen_by_mtp_rs
            .iter()
            .find(|m| m.vendor_id == GARMIN_VID && m.product_id == d.product_id())
        {
            Some(m) => println!(
                "  mtp-rs lists it on its own: yes, match reason {}",
                m.match_reason.as_str()
            ),
            None => println!(
                "  mtp-rs lists it on its own: NO (the probe passes the PID as a known device)"
            ),
        }
        let Some(iface) = mtp_iface else {
            println!("  no interface named \"MTP\": the watch is probably in 'Garmin' USB mode. Set USB Mode = MTP.");
            continue;
        };
        held_check(d, iface);
    }
    Ok(())
}

fn held_check(d: &nusb::DeviceInfo, iface: u8) {
    let t = Instant::now();
    match d.open().wait() {
        Err(e) if e.kind() == nusb::ErrorKind::PermissionDenied => {
            println!("  open USB device: NO PERMISSION ({e})");
            println!("{PERMISSION_HELP}");
        }
        Err(e) => println!("  open USB device: failed: {e} (kind {:?})", e.kind()),
        Ok(dev) => match dev.claim_interface(iface).wait() {
            Ok(_claimed) => println!(
                "  held by another program: no (interface {iface} claimed and released in {})",
                crate::watch::secs(t.elapsed())
            ),
            Err(e) if e.kind() == nusb::ErrorKind::Busy => {
                println!("  held by another program: YES ({e})");
                print_holders(d);
                println!("{HELD_HELP}");
            }
            Err(e) => println!(
                "  claim interface {iface}: failed: {e} (kind {:?})",
                e.kind()
            ),
        },
    }
    #[cfg(target_os = "linux")]
    print_known_grabbers();
}

#[cfg(target_os = "linux")]
fn print_holders(d: &nusb::DeviceInfo) {
    let node = format!("/dev/bus/usb/{:03}/{:03}", d.busnum(), d.device_address());
    let mut found = false;
    if let Ok(procs) = std::fs::read_dir("/proc") {
        for p in procs.flatten() {
            let pid = p.file_name().to_string_lossy().to_string();
            if !pid.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let Ok(fds) = std::fs::read_dir(p.path().join("fd")) else {
                continue;
            };
            for fd in fds.flatten() {
                if std::fs::read_link(fd.path()).is_ok_and(|l| l.to_string_lossy() == node) {
                    let comm = std::fs::read_to_string(p.path().join("comm")).unwrap_or_default();
                    println!("  holder: pid {pid} ({})", comm.trim());
                    found = true;
                    break;
                }
            }
        }
    }
    if !found {
        println!("  holder: not visible to this user (try `sudo fuser -v {node}`)");
    }
}

#[cfg(not(target_os = "linux"))]
fn print_holders(_d: &nusb::DeviceInfo) {}

#[cfg(target_os = "linux")]
fn print_known_grabbers() {
    const NAMES: [&str; 5] = [
        "gvfsd-mtp",
        "gvfs-mtp-volume",
        "kiod6",
        "kiod5",
        "gvfs-gphoto2-vo",
    ];
    let mut hits = Vec::new();
    if let Ok(procs) = std::fs::read_dir("/proc") {
        for p in procs.flatten() {
            if let Ok(comm) = std::fs::read_to_string(p.path().join("comm")) {
                let c = comm.trim();
                if NAMES.iter().any(|n| c.starts_with(n)) {
                    hits.push(format!("{} (pid {})", c, p.file_name().to_string_lossy()));
                }
            }
        }
    }
    if hits.is_empty() {
        println!("  known MTP grabbers running: none (gvfsd-mtp, gvfs-mtp-volume-monitor, kiod6)");
    } else {
        println!("  known MTP grabbers running: {}", hits.join(", "));
    }
}
