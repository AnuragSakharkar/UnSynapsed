//! Match input sysnames to this USB arrival before asking a compositor
//! about a pointer or opening one of the selected input nodes.
use super::{Unit, linux_usb};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub(crate) fn hid(unit: Unit, path: &Path) -> Option<&Path> {
    let prefix = format!("0003:1532:{:04X}.", unit.pid);
    let hid = path.ancestors().find(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|s| s.starts_with(&prefix))
    })?;
    (linux_usb(hid.parent()?.parent()?) == Some(unit)).then_some(hid)
}

/// Only sysfs metadata. Never open /dev/input to display mouse preferences.
pub(crate) fn events(unit: Unit) -> anyhow::Result<BTreeMap<String, PathBuf>> {
    anyhow::ensure!(!crate::TEST_SUPPORT && !unit.bluetooth);
    let mut found = BTreeMap::new();
    for entry in fs::read_dir("/sys/class/input")? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !name
            .strip_prefix("event")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        if let Ok(path) = entry.path().canonicalize()
            && hid(unit, &path).is_some()
        {
            found.insert(name, path);
        }
    }
    Ok(found)
}
