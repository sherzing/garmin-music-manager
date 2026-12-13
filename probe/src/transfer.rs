//! Send, read back, delete and listen for events, each with the name guard and timings.

use crate::identity::is_identity_file;
use crate::names::{is_probe_name, ProbeName};
use crate::watch::{explain, human_bytes, secs, step, Opts};
use anyhow::{anyhow, Result};
use bytes::Bytes;
use mtp_rs::mtp::{MtpDevice, NewObjectInfo, ObjectHandle, Storage};
use mtp_rs::{ByteRange, UploadError, UploadPacing};
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A refusal by one of the safety guards. `main` exits with code 2 for these.
#[derive(Debug)]
pub struct GuardRefusal(pub String);

impl std::fmt::Display for GuardRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "REFUSED by guard: {}", self.0)
    }
}
impl std::error::Error for GuardRefusal {}

pub fn refuse(msg: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(GuardRefusal(msg.into()))
}

/// Check a name before anything touches the watch.
pub fn check_deletable_name(name: &str) -> Result<()> {
    if is_identity_file(name) {
        return Err(refuse(format!(
            "{name:?} is the watch identity file; the probe never touches it"
        )));
    }
    if !is_probe_name(name) {
        return Err(refuse(format!(
            "{name:?} does not start with \"gmm-probe-<YYYYMMDD>-<HHMMSS>-\"; the probe deletes only its own files"
        )));
    }
    Ok(())
}

/// Check a file inside a folder before deleting it: the folder must be a probe folder
/// (`gmm-probe-<stamp>-...`, as `playlist-test` makes), and the name a plain file name.
pub fn check_deletable_in_probe_folder(folder: &str, name: &str) -> Result<()> {
    if !is_probe_name(folder) || is_identity_file(folder) {
        return Err(refuse(format!(
            "{folder:?} is not a probe folder; the probe deletes files only in its own folders"
        )));
    }
    if is_identity_file(name) {
        return Err(refuse(format!(
            "{name:?} is the watch identity file; the probe never touches it"
        )));
    }
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
        return Err(refuse(format!(
            "{name:?} in {folder:?} is not a plain file name"
        )));
    }
    Ok(())
}

pub struct SendReport {
    pub handle: ObjectHandle,
    pub size: u64,
    pub data_phase: Option<Duration>,
    pub answer_after_last_byte: Option<Duration>,
    pub total: Duration,
}

/// Upload `local` as `name` into `parent`. Only a [`ProbeName`] can be sent.
pub async fn send_probe_file(
    storage: &Storage,
    parent: Option<ObjectHandle>,
    name: &ProbeName,
    local: &Path,
    opts: &Opts,
) -> Result<SendReport> {
    let size = std::fs::metadata(local)?.len();
    // mtp-rs maps .m4b to Undefined (0x3000); Garmin watches advertise MP4 container 0xB982.
    let info = if name.as_str().ends_with(".m4b") {
        NewObjectInfo::with_format(name.as_str(), size, mtp_rs::ObjectFormat(0xB982))
    } else {
        NewObjectInfo::file(name.as_str(), size)
    };
    let format = info.format.map(|f| f.code()).unwrap_or(0x3000);
    let start = Instant::now();
    // Generous outer limit: data at >= 256 KiB/s, plus mtp-rs's own answer deadline.
    let limit = opts.timeout * 2 + Duration::from_secs(size / (256 * 1024) + size / (4 << 20) + 30);
    println!(
        "  sending {} ({}, object format {:#06x}) ... (a Garmin may answer 30 s or more after the last byte)",
        name,
        human_bytes(size),
        format
    );
    // FileUpload by hand (not upload_with_progress, whose callback fires before each chunk is
    // written): the instant the last write_chunk returns is the end of the data phase, and
    // finish() is the wait for the watch's answer.
    let last_byte: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
    let lb = Arc::clone(&last_byte);
    let mut file = std::fs::File::open(local)?;
    let fail = |e: UploadError| (e.source, e.partial);
    let work = async move {
        let mut up = storage
            .start_upload(parent, info, UploadPacing::default())
            .await
            .map_err(fail)?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = match file.read(&mut buf) {
                Ok(n) => n,
                Err(e) => {
                    let partial = up.cancel().await;
                    return Err((
                        mtp_rs::Error::Io {
                            message: e.to_string(),
                        },
                        partial,
                    ));
                }
            };
            if n == 0 {
                break;
            }
            up.write_chunk(Bytes::copy_from_slice(&buf[..n]))
                .await
                .map_err(fail)?;
        }
        *lb.lock().unwrap() = Some(Instant::now());
        up.finish().await.map_err(fail)
    };
    let res = tokio::time::timeout(limit, work).await;
    let end = Instant::now();
    let lb = *last_byte.lock().unwrap();
    let data_phase = lb.map(|t| t - start);
    let answer = lb.map(|t| end - t);
    match res {
        Ok(Ok(handle)) => {
            println!(
                "  [{:>10}] ok    SendObjectInfo + SendObject {}  (data phase {}, answer {} after last byte, {:.2} MiB/s)",
                secs(end - start),
                name,
                data_phase.map(secs).unwrap_or_else(|| "?".into()),
                answer.map(secs).unwrap_or_else(|| "?".into()),
                size as f64 / (1 << 20) as f64 / (end - start).as_secs_f64().max(1e-9)
            );
            Ok(SendReport {
                handle,
                size,
                data_phase,
                answer_after_last_byte: answer,
                total: end - start,
            })
        }
        Ok(Err((source, partial))) => {
            println!(
                "  [{:>10}] FAIL  send {name}: {}  (last byte {} ago)",
                secs(end - start),
                source,
                answer.map(secs).unwrap_or_else(|| "never sent".into())
            );
            if let Some(p) = partial {
                println!("  the watch may keep a partial object, handle {:#x}; remove it with `delete-test` by its path", p.0);
            }
            Err(anyhow!("send failed: {source}\n{}", explain(&source)))
        }
        Err(_) => {
            println!(
                "  [{:>10}] HUNG  send {name}: no answer within {}",
                secs(end - start),
                secs(limit)
            );
            Err(anyhow!("send hung\n{}", explain(&mtp_rs::Error::Timeout)))
        }
    }
}

