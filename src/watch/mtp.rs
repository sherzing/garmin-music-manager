//! The real watch, over MTP (on mtp-rs).
//!
//! The watch is found by its USB vendor (Garmin, `091e`) and an interface
//! that says it speaks MTP, never by a list of models (spec W7). A Garmin
//! device on USB with no MTP interface (Garmin USB mode, or a watch that has
//! not switched to MTP yet) is a watch not offering its music storage. A
//! wake resets such a device's USB connection (nusb), which can make the
//! watch come back offering MTP; it never resets anything else. The watch
//! is found in the system's own USB listing, which opens nothing, and only
//! that one device is opened and handed to mtp-rs.
//!
//! mtp-rs is async and the port is not: each session owns a small runtime of
//! its own and blocks on it. So the port must not be called from inside an
//! async runtime; the app calls it from the keeper's thread.
//!
//! Nothing below the watch's `GARMIN` folder is ever listed or read: it holds
//! the identity file with the serial number and unlock codes. The serial
//! number the watch reports is never kept either.

use std::future::Future;
use std::io::{Read, Write};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mtp_rs::{
    ByteRange, DEFAULT_CANCEL_TIMEOUT, MtpDevice, MtpDeviceBuilder, NewObjectInfo, ObjectFormat,
    ObjectHandle, ObjectInfo, Storage, UploadPacing, UtcOffset,
};
use tokio::runtime::Runtime;

use super::{
    Handle, Limits, Object, ObjectTags, OnUsbNow, Refusal, Session, Space, Stop, Watch, WatchError,
    check_name,
};

/// Garmin's USB vendor id.
const GARMIN: u16 = 0x091e;

/// How much of a file goes to the watch, or comes from it, between two looks
/// at the stop. About 60 ms at the watch's speed.
const CHUNK: usize = 1024 * 1024;

/// How long a delete the watch refuses is tried again, and how often: the
/// watch is busy for a moment after a session that deleted a folder.
const BUSY: Duration = Duration::from_secs(2);
const BUSY_RETRY: Duration = Duration::from_millis(100);

/// The longest wait for the watch to close the session when a session ends.
const CLOSE_LIMIT: Duration = Duration::from_secs(2);

/// What opens the device, given a builder the adapter has set up.
pub type OpenFuture = Pin<Box<dyn Future<Output = Result<MtpDevice, mtp_rs::Error>> + Send>>;

/// How the watch is opened.
enum Opener {
    /// Some other way than from USB, such as mtp-rs's virtual device.
    Given(Box<dyn Fn(MtpDeviceBuilder) -> OpenFuture + Send + Sync>),
    /// The one device from the USB listing that is the watch.
    Listed(Box<dyn Fn(MtpDeviceBuilder, UsbDevice) -> OpenFuture + Send + Sync>),
}

/// What lists the USB devices as the system knows them, without opening any.
type UsbListing = Box<dyn Fn() -> Vec<UsbDevice> + Send + Sync>;

/// The Garmin watch plugged in over USB in MTP mode.
pub struct MtpWatch {
    opener: Opener,
    /// A session of this watch is alive. The OS refuses a second claim of the
    /// USB interface anyway; this says so before trying.
    held: Arc<AtomicBool>,
    /// For the watch on USB: what lists the USB devices without opening
    /// any. Each open looks at it first, so a watch that does not offer MTP
    /// is never opened; a wake resets such a device. `None` for a watch
    /// opened some other way.
    usb: Option<UsbListing>,
}

impl MtpWatch {
    /// The watch on USB.
    pub fn new() -> MtpWatch {
        MtpWatch::on_usb_listed_by(listed_usb_devices, open_listed)
    }

    /// The watch on USB, with the USB devices listed by `list`. Once the
    /// listing shows a Garmin device that offers MTP, `open` is given that
    /// one device, and no other is ever opened.
    pub(crate) fn on_usb_listed_by(
        list: impl Fn() -> Vec<UsbDevice> + Send + Sync + 'static,
        open: impl Fn(MtpDeviceBuilder, UsbDevice) -> OpenFuture + Send + Sync + 'static,
    ) -> MtpWatch {
        MtpWatch {
            opener: Opener::Listed(Box::new(open)),
            held: Arc::new(AtomicBool::new(false)),
            usb: Some(Box::new(list)),
        }
    }

    /// A watch that `open` opens instead of the one on USB, such as mtp-rs's
    /// folder-backed virtual device in tests. Everything else is as for the
    /// watch on USB.
    pub fn opening_with(
        open: impl Fn(MtpDeviceBuilder) -> OpenFuture + Send + Sync + 'static,
    ) -> MtpWatch {
        MtpWatch {
            opener: Opener::Given(Box::new(open)),
            held: Arc::new(AtomicBool::new(false)),
            usb: None,
        }
    }
}

impl Default for MtpWatch {
    fn default() -> Self {
        MtpWatch::new()
    }
}

