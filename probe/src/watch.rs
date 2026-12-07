//! Finding the watch, opening it (real or virtual), timing every step, and turning library
//! errors into messages a person can act on.

use anyhow::{anyhow, bail, Context, Result};
use mtp_rs::mtp::{MtpDevice, ObjectHandle, ObjectInfo, Storage};
use mtp_rs::ptp::{PtpDevice, PtpSession};
use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig};
use mtp_rs::Error;
use nusb::MaybeFuture;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const GARMIN_VID: u16 = 0x091e;

/// Options every command shares.
#[derive(Debug, Clone)]
pub struct Opts {
    /// Bulk-transfer timeout handed to mtp-rs. A send's answer deadline is this plus 1 s per 4 MiB.
    pub timeout: Duration,
    /// Use the filesystem-backed virtual watch in this folder instead of USB.
    pub virtual_dir: Option<PathBuf>,
    /// Turn off mtp-rs's GetObjectPropList listing path.
    pub use_prop_list: bool,
}

/// Where the probe keeps its output (git-ignored).
pub fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("out")
}

pub fn default_virtual_dir() -> PathBuf {
    out_dir().join("virtual-watch")
}

// ---------------------------------------------------------------------------------------------
// Timing
// ---------------------------------------------------------------------------------------------

pub fn secs(d: Duration) -> String {
    format!("{:.3} s", d.as_secs_f64())
}

/// Run one step, print how long it took, and stop it after `limit` (a hung watch must not hang
/// the probe forever). Errors come back with the advice from [`explain`].
pub async fn step<T, E, F>(label: &str, limit: Duration, fut: F) -> Result<T>
where
    F: Future<Output = std::result::Result<T, E>>,
    E: Into<Error>,
{
    let start = Instant::now();
    match tokio::time::timeout(limit, fut).await {
        Ok(Ok(v)) => {
            println!("  [{:>10}] ok    {label}", secs(start.elapsed()));
            Ok(v)
        }
        Ok(Err(e)) => {
            let e: Error = e.into();
            println!("  [{:>10}] FAIL  {label}: {e}", secs(start.elapsed()));
            Err(anyhow!("{label} failed: {e}\n{}", explain(&e)))
        }
        Err(_) => {
            println!(
                "  [{:>10}] HUNG  {label}: no answer within {}",
                secs(start.elapsed()),
                secs(limit)
            );
            Err(anyhow!(
                "{label}: the watch gave no answer within {}.\n{}",
                secs(limit),
                explain(&Error::Timeout)
            ))
        }
    }
}

/// Like [`step`] for work that is not a library call.
pub fn timed<T>(label: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let start = Instant::now();
    let r = f();
    let tag = if r.is_ok() { "ok   " } else { "FAIL " };
    println!("  [{:>10}] {tag} {label}", secs(start.elapsed()));
    r
}

// ---------------------------------------------------------------------------------------------
// Messages
// ---------------------------------------------------------------------------------------------

pub const NO_WATCH_HELP: &str = "\
No Garmin watch with an MTP interface was found (USB vendor 091e). Check two things:
  1. The cable carries data. Many charging cables do not; use the Garmin cable or another
     cable you know carries data, and plug straight into the computer, not a hub.
  2. On the watch, USB Mode is set to MTP (Settings > System > USB Mode, the exact menu path
     varies by model). In 'Garmin' mode the watch may ask on plug-in; answer it on the watch.
Also unlock the watch if it has a passcode, then run `gmm-probe identify` again.";

pub const HELD_HELP: &str = "\
The watch is held by another program. Only one program can use it at a time.
On Linux desktops the file service (gvfs, used by GNOME Files) usually grabs MTP devices on
plug-in; on KDE it is kiod6 (Dolphin). To release it:
  - close the file manager window that shows the watch;
  - GNOME/gvfs: `gio mount -l` shows the watch's mtp:// mount; run `gio mount -u <that mtp:// uri>`.
    If it comes back on its own, stop the automounter for this login with
    `pkill -f gvfs-mtp-volume-monitor; pkill -f gvfsd-mtp` (it returns at next login);
  - KDE: `kquitapp6 kiod6`;
  - then unplug and replug the watch and run the command again.