/// Read the object back and compare it byte for byte with the local file.
pub async fn read_back_and_compare(
    storage: &Storage,
    handle: ObjectHandle,
    local: &Path,
    opts: &Opts,
) -> Result<bool> {
    let info = step(
        "GetObjectInfo (check name)",
        opts.timeout,
        storage.get_object_info(handle),
    )
    .await?;
    if is_identity_file(&info.filename) || !is_probe_name(&info.filename) {
        return Err(refuse(format!(
            "read-back of {:?} refused: not a probe file",
            info.filename
        )));
    }
    let expected = std::fs::read(local)?;
    let start = Instant::now();
    let mut dl = step(
        "start download",
        opts.timeout,
        storage.download(handle, ByteRange::Full),
    )
    .await?;
    let mut offset = 0usize;
    let mut same = true;
    while let Some(chunk) = tokio::time::timeout(opts.timeout, dl.next_chunk())
        .await
        .map_err(|_| anyhow!("read-back stalled\n{}", explain(&mtp_rs::Error::Timeout)))?
    {
        let chunk = chunk.map_err(|e| anyhow!("read-back failed: {e}\n{}", explain(&e)))?;
        let end = offset + chunk.len();
        if end > expected.len() || expected[offset..end] != chunk[..] {
            same = false;
        }
        offset = end;
    }
    if offset != expected.len() {
        same = false;
    }
    println!(
        "  [{:>10}] {}  read back {} bytes, {}",
        secs(start.elapsed()),
        if same { "ok   " } else { "DIFF " },
        offset,
        if same {
            "identical to what was sent"
        } else {
            "DIFFERENT from what was sent"
        }
    );
    Ok(same)
}

/// Delete one object, after checking the name the watch itself reports for that handle.
pub async fn delete_probe_object(
    storage: &Storage,
    handle: ObjectHandle,
    opts: &Opts,
) -> Result<()> {
    let info = step(
        "GetObjectInfo (check name before delete)",
        opts.timeout,
        storage.get_object_info(handle),
    )
    .await?;
    if info.is_folder() {
        return Err(refuse(format!(
            "{:?} is a folder; the probe deletes only its own files",
            info.filename
        )));
    }
    check_deletable_name(&info.filename)?;
    step(
        &format!("DeleteObject {}", info.filename),
        opts.timeout * 2,
        storage.delete(handle),
    )
    .await
}