/// Opens `device`, found in the system's USB listing, and hands it to
/// mtp-rs. Only that device is opened: mtp-rs's own listing, which opens
/// every device it cannot tell from its listing, is never used.
fn open_listed(builder: MtpDeviceBuilder, device: UsbDevice) -> OpenFuture {
    Box::pin(async move {
        use nusb::MaybeFuture;
        let info = nusb::list_devices()
            .wait()
            .map_err(from_nusb)?
            .find(|info| Some(info.id()) == device.id)
            .ok_or(mtp_rs::Error::NoDevice)?;
        let usb = info.open().wait().map_err(from_nusb)?;
        builder.open_nusb_device(usb).await
    })
}

/// A USB error as mtp-rs gives it when it opens a device itself.
fn from_nusb(error: nusb::Error) -> mtp_rs::Error {
    use nusb::ErrorKind as K;
    match error.kind() {
        K::Busy => mtp_rs::Error::ExclusiveAccess,
        K::PermissionDenied => mtp_rs::Error::PermissionDenied,
        K::Disconnected | K::NotFound => mtp_rs::Error::Disconnected,
        K::Unsupported => mtp_rs::Error::Unsupported,
        _ => mtp_rs::Error::Io {
            message: error.to_string(),
        },
    }
}

/// The device to open as the watch: the first Garmin device that offers
/// MTP. Says so when there is more than one.
fn the_watch(devices: &[UsbDevice]) -> Option<UsbDevice> {
    let mut offering = devices
        .iter()
        .filter(|d| d.vendor == GARMIN && d.offers_mtp);
    let first = offering.next()?;
    let others = offering.count();
    if others > 0 {
        crate::log::stderr_line(&format!(
            "gmm: {} Garmin devices show MTP on USB; opening the first ({})",
            others + 1,
            describe(first)
        ));
    }
    Some(first.clone())
}

/// A USB device as the system lists it, without opening it. Its serial
/// number is never kept.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UsbDevice {
    vendor: u16,
    product_id: u16,
    /// The product string (the model name), when the listing has it.
    product: Option<String>,
    /// Each interface's class and its name, when it has one.
    interfaces: Vec<(u8, Option<String>)>,
    /// It shows an MTP interface in the listing ([`offers_mtp`]).
    offers_mtp: bool,
    /// Which device it is in the system's listing, to open it by; `None`
    /// in tests.
    id: Option<nusb::DeviceId>,
}

/// What the listing shows of the watch: the Garmin device that offers MTP,
/// else the first Garmin device, described for the log.
fn on_usb_now(devices: &[UsbDevice]) -> OnUsbNow {
    let garmin = || devices.iter().filter(|d| d.vendor == GARMIN);
    match garmin().find(|d| d.offers_mtp).or_else(|| garmin().next()) {
        None => OnUsbNow::Gone,
        Some(device) => OnUsbNow::Garmin {
            product_id: device.product_id,
            offers_mtp: device.offers_mtp,
            description: describe(device),
        },
    }
}

/// A device for the log, such as `091e:50a1 "tactix 8"; interfaces: ff
/// "MTP", 02`: its vendor and product id, its product string (`?` when it
/// has none), and each interface's class with its name, when it has one.
fn describe(device: &UsbDevice) -> String {
    let interfaces: Vec<String> = device
        .interfaces
        .iter()
        .map(|(class, name)| match name {
            Some(name) => format!("{class:02x} \"{name}\""),
            None => format!("{class:02x}"),
        })
        .collect();
    format!(
        "{:04x}:{:04x} \"{}\"; interfaces: {}",
        device.vendor,
        device.product_id,
        device.product.as_deref().unwrap_or("?"),
        interfaces.join(", ")
    )
}

/// What is on USB, as far as the watch goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OnUsb {
    /// A Garmin device that offers MTP.
    Watch,
    /// Garmin devices, none of which offers MTP: the watch is plugged in but
    /// not offering its music storage.
    NotOffering,
    /// No Garmin device at all.
    NoWatch,
}

fn on_usb(devices: &[UsbDevice]) -> OnUsb {
    let garmin = devices.iter().filter(|d| d.vendor == GARMIN);
    if garmin.clone().any(|d| d.offers_mtp) {
        OnUsb::Watch
    } else if garmin.count() > 0 {
        OnUsb::NotOffering
    } else {
        OnUsb::NoWatch
    }
}

/// A USB class, subclass and protocol.
type Class = (u8, u8, u8);

/// Whether a device shows an MTP interface in its listing, judged as mtp-rs
/// judges it before opening anything (its `StandardClass` and
/// `InterfaceString` reasons; never a device that only looks like MTP once
/// opened): the MTP class on the device, or, on a composite or
/// vendor-specific device, an interface of the MTP class or named "MTP".
fn offers_mtp(device: Class, interfaces: &[(Class, Option<&str>)]) -> bool {
    let mtp_class = |(class, subclass, protocol): Class| {
        matches!(class, 6 | 0xff) && subclass == 1 && protocol == 1
    };
    if mtp_class(device) {
        return true;
    }
    matches!(device.0, 0 | 0xff)
        && interfaces.iter().any(|&(class, name)| {
            mtp_class(class) || name.is_some_and(|n| n.trim().eq_ignore_ascii_case("MTP"))
        })
}

/// Whether a wake may reset `device`: only a Garmin device that offers no
/// MTP. Never the watch while it offers its storage, never another vendor's.
fn may_wake(device: &UsbDevice) -> bool {
    device.vendor == GARMIN && !device.offers_mtp
}

