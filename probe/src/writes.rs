//! Commands that write: `write-test`, `delete-test`, `category-test`, `overwrite-test`.
//! Every file they create is a [`ProbeName`]; every delete passes the name guard twice
//! (on the argument before connecting, and on the name the watch reports for the handle).

use crate::audio::{self, Kind, Tags};
use crate::look::space_now;
use crate::names::{leaf, stamp_now, ProbeName};
use crate::transfer::{
    check_deletable_name, delete_probe_folder, delete_probe_object, drain_events, find_in_folder,
    read_back_and_compare, refuse, send_probe_file,
};
use crate::watch::{first_storage, human_bytes, open_mtp, resolve_folder, step, Opts};
use anyhow::{bail, Result};
use std::time::Duration;

const EVENT_WAIT: Duration = Duration::from_secs(3);

fn split_path(p: &str) -> (&str, &str) {
    let p = p.trim_matches('/');
    match p.rfind('/') {
        Some(i) => (&p[..i], &p[i + 1..]),
        None => ("", p),
    }
}

pub async fn write_test(opts: &Opts, folder: &str, size_mb: Option<u64>) -> Result<()> {
    let stamp = stamp_now();
    let name = ProbeName::new(&stamp, "write", "mp3");
    let tmp = tempfile::tempdir()?;
    let title = format!("gmm-probe write test {stamp}");
    let (secs_len, kbps) = match size_mb {
        Some(mb) => (audio::seconds_for_mib(mb, 320), 320),
        None => (5, 128),
    };
    let local = crate::watch::timed(&format!("generate {}s MP3 with ffmpeg", secs_len), || {
        audio::generate(
            tmp.path(),
            name.as_str(),
            Kind::Mp3,
            secs_len,
            kbps,
            &Tags {
                title: &title,
                album: "gmm-probe",
                genre: None,
                track: Some(1),
            },
        )
    })?;
    let local_size = std::fs::metadata(&local)?.len();

    let dev = open_mtp(opts).await?;
    let storage = first_storage(&dev, opts).await?;
    let before = space_now(&dev, "before", opts).await?;
    let dir = resolve_folder(&storage, folder, opts).await?;
    if !find_in_folder(&storage, dir.handle, name.as_str(), opts)
        .await?
        .is_empty()
    {
        return Err(refuse(format!(
            "{name} already exists; the probe never sends to a used name"
        )));
    }

    let rep = send_probe_file(&storage, Some(dir.handle), &name, &local, opts).await?;

    let found = find_in_folder(&storage, dir.handle, name.as_str(), opts).await?;
    match found.as_slice() {
        [] => println!("  listing: NOT FOUND after send (the watch dropped it?)"),
        [o] => println!(
            "  listing: found, handle {:#x}, size on watch {} vs sent {} -> {}",
            o.handle.0,
            o.size,
            local_size,
            if o.size == local_size {
                "same"
            } else {
                "DIFFERENT"
            }
        ),
        many => println!("  listing: {} objects with that name!", many.len()),
    }
    let same = read_back_and_compare(&storage, rep.handle, &local, opts).await?;
    let after = space_now(&dev, "after", opts).await?;
    println!(
        "  free space change: {} bytes (file is {} bytes)",
        before as i128 - after as i128,
        rep.size
    );
    println!("  events after the send:");
    drain_events(&dev, EVENT_WAIT).await;
    let _ = dev.close().await;

    println!();
    println!(
        "result: sent {} in {}; answer came {} after the last byte; read-back {}",
        human_bytes(rep.size),
        crate::watch::secs(rep.total),
        rep.answer_after_last_byte
            .map(crate::watch::secs)
            .unwrap_or_else(|| "?".into()),
        if same { "identical" } else { "DIFFERENT" }
    );
    if let Some(d) = rep.data_phase {
        println!("        data phase {}", crate::watch::secs(d));
    }
    println!("next:   unplug, look for the track \"{title}\" on the watch, then replug and run");
    println!("        gmm-probe delete-test {}/{}", dir.filename, name);
    Ok(())
}

