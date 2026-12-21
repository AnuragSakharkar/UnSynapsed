//! Connected peripherals only. No discovery, bonding, or background access
//! to Bluetooth before the user chooses Scan. A worker session pins the
//! OS device identity and shares one notification subscription per route.
use super::{transport::Target, *};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Weak,
    time::{Duration, Instant},
};

struct Entry {
    target: Target,
    live: Weak<Connection>,
}
thread_local! {static DEVICES:RefCell<BTreeMap<u16,Entry>>=const{RefCell::new(BTreeMap::new())};}

pub(crate) fn connected() -> Vec<u16> {
    DEVICES.with_borrow_mut(|all| {
        all.retain(|_, d| d.target.active());
        all.keys().copied().collect()
    })
}

pub(super) fn shared(pid: u16) -> Result<Rc<Connection>> {
    DEVICES.with_borrow_mut(|all| {
        let entry = all
            .get_mut(&pid)
            .context("Scan paired Bluetooth devices first")?;
        ensure!(
            entry.target.active(),
            "Bluetooth device disconnected. Check the connection and scan again."
        );
        if let Some(io) = entry.live.upgrade() {
            return Ok(io);
        }
        let io = Rc::new(Connection::connect(&entry.target)?);
        ensure!(io.pid == pid, "Bluetooth product changed. Scan again.");
        entry.live = Rc::downgrade(&io);
        Ok(io)
    })
}

pub(crate) fn scan_for(target: Option<u16>) -> Result<()> {
    let wanted = target
        .map(|pid| Family::of(pid).context("Unsupported Bluetooth device"))
        .transpose()?;
    let candidates = transport::candidates(wanted)?;
    ensure!(
        candidates.len() <= 32,
        "Too many Bluetooth devices. Connect one at a time."
    );
    let mut found = BTreeMap::new();
    let mut duplicates = BTreeSet::new();
    let mut error = None;
    let deadline = Instant::now() + Duration::from_secs(15);
    for device in candidates {
        ensure!(
            Instant::now() < deadline,
            "Bluetooth scan took too long. Scan again."
        );
        // Reusing a subscription avoids stealing it from an open editor.
        let current = DEVICES.with_borrow(|all| {
            all.values()
                .find(|e| e.target.key == device.key && e.target.family == device.family)
                .and_then(|e| e.live.upgrade())
        });
        let result = if let Some(io) = current {
            Ok(io)
        } else {
            Connection::connect(&device).map(Rc::new)
        };
        let io = match result {
            Ok(io) => io,
            Err(e) => {
                error = Some(e);
                continue;
            }
        };
        let pid = io.pid;
        if target.is_some_and(|t| t != pid) {
            continue;
        }
        ensure!(
            Family::of(pid) == Some(device.family),
            "Inconsistent Bluetooth identity"
        );
        if found
            .insert(
                pid,
                Entry {
                    target: device,
                    live: Rc::downgrade(&io),
                },
            )
            .is_some()
        {
            duplicates.insert(pid);
        }
    }
    for id in &duplicates {
        found.remove(id);
    }
    let empty = found.is_empty();
    DEVICES.with_borrow_mut(|all| *all = found);
    ensure!(
        duplicates.is_empty(),
        "Multiple Bluetooth devices of the same model. Connect one at a time and scan again."
    );
    if empty {
        if let Some(e) = error {
            return Err(e.context("No supported paired device responded"));
        }
        bail!(
            "No supported paired Bluetooth device found. Connect it in system settings and scan again."
        )
    }
    Ok(())
}

pub(super) const INFO: u128 = 0x0000180a_0000_1000_8000_00805f9b34fb;
pub(super) const PNP: u128 = 0x00002a50_0000_1000_8000_00805f9b34fb;
pub(super) fn uuid(id: u128) -> String {
    let s = format!("{id:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &s[..8],
        &s[8..12],
        &s[12..16],
        &s[16..20],
        &s[20..]
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uuids_follow_wire_order() {
        assert_eq!(uuid(PNP), "00002a50-0000-1000-8000-00805f9b34fb");
        assert_eq!(
            uuid(Family::Rz30.ids()[1]),
            "52401524-f97c-7f90-0e7f-6c6f4e36db1c"
        );
    }
    #[test]
    fn untouched_worker_does_not_probe_the_radio() {
        assert!(connected().is_empty());
        assert!(shared(0x566).is_err());
        assert!(scan_for(Some(0)).is_err());
    }
}