/// The USB devices as the system lists them, without opening any; none when
/// they cannot be listed.
fn usb_devices() -> Vec<(UsbDevice, nusb::DeviceInfo)> {
    use nusb::MaybeFuture;
    let Ok(devices) = nusb::list_devices().wait() else {
        return Vec::new();
    };
    devices
        .map(|info| {
            let interfaces: Vec<(Class, Option<&str>)> = info
                .interfaces()
                .map(|i| {
                    (
                        (i.class(), i.subclass(), i.protocol()),
                        i.interface_string(),
                    )
                })
                .collect();
            let device = UsbDevice {
                vendor: info.vendor_id(),
                product_id: info.product_id(),
                product: info.product_string().map(str::to_string),
                interfaces: interfaces
                    .iter()
                    .map(|&((class, _, _), name)| (class, name.map(str::to_string)))
                    .collect(),
                offers_mtp: offers_mtp(
                    (info.class(), info.subclass(), info.protocol()),
                    &interfaces,
                ),
                id: Some(info.id()),
            };
            (device, info)
        })
        .collect()
}

/// The USB devices as the system lists them, without opening any.
fn listed_usb_devices() -> Vec<UsbDevice> {
    usb_devices().into_iter().map(|(d, _)| d).collect()
}

/// Resets the USB connection of every device [`may_wake`] allows. The
/// device leaves USB and comes back, which can take the watch some seconds.
/// Fails when no device could be reset, with a reason that names no device.
fn wake_on_usb() -> Result<(), String> {
    use nusb::MaybeFuture;
    let mut failed = None;
    let mut reset = false;
    for (device, info) in usb_devices() {
        if !may_wake(&device) {
            continue;
        }
        let done = info
            .open()
            .wait()
            .map_err(|e| format!("its USB connection could not be opened ({})", kind(&e)))
            .and_then(|d| {
                d.reset()
                    .wait()
                    .map_err(|e| format!("its USB connection could not be reset ({})", kind(&e)))
            });
        match done {
            Ok(()) => {
                crate::log::stderr_line("gmm: asked the watch to start again (USB reset)");
                reset = true;
            }
            Err(why) => {
                crate::log::stderr_line(&format!(
                    "gmm: could not ask the watch to start again: {why}"
                ));
                failed.get_or_insert(why);
            }
        }
    }
    match (reset, failed) {
        (true, _) => Ok(()),
        (false, Some(why)) => Err(why),
        (false, None) => {
            Err("no Garmin device that is not offering its music storage is on USB".into())
        }
    }
}

/// What went wrong with a USB device, in a few words and without the
/// system's own text, which can name the device.
fn kind(error: &nusb::Error) -> &'static str {
    use nusb::ErrorKind as K;
    match error.kind() {
        K::Disconnected => "it was unplugged",
        K::Busy => "another program holds it",
        K::PermissionDenied => "this user may not open it",
        K::NotFound => "it is gone",
        K::Unsupported => "not supported on this computer",
        _ => "a USB error",
    }
}

