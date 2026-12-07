//! `info`: model, firmware, supported operations, events, formats, the object properties per
//! audio format (is 0xDC91 Use Count there?), and storages. Check 2. The serial is masked.

use crate::props::{is_play_state, parse_prop_desc_head, parse_u16_array, prop_name, type_name};
use crate::watch::{human_bytes, mask, open_ptp, secs, Opts};
use anyhow::Result;
use mtp_rs::ptp::{ObjectFormatCode, OperationCode, PtpSession, ResponseCode, StorageId};
use std::time::Instant;

const KEY_OPS: &[(u16, &str)] = &[
    (0x1005, "GetStorageInfo (free space)"),
    (0x1007, "GetObjectHandles (list)"),
    (0x100B, "DeleteObject"),
    (0x100C, "SendObjectInfo"),
    (0x100D, "SendObject"),
    (0x101B, "GetPartialObject"),
    (0x95C1, "GetPartialObject64"),
    (0x9801, "GetObjectPropsSupported"),
    (0x9802, "GetObjectPropDesc"),
    (0x9803, "GetObjectPropValue"),
    (0x9804, "SetObjectPropValue"),
    (0x9805, "GetObjectPropList"),
    (0x9806, "SetObjectPropList"),
    (0x9808, "SendObjectPropList"),
    (0x95C4, "BeginEditObject (windowed upload)"),
];

/// Audio and playlist formats worth asking about.
const AUDIO_FORMATS: &[u16] = &[
    0x3009, 0x3008, 0xB903, 0xB982, 0xB984, 0x300C, 0xB901, 0xBA11, 0xBA05, 0x3000,
];

pub async fn run(opts: &Opts) -> Result<()> {
    let (session, di) = open_ptp(opts).await?;

    println!();
    println!("device");
    println!("  manufacturer:     {}", di.manufacturer);
    println!("  model:            {}", di.model);
    println!("  firmware:         {}", di.device_version);
    println!("  serial:           {}", mask(&di.serial_number));
    println!("  PTP version:      {}", di.standard_version);
    println!(
        "  vendor extension: id {:#x}, version {}, {:?}",
        di.vendor_extension_id, di.vendor_extension_version, di.vendor_extension_desc
    );
    println!("  functional mode:  {:#06x}", di.functional_mode);

    let ops: Vec<u16> = di
        .operations_supported
        .iter()
        .map(|o| u16::from(*o))
        .collect();
    println!();
    println!("operations ({} supported)", ops.len());
    for (code, label) in KEY_OPS {
        println!(
            "  {:#06x} {:<36} {}",
            code,
            label,
            if ops.contains(code) { "yes" } else { "NO" }
        );
    }
    let vendor: Vec<String> = ops
        .iter()
        .filter(|c| **c >= 0x9000 && **c < 0x9100)
        .map(|c| format!("{c:#06x}"))
        .collect();
    println!(
        "  vendor operations (not called): {}",
        if vendor.is_empty() {
            "none".into()
        } else {
            vendor.join(" ")
        }
    );
    let mut all: Vec<String> = di
        .operations_supported
        .iter()
        .map(|o| format!("{:#06x} {:?}", u16::from(*o), o))
        .collect();
    all.sort();
    println!("  all: {}", all.join(", "));

    println!();
    println!(
        "events: {}",
        list(
            di.events_supported
                .iter()
                .map(|e| format!("{:#06x} {:?}", u16::from(*e), e))
        )
    );
    println!(
        "device properties: {}",
        list(
            di.device_properties_supported
                .iter()
                .map(|p| format!("{p:#06x}"))
        )
    );
    println!(
        "playback formats: {}",
        list(
            di.playback_formats
                .iter()
                .map(|f| format!("{:#06x} {:?}", u16::from(*f), f))
        )
    );
    println!(
        "capture formats: {}",
        list(
            di.capture_formats
                .iter()
                .map(|f| format!("{:#06x} {:?}", u16::from(*f), f))
        )
    );

    println!();
    println!("object properties per audio format (* = could carry a listened signal)");
    let mut use_count_seen = false;
    let playback: Vec<u16> = di.playback_formats.iter().map(|f| u16::from(*f)).collect();
    for fmt in AUDIO_FORMATS
        .iter()
        .filter(|f| playback.contains(f) || **f == 0x3009)
    {
        let t = Instant::now();
        match supported_props(&session, *fmt).await {
            Ok(props) => {
                println!(
                    "  format {:#06x} {:?}: {} properties ({})",
                    fmt,
                    ObjectFormatCode::from(*fmt),
                    props.len(),
                    secs(t.elapsed())
                );
                for p in props {
                    let desc = prop_desc(&session, p, *fmt).await;
                    let star = if is_play_state(p) { "*" } else { " " };
                    use_count_seen |= p == 0xDC91;
                    match desc {
                        Some((_, dt, gs)) => println!(
                            "   {star} {p:#06x} {:<34} {:<8} {}",
                            prop_name(p),
                            type_name(dt),
                            if gs == 1 { "get/set" } else { "read-only" }
                        ),
                        None => {
                            println!("   {star} {p:#06x} {:<34} (no description)", prop_name(p))
                        }
                    }
                }
            }
            Err(e) => println!(
                "  format {:#06x}: GetObjectPropsSupported not answered: {e}",
                fmt
            ),
        }
    }
    println!(
        "  0xDC91 UseCount advertised: {}",
        if use_count_seen {
            "YES"
        } else {
            "no (or the watch did not answer GetObjectPropsSupported)"
        }
    );

    println!();
    println!("storages");
    let t = Instant::now();
    let ids = session.get_storage_ids().await?;
    println!(
        "  [{:>10}] ok    GetStorageIDs: {:?}",
        secs(t.elapsed()),
        ids.iter()
            .map(|s| format!("{:#010x}", s.0))
            .collect::<Vec<_>>()
    );
    for id in ids {
        storage_block(&session, id).await;
    }
    let _ = session.close().await;
    Ok(())
}

