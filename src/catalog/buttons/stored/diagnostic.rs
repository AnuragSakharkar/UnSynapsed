//! A read-only check of the Trinity's wheel tilt addresses for --read-controls.
//! Report the selector bytes only. Never include actions, profile names or IDs.
use super::{BTreeSet, PRODUCTS, Route, TRINITY, spec};
use crate::{
    catalog::{Session, firmware, onboard},
    link::ReadOnly,
};

impl Session {
    pub(crate) fn tilt_diagnostic(self) -> Option<String> {
        let (mut link, _) = self.0?;
        if link.pid != TRINITY || link.io.paired_receiver().is_some() {
            return None;
        }
        link.io = Box::new(ReadOnly(link.io));
        let spec = *spec(link.pid)?;
        let route = Route::new(&PRODUCTS[&link.pid], spec).ok()?;
        let firmware = firmware::standard(&mut link, 0xff, 0x87)
            .ok()
            .and_then(firmware::Version::reported)
            .map_or_else(|| "unknown".into(), |v| v.to_string());
        let mode = match onboard::mode(&mut link, spec) {
            Ok(true) => "driver",
            Ok(false) => "standalone",
            Err(_) => "unknown",
        };
        let mut rows = vec![format!("0067  firmware {firmware}, mode {mode}")];
        let Some(active) = self.2.filter(|_| onboard::guard(&mut link, self.2).is_ok()) else {
            rows.push("Tilt check stopped. Active profile changed or unavailable".into());
            return Some(rows.join("\n"));
        };
        rows.push(format!("Active slot  {active}"));
        let Ok(ids) = route.inventory(&mut link) else {
            rows.push("Tilt check stopped. Button inventory unavailable".into());
            return Some(rows.join("\n"));
        };
        // Slot 1 is the built-in profile. Also check the user's current slot
        // if it differs. Failure on one layer must not hide the other probes.
        for id in [52, 53] {
            if !ids.contains(&id) {
                rows.push(format!("Input {id} absent from button inventory"));
                continue;
            }
            for slot in BTreeSet::from([1, active]) {
                for layer in [0, 1] {
                    let address = [slot, id, layer];
                    let mut replies = vec![];
                    let result = route.read_checked(&mut link, address, |tx, echo, len| {
                        replies.push(format!("TX {tx:02X} {echo:?} ({len} bytes)"));
                    });
                    let status = if result.is_ok() {
                        "verified"
                    } else if replies.is_empty() {
                        "no matching reply"
                    } else {
                        "unverified"
                    };
                    rows.push(format!(
                        "02/8C {address:?} {status}  {}",
                        replies.join(", ")
                    ));
                }
            }
        }
        if route.inventory(&mut link).as_ref().ok() != Some(&ids)
            || onboard::guard(&mut link, self.2).is_err()
        {
            rows.push("Discard tilt results. Button inventory or active profile changed".into());
        }
        Some(rows.join("\n"))
    }
}
