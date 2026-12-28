//! Read-only desktop diagnostics on request. A portal version does not imply
//! approval. File permissions do not prove that a particular switch exists.
use super::{Connection, GLOBAL, OwnedValue, REMOTE, ROOT, SERVICE, Unit, clipboard};
use std::{
    ffi::CString,
    fs,
    os::unix::fs::{FileTypeExt, MetadataExt},
    time::Duration,
};
use tokio::time::timeout;

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct DesktopCheck {
    pub focus: bool,
    pub shortcuts: Option<u32>,
    pub remote: Option<u32>,
    pub screen: Option<u32>,
    pub clipboard: Option<u32>,
    pub events: Option<(usize, usize)>,
    pub uinput: bool,
}

impl DesktopCheck {
    /// Called from the Settings worker, never on startup or a UI frame.
    pub fn read(unit: Option<Unit>) -> Self {
        if crate::TEST_SUPPORT || !crate::foreground::LINUX_SESSION.wayland {
            return Self::default();
        }
        let mut check = Self {
            events: unit.and_then(events),
            uinput: allowed("/dev/uinput", libc::W_OK, None),
            ..Self::default()
        };
        if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            rt.block_on(async {
                let (focus, _) =
                    tokio::join!(observe(), timeout(Duration::from_secs(3), check.portals()));
                check.focus = focus;
            });
        }
        check
    }

    async fn portals(&mut self) {
        let Ok(bus) = Connection::session().await else {
            return;
        };
        (self.shortcuts, self.remote, self.screen, self.clipboard) = tokio::join!(
            version(&bus, GLOBAL),
            version(&bus, REMOTE),
            version(&bus, "org.freedesktop.portal.ScreenCast"),
            version(&bus, clipboard::CLIP)
        );
    }
}

async fn version(bus: &Connection, interface: &str) -> Option<u32> {
    let reply = bus
        .call_method(
            Some(SERVICE),
            ROOT,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(interface, "version"),
        )
        .await
        .ok()?;
    let value: OwnedValue = reply.body().deserialize().ok()?;
    u32::try_from(&value).ok().filter(|n| *n > 0)
}

async fn observe() -> bool {
    use crate::games::wayland;
    if !wayland::available() {
        return false;
    }
    // Give the shell time to report after an idle observer is restarted.
    timeout(Duration::from_secs(4), async {
        while !wayland::sees_application() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .is_ok()
}

fn events(unit: Unit) -> Option<(usize, usize)> {
    let nodes = crate::catalog::units::sysfs::events(unit).ok()?;
    if nodes.is_empty() {
        return None;
    }
    let readable = nodes
        .iter()
        .filter(|(name, path)| {
            let Ok(dev) = fs::read_to_string(path.join("dev")) else {
                return false;
            };
            allowed(&format!("/dev/input/{name}"), libc::R_OK, Some(dev.trim()))
        })
        .count();
    Some((readable, nodes.len()))
}

fn allowed(path: &str, mode: i32, device: Option<&str>) -> bool {
    let Ok(m) = fs::symlink_metadata(path) else {
        return false;
    };
    if !m.file_type().is_char_device()
        || device
            .is_some_and(|d| d != format!("{}:{}", libc::major(m.rdev()), libc::minor(m.rdev())))
    {
        return false;
    }
    let Ok(name) = CString::new(path) else {
        return false;
    };
    // SAFETY: the NUL-terminated name is live. access checks permissions
    // without opening the node, reading events or creating a virtual device.
    unsafe { libc::access(name.as_ptr(), mode) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_tests_do_not_probe_a_live_session() {
        assert_eq!(DesktopCheck::read(None), DesktopCheck::default());
    }
    #[test]
    fn do_not_report_a_reused_or_symlinked_device_as_accessible() {
        assert!(!allowed("/dev/null", libc::R_OK, Some("0:0")));
        assert!(allowed("/dev/null", libc::W_OK, Some("1:3")));
        let temp = tempfile::tempdir().unwrap();
        let link = temp.path().join("event0");
        std::os::unix::fs::symlink("/dev/null", &link).unwrap();
        assert!(!allowed(link.to_str().unwrap(), libc::R_OK, Some("1:3")));
    }
}
