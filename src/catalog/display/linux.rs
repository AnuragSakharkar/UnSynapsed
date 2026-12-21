//! Use only the DDC adapter linked by a live DRM connector with a matching
//! EDID. Never enumerate unrelated buses or override a kernel driver.
use super::*;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{FileTypeExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};

fn model(data: &[u8]) -> Option<u16> {
    let block = data.get(..128)?;
    let vendor = u16::from_be_bytes([block[8], block[9]]);
    let product = u16::from_le_bytes([block[10], block[11]]);
    if block[..8] != [0, 255, 255, 255, 255, 255, 255, 0]
        || vendor != (18 << 10 | 26 << 5 | 18)
        || block.iter().copied().fold(0u8, u8::wrapping_add) != 0
    {
        return None;
    }
    series(product).map(|_| product)
}

#[derive(PartialEq, Eq)]
pub(super) struct Endpoint {
    pub product: u16,
    path: PathBuf,
    adapter: Option<u32>,
    edid: Vec<u8>,
}
// On AMDGPU the ddc symlink may point to a hardware I2C controller
// while DisplayPort DDC is carried by the connector's own AUX adapter.
fn adapter_for(path: &Path) -> Option<u32> {
    let bus = |name: &str| name.strip_prefix("i2c-")?.parse::<u32>().ok();
    let mut aux = false;
    let mut direct = None;
    for entry in fs::read_dir(path).ok()? {
        let entry = entry.ok()?;
        if !entry.file_type().ok()?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_str()?;
        aux |= name.starts_with("drm_dp_aux");
        if let Some(id) = bus(name) {
            if direct.is_some() {
                return None;
            }
            direct = Some(id);
        }
    }
    if aux && direct.is_some() {
        return direct;
    }
    let linked = fs::canonicalize(path.join("ddc")).ok()?;
    bus(linked.file_name()?.to_str()?)
}

fn identify(path: &Path) -> Option<Endpoint> {
    let edid = fs::read(path.join("edid")).ok()?;
    let product = model(&edid)?;
    if fs::read_to_string(path.join("enabled")).ok()?.trim() != "enabled" {
        return None;
    }
    let adapter = adapter_for(path);
    Some(Endpoint {
        product,
        path: path.to_owned(),
        adapter,
        edid,
    })
}
fn selected(wanted: Option<&std::ffi::OsStr>, actual: Option<&std::ffi::OsStr>) -> bool {
    wanted.is_none() || wanted == actual
}

// A stand's USB topology and a panel's DRM connector are independent.
// Never pair by enumeration order or substitute another port after unplug.
pub(crate) fn selected_stand(path: &std::ffi::CStr) -> bool {
    let Some(port) = std::env::var_os("UNSYNAPSED_RAPTOR_USB") else {
        return true;
    };
    let Ok(node) = path.to_str() else {
        return false;
    };
    let Some(name) = Path::new(node).file_name() else {
        return false;
    };
    let Ok(device) = fs::canonicalize(Path::new("/sys/class/hidraw").join(name).join("device"))
    else {
        return false;
    };
    let usb = device
        .parent()
        .and_then(Path::parent)
        .and_then(Path::file_name);
    selected(Some(&port), usb)
}
pub(super) fn displays() -> Result<Vec<Endpoint>> {
    let connector = std::env::var_os("UNSYNAPSED_RAPTOR_DRM");
    Ok(fs::read_dir("/sys/class/drm")?
        .flatten()
        .filter(|f| {
            let n = f.file_name();
            let name = n.to_string_lossy();
            name.starts_with("card")
                && name.contains('-')
                && selected(connector.as_deref(), Some(&n))
        })
        .filter_map(|f| identify(&f.path()))
        .collect())
}

// The desktop backend still works when the DDC adapter is unavailable.
// Return the exact output identity. Never substitute another monitor.
pub(crate) fn active_monitor(pid: u16) -> Result<(String, [u8; 128])> {
    let mut candidates = displays()?
        .into_iter()
        .filter(|d| series(d.product) == Some(pid));
    let d = candidates
        .next()
        .context("The selected monitor is inactive")?;
    ensure!(
        candidates.next().is_none(),
        "Connect one matching monitor at a time"
    );
    let path = d
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .context("Missing display connector")?;
    let (_, port) = path.split_once('-').context("Missing display connector")?;
    Ok((
        port.into(),
        d.edid
            .get(..128)
            .context("Missing display identity")?
            .try_into()?,
    ))
}