pub async fn delete_test(
    opts: &Opts,
    paths: &[String],
    all: bool,
    stamps: &[String],
) -> Result<()> {
    if paths.is_empty() && !all && stamps.is_empty() {
        bail!(
            "give one or more paths like Music/gmm-probe-...mp3, --stamp <YYYYMMDD-HHMMSS>, \
             or --all-probe-files"
        );
    }
    // Guard 1: refuse before touching the watch.
    if !stamps.is_empty() && (all || !paths.is_empty()) {
        return Err(refuse(
            "--stamp cannot be combined with --all-probe-files or with paths",
        ));
    }
    for st in stamps {
        if !crate::names::is_stamp(st) {
            return Err(refuse(format!(
                "{st:?} is not a stamp like 20261213-221045; nothing was deleted"
            )));
        }
    }
    for p in paths {
        check_deletable_name(leaf(p))?;
    }
    // Which names a listing pass picks up: every probe name, or only the given runs'.
    let wanted = |name: &str| -> bool {
        if all {
            crate::names::is_probe_name(name)
        } else {
            stamps
                .iter()
                .any(|st| crate::names::matches_stamp(name, st))
        }
    };
    let dev = open_mtp(opts).await?;
    let storage = first_storage(&dev, opts).await?;
    let before = space_now(&dev, "before", opts).await?;

    let mut targets: Vec<(String, String)> = paths
        .iter()
        .map(|p| {
            let (d, l) = split_path(p);
            (d.to_string(), l.to_string())
        })
        .collect();
    // Probe folders (playlist-test's track folder), found only by --all-probe-files.
    let mut folders: Vec<(String, String)> = Vec::new();
    if all || !stamps.is_empty() {
        for folder in ["Music", "Podcasts", "Audiobooks"] {
            let Ok(dir) = resolve_folder(&storage, folder, opts).await else {
                continue;
            };
            let list = step(
                &format!("list {folder}/"),
                opts.timeout * 4,
                storage.list_objects(Some(dir.handle)),
            )
            .await?;
            for o in list.into_iter().filter(|o| wanted(&o.filename)) {
                if o.is_folder() {
                    folders.push((folder.to_string(), o.filename));
                } else {
                    targets.push((folder.to_string(), o.filename));
                }
            }
        }
        println!(
            "  probe files found: {}, probe folders: {}",
            targets.len(),
            folders.len()
        );
        for st in stamps {
            let mine = |list: &[(String, String)]| -> Vec<String> {
                list.iter()
                    .filter(|(_, n)| crate::names::matches_stamp(n, st))
                    .map(|(f, n)| format!("{f}/{n}"))
                    .collect()
            };
            let (files, dirs) = (mine(&targets), mine(&folders));
            println!(
                "  stamp {st}: {} file(s), {} folder(s)",
                files.len(),
                dirs.len()
            );
            for f in files {
                println!("    file   {f}");
            }
            for d in dirs {
                println!("    folder {d}/ (with the files in it)");
            }
        }
    }

    let mut deleted = 0;
    for (folder, name) in &targets {
        if folder.is_empty() {
            return Err(refuse(format!(
                "{name:?}: give the folder too, e.g. Music/{name}"
            )));
        }
        let dir = resolve_folder(&storage, folder, opts).await?;
        let hits = find_in_folder(&storage, dir.handle, name, opts).await?;
        if hits.is_empty() {
            println!("  {folder}/{name}: not on the watch");
            continue;
        }
        for o in hits {
            // Guard 2 runs inside, on the name the watch reports for this handle.
            delete_probe_object(&storage, o.handle, opts).await?;
            deleted += 1;
        }
        let left = find_in_folder(&storage, dir.handle, name, opts).await?;
        println!(
            "  {folder}/{name}: {}",
            if left.is_empty() {
                "gone from the listing"
            } else {
                "STILL LISTED"
            }
        );
    }
    for (folder, name) in &folders {
        let dir = resolve_folder(&storage, folder, opts).await?;
        let list = step(
            &format!("list {folder}/"),
            opts.timeout * 4,
            storage.list_objects(Some(dir.handle)),
        )
        .await?;
        for o in list
            .into_iter()
            .filter(|o| o.is_folder() && o.filename == *name)
        {
            // The guards run inside, on what the watch reports for the folder and each file.
            deleted += delete_probe_folder(&storage, o.handle, opts).await?;
        }
        let left = list_has(&storage, dir.handle, name, opts).await?;
        println!(
            "  {folder}/{name}/: {}",
            if left {
                "STILL LISTED"
            } else {
                "gone from the listing"
            }
        );
    }
    if !stamps.is_empty() {
        println!("  other gmm-probe-* names still on the watch (left alone):");
        let mut n = 0;
        for folder in ["Music", "Podcasts", "Audiobooks"] {
            let Ok(dir) = resolve_folder(&storage, folder, opts).await else {
                continue;
            };
            let list = step(
                &format!("list {folder}/"),
                opts.timeout * 4,
                storage.list_objects(Some(dir.handle)),
            )
            .await?;
            for o in list
                .iter()
                .filter(|o| o.filename.starts_with(crate::names::PREFIX))
            {
                n += 1;
                println!(
                    "    {folder}/{}{}",
                    o.filename,
                    if o.is_folder() { "/" } else { "" }
                );
            }
        }
        if n == 0 {
            println!("    none");
        }
    }
    let after = space_now(&dev, "after", opts).await?;
    println!(
        "  free space change: +{} bytes after {} delete(s)",
        after as i128 - before as i128,
        deleted
    );
    println!("  events after the delete:");
    drain_events(&dev, EVENT_WAIT).await;
    let _ = dev.close().await;
    println!();
    println!("next: unplug and check the track is gone from the watch menus (no ghost entry).");
    Ok(())
}