fn list(it: impl Iterator<Item = String>) -> String {
    let v: Vec<String> = it.collect();
    if v.is_empty() {
        "none".into()
    } else {
        v.join(", ")
    }
}

pub async fn supported_props(session: &PtpSession, fmt: u16) -> Result<Vec<u16>, String> {
    let (resp, data) = session
        .execute_with_receive(OperationCode::GetObjectPropsSupported, &[u32::from(fmt)])
        .await
        .map_err(|e| e.to_string())?;
    if resp.code != ResponseCode::Ok {
        return Err(format!("{:?}", resp.code));
    }
    parse_u16_array(&data).ok_or_else(|| "unparseable answer".into())
}

pub async fn prop_desc(session: &PtpSession, prop: u16, fmt: u16) -> Option<(u16, u16, u8)> {
    let (resp, data) = session
        .execute_with_receive(
            OperationCode::GetObjectPropDesc,
            &[u32::from(prop), u32::from(fmt)],
        )
        .await
        .ok()?;
    if resp.code != ResponseCode::Ok {
        return None;
    }
    parse_prop_desc_head(&data)
}

async fn storage_block(session: &PtpSession, id: StorageId) {
    let t = Instant::now();
    match session.get_storage_info(id).await {
        Ok(s) => {
            println!(
                "  [{:>10}] ok    GetStorageInfo {:#010x}",
                secs(t.elapsed()),
                id.0
            );
            println!("    description:   {:?}", s.description);
            println!("    volume id:     {}", mask(&s.volume_identifier));
            println!(
                "    type / fs:     {:?} / {:?}, access {:?}",
                s.storage_type, s.filesystem_type, s.access_capability
            );
            println!("    capacity:      {}", human_bytes(s.max_capacity));
            println!("    free:          {}", human_bytes(s.free_space_bytes));
            println!("    free objects:  {:#x}", s.free_space_objects);
        }
        Err(e) => println!("  GetStorageInfo {:#010x} failed: {e}", id.0),
    }
}