pub(super) struct Monitor<'a>(&'a Endpoint, File);
impl Endpoint {
    pub(super) fn open(&self) -> Result<Monitor<'_>> {
        let id = self
            .adapter
            .context("The DRM display has no linked DDC adapter")?;
        let dev = format!("/dev/i2c-{id}");
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&dev)
            .with_context(|| {
                format!("Cannot open {dev}. Check i2c-dev and access to the display's DDC adapter.")
            })?;
        ensure!(
            f.metadata()?.file_type().is_char_device(),
            "Invalid I²C device"
        );
        // SAFETY: I2C_SLAVE takes the 7-bit device address by value.
        // Unlike I2C_SLAVE_FORCE this respects the kernel's ownership.
        ensure!(
            unsafe { libc::ioctl(f.as_raw_fd(), 0x0703, 0x37 as libc::c_ulong) } == 0,
            "Cannot select DDC/CI on {dev}"
        );
        Ok(Monitor(self, f))
    }
}
fn checksum(seed: u8, data: &[u8]) -> u8 {
    data.iter().fold(seed, |x, b| x ^ b)
}
fn reply(code: u8, bytes: [u8; 11]) -> Result<u8> {
    ensure!(
        bytes[..6] == [0x6e, 0x88, 0x02, 0, code, 0] && checksum(0x50, &bytes) == 0,
        "Invalid or unsupported display reply to {code:02X}"
    );
    let number = |index| u32::from(u16::from_be_bytes([bytes[index], bytes[index + 1]]));
    io::checked(code, number(8), number(6))
}
impl Monitor<'_> {
    fn send(&mut self, data: &mut [u8]) -> Result<()> {
        ensure!(
            identify(&self.0.path).as_ref() == Some(self.0),
            "Display connector changed"
        );
        let len = data.len();
        data[len - 1] = checksum(0x6e, &data[..len - 1]);
        ensure!(self.1.write(data)? == len, "Incomplete DDC packet");
        std::thread::sleep(Duration::from_millis(60));
        Ok(())
    }
}
impl Bus for Monitor<'_> {
    fn get(&mut self, code: u8) -> Result<u8> {
        self.send(&mut [0x51, 0x82, 1, code, 0])?;
        let mut bytes = [0; 11];
        let n = self.1.read(&mut bytes)?;
        std::thread::sleep(Duration::from_millis(32));
        ensure!(n == bytes.len(), "Incomplete monitor reply");
        reply(code, bytes)
    }
    fn set(&mut self, code: u8, value: u8) -> Result<()> {
        self.send(&mut [0x51, 0x84, 3, code, 0, value, 0])
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_edid_and_vcp_reply() {
        let mut edid = [0u8; 128];
        edid[..12].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0, 0x4b, 0x52, 6, 0x14]);
        edid[127] = 0u8.wrapping_sub(edid.iter().copied().fold(0, u8::wrapping_add));
        assert_eq!(model(&edid), Some(0x1406));
        edid[77] ^= 1;
        assert_eq!(model(&edid), None);
        let mut packet = [0x6e, 0x88, 2, 0, 0x10, 0, 0, 100, 0, 42, 0];
        packet[10] = checksum(0x50, &packet[..10]);
        assert_eq!(reply(0x10, packet).unwrap(), 42);
        assert!(reply(0x12, packet).is_err());
        packet[9] ^= 1;
        assert!(reply(0x10, packet).is_err());
        packet[3] = 1;
        packet[10] = checksum(0x50, &packet[..10]);
        assert!(reply(0x10, packet).is_err());
    }
    #[test]
    fn prefer_unique_connector_aux_over_ddc_link() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let mut edid = [0u8; 128];
        edid[..12].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0, 0x4b, 0x52, 7, 0x14]);
        edid[127] = 0u8.wrapping_sub(edid.iter().copied().fold(0, u8::wrapping_add));
        fs::write(path.join("edid"), edid).unwrap();
        fs::write(path.join("enabled"), "enabled").unwrap();
        let bus = root.path().join("gpu/i2c-14");
        fs::create_dir_all(&bus).unwrap();
        std::os::unix::fs::symlink(bus, path.join("ddc")).unwrap();
        assert_eq!(identify(path).unwrap().adapter, Some(14));
        fs::create_dir(path.join("drm_dp_aux2")).unwrap();
        fs::create_dir(path.join("i2c-16")).unwrap();
        assert_eq!(identify(path).unwrap().adapter, Some(16));
        fs::create_dir(path.join("i2c-17")).unwrap();
        assert_eq!(identify(path).unwrap().adapter, None);
    }

    #[test]
    fn raptor_selection_requires_exact_port_and_never_falls_back() {
        let ports = ["1-2.1.3", "1-2.3.3"];
        let matching = |wanted: Option<&str>| {
            ports
                .into_iter()
                .filter(|p| selected(wanted.map(AsRef::as_ref), Some((*p).as_ref())))
                .collect::<Vec<_>>()
        };
        assert_eq!(matching(None), ports);
        assert_eq!(matching(Some("1-2.3.3")), ["1-2.3.3"]);
        assert!(matching(Some("1-2")).is_empty());
        assert!(!selected(
            Some("card1-DP-3".as_ref()),
            Some("card1-DP-4".as_ref())
        ));
        assert!(!selected(Some("card1-DP-3".as_ref()), None));
    }
}