/// Whether `folder` lists an object named `name` (file or folder).
async fn list_has(
    storage: &mtp_rs::mtp::Storage,
    folder: mtp_rs::mtp::ObjectHandle,
    name: &str,
    opts: &Opts,
) -> Result<bool> {
    let list = step(
        "list folder",
        opts.timeout * 4,
        storage.list_objects(Some(folder)),
    )
    .await?;
    Ok(list.iter().any(|o| o.filename == name))
}

struct Case {
    id: &'static str,
    tag: &'static str,
    folder: &'static str,
    genre: Option<&'static str>,
    kind: Kind,
}

pub async fn category_test(opts: &Opts, with_m4b: bool) -> Result<()> {
    let mut cases = vec![
        Case {
            id: "A",
            tag: "cat-a-genre-podcast-in-music",
            folder: "Music",
            genre: Some("Podcast"),
            kind: Kind::Mp3,
        },
        Case {
            id: "B",
            tag: "cat-b-genre-rock-in-podcasts",
            folder: "Podcasts",
            genre: Some("Rock"),
            kind: Kind::Mp3,
        },
        Case {
            id: "C",
            tag: "cat-c-no-genre-in-audiobooks",
            folder: "Audiobooks",
            genre: None,
            kind: Kind::Mp3,
        },
        Case {
            id: "D",
            tag: "cat-d-genre-audiobook-in-music",
            folder: "Music",
            genre: Some("Audiobook"),
            kind: Kind::Mp3,
        },
    ];
    if with_m4b {
        cases.push(Case {
            id: "E",
            tag: "cat-e-m4b-no-genre-in-music",
            folder: "Music",
            genre: None,
            kind: Kind::M4b,
        });
    }
    let stamp = stamp_now();
    let album = format!("gmm-probe category {stamp}");
    let tmp = tempfile::tempdir()?;
    let mut files = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let ext = match c.kind {
            Kind::Mp3 => "mp3",
            Kind::M4b => "m4b",
        };
        let name = ProbeName::new(&stamp, c.tag, ext);
        let title = format!(
            "gmm-probe {}: genre {}, in {}{}",
            c.id,
            c.genre.unwrap_or("none"),
            c.folder,
            if ext == "m4b" { ", .m4b" } else { "" }
        );
        let local = crate::watch::timed(&format!("generate case {} with ffmpeg", c.id), || {
            audio::generate(
                tmp.path(),
                name.as_str(),
                c.kind,
                20,
                64,
                &Tags {
                    title: &title,
                    album: &album,
                    genre: c.genre,
                    track: Some(i as u32 + 1),
                },
            )
        })?;
        files.push((c, name, title, local));
    }

    let dev = open_mtp(opts).await?;
    let storage = first_storage(&dev, opts).await?;
    for folder in ["Music", "Podcasts", "Audiobooks"] {
        resolve_folder(&storage, folder, opts).await?;
    }
    for (c, name, _, local) in &files {
        let dir = resolve_folder(&storage, c.folder, opts).await?;
        send_probe_file(&storage, Some(dir.handle), name, local, opts).await?;
        let n = find_in_folder(&storage, dir.handle, name.as_str(), opts)
            .await?
            .len();
        println!(
            "  case {}: {} in {}/ -> listed {}x",
            c.id, name, c.folder, n
        );
    }
    let _ = dev.close().await;

    println!();
    println!("Unplug the watch, wait for it to index, then fill in where each title shows up");
    println!("(Music / Podcasts / Audiobooks / not at all), and whether it resumes or skips 30 s:");
    println!();
    println!("| case | file in | genre tag | title on the watch | shows up under | notes |");
    println!("|---|---|---|---|---|---|");
    for (c, _, title, _) in &files {
        println!(
            "| {} | {}/ | {} | {} |  |  |",
            c.id,
            c.folder,
            c.genre.unwrap_or("none"),
            title
        );
    }
    println!();
    println!("Clean up later with: gmm-probe delete-test --all-probe-files");
    Ok(())
}

