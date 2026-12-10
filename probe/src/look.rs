//! Read-only commands on the high-level API: `tree` (check 3), `space` (check 11),
//! `media-folders` (check 4).

use crate::identity::{extract_media_folders, is_identity_file};
use crate::watch::{
    first_storage, fmt_date, human_bytes, open_mtp, resolve_folder, secs, step, Opts,
};
use anyhow::{anyhow, Result};
use mtp_rs::mtp::{MtpDevice, ObjectHandle, Storage};
use std::collections::BTreeSet;
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    pub path: String,
    pub folder: bool,
    pub size: u64,
    pub format: u16,
    pub created: String,
    pub modified: String,
}

pub fn is_system_folder(name: &str) -> bool {
    name.eq_ignore_ascii_case("GARMIN")
}

/// Walk a folder recursively (one `list_objects` per folder).
pub async fn walk(
    storage: &Storage,
    root: Option<ObjectHandle>,
    prefix: &str,
    opts: &Opts,
) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    let mut todo = vec![(root, prefix.to_string())];
    while let Some((h, p)) = todo.pop() {
        let list = step(
            &format!("list {}", if p.is_empty() { "/" } else { &p }),
            opts.timeout * 4,
            storage.list_objects(h),
        )
        .await?;
        for o in list {
            let path = if p.is_empty() {
                o.filename.clone()
            } else {
                format!("{p}/{}", o.filename)
            };
            if o.is_folder() {
                todo.push((Some(o.handle), path.clone()));
            }
            out.push(Entry {
                path,
                folder: o.is_folder(),
                size: o.size,
                format: o.format.code(),
                created: fmt_date(&o.created),
                modified: fmt_date(&o.modified),
            });
        }
    }
    out.sort();
    Ok(out)
}

fn print_entries(entries: &[Entry]) {
    for e in entries {
        let depth = e.path.matches('/').count();
        let name = e.path.rsplit('/').next().unwrap_or(&e.path);
        if e.folder {
            println!("    {}{name}/", "  ".repeat(depth));
        } else {
            println!(
                "    {}{name}  {} B  fmt {:#06x}  created {}  modified {}",
                "  ".repeat(depth),
                e.size,
                e.format,
                e.created,
                e.modified
            );
        }
    }
}

async fn media_listing(
    dev: &MtpDevice,
    opts: &Opts,
) -> Result<(Vec<Entry>, Vec<mtp_rs::mtp::ObjectInfo>)> {
    let storage = first_storage(dev, opts).await?;
    let root = step("list root", opts.timeout * 4, storage.list_objects(None)).await?;
    let mut all = Vec::new();
    for f in root
        .iter()
        .filter(|o| o.is_folder() && !is_system_folder(&o.filename))
    {
        all.extend(walk(&storage, Some(f.handle), &f.filename, opts).await?);
    }
    Ok((all, root))
}

pub async fn tree(opts: &Opts, compare: bool) -> Result<()> {
    let dev = open_mtp(opts).await?;
    let storage = first_storage(&dev, opts).await?;
    println!();
    println!("storage {:?}", storage.info().description);
    let t = Instant::now();
    let (entries, root) = media_listing(&dev, opts).await?;
    let walk_time = t.elapsed();

    println!();
    println!("root ({} objects)", root.len());
    for o in &root {
        println!(
            "  {} {:<24} {:>12} B  modified {}",
            if o.is_folder() { "D" } else { "F" },
            o.filename,
            o.size,
            fmt_date(&o.modified)
        );
    }
    if let Some(g) = root
        .iter()
        .find(|o| o.is_folder() && is_system_folder(&o.filename))
    {
        let list = step(
            "list GARMIN (names only, one level)",
            opts.timeout * 4,
            storage.list_objects(Some(g.handle)),
        )
        .await?;
        println!();
        println!(
            "{}/ (one level, names only; contents are not read)",
            g.filename
        );
        for o in list {
            println!("  {} {}", if o.is_folder() { "D" } else { "F" }, o.filename);
        }
    }
    for top in root
        .iter()
        .filter(|o| o.is_folder() && !is_system_folder(&o.filename))
    {
        let mine: Vec<Entry> = entries
            .iter()
            .filter(|e| e.path.split('/').next() == Some(top.filename.as_str()))
            .cloned()
            .collect();
        let files = mine.iter().filter(|e| !e.folder).count();
        let bytes: u64 = mine.iter().filter(|e| !e.folder).map(|e| e.size).sum();
        println!();
        println!(
            "{}/  ({} files, {} folders, {})",
            top.filename,
            files,
            mine.len() - files,
            human_bytes(bytes)
        );
        print_entries(&mine);
    }
    println!();
    println!(
        "walked {} objects outside GARMIN/ in {} (GetObjectPropList listing path {})",
        entries.len(),
        secs(walk_time),
        if opts.use_prop_list { "allowed" } else { "off" }
    );
    let _ = dev.close().await;
    // The storage keeps the USB claim alive; a second open in this process is refused
    // ("held exclusively by another process") until it is gone.
    drop(storage);

    if compare {
        println!();
        println!(
            "compare: listing again with the GetObjectPropList path {}",
            if opts.use_prop_list { "off" } else { "on" }
        );
        let other = Opts {
            use_prop_list: !opts.use_prop_list,
            ..opts.clone()
        };
        let dev2 = open_mtp(&other).await?;
        let t = Instant::now();
        let (entries2, _) = media_listing(&dev2, &other).await?;
        println!("  second walk took {}", secs(t.elapsed()));
        let a: BTreeSet<_> = entries
            .iter()
            .map(|e| (&e.path, e.folder, e.size, &e.modified))
            .collect();
        let b: BTreeSet<_> = entries2
            .iter()
            .map(|e| (&e.path, e.folder, e.size, &e.modified))
            .collect();
        if a == b {
            println!(
                "  SAME: both listing paths agree on {} objects (path, kind, size, modified)",
                a.len()
            );
        } else {
            println!("  DIFFERENT listings:");
            for x in a.difference(&b) {
                println!("    only first:  {x:?}");
            }
            for x in b.difference(&a) {
                println!("    only second: {x:?}");
            }
        }
        let _ = dev2.close().await;
    }
    Ok(())
}

