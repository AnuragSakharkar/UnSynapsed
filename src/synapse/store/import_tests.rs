//! Exercise setup and the device importer through a complete LevelDB log.
use super::*;
use crate::{catalog::PRODUCTS, model::Library, synapse::profiles};
use serde_json::json;

fn number(out: &mut Vec<u8>, mut n: usize) {
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

fn bytes(out: &mut Vec<u8>, data: &[u8]) {
    number(out, data.len());
    out.extend(data);
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn key(store: u8, path: &str) -> Vec<u8> {
    let mut k = vec![0, 1, store, 1, 1];
    number(&mut k, path.encode_utf16().count());
    k.extend(utf16(path));
    k
}

fn log(data: &[u8]) -> Vec<u8> {
    assert!(data.len() < 32768 - 7);
    let crc = crc32c::crc32c_append(crc32c::crc32c(&[1]), data)
        .rotate_right(15)
        .wrapping_add(0xa282ead8);
    let mut record = crc.to_le_bytes().to_vec();
    record.extend((data.len() as u16).to_le_bytes());
    record.push(1);
    record.extend(data);
    record
}

fn database(dir: &Path, broken: bool) -> Result<()> {
    fs::create_dir(dir)?;
    fs::write(dir.join("CURRENT"), "MANIFEST-000001\n")?;
    fs::write(dir.join("MANIFEST-000001"), log(&[2, 2]))?;
    let mut rows = vec![
        (vec![0, 1, 0, 0, 50, 1, 0], utf16("nodes")),
        (vec![0, 1, 0, 0, 50, 2, 0], utf16("macros")),
    ];
    for i in 0..30 {
        let path = format!("/devices/{i:02}");
        let mut doc = b"\x01\xff\x14\xff\x0foS\x04pathS".to_vec();
        bytes(&mut doc, path.as_bytes());
        doc.extend(b"{\x01");
        rows.push((key(1, &path), doc));
    }
    if broken {
        rows.push((
            key(1, "/devices/bad"),
            b"\x01\xff\x14\x00/devices/".to_vec(),
        ));
    }
    let path = "/account/devices/167/profiles/";
    let mut index = b"\xff\x14\xff\x0foS\x04pathS".to_vec();
    bytes(&mut index, path.as_bytes());
    index.extend(b"S\x06commonoS\x08itemsMapoS\x02idT{\x01{\x01{\x02");
    let mut compressed = vec![1, 255, 17, 2];
    compressed.extend(snap::raw::Encoder::new().compress_vec(&index)?);
    rows.push((key(1, path), compressed));
    let profile = json!({"guid":"id","name":"Test","mappings":[],
        "sidePanelMappings":{"12ButtonSide":[{"inputID":"KEY_2","outputType":"macroGroup",
        "macroGroup":{"guid":"g","macroPlaybackOption":"Once","repeatCount":2}}]}});
    let mut doc = b"\x01\xff\x14\xff\x0foS\x04pathS".to_vec();
    let path = format!("{path}id");
    bytes(&mut doc, path.as_bytes());
    doc.extend(b"S\x06commonoS\x04bodyS");
    bytes(
        &mut doc,
        json!({"payload":profile.to_string()})
            .to_string()
            .as_bytes(),
    );
    doc.extend(b"{\x01{\x02");
    rows.push((key(1, &path), doc));

    // A compressed value stored in Chromium's sibling blob directory.
    let mut blob = vec![255, 17, 2];
    blob.extend(snap::raw::Encoder::new().compress_vec(
        b"\xff\x14\xff\x0foS\x04guidS\x01gS\x04nameS\x05NamedS\x09appEngineoS\x06eventsa\x01I\x00oS\x04typeS\x05delayS\x02msU\x14{\x02@\x01\x01{\x01{\x03"
    )?);
    let file = dir.with_extension("blob").join("1/01/123");
    fs::create_dir_all(file.parent().unwrap())?;
    fs::write(file, &blob)?;
    let mut wrapper = vec![1, 255, 17, 1];
    number(&mut wrapper, blob.len());
    wrapper.push(0);
    rows.push((key(2, "g"), wrapper));
    let mut reference = key(2, "g");
    reference[3] = 3;
    let mut meta = vec![0];
    number(&mut meta, 0x123);
    let mime = "application/vnd.blink-idb-value-wrapper";
    number(&mut meta, mime.len());
    meta.extend(utf16(mime));
    number(&mut meta, blob.len());
    rows.push((reference, meta));

    let mut batch = 1u64.to_le_bytes().to_vec();
    batch.extend((rows.len() as u32).to_le_bytes());
    for (k, v) in rows {
        batch.push(1);
        bytes(&mut batch, &k);
        bytes(&mut batch, &v);
    }
    fs::write(dir.join("000002.log"), log(&batch))?;
    Ok(())
}

#[test]
fn setup_and_device_import_keep_bindings_after_record_31() -> Result<()> {
    for broken in [false, true] {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("test.indexeddb.leveldb");
        database(&dir, broken)?;
        let lib = Library::default();
        for (out, report) in [
            profiles::welcome(&dir, &lib, true, true)?,
            profiles::import(&dir, &lib)?,
            profiles::import_buttons(&dir, &PRODUCTS[&167], &lib)?,
        ] {
            assert_eq!(out.macros.len(), 1);
            assert_eq!(
                out.products[&167].entries["Test"][0]["side-3-KEY_2"]
                    .name
                    .as_deref(),
                Some("Named")
            );
            assert_eq!(
                report.contains("Skipped device profile record 31"),
                broken,
                "{report}"
            );
        }
        let (out, report) = profiles::welcome(&dir, &lib, false, true)?;
        assert_eq!(out.macros.len(), 1);
        assert!(out.products.is_empty() && !report.contains("device profile record"));
    }
    Ok(())
}

#[test]
fn missing_or_mismatched_blobs_and_broken_logs_are_reported() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("test.indexeddb.leveldb");
    database(&dir, false)?;
    let file = dir.with_extension("blob").join("1/01/123");
    fs::write(&file, [0])?;
    let error = profiles::import(&dir, &Library::default()).unwrap_err();
    assert!(format!("{error:#}").contains("Incorrect Synapse blob size"));
    fs::remove_file(file)?;
    let error = profiles::welcome(&dir, &Library::default(), false, true).unwrap_err();
    assert!(format!("{error:#}").contains(".indexeddb.blob"));
    let path = dir.join("000002.log");
    let mut data = fs::read(&path)?;
    data[0] ^= 1;
    fs::write(path, data)?;
    let error = profiles::import(&dir, &Library::default()).unwrap_err();
    assert!(format!("{error:#}").contains("checksum failed"));
    Ok(())
}