/// Delete a probe folder (`gmm-probe-<stamp>-...`, as `playlist-test` makes): first each file
/// in it, each checked again on the name and parent the watch reports, then the folder, and only
/// when the watch lists it empty. A folder inside is never deleted. Returns the objects deleted.
pub async fn delete_probe_folder(
    storage: &Storage,
    handle: ObjectHandle,
    opts: &Opts,
) -> Result<usize> {
    let info = step(
        "GetObjectInfo (check folder name before delete)",
        opts.timeout,
        storage.get_object_info(handle),
    )
    .await?;
    if !info.is_folder() || !is_probe_name(&info.filename) {
        return Err(refuse(format!(
            "{:?} is not a probe folder; the probe deletes only its own folders",
            info.filename
        )));
    }
    let folder = info.filename;
    let inside = step(
        &format!("list {folder}/"),
        opts.timeout * 4,
        storage.list_objects(Some(handle)),
    )
    .await?;
    let mut deleted = 0;
    for o in inside {
        if o.is_folder() {
            println!("  {folder}/{}: a folder; left alone", o.filename);
            continue;
        }
        check_deletable_in_probe_folder(&folder, &o.filename)?;
        // The watch can list a track under two handles; deleting one may take the other with
        // it. A handle that can no longer be described, or not deleted, is reported, not fatal.
        let now = match step(
            "GetObjectInfo (check name before delete)",
            opts.timeout,
            storage.get_object_info(o.handle),
        )
        .await
        {
            Ok(now) => now,
            Err(_) => {
                println!(
                    "  {folder}/{} (handle {:#x}): cannot be described now (gone with a twin handle?); going on",
                    o.filename, o.handle.0
                );
                continue;
            }
        };
        if now.is_folder() || now.parent != handle {
            return Err(refuse(format!(
                "handle {:#x} is no longer a file in {folder:?}",
                o.handle.0
            )));
        }
        check_deletable_in_probe_folder(&folder, &now.filename)?;
        if step(
            &format!(
                "DeleteObject {folder}/{} (handle {:#x})",
                now.filename, o.handle.0
            ),
            opts.timeout * 2,
            storage.delete(o.handle),
        )
        .await
        .is_ok()
        {
            deleted += 1;
        }
    }
    let left = step(
        &format!("list {folder}/ again"),
        opts.timeout * 4,
        storage.list_objects(Some(handle)),
    )
    .await?;
    if !left.is_empty() {
        println!(
            "  {folder}/: still holds {} object(s); the folder is left",
            left.len()
        );
        return Ok(deleted);
    }
    step(
        &format!("DeleteObject {folder}/ (empty folder)"),
        opts.timeout * 2,
        storage.delete(handle),
    )
    .await?;
    Ok(deleted + 1)
}

/// Print every event the watch sends within `wait`.
pub async fn drain_events(dev: &MtpDevice, wait: Duration) {
    let deadline = Instant::now() + wait;
    let mut n = 0;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match tokio::time::timeout(left, dev.next_event()).await {
            Ok(Ok(ev)) => {
                n += 1;
                println!("  event: {ev:?}");
            }
            // An idle interrupt endpoint reports a timeout; keep listening until the deadline.
            Ok(Err(mtp_rs::Error::Timeout)) => continue,
            Ok(Err(e)) => {
                println!("  event channel error: {e}");
                break;
            }
            Err(_) => break,
        }
    }
    if n == 0 {
        println!("  no events within {}", secs(wait));
    }
}