pub async fn print_space(storage: &Storage, label: &str) {
    let i = storage.info();
    println!(
        "  space {label}: free {} of {} (used {})",
        human_bytes(i.free_space),
        human_bytes(i.total_capacity),
        human_bytes(i.total_capacity.saturating_sub(i.free_space))
    );
}

/// Re-read storage info and print it. Returns free bytes.
pub async fn space_now(dev: &MtpDevice, label: &str, opts: &Opts) -> Result<u64> {
    let s = first_storage(dev, opts).await?;
    print_space(&s, label).await;
    Ok(s.info().free_space)
}

pub async fn space(opts: &Opts) -> Result<()> {
    let dev = open_mtp(opts).await?;
    let storages = step(
        "GetStorageIDs + GetStorageInfo",
        opts.timeout,
        dev.storages(),
    )
    .await?;
    for s in &storages {
        let i = s.info();
        println!();
        println!("storage {:#010x} {:?}", i.id.0, i.description);
        println!("  capacity:  {}", human_bytes(i.total_capacity));
        println!("  free:      {}", human_bytes(i.free_space));
        println!(
            "  used:      {}",
            human_bytes(i.total_capacity.saturating_sub(i.free_space))
        );
        println!(
            "  writable:  {}, type {:?}, fs {:?}",
            i.is_writable, i.storage_type, i.filesystem_type
        );
    }
    println!();
    println!("Compare with the watch's own storage screen and write both numbers down.");
    let _ = dev.close().await;
    Ok(())
}

/// The only reader of the identity file. Its bytes stay in memory; only media entries print.
pub async fn media_folders(opts: &Opts) -> Result<()> {
    let dev = open_mtp(opts).await?;
    let storage = first_storage(&dev, opts).await?;
    let garmin = resolve_folder(&storage, "GARMIN", opts).await?;
    let list = step(
        "list GARMIN/",
        opts.timeout * 4,
        storage.list_objects(Some(garmin.handle)),
    )
    .await?;
    let file = list
        .into_iter()
        .find(|o| o.is_file() && is_identity_file(&o.filename))
        .ok_or_else(|| anyhow!("GARMIN/GarminDevice.xml not found"))?;
    let bytes = step(
        "read GARMIN/GarminDevice.xml into memory",
        opts.timeout * 2,
        storage.download_to_vec(file.handle),
    )
    .await?;
    println!(
        "  read {} bytes (kept in memory only, never printed or written)",
        bytes.len()
    );
    let m = extract_media_folders(bytes)?;
    println!();
    println!(
        "declared media folders ({} media entries; {} other entries dropped unread)",
        m.media.len(),
        m.other_data_types
    );
    for d in &m.media {
        println!("  {}", d.name);
        for f in &d.files {
            println!(
                "    path {:<20} extension {:<6} direction {}",
                f.path.as_deref().unwrap_or("-"),
                f.extension.as_deref().unwrap_or("-"),
                f.direction.as_deref().unwrap_or("-")
            );
        }
    }
    let _ = dev.close().await;
    Ok(())
}