`gmm-probe identify` shows which process holds the USB device, when it can tell.
On macOS: quit Garmin Express and Android File Transfer; ptpcamerad may also hold it.";

pub const PERMISSION_HELP: &str = "\
No permission to open the watch's USB device. A udev rule is needed (one time, as root):
  echo 'SUBSYSTEM==\"usb\", ATTR{idVendor}==\"091e\", TAG+=\"uaccess\"' \\
    | sudo tee /etc/udev/rules.d/70-garmin-watch.rules
  sudo udevadm control --reload-rules && sudo udevadm trigger
Then unplug and replug the watch. (`uaccess` gives the logged-in desktop user access; it does
not make the device world-writable.)";

pub const TIMEOUT_HELP: &str = "\
The watch did not answer in time. Look at the watch: unlock it, answer any prompt on its
screen (for example a maps or USB-mode question), and keep the computer awake. If it stays
stuck, unplug and replug it. A send can legitimately take 30 s or more after the last byte;
raise --timeout-secs if you sent a large file.";

/// Advice for a library error.
pub fn explain(e: &Error) -> &'static str {
    match e {
        Error::NoDevice => NO_WATCH_HELP,
        Error::ExclusiveAccess | Error::Busy => HELD_HELP,
        Error::PermissionDenied => PERMISSION_HELP,
        Error::Timeout | Error::NoAnswerAfterData | Error::DeviceReset => TIMEOUT_HELP,
        Error::Disconnected => {
            "The watch disconnected. Check the cable, replug, and run the command again."
        }
        _ => "Unexpected error. Note the exact message and the step it happened in.",
    }
}

/// Never print a serial number: show only that one exists and how long it is.
pub fn mask(serial: &str) -> String {
    if serial.trim().is_empty() {
        "(empty)".to_string()
    } else {
        format!("<masked, {} chars>", serial.chars().count())
    }
}

// ---------------------------------------------------------------------------------------------
// Locating the watch over USB (by vendor id and interface string, never by product id)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Located {
    pub vid: u16,
    pub pid: u16,
    pub location_id: u64,
    pub match_reason: &'static str,
    pub speed: Option<String>,
}

pub fn is_mtp_interface_string(s: Option<&str>) -> bool {
    s.is_some_and(|s| s.trim().eq_ignore_ascii_case("MTP"))
}

/// Find the one Garmin device with an "MTP" interface and the location mtp-rs knows it by.
pub fn locate() -> Result<Located> {
    let all: Vec<nusb::DeviceInfo> = nusb::list_devices()
        .wait()
        .context("could not list USB devices")?
        .filter(|d| d.vendor_id() == GARMIN_VID)
        .collect();
    if all.is_empty() {
        bail!("{NO_WATCH_HELP}");
    }
    let mtp: Vec<&nusb::DeviceInfo> = all
        .iter()
        .filter(|d| {
            d.interfaces()
                .any(|i| is_mtp_interface_string(i.interface_string()))
        })
        .collect();
    if mtp.is_empty() {
        let pids: Vec<String> = all
            .iter()
            .map(|d| format!("091e:{:04x}", d.product_id()))
            .collect();
        bail!(
            "Found a Garmin USB device ({}) but none with an interface named \"MTP\".\n\
             The watch is probably in 'Garmin' USB mode. Set USB Mode = MTP on the watch, replug,\n\
             and run `gmm-probe identify` to see what it reports.",
            pids.join(", ")
        );
    }
    if mtp.len() > 1 {
        bail!(
            "Found {} Garmin MTP devices. Plug in only the watch to probe.",
            mtp.len()
        );
    }
    let pid = mtp[0].product_id();
    // Hand mtp-rs the PID we just found by interface, so it lists the device even if its own
    // interface-string check does not see it. This is not a PID whitelist: the PID comes from
    // the device that matched vendor + interface string.
    let listed = MtpDevice::list_devices_with_known(&[(GARMIN_VID, pid)])
        .map_err(|e| anyhow!("mtp-rs could not list devices: {e}\n{}", explain(&e)))?;
    let hit = listed
        .into_iter()
        .find(|d| d.vendor_id == GARMIN_VID && d.product_id == pid)
        .ok_or_else(|| anyhow!("mtp-rs does not list the Garmin device 091e:{pid:04x}"))?;
    Ok(Located {
        vid: GARMIN_VID,
        pid,
        location_id: hit.location_id,
        match_reason: hit.match_reason.as_str(),
        speed: hit.speed.map(|s| format!("{s:?}")),
    })
}