/// Find a file by exact name in a folder listing.
pub async fn find_in_folder(
    storage: &Storage,
    folder: ObjectHandle,
    name: &str,
    opts: &Opts,
) -> Result<Vec<mtp_rs::mtp::ObjectInfo>> {
    let list = step(
        "list folder",
        opts.timeout * 4,
        storage.list_objects(Some(folder)),
    )
    .await?;
    Ok(list.into_iter().filter(|o| o.filename == name).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::{resolve_folder, seed_virtual, virtual_config};

    async fn virtual_watch() -> (tempfile::TempDir, MtpDevice, Storage, Opts) {
        let dir = tempfile::tempdir().unwrap();
        seed_virtual(dir.path()).unwrap();
        std::fs::write(dir.path().join("Music/song.mp3"), b"not ours").unwrap();
        std::fs::create_dir_all(
            dir.path()
                .join("Music/gmm-probe-20261207-101500-folder.mp3"),
        )
        .unwrap();
        let opts = Opts {
            timeout: Duration::from_secs(10),
            virtual_dir: Some(dir.path().into()),
            use_prop_list: true,
        };
        let mut cfg = virtual_config(dir.path());
        cfg.serial = format!("probe-test-{}", dir.path().display());
        cfg.watch_backing_dirs = false;
        let dev = MtpDevice::builder().open_virtual(cfg).await.unwrap();
        let storage = dev.storages().await.unwrap().remove(0);
        (dir, dev, storage, opts)
    }

    fn is_guard(e: &anyhow::Error) -> bool {
        e.downcast_ref::<GuardRefusal>().is_some()
    }

    #[tokio::test]
    async fn delete_checks_the_name_the_watch_reports_for_the_handle() {
        let (dir, _dev, storage, opts) = virtual_watch().await;
        let music = resolve_folder(&storage, "Music", &opts).await.unwrap();
        let song = find_in_folder(&storage, music.handle, "song.mp3", &opts)
            .await
            .unwrap()
            .remove(0);
        let err = delete_probe_object(&storage, song.handle, &opts)
            .await
            .unwrap_err();
        assert!(is_guard(&err), "{err}");
        assert!(
            dir.path().join("Music/song.mp3").exists(),
            "the file must survive"
        );
    }

    #[tokio::test]
    async fn delete_refuses_folders_even_with_a_probe_name() {
        let (dir, _dev, storage, opts) = virtual_watch().await;
        let music = resolve_folder(&storage, "Music", &opts).await.unwrap();
        let f = find_in_folder(
            &storage,
            music.handle,
            "gmm-probe-20261207-101500-folder.mp3",
            &opts,
        )
        .await
        .unwrap()
        .remove(0);
        let err = delete_probe_object(&storage, f.handle, &opts)
            .await
            .unwrap_err();
        assert!(is_guard(&err), "{err}");
        assert!(dir
            .path()
            .join("Music/gmm-probe-20261207-101500-folder.mp3")
            .is_dir());
    }

    #[tokio::test]
    async fn read_back_refuses_the_identity_file() {
        let (_dir, _dev, storage, opts) = virtual_watch().await;
        let garmin = resolve_folder(&storage, "GARMIN", &opts).await.unwrap();
        let id = find_in_folder(&storage, garmin.handle, "GarminDevice.xml", &opts)
            .await
            .unwrap()
            .remove(0);
        let err = read_back_and_compare(&storage, id.handle, Path::new("/nonexistent"), &opts)
            .await
            .unwrap_err();
        assert!(is_guard(&err), "{err}");
    }

    #[test]
    fn files_in_a_probe_folder_may_go_and_nothing_else() {
        let pl = "gmm-probe-20261213-220000-pl";
        assert!(check_deletable_in_probe_folder(pl, "one.mp3").is_ok());
        for (folder, name) in [
            ("Linkin Park", "one.mp3"),
            ("gmm-probe-x", "one.mp3"),
            ("gmm-test-1-1.folder", "one.mp3"),
            (pl, ""),
            (pl, "."),
            (pl, ".."),
            (pl, "../one.mp3"),
            (pl, "a\\b.mp3"),
            (pl, "GarminDevice.xml"),
        ] {
            let err = check_deletable_in_probe_folder(folder, name).unwrap_err();
            assert!(is_guard(&err), "{folder:?}/{name:?}: {err}");
        }
    }

    #[test]
    fn round2_names_may_go_from_their_probe_folder() {
        let pl2 = "gmm-probe-20261213-220000-pl2";
        assert!(crate::names::is_probe_name(pl2));
        for name in [
            "01 With Space.mp3",
            "02 Rock & Roll (Live), Pt. 1.mp3",
            "03 It's #1.mp3",
            "04 Mot\u{f6}rhead \u{c7}a va.mp3",
            "05 A Very Long Track Name With Filler Words To See How The Watch Copes With Long File Names In Its Playlists Too, Ok.mp3",
        ] {
            assert!(check_deletable_in_probe_folder(pl2, name).is_ok(), "{name:?}");
        }
        for list in [
            "gmm-probe-20261213-220000-pl2-N.m3u8",
            "gmm-probe-20261213-220000-pl2-R.m3u8",
        ] {
            assert!(check_deletable_name(list).is_ok(), "{list:?}");
        }
        // The same names outside a probe folder stay refused.
        let err = check_deletable_in_probe_folder("Music", "01 With Space.mp3").unwrap_err();
        assert!(is_guard(&err));
        assert!(is_guard(
            &check_deletable_name("01 With Space.mp3").unwrap_err()
        ));
    }

    #[test]
    fn names_are_checked_before_connecting() {
        assert!(check_deletable_name("gmm-probe-20261207-101500-write.mp3").is_ok());
        for bad in ["song.mp3", "GarminDevice.xml", "gmm-probe-x.mp3"] {
            assert!(is_guard(&check_deletable_name(bad).unwrap_err()));
        }
    }
}