pub async fn overwrite_test(
    opts: &Opts,
    folder: &str,
    after_delete: bool,
    confirmed: bool,
) -> Result<()> {
    if !confirmed {
        return Err(refuse(
            "overwrite-test can make one file name unusable on the watch until a factory reset \
             (research check 9). Run it only on purpose, with --yes-burn-a-name",
        ));
    }
    let stamp = stamp_now();
    let name = ProbeName::new(&stamp, "overwrite", "mp3");
    let tmp = tempfile::tempdir()?;
    let title = format!("gmm-probe overwrite {stamp}");
    let v1 = tmp.path().join("v1");
    let v2 = tmp.path().join("v2");
    std::fs::create_dir_all(&v1)?;
    std::fs::create_dir_all(&v2)?;
    // Two versions of different length, so the size tells which one the watch kept.
    let f1 = audio::generate(
        &v1,
        name.as_str(),
        Kind::Mp3,
        5,
        128,
        &Tags {
            title: &title,
            album: "gmm-probe",
            genre: None,
            track: Some(1),
        },
    )?;
    let f2 = audio::generate(
        &v2,
        name.as_str(),
        Kind::Mp3,
        9,
        128,
        &Tags {
            title: &title,
            album: "gmm-probe",
            genre: None,
            track: Some(2),
        },
    )?;
    println!(
        "  version 1: {} B, version 2: {} B",
        std::fs::metadata(&f1)?.len(),
        std::fs::metadata(&f2)?.len()
    );

    let dev = open_mtp(opts).await?;
    let storage = first_storage(&dev, opts).await?;
    let dir = resolve_folder(&storage, folder, opts).await?;
    if !find_in_folder(&storage, dir.handle, name.as_str(), opts)
        .await?
        .is_empty()
    {
        return Err(refuse(format!("{name} already exists")));
    }
    let show = |label: &str, list: &[mtp_rs::mtp::ObjectInfo]| {
        println!("  after {label}: {} object(s) named {name}", list.len());
        for o in list {
            println!("    handle {:#x} size {} B", o.handle.0, o.size);
        }
    };
    let r1 = send_probe_file(&storage, Some(dir.handle), &name, &f1, opts).await?;
    show(
        "send 1",
        &find_in_folder(&storage, dir.handle, name.as_str(), opts).await?,
    );
    if after_delete {
        delete_probe_object(&storage, r1.handle, opts).await?;
        show(
            "delete",
            &find_in_folder(&storage, dir.handle, name.as_str(), opts).await?,
        );
    }
    match send_probe_file(&storage, Some(dir.handle), &name, &f2, opts).await {
        Ok(r2) => println!("  send 2 answered OK, handle {:#x}", r2.handle.0),
        Err(e) => println!("  send 2 failed: {e}"),
    }
    show(
        "send 2",
        &find_in_folder(&storage, dir.handle, name.as_str(), opts).await?,
    );
    println!("  events:");
    drain_events(&dev, EVENT_WAIT).await;
    let _ = dev.close().await;
    println!();
    println!("Unplug. Does \"{title}\" show on the watch? Which length (5 s = v1, 9 s = v2)?");
    println!(
        "Replug and run `gmm-probe tree`: is {}/{} still listed? Note it all.",
        folder, name
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn opts_for(dir: &Path) -> Opts {
        Opts {
            timeout: Duration::from_secs(10),
            virtual_dir: Some(dir.into()),
            use_prop_list: true,
        }
    }

    fn probe_names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("gmm-probe-"))
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn all_probe_files_removes_a_probe_folder_with_its_tracks_and_the_lists() {
        let dir = tempfile::tempdir().unwrap();
        crate::watch::seed_virtual(dir.path()).unwrap();
        let music = dir.path().join("Music");
        let pl = music.join("gmm-probe-20261213-220000-pl");
        std::fs::create_dir_all(&pl).unwrap();
        for f in ["one.mp3", "two.mp3", "three.mp3"] {
            std::fs::write(pl.join(f), b"virtual only").unwrap();
        }
        std::fs::write(music.join("gmm-probe-20261213-220000-pl-A.m3u8"), b"x\n").unwrap();
        std::fs::write(music.join("gmm-probe-20261213-220000-pl-D.pla"), b"").unwrap();
        std::fs::create_dir_all(music.join("Album")).unwrap();
        std::fs::write(music.join("Album/one.mp3"), b"not ours").unwrap();
        std::fs::write(music.join("song.mp3"), b"not ours").unwrap();

        delete_test(&opts_for(dir.path()), &[], true, &[])
            .await
            .unwrap();

        assert_eq!(probe_names_in(&music), Vec::<String>::new());
        assert!(music.join("Album/one.mp3").exists());
        assert!(music.join("song.mp3").exists());
    }

    /// Two playlist runs, two older `-cat-` files and a look-alike name.
    fn seed_two_runs(dir: &Path) -> std::path::PathBuf {
        crate::watch::seed_virtual(dir).unwrap();
        let music = dir.join("Music");
        let pl = music.join("gmm-probe-20261213-221045-pl");
        std::fs::create_dir_all(&pl).unwrap();
        for f in ["one.mp3", "two.mp3", "three.mp3"] {
            std::fs::write(pl.join(f), b"virtual only").unwrap();
        }
        for f in [
            "gmm-probe-20261213-221045-pl-A.m3u8",
            "gmm-probe-20261213-221045-pl-B.m3u8",
            "gmm-probe-20261213-221045-pl-C.m3u",
        ] {
            std::fs::write(music.join(f), b"x\n").unwrap();
        }
        let pl2 = music.join("gmm-probe-20261213-225044-pl2");
        std::fs::create_dir_all(&pl2).unwrap();
        for f in [
            "01 With Space.mp3",
            "04 Mot\u{f6}rhead \u{c7}a va.mp3",
            "05 A Very Long Track Name With Filler Words To See How The Watch Copes With Long File Names In Its Playlists Too, Ok.mp3",
        ] {
            std::fs::write(pl2.join(f), b"virtual only").unwrap();
        }
        for f in [
            "gmm-probe-20261213-225044-pl2-N.m3u8",
            "gmm-probe-20261213-225044-pl2-R.m3u8",
        ] {
            std::fs::write(music.join(f), b"x\n").unwrap();
        }
        std::fs::write(
            music.join("gmm-probe-20261210-234017-cat-a-genre-podcast-in-music.mp3"),
            b"older",
        )
        .unwrap();
        std::fs::write(
            dir.join("Podcasts/gmm-probe-20261210-234017-cat-b-genre-rock-in-podcasts.mp3"),
            b"older",
        )
        .unwrap();
        std::fs::write(music.join("gmm-probe-20261213-2210450-lookalike.mp3"), b"x").unwrap();
        music
    }

    #[tokio::test]
    async fn stamps_remove_their_runs_and_leave_every_other_probe_file() {
        let dir = tempfile::tempdir().unwrap();
        let music = seed_two_runs(dir.path());
        let stamps = ["20261213-221045".to_string(), "20261213-225044".to_string()];

        delete_test(&opts_for(dir.path()), &[], false, &stamps)
            .await
            .unwrap();

        assert_eq!(
            probe_names_in(&music),
            [
                "gmm-probe-20261210-234017-cat-a-genre-podcast-in-music.mp3",
                "gmm-probe-20261213-2210450-lookalike.mp3",
            ]
        );
        assert_eq!(
            probe_names_in(&dir.path().join("Podcasts")),
            ["gmm-probe-20261210-234017-cat-b-genre-rock-in-podcasts.mp3"]
        );
    }

    #[tokio::test]
    async fn an_invalid_stamp_is_refused_and_nothing_is_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let music = seed_two_runs(dir.path());
        let before = probe_names_in(&music);
        for bad in ["2026", "20261213-2210450", "20261213-221045-pl", ""] {
            let err = delete_test(
                &opts_for(dir.path()),
                &[],
                false,
                &["20261213-225044".to_string(), bad.to_string()],
            )
            .await
            .unwrap_err();
            assert!(
                err.downcast_ref::<crate::transfer::GuardRefusal>()
                    .is_some(),
                "{bad:?}: {err}"
            );
        }
        assert_eq!(probe_names_in(&music), before);
        let both = delete_test(
            &opts_for(dir.path()),
            &["Music/gmm-probe-20261213-225044-pl2-N.m3u8".to_string()],
            false,
            &["20261213-225044".to_string()],
        )
        .await;
        assert!(both.is_err(), "--stamp with paths must be refused");
        let with_all = delete_test(
            &opts_for(dir.path()),
            &[],
            true,
            &["20261213-225044".to_string()],
        )
        .await;
        assert!(
            with_all.is_err(),
            "--stamp with --all-probe-files must be refused"
        );
        assert_eq!(probe_names_in(&music), before);
    }
}