// ---------------------------------------------------------------------------------------------
// The virtual watch
// ---------------------------------------------------------------------------------------------

pub const VIRTUAL_SERIAL: &str = "VIRTUAL-SERIAL-0123456789";

/// Create the virtual watch's folders on first use: `GARMIN/GarminDevice.xml` (synthetic),
/// `Music/`, `Podcasts/`, `Audiobooks/`.
pub fn seed_virtual(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir.join("GARMIN"))?;
    for d in ["Music", "Podcasts", "Audiobooks"] {
        std::fs::create_dir_all(dir.join(d))?;
    }
    let id = dir.join("GARMIN").join(crate::identity::IDENTITY_FILE);
    if !id.exists() {
        std::fs::write(id, crate::identity::FAKE_IDENTITY_XML)?;
    }
    Ok(())
}

pub fn virtual_config(dir: &Path) -> VirtualDeviceConfig {
    VirtualDeviceConfig {
        manufacturer: "Garmin".into(),
        model: "Virtual watch (gmm-probe)".into(),
        serial: VIRTUAL_SERIAL.into(),
        storages: vec![VirtualStorageConfig {
            description: "Internal Storage".into(),
            capacity: 4 * 1024 * 1024 * 1024,
            backing_dir: dir.to_path_buf(),
            read_only: false,
        }],
        watch_backing_dirs: true,
        // Garmin reports only the microsoft.com extension and no Android edit operations.
        android: false,
        supports_edit_objects: false,
        // Garmin answers a send only after storing the file; simulate a short delay.
        send_object_answer_delay: Duration::from_secs(2),
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------------------------
// Opening
// ---------------------------------------------------------------------------------------------

/// Open the high-level device (what the real watch port will use).
pub async fn open_mtp(opts: &Opts) -> Result<MtpDevice> {
    let builder = MtpDevice::builder()
        .timeout(opts.timeout)
        .use_object_prop_list(opts.use_prop_list);
    if let Some(dir) = &opts.virtual_dir {
        seed_virtual(dir)?;
        println!("  virtual watch backed by {}", dir.display());
        return step(
            "open virtual watch",
            opts.timeout,
            builder.open_virtual(virtual_config(dir)),
        )
        .await;
    }
    let loc = timed("find watch by vendor 091e + \"MTP\" interface", locate)?;
    println!(
        "  found 091e:{:04x}, mtp-rs match: {}, speed: {}",
        loc.pid,
        loc.match_reason,
        loc.speed.as_deref().unwrap_or("unknown")
    );
    step(
        "open watch (USB claim + OpenSession + GetDeviceInfo)",
        opts.timeout + Duration::from_secs(10),
        builder
            .known_devices(&[(loc.vid, loc.pid)])
            .open_by_location(loc.location_id),
    )
    .await
}

/// Open a raw PTP session, for object properties and the full DeviceInfo. Sets Garmin's
/// split-header mode the way `MtpDeviceBuilder` does (the raw PTP layer does not do it).
pub async fn open_ptp(opts: &Opts) -> Result<(PtpSession, mtp_rs::ptp::DeviceInfo)> {
    let session = if let Some(dir) = &opts.virtual_dir {
        seed_virtual(dir)?;
        println!("  virtual watch backed by {}", dir.display());
        let transport: Arc<dyn mtp_rs::transport::Transport> = Arc::new(
            mtp_rs::transport::virtual_device::VirtualTransport::new(virtual_config(dir)),
        );
        step(
            "open virtual PTP session",
            opts.timeout,
            PtpSession::open(transport, 1),
        )
        .await?
    } else {
        let loc = timed("find watch by vendor 091e + \"MTP\" interface", locate)?;
        println!(
            "  found 091e:{:04x}, mtp-rs match: {}, speed: {}",
            loc.pid,
            loc.match_reason,
            loc.speed.as_deref().unwrap_or("unknown")
        );
        let dev = step(
            "open watch (USB claim)",
            opts.timeout + Duration::from_secs(10),
            PtpDevice::builder()
                .timeout(opts.timeout)
                .known_devices(&[(loc.vid, loc.pid)])
                .open_by_location(loc.location_id),
        )
        .await?;
        step("OpenSession", opts.timeout, dev.open_session()).await?
    };
    let info = step("GetDeviceInfo", opts.timeout, session.get_device_info()).await?;
    if info.manufacturer == "Garmin" && opts.virtual_dir.is_none() {
        session.set_split_header_data(true);
    }
    Ok((session, info))
}

// ---------------------------------------------------------------------------------------------
// Storage helpers
// ---------------------------------------------------------------------------------------------

pub async fn first_storage(dev: &MtpDevice, opts: &Opts) -> Result<Storage> {
    let mut storages = step(
        "GetStorageIDs + GetStorageInfo",
        opts.timeout,
        dev.storages(),
    )
    .await?;
    if storages.is_empty() {
        bail!("the watch reports no storage (is it still busy starting up?)");
    }
    if storages.len() > 1 {
        println!("  note: {} storages; using the first", storages.len());
    }
    Ok(storages.remove(0))
}

/// Resolve a folder path like `Music` or `GARMIN/Apps` case-insensitively. Never creates.
pub async fn resolve_folder(storage: &Storage, path: &str, opts: &Opts) -> Result<ObjectInfo> {
    let mut parent: Option<ObjectHandle> = None;
    let mut found: Option<ObjectInfo> = None;
    for part in path.split('/').filter(|p| !p.is_empty()) {
        let list = step(
            &format!("list {}", shown(&found)),
            opts.timeout * 4,
            storage.list_objects(parent),
        )
        .await?;
        let hit = list
            .into_iter()
            .find(|o| o.is_folder() && o.filename.eq_ignore_ascii_case(part))
            .ok_or_else(|| anyhow!("folder {part:?} of {path:?} not found on the watch (the probe never creates folders)"))?;
        parent = Some(hit.handle);
        found = Some(hit);
    }
    found.ok_or_else(|| anyhow!("empty folder path"))
}

fn shown(o: &Option<ObjectInfo>) -> String {
    match o {
        None => "root".into(),
        Some(o) => format!("{}/", o.filename),
    }
}

pub fn fmt_date(d: &Option<mtp_rs::DateTime>) -> String {
    match d {
        None => "-".into(),
        Some(d) => {
            let off = match d.offset {
                Some(o) => format!("{o:?}"),
                None => String::new(),
            };
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}{off}",
                d.year, d.month, d.day, d.hour, d.minute, d.second
            )
        }
    }
}

pub fn human_bytes(n: u64) -> String {
    const U: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.2} {} ({n} B)", U[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serials_are_masked() {
        let m = mask("3412345678");
        assert!(!m.contains("3412345678"));
        assert_eq!(m, "<masked, 10 chars>");
    }

    #[test]
    fn each_error_kind_gets_its_advice() {
        assert!(explain(&Error::NoDevice).contains("cable"));
        assert!(explain(&Error::NoDevice).contains("USB Mode"));
        assert!(explain(&Error::ExclusiveAccess).contains("gvfs"));
        assert!(explain(&Error::PermissionDenied).contains("udev rule"));
        assert!(explain(&Error::Timeout).contains("prompt"));
    }

    #[test]
    fn interface_string_match() {
        assert!(is_mtp_interface_string(Some("MTP")));
        assert!(is_mtp_interface_string(Some(" mtp ")));
        assert!(!is_mtp_interface_string(Some("MTP2")));
        assert!(!is_mtp_interface_string(None));
    }
}
