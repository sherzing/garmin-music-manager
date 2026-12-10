//! `stuck-test-folders`: look at test folders the watch can no longer list, and remove them.
//!
//! The app's own test suite makes `gmm-test-*` folders in the audio folders and removes them
//! again. A folder that got a file which is not audio can end up unlistable: the watch answers
//! GeneralError for it, and a tool that lists a folder before deleting it can never remove it.
//!
//! A file that is not audio, sent under an audio name, can also stay behind as an object the
//! watch lists by handle but cannot describe: it has no name any more.
//!
//! This command works on exactly those: folders whose name starts with `gmm-test-`, directly
//! in `Music/`, `Podcasts/` or `Audiobooks/`, what is in them, and objects without a
//! description in those folders. Without `--delete` it only looks. An object without a
//! description has no name to check, so it is deleted only when its handle is higher than
//! `--made-after`: the highest handle known from before the test run that left it.

use crate::transfer::refuse;
use crate::watch::{open_ptp, Opts};
use anyhow::{Context, Result};
use mtp_rs::ptp::{ObjectHandle, ObjectPropertyCode, PtpSession, StorageId};

/// The prefix of every name the app's test suite makes on a watch.
pub const TEST_PREFIX: &str = "gmm-test-";

const AUDIO_FOLDERS: [&str; 3] = ["Music", "Podcasts", "Audiobooks"];

/// How many handles after a folder's own are looked at for its children: the test suite makes
/// a folder and puts one or two files into it right away, so they get the next handles.
const LOOK_AHEAD: u32 = 4;

const PARENT_OBJECT: u16 = 0xDC0B;

/// A name this command may delete: a test folder's, and nothing that could be a path.
pub fn is_test_folder_name(name: &str) -> bool {
    name.starts_with(TEST_PREFIX) && name.len() > TEST_PREFIX.len() && !name.contains(['/', '\\'])
}

/// The parent the watch gives for `handle`: from its description, else from the property.
async fn parent_of(s: &PtpSession, handle: ObjectHandle) -> Option<ObjectHandle> {
    if let Ok(info) = s.get_object_info(handle).await {
        return Some(info.parent);
    }
    let bytes = s
        .get_object_prop_value(handle, ObjectPropertyCode::from(PARENT_OBJECT))
        .await
        .ok()?;
    let four: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
    Some(ObjectHandle(u32::from_le_bytes(four)))
}

async fn describe(s: &PtpSession, handle: ObjectHandle) -> String {
    match s.get_object_info(handle).await {
        Ok(info) => format!(
            "{:?}, {} B, format {:?}, parent {:#x}",
            info.filename, info.size, info.format, info.parent.0
        ),
        Err(e) => format!("cannot be described: {e}"),
    }
}

/// What the test suite can leave in the audio folders.
#[derive(Default)]
struct Left {
    /// Test folders: (audio folder, name, handle).
    folders: Vec<(String, String, ObjectHandle)>,
    /// Objects the watch lists but cannot describe: (audio folder, handle).
    nameless: Vec<(String, ObjectHandle)>,
}

async fn left_behind(s: &PtpSession, sid: StorageId) -> Result<Left> {
    let mut found = Left::default();
    let top = s
        .get_object_handles(sid, None, Some(ObjectHandle::ALL))
        .await
        .context("listing the top of the watch")?;
    for handle in top {
        let Ok(info) = s.get_object_info(handle).await else {
            continue;
        };
        if !info.is_folder()
            || !AUDIO_FOLDERS
                .iter()
                .any(|a| a.eq_ignore_ascii_case(&info.filename))
        {
            continue;
        }
        let inside = s
            .get_object_handles(sid, None, Some(handle))
            .await
            .with_context(|| format!("listing {}/", info.filename))?;
        for child in inside {
            match s.get_object_info(child).await {
                Ok(c)
                    if c.parent == handle && c.is_folder() && is_test_folder_name(&c.filename) =>
                {
                    found
                        .folders
                        .push((info.filename.clone(), c.filename, child));
                }
                Ok(_) => {}
                Err(e) => {
                    println!(
                        "{}/ holds an object the watch cannot describe (handle {:#x}): {e}",
                        info.filename, child.0
                    );
                    found.nameless.push((info.filename.clone(), child));
                }
            }
        }
    }
    Ok(found)
}