impl Watch for MtpWatch {
    fn open(&self, limits: Limits) -> Result<Box<dyn Session>, WatchError> {
        let hold = Hold::take(&self.held)?;
        // The system's own listing first, which opens nothing: a watch that
        // has not switched to MTP yet is never opened, since being opened
        // keeps it from switching. Only one that offers MTP goes on to mtp-rs.
        let mut listed = None;
        if let Some(list) = &self.usb {
            let devices = list();
            match on_usb(&devices) {
                OnUsb::NoWatch => return Err(WatchError::NoWatch),
                OnUsb::NotOffering => return Err(WatchError::NotOffering),
                OnUsb::Watch => listed = the_watch(&devices),
            }
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(refused)?;
        let builder = MtpDevice::builder()
            .timeout(limits.no_progress)
            .upload_pacing(UploadPacing::HeldOpen);
        let opening_device = match (&self.opener, listed) {
            (Opener::Given(open), _) => open(builder),
            (Opener::Listed(open), Some(device)) => open(builder, device),
            (Opener::Listed(_), None) => return Err(WatchError::NoWatch),
        };
        let device = wait(&runtime, limits.no_progress * 2, opening_device)
            .map_err(opening)
            .map_err(|error| self.why_no_watch(error))?;
        let storage = wait(&runtime, limits.no_progress, device.storages())
            .map_err(opening)?
            .into_iter()
            .next()
            .ok_or_else(|| refused("the watch shows no storage"))?;
        let garmin = wait(&runtime, limits.no_progress, storage.list_objects(None))
            .map_err(opening)?
            .into_iter()
            .find(|o| o.is_folder() && o.filename.eq_ignore_ascii_case("GARMIN"))
            .map(|o| o.handle);
        Ok(Box::new(MtpSession {
            name: device.device_info().model.trim().to_string(),
            storage,
            device: Some(device),
            garmin,
            limits,
            runtime,
            _hold: hold,
        }))
    }

    fn on_usb_now(&self) -> Option<OnUsbNow> {
        self.usb.as_ref().map(|list| on_usb_now(&list()))
    }

    /// Resets the Garmin devices on USB that offer no MTP. Not while this
    /// program holds the watch, and never another device.
    fn wake(&self) -> Result<(), String> {
        if self.usb.is_none() {
            return Ok(());
        }
        if self.held.load(Ordering::SeqCst) {
            return Err("the app holds the watch".into());
        }
        wake_on_usb()
    }
}

impl MtpWatch {
    /// With no watch offering MTP, whether a Garmin device is there anyway.
    fn why_no_watch(&self, error: WatchError) -> WatchError {
        match &self.usb {
            Some(list) if error == WatchError::NoWatch && on_usb(&list()) == OnUsb::NotOffering => {
                WatchError::NotOffering
            }
            _ => error,
        }
    }
}

/// This program's hold on the watch; letting go of it lets the next open in.
struct Hold(Arc<AtomicBool>);

impl Hold {
    fn take(held: &Arc<AtomicBool>) -> Result<Hold, WatchError> {
        if held.swap(true, Ordering::SeqCst) {
            Err(WatchError::HeldElsewhere)
        } else {
            Ok(Hold(held.clone()))
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// The watch, held. Fields drop in order: the device and the storage (which
/// let go of the USB interface), then the runtime, then the hold.
struct MtpSession {
    name: String,
    storage: Storage,
    device: Option<MtpDevice>,
    /// The `GARMIN` folder at the top, which is never looked into.
    garmin: Option<ObjectHandle>,
    limits: Limits,
    runtime: Runtime,
    _hold: Hold,
}

impl Drop for MtpSession {
    /// Ends the MTP session, so the watch is free for the next open.
    fn drop(&mut self) {
        if let Some(device) = self.device.take() {
            let limit = self.limits.no_progress.min(CLOSE_LIMIT);
            let _ = wait(&self.runtime, limit, device.close());
        }
    }
}

/// Runs `call` to its end, or until `limit` passes (`None`).
fn within<T>(runtime: &Runtime, limit: Duration, call: impl Future<Output = T>) -> Option<T> {
    runtime
        .block_on(async { tokio::time::timeout(limit, call).await })
        .ok()
}

/// Runs an mtp-rs call to its end, or until `limit` passes.
fn wait<T>(
    runtime: &Runtime,
    limit: Duration,
    call: impl Future<Output = Result<T, mtp_rs::Error>>,
) -> Result<T, WatchError> {
    within(runtime, limit, call)
        .ok_or(WatchError::NotAnswering)?
        .map_err(from_mtp)
}

/// What an mtp-rs error means for the port.
fn from_mtp(error: mtp_rs::Error) -> WatchError {
    use mtp_rs::Error as E;
    match error {
        E::NoDevice | E::Disconnected => WatchError::Unplugged,
        E::ExclusiveAccess => WatchError::HeldElsewhere,
        E::Timeout | E::NoAnswerAfterData | E::DeviceReset | E::Busy => WatchError::NotAnswering,
        E::StorageFull => WatchError::Refused(Refusal::Full),
        E::NotFound | E::StaleHandle => WatchError::Refused(Refusal::NotFound),
        E::AlreadyExists => WatchError::Refused(Refusal::AlreadyThere),
        E::NameTooLong { .. } => WatchError::Refused(Refusal::BadName),
        E::Cancelled => WatchError::Stopped,
        E::PermissionDenied => WatchError::Refused(Refusal::Other(
            "this user may not open the watch's USB device".into(),
        )),
        other => WatchError::Refused(Refusal::Other(other.to_string())),
    }
}

/// What an mtp-rs error during a read means for the port. As
/// [`from_mtp`], except that a watch answering "busy" refused this read: it
/// answered, so the session goes on. The real watch is busy for about two
/// seconds after it was sent a list, rewriting it, and a read then can break
/// off (probe, slice 02); a break-off that comes as an error answer or as
/// data cut short is a refusal already.
fn from_mtp_reading(error: mtp_rs::Error) -> WatchError {
    match error {
        mtp_rs::Error::Busy => refused("the watch was busy and broke off the read"),
        other => from_mtp(other),
    }
}

/// While opening, a watch that is gone is no watch.
fn opening(error: WatchError) -> WatchError {
    match error {
        WatchError::Unplugged => WatchError::NoWatch,
        other => other,
    }
}

fn stopped(stop: &Stop) -> Result<(), WatchError> {
    if stop.is_stopped() {
        Err(WatchError::Stopped)
    } else {
        Ok(())
    }
}

/// The folder as mtp-rs names it: `None` for the top.
fn folder(handle: Handle) -> Option<ObjectHandle> {
    (handle != Handle::TOP).then_some(ObjectHandle(u64::from(handle.0)))
}

/// An object as the port gives it. Tags stay empty: mtp-rs's listing does
/// not carry them, and asking per file would cost a round trip each.
fn object(info: ObjectInfo) -> Option<Object> {
    let is_folder = info.is_folder();
    Some(Object {
        handle: Handle(u32::try_from(info.handle.0).ok()?),
        is_folder,
        size: if is_folder { 0 } else { info.size },
        modified: info
            .modified
            .and_then(|d| d.to_unix_seconds_with_fallback(UtcOffset::UTC)),
        tags: ObjectTags::default(),
        name: info.filename,
    })
}

/// How a new file is described to the watch. An `.m4b` goes as an MP4
/// container, the format the watch lists for audiobooks; an `.m3u` or
/// `.m3u8` list as `0xBA11`, the format the watch took test lists in and
/// read into tracks (probe, slice 02); others by their extension.
fn new_file(name: &str, size: u64) -> NewObjectInfo {
    if name.to_lowercase().ends_with(".m4b") {
        NewObjectInfo::with_format(name, size, ObjectFormat(0xB982))
    } else if super::playlist::is_list_name(name) {
        NewObjectInfo::with_format(name, size, ObjectFormat(0xBA11))
    } else {
        NewObjectInfo::file(name, size)
    }
}

fn refused(what: impl ToString) -> WatchError {
    WatchError::Refused(Refusal::Other(what.to_string()))
}

impl MtpSession {
    fn wait<T>(
        &self,
        stop: &Stop,
        call: impl Future<Output = Result<T, mtp_rs::Error>>,
    ) -> Result<T, WatchError> {
        stopped(stop)?;
        wait(&self.runtime, self.limits.no_progress, call)
    }

    /// Refuses the `GARMIN` folder.
    fn not_garmin(&self, handle: Handle) -> Result<(), WatchError> {
        if folder(handle).is_some() && folder(handle) == self.garmin {
            Err(refused("the watch's GARMIN folder is not for this app"))
        } else {
            Ok(())
        }
    }

    /// What the watch says about one object. The watch answers a handle it
    /// does not know (any more) with a general error rather than "invalid
    /// handle"; either way the object is not found.
    fn describe(&self, handle: ObjectHandle, stop: &Stop) -> Result<ObjectInfo, WatchError> {
        self.wait(stop, self.storage.get_object_info(handle))
            .map_err(|error| match error {
                WatchError::Refused(_) => WatchError::Refused(Refusal::NotFound),
                other => other,
            })
    }

    /// The objects directly in `parent`, as mtp-rs gives them.
    fn children(&self, parent: Handle, stop: &Stop) -> Result<Vec<ObjectInfo>, WatchError> {
        self.not_garmin(parent)?;
        self.wait(stop, self.storage.list_objects(folder(parent)))
    }

    /// Whether `parent` holds something named `name`. The watch's file
    /// system ignores case, so names that differ only in case are the same
    /// name; MTP itself would make a second object.
    fn name_taken(&self, parent: Handle, name: &str, stop: &Stop) -> Result<bool, WatchError> {
        let name = name.to_lowercase();
        Ok(self
            .children(parent, stop)?
            .iter()
            .any(|o| o.filename.to_lowercase() == name))
    }

    /// Removes what a send that did not finish left under `name`. The name
    /// was free before the send, so whatever has it now came from the send.
    fn clean_up(&self, parent: Handle, name: &str, partial: Option<ObjectHandle>) {
        let stop = Stop::new();
        if let Some(handle) = partial {
            let _ = self.wait(&stop, self.storage.delete(handle));
        }
        if let Ok(left) = self.children(parent, &stop) {
            for object in left.iter().filter(|o| o.filename == name) {
                let _ = self.wait(&stop, self.storage.delete(object.handle));
            }
        }
    }

    /// Sends the bytes of a started upload: `size` bytes from `data`.
    fn feed(
        &self,
        upload: &mut mtp_rs::FileUpload,
        size: u64,
        data: &mut dyn Read,
        stop: &Stop,
    ) -> Result<(), Failed> {
        let mut buffer = vec![0u8; CHUNK];
        let mut left = size;
        while left > 0 {
            if stop.is_stopped() {
                return Err(Failed::Here(WatchError::Stopped));
            }
            let want = buffer
                .len()
                .min(usize::try_from(left).unwrap_or(usize::MAX));
            let n = data
                .read(&mut buffer[..want])
                .map_err(|e| Failed::Here(refused(format!("cannot read the file to send: {e}"))))?;
            if n == 0 {
                return Err(Failed::Here(refused(format!(
                    "the file to send ended after {} of {size} bytes",
                    size - left
                ))));
            }
            let chunk = buffer[..n].to_vec().into();
            match within(
                &self.runtime,
                self.limits.no_progress,
                upload.write_chunk(chunk),
            ) {
                Some(Ok(())) => {}
                Some(Err(e)) => return Err(Failed::Watch(from_mtp(e.source), e.partial)),
                None => return Err(Failed::Watch(WatchError::NotAnswering, None)),
            }
            left -= n as u64;
        }
        Ok(())
    }
}

/// Why a send ended early: on this side (the upload still runs and is
/// cancelled), or on the watch's (the upload is over).
enum Failed {
    Here(WatchError),
    Watch(WatchError, Option<ObjectHandle>),
}

impl Session for MtpSession {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn space(&mut self, stop: &Stop) -> Result<Space, WatchError> {
        stopped(stop)?;
        wait(
            &self.runtime,
            self.limits.no_progress,
            self.storage.refresh(),
        )?;
        let info = self.storage.info();
        Ok(Space {
            capacity: info.total_capacity,
            free: info.free_space,
        })
    }

    fn list(&mut self, folder: Handle, stop: &Stop) -> Result<Vec<Object>, WatchError> {
        let mut objects: Vec<Object> = self
            .children(folder, stop)?
            .into_iter()
            .filter_map(object)
            .collect();
        objects.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(objects)
    }

    fn create_folder(
        &mut self,
        parent: Handle,
        name: &str,
        stop: &Stop,
    ) -> Result<Handle, WatchError> {
        check_name(name)?;
        if self.name_taken(parent, name, stop)? {
            return Err(WatchError::Refused(Refusal::AlreadyThere));
        }
        let made = self.wait(stop, self.storage.create_folder(folder(parent), name))?;
        u32::try_from(made.0)
            .map(Handle)
            .map_err(|_| refused("the watch gave a handle out of range"))
    }

    fn send(
        &mut self,
        parent: Handle,
        name: &str,
        size: u64,
        data: &mut dyn Read,
        stop: &Stop,
    ) -> Result<Handle, WatchError> {
        stopped(stop)?;
        check_name(name)?;
        if self.name_taken(parent, name, stop)? {
            return Err(WatchError::Refused(Refusal::AlreadyThere));
        }
        if size > self.space(stop)?.free {
            return Err(WatchError::Refused(Refusal::Full));
        }
        let start =
            self.storage
                .start_upload(folder(parent), new_file(name, size), UploadPacing::HeldOpen);
        let mut upload = match within(&self.runtime, self.limits.no_progress, start) {
            Some(Ok(upload)) => upload,
            Some(Err(e)) => {
                let error = from_mtp(e.source);
                if error != WatchError::Unplugged {
                    self.clean_up(parent, name, e.partial);
                }
                return Err(error);
            }
            None => return Err(WatchError::NotAnswering),
        };
        let (error, partial) = match self.feed(&mut upload, size, data, stop) {
            Ok(()) => {
                // The watch answers once it has stored the file: allow for that
                // as mtp-rs does, 1 s per 4 MiB on top.
                let limit = self.limits.no_progress + Duration::from_secs(1 + size / (4 << 20));
                match within(&self.runtime, limit, upload.finish()) {
                    Some(Ok(handle)) => {
                        return u32::try_from(handle.0)
                            .map(Handle)
                            .map_err(|_| refused("the watch gave a handle out of range"));
                    }
                    Some(Err(e)) => (from_mtp(e.source), e.partial),
                    None => (WatchError::NotAnswering, None),
                }
            }
            Err(Failed::Here(error)) => {
                let Some(partial) = within(&self.runtime, self.limits.no_progress, upload.cancel())
                else {
                    return Err(WatchError::NotAnswering);
                };
                (error, partial)
            }
            Err(Failed::Watch(error, partial)) => (error, partial),
        };
        if !matches!(error, WatchError::Unplugged | WatchError::NotAnswering) {
            self.clean_up(parent, name, partial);
        }
        Err(error)
    }

    fn delete(&mut self, object: Handle, stop: &Stop) -> Result<(), WatchError> {
        let Some(handle) = folder(object) else {
            return Err(WatchError::Refused(Refusal::NotFound));
        };
        self.not_garmin(object)?;
        let info = self.describe(handle, stop)?;
        // Some devices delete a folder with all that is in it; the port
        // deletes only empty ones.
        if info.is_folder() && !self.children(object, stop)?.is_empty() {
            return Err(WatchError::Refused(Refusal::NotEmpty));
        }
        // Right after a session that deleted a folder, the watch refuses
        // deletes with a general error for a fraction of a second.
        let busy_until = Instant::now() + BUSY;
        loop {
            match self.wait(stop, self.storage.delete(handle)) {
                Err(WatchError::Refused(Refusal::Other(_))) if Instant::now() < busy_until => {
                    std::thread::sleep(BUSY_RETRY);
                }
                done => return done,
            }
        }
    }

    fn read(&mut self, object: Handle, out: &mut dyn Write, stop: &Stop) -> Result<(), WatchError> {
        let Some(handle) = folder(object) else {
            return Err(WatchError::Refused(Refusal::NotFound));
        };
        self.not_garmin(object)?;
        let info = self.describe(handle, stop)?;
        if info.is_folder() {
            return Err(WatchError::Refused(Refusal::NotFound));
        }
        if self.garmin.is_some() && Some(info.parent) == self.garmin {
            return Err(refused("the watch's GARMIN folder is not for this app"));
        }
        stopped(stop)?;
        let mut download = within(
            &self.runtime,
            self.limits.no_progress,
            self.storage.download(handle, ByteRange::Full),
        )
        .ok_or(WatchError::NotAnswering)?
        .map_err(from_mtp_reading)?;
        loop {
            if stop.is_stopped() {
                let _ = within(
                    &self.runtime,
                    self.limits.no_progress,
                    download.cancel(DEFAULT_CANCEL_TIMEOUT),
                );
                return Err(WatchError::Stopped);
            }
            match within(
                &self.runtime,
                self.limits.no_progress,
                download.next_chunk(),
            ) {
                Some(None) => return Ok(()),
                Some(Some(Ok(chunk))) => {
                    if let Err(e) = out.write_all(&chunk) {
                        let _ = within(
                            &self.runtime,
                            self.limits.no_progress,
                            download.cancel(DEFAULT_CANCEL_TIMEOUT),
                        );
                        return Err(refused(format!("cannot keep what was read: {e}")));
                    }
                }
                Some(Some(Err(e))) => return Err(from_mtp_reading(e)),
                None => return Err(WatchError::NotAnswering),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn garmin(offers_mtp: bool) -> UsbDevice {
        UsbDevice {
            vendor: GARMIN,
            offers_mtp,
            ..UsbDevice::default()
        }
    }

    #[test]
    fn a_garmin_device_without_mtp_is_a_watch_not_offering_its_storage() {
        let phone = UsbDevice {
            vendor: 0x18d1,
            offers_mtp: true,
            ..UsbDevice::default()
        };
        let keyboard = UsbDevice {
            vendor: 0x046d,
            offers_mtp: false,
            ..UsbDevice::default()
        };

        assert_eq!(on_usb(&[]), OnUsb::NoWatch);
        assert_eq!(on_usb(&[phone, keyboard.clone()]), OnUsb::NoWatch);
        assert_eq!(on_usb(&[keyboard, garmin(false)]), OnUsb::NotOffering);
        assert_eq!(on_usb(&[garmin(true)]), OnUsb::Watch);
        // One that offers MTP is the watch, whatever else is there.
        assert_eq!(on_usb(&[garmin(false), garmin(true)]), OnUsb::Watch);
    }

    #[test]
    fn a_wake_resets_only_garmin_devices_that_offer_no_mtp() {
        let phone_without_mtp = UsbDevice {
            vendor: 0x18d1,
            offers_mtp: false,
            ..UsbDevice::default()
        };
        let phone = UsbDevice {
            vendor: 0x18d1,
            offers_mtp: true,
            ..UsbDevice::default()
        };

        assert!(may_wake(&garmin(false)));
        assert!(!may_wake(&garmin(true)), "the watch offering MTP");
        assert!(!may_wake(&phone_without_mtp));
        assert!(!may_wake(&phone));
    }

    #[test]
    fn a_device_offers_mtp_by_its_class_or_an_interface_named_mtp_as_listed() {
        const COMPOSITE: Class = (0, 0, 0);
        const STILL_IMAGE: Class = (6, 1, 1);
        const VENDOR: Class = (0xff, 0xff, 0);

        // The watch stuck as the plain Garmin device: one vendor-specific
        // interface without a name.
        assert!(!offers_mtp(COMPOSITE, &[(VENDOR, None)]));
        // The watch in MTP mode, as mtp-rs finds it.
        assert!(offers_mtp(COMPOSITE, &[(VENDOR, Some(" mtp "))]));
        assert!(offers_mtp(COMPOSITE, &[(STILL_IMAGE, None)]));
        assert!(offers_mtp((0xff, 1, 1), &[]));
        assert!(offers_mtp(STILL_IMAGE, &[]));
        // A device of another class is not looked into, as mtp-rs does.
        assert!(!offers_mtp((2, 0, 0), &[(VENDOR, Some("MTP"))]));
        assert!(!offers_mtp(COMPOSITE, &[(VENDOR, Some("MTP device"))]));
    }

    #[test]
    fn what_is_on_usb_is_described_from_the_listing_alone_without_a_serial_number() {
        // What is kept of a listed device has no field for a serial number,
        // so none can reach a description.
        let keyboard = UsbDevice {
            vendor: 0x046d,
            product_id: 0xc31c,
            product: Some("Keyboard".into()),
            interfaces: vec![(0x03, None)],
            offers_mtp: false,
            id: None,
        };
        let starting = UsbDevice {
            vendor: GARMIN,
            product_id: 0x0003,
            product: None,
            interfaces: vec![(0xff, None)],
            offers_mtp: false,
            id: None,
        };
        let offering = UsbDevice {
            vendor: GARMIN,
            product_id: 0x50a1,
            product: Some("tactix 8".into()),
            interfaces: vec![(0xff, Some("MTP".into())), (0x02, None)],
            offers_mtp: true,
            id: None,
        };

        assert_eq!(on_usb_now(&[]), OnUsbNow::Gone);
        assert_eq!(on_usb_now(std::slice::from_ref(&keyboard)), OnUsbNow::Gone);
        assert_eq!(
            on_usb_now(&[keyboard.clone(), starting.clone()]),
            OnUsbNow::Garmin {
                product_id: 0x0003,
                offers_mtp: false,
                description: r#"091e:0003 "?"; interfaces: ff"#.into(),
            }
        );
        assert_eq!(
            on_usb_now(&[starting, keyboard, offering]),
            OnUsbNow::Garmin {
                product_id: 0x50a1,
                offers_mtp: true,
                description: r#"091e:50a1 "tactix 8"; interfaces: ff "MTP", 02"#.into(),
            },
            "the one that offers MTP is the watch"
        );
    }

    /// The watch on USB with `devices` listed, and the devices its opener
    /// (the path that hands the watch to mtp-rs) was given.
    fn on_usb_with(devices: Vec<UsbDevice>) -> (MtpWatch, Arc<Mutex<Vec<UsbDevice>>>) {
        let handed = Arc::new(Mutex::new(Vec::new()));
        let given = handed.clone();
        let watch = MtpWatch::on_usb_listed_by(
            move || devices.clone(),
            move |_, device: UsbDevice| {
                given.lock().unwrap().push(device);
                Box::pin(async { Err(mtp_rs::Error::NoDevice) })
            },
        );
        (watch, handed)
    }

    fn open_error(watch: &MtpWatch) -> Option<WatchError> {
        watch
            .open(Limits {
                no_progress: Duration::from_millis(500),
            })
            .err()
    }

    #[test]
    fn a_garmin_device_without_mtp_is_not_offering_and_is_never_opened() {
        let (watch, handed) = on_usb_with(vec![garmin(false)]);

        assert_eq!(open_error(&watch), Some(WatchError::NotOffering));
        assert!(handed.lock().unwrap().is_empty(), "the device was opened");
    }

    #[test]
    fn with_no_garmin_device_there_is_no_watch_and_nothing_is_opened() {
        let phone = UsbDevice {
            vendor: 0x18d1,
            offers_mtp: true,
            ..UsbDevice::default()
        };
        let (watch, handed) = on_usb_with(vec![phone]);

        assert_eq!(open_error(&watch), Some(WatchError::NoWatch));
        assert!(handed.lock().unwrap().is_empty(), "a device was opened");
    }

    #[test]
    fn a_garmin_device_that_offers_mtp_is_handed_to_the_opener() {
        let (watch, handed) = on_usb_with(vec![garmin(false), garmin(true)]);

        // This opener finds nothing, so there is no watch after all.
        assert_eq!(open_error(&watch), Some(WatchError::NoWatch));
        assert!(
            !handed.lock().unwrap().is_empty(),
            "the watch was not opened"
        );
    }

    #[test]
    fn only_the_garmin_device_that_shows_mtp_is_handed_to_the_opener_and_nothing_else() {
        let device = |vendor, product_id, offers_mtp| UsbDevice {
            vendor,
            product_id,
            offers_mtp,
            ..UsbDevice::default()
        };
        let keyboard = device(0x046d, 0xc31c, false);
        let phone = device(0x18d1, 0x4ee1, true);
        let starting = device(GARMIN, 0x0003, false);
        let watch_device = device(GARMIN, 0x50a1, true);
        let second = device(GARMIN, 0x50a2, true);
        let (watch, handed) = on_usb_with(vec![
            keyboard,
            phone,
            starting,
            watch_device.clone(),
            second,
        ]);

        open_error(&watch);

        assert_eq!(
            *handed.lock().unwrap(),
            [watch_device],
            "of two that show MTP, the first; nothing else"
        );
    }

    #[test]
    fn a_list_file_is_sent_as_a_playlist_and_an_audiobook_as_mp4() {
        let format = |name: &str| new_file(name, 10).format;

        // The format the real watch took lists in (probe, 2026-12-13).
        assert_eq!(format("Run.m3u8"), Some(ObjectFormat(0xBA11)));
        assert_eq!(format("Run.M3U"), Some(ObjectFormat(0xBA11)));
        assert_eq!(format("book.m4b"), Some(ObjectFormat(0xB982)));
        assert_eq!(
            format("song.mp3"),
            NewObjectInfo::file("song.mp3", 10).format
        );
        assert_ne!(format("song.mp3"), Some(ObjectFormat(0xBA11)));
        assert_ne!(format("Run.m3u8.mp3"), Some(ObjectFormat(0xBA11)));
    }

    #[test]
    fn a_read_the_watch_answers_busy_or_breaks_off_is_refused_not_a_watch_that_stopped_answering() {
        use mtp_rs::Error as E;

        assert!(matches!(
            from_mtp_reading(E::Busy),
            WatchError::Refused(Refusal::Other(_))
        ));
        assert!(matches!(
            from_mtp_reading(E::invalid_data("device returned no data")),
            WatchError::Refused(Refusal::Other(_))
        ));
        // A watch that is gone or silent is still that.
        assert_eq!(from_mtp_reading(E::Disconnected), WatchError::Unplugged);
        assert_eq!(from_mtp_reading(E::Timeout), WatchError::NotAnswering);
        assert_eq!(from_mtp_reading(E::DeviceReset), WatchError::NotAnswering);
        assert_eq!(from_mtp_reading(E::Cancelled), WatchError::Stopped);
    }

    #[test]
    fn mtp_errors_map_onto_the_port() {
        use mtp_rs::Error as E;
        let cases = [
            (E::Disconnected, WatchError::Unplugged),
            (E::NoDevice, WatchError::Unplugged),
            (E::ExclusiveAccess, WatchError::HeldElsewhere),
            (E::Timeout, WatchError::NotAnswering),
            (E::NoAnswerAfterData, WatchError::NotAnswering),
            (E::DeviceReset, WatchError::NotAnswering),
            (E::StorageFull, WatchError::Refused(Refusal::Full)),
            (E::StaleHandle, WatchError::Refused(Refusal::NotFound)),
            (E::NotFound, WatchError::Refused(Refusal::NotFound)),
            (E::AlreadyExists, WatchError::Refused(Refusal::AlreadyThere)),
            (
                E::NameTooLong { units: 300 },
                WatchError::Refused(Refusal::BadName),
            ),
            (E::Cancelled, WatchError::Stopped),
        ];
        for (error, expected) in cases {
            assert_eq!(from_mtp(error), expected);
        }
        assert_eq!(opening(from_mtp(E::Disconnected)), WatchError::NoWatch);
    }
}
