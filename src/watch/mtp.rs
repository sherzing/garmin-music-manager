//! The real watch, over MTP (on mtp-rs).
//!
//! The watch is found by its USB vendor (Garmin, `091e`) and an interface
//! that says it speaks MTP, never by a list of models (spec W7). In Garmin USB
//! mode the watch shows no MTP interface, so it counts as no watch.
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
    ByteRange, DEFAULT_CANCEL_TIMEOUT, MtpDevice, MtpDeviceBuilder, MtpMatchReason, NewObjectInfo,
    ObjectFormat, ObjectHandle, ObjectInfo, Storage, UploadPacing, UtcOffset,
};
use tokio::runtime::Runtime;

use super::{
    Handle, Limits, Object, ObjectTags, Refusal, Session, Space, Stop, Watch, WatchError,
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

type Opener = Box<dyn Fn(MtpDeviceBuilder) -> OpenFuture + Send + Sync>;

/// The Garmin watch plugged in over USB in MTP mode.
pub struct MtpWatch {
    opener: Opener,
    /// A session of this watch is alive. The OS refuses a second claim of the
    /// USB interface anyway; this says so before trying.
    held: Arc<AtomicBool>,
}

impl MtpWatch {
    /// The watch on USB.
    pub fn new() -> MtpWatch {
        MtpWatch::opening_with(open_on_usb)
    }

    /// A watch that `open` opens instead of the one on USB, such as mtp-rs's
    /// folder-backed virtual device in tests. Everything else is as for the
    /// watch on USB.
    pub fn opening_with(
        open: impl Fn(MtpDeviceBuilder) -> OpenFuture + Send + Sync + 'static,
    ) -> MtpWatch {
        MtpWatch {
            opener: Box::new(open),
            held: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Default for MtpWatch {
    fn default() -> Self {
        MtpWatch::new()
    }
}

/// Finds the watch on USB and opens it.
fn open_on_usb(builder: MtpDeviceBuilder) -> OpenFuture {
    Box::pin(async move {
        let found = MtpDevice::list_devices()?
            .into_iter()
            .find(|d| is_the_watch(d.vendor_id, d.match_reason))
            .ok_or(mtp_rs::Error::NoDevice)?;
        builder
            .known_devices(&[(found.vendor_id, found.product_id)])
            .open_by_location(found.location_id)
            .await
    })
}

/// A Garmin device with an MTP interface: one named "MTP", or one of the
/// standard MTP class. Not a device that only looks like MTP once opened.
fn is_the_watch(vendor: u16, reason: MtpMatchReason) -> bool {
    vendor == GARMIN
        && matches!(
            reason,
            MtpMatchReason::InterfaceString | MtpMatchReason::StandardClass
        )
}

impl Watch for MtpWatch {
    fn open(&self, limits: Limits) -> Result<Box<dyn Session>, WatchError> {
        let hold = Hold::take(&self.held)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(refused)?;
        let builder = MtpDevice::builder()
            .timeout(limits.no_progress)
            .upload_pacing(UploadPacing::HeldOpen);
        let device =
            wait(&runtime, limits.no_progress * 2, (self.opener)(builder)).map_err(opening)?;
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
/// container, the format the watch lists for audiobooks; others by their
/// extension.
fn new_file(name: &str, size: u64) -> NewObjectInfo {
    if name.to_lowercase().ends_with(".m4b") {
        NewObjectInfo::with_format(name, size, ObjectFormat(0xB982))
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
        let mut download = self.wait(stop, self.storage.download(handle, ByteRange::Full))?;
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
                Some(Some(Err(e))) => return Err(from_mtp(e)),
                None => return Err(WatchError::NotAnswering),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_watch_is_a_garmin_device_with_an_mtp_interface() {
        assert!(is_the_watch(GARMIN, MtpMatchReason::InterfaceString));
        assert!(is_the_watch(GARMIN, MtpMatchReason::StandardClass));
        // Garmin USB mode: no MTP interface, though the endpoints may look
        // like one once the device is opened.
        assert!(!is_the_watch(GARMIN, MtpMatchReason::OpenedDescriptorScan));
        assert!(!is_the_watch(GARMIN, MtpMatchReason::KnownVidPid));
        // A phone.
        assert!(!is_the_watch(0x18d1, MtpMatchReason::StandardClass));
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