/// Deletes one object and says what the watch answered.
async fn delete_and_say(s: &PtpSession, handle: ObjectHandle, what: &str) -> bool {
    match s.delete_object(handle).await {
        Ok(()) => {
            println!("  DeleteObject on {what} {:#x}: ok", handle.0);
            true
        }
        Err(e) => {
            println!("  DeleteObject on {what} {:#x}: {e}", handle.0);
            false
        }
    }
}

pub async fn run(opts: &Opts, delete: bool, made_after: Option<u32>) -> Result<()> {
    if opts.virtual_dir.is_some() {
        return Err(refuse("stuck-test-folders is for the real watch only"));
    }
    let (s, _info) = open_ptp(opts).await?;
    let sid = *s
        .get_storage_ids()
        .await?
        .first()
        .context("the watch shows no storage")?;
    let left = left_behind(&s, sid).await?;
    if left.folders.is_empty() && left.nameless.is_empty() {
        println!("nothing left behind in Music/, Podcasts/ or Audiobooks/");
    }
    // An object without a description may go only when it was made after `made_after`.
    let may_go = |handle: ObjectHandle| made_after.is_some_and(|after| handle.0 > after);
    if delete {
        for (audio_folder, handle) in &left.nameless {
            if may_go(*handle) {
                delete_and_say(
                    &s,
                    *handle,
                    &format!("the nameless object in {audio_folder}/"),
                )
                .await;
            } else {
                println!(
                    "  left alone: nameless object {:#x} in {audio_folder}/ (not above --made-after)",
                    handle.0
                );
            }
        }
    }
    for (audio_folder, name, handle) in &left.folders {
        println!();
        println!("{audio_folder}/{name}  (handle {:#x})", handle.0);
        let listed = s.get_object_handles(sid, None, Some(*handle)).await;
        match &listed {
            Ok(children) => {
                println!("  lists {} object(s)", children.len());
                for c in children {
                    println!("    {:#x}: {}", c.0, describe(&s, *c).await);
                }
            }
            Err(e) => println!("  cannot be listed: {e}"),
        }
        // What was made right after the folder is most likely in it.
        let mut inside: Vec<ObjectHandle> = listed.unwrap_or_default();
        for n in 1..=LOOK_AHEAD {
            let next = ObjectHandle(handle.0 + n);
            let parent = parent_of(&s, next).await;
            let is_child = parent == Some(*handle);
            println!(
                "  next handle {:#x}: {}; parent {}{}",
                next.0,
                describe(&s, next).await,
                parent.map_or("unknown".to_string(), |p| format!("{:#x}", p.0)),
                if is_child { "  <- in this folder" } else { "" }
            );
            if is_child && !inside.contains(&next) {
                inside.push(next);
            }
        }
        if !delete {
            continue;
        }
        // Guard, again, on the name the watch gives for this handle right now.
        let now = s.get_object_info(*handle).await?;
        if !now.is_folder() || !is_test_folder_name(&now.filename) || now.filename != *name {
            return Err(refuse(format!(
                "handle {:#x} is now {:?}, not the test folder {name:?}",
                handle.0, now.filename
            )));
        }
        // First what the watch itself says is in the folder, then the folder.
        let in_folder = s
            .get_object_handles(sid, None, Some(*handle))
            .await
            .unwrap_or_default();
        for c in inside.iter().filter(|c| in_folder.contains(c)) {
            let named = s.get_object_info(*c).await.is_ok();
            if named || may_go(*c) {
                delete_and_say(&s, *c, "the object in the folder").await;
            } else {
                println!(
                    "  left alone: nameless object {:#x} in the folder (not above --made-after)",
                    c.0
                );
            }
        }
        delete_and_say(&s, *handle, "the folder").await;
    }
    if delete {
        println!();
        println!("after:");
        let left = left_behind(&s, sid).await?;
        if left.folders.is_empty() && left.nameless.is_empty() {
            println!("nothing left behind");
        }
        for (audio_folder, name, _) in &left.folders {
            println!("still there: {audio_folder}/{name}");
        }
    }
    let _ = s.close().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_test_folder_names_pass_the_guard() {
        assert!(is_test_folder_name("gmm-test-1796932533523189000-1.folder"));
        assert!(!is_test_folder_name("gmm-test-"));
        assert!(!is_test_folder_name("gmm-probe-20261210-234017-cat-a.mp3"));
        assert!(!is_test_folder_name("Linkin Park"));
        assert!(!is_test_folder_name("gmm-test-x/../Music"));
        assert!(!is_test_folder_name("GARMIN"));
    }
}
