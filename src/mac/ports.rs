//! Match the BSD callout node to its USB parent. Use the IORegistry entry
//! ID to reject a new attachment that reuses a path during discovery.
//! https://developer.apple.com/documentation/iokit/communicating_with_a_modem_on_a_serial_port
use super::{
    CFGetTypeID, IOObjectRelease, IORegistryEntryCreateCFProperty, IORegistryEntryGetParentEntry,
    Owned, Ref, cf_string, number,
};
use anyhow::{Result, ensure};
use std::{
    ffi::{CStr, c_char},
    path::PathBuf,
    ptr::null,
};

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> Ref;
    fn IOServiceGetMatchingServices(port: u32, matching: Ref, iter: *mut u32) -> i32;
    fn IOIteratorNext(iter: u32) -> u32;
    fn IORegistryEntryGetRegistryEntryID(entry: u32, id: *mut u64) -> i32;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringGetTypeID() -> usize;
    fn CFStringGetCString(s: Ref, bytes: *mut c_char, n: isize, encoding: u32) -> u8;
}
struct Object(u32);
impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: Object owns one nonzero IORegistry handle.
        unsafe {
            IOObjectRelease(self.0);
        }
    }
}

impl Object {
    fn property(&self, k: &CStr) -> Option<Owned> {
        let key = cf_string(k).ok()?;
        // SAFETY: the object and key stay alive and the result is retained.
        let p = unsafe { IORegistryEntryCreateCFProperty(self.0, key.0, null(), 0) };
        (!p.is_null()).then(|| Owned(p))
    }
    fn parent(&self) -> Option<Self> {
        let mut parent = 0;
        // SAFETY: valid parent slot and a static, NUL terminated plane name.
        let ok =
            unsafe { IORegistryEntryGetParentEntry(self.0, c"IOService".as_ptr(), &mut parent) };
        (ok == 0 && parent != 0).then(|| Self(parent))
    }
    fn usb(&self) -> Option<u16> {
        let mut entry = self.parent()?;
        for _ in 0..16 {
            if let Some(v) = entry.property(c"idVendor")
                && let Some(p) = entry.property(c"idProduct")
            {
                return (number(v.0) == 0x1532)
                    .then(|| u16::try_from(number(p.0)).ok())
                    .flatten();
            }
            entry = entry.parent()?;
        }
        None
    }
    fn port(&self) -> Option<(u16, PathBuf, u64)> {
        let pid = self.usb()?;
        let callout = self.property(c"IOCalloutDevice")?;
        let mut id = 0;
        let mut buf = [0; 1024];
        // SAFETY: keep the typed string and service retained through both
        // calls. CFStringGetCString guarantees the NUL on success.
        let path = unsafe {
            if CFGetTypeID(callout.0) != CFStringGetTypeID()
                || CFStringGetCString(callout.0, buf.as_mut_ptr(), buf.len() as isize, 0x08000100)
                    == 0
                || IORegistryEntryGetRegistryEntryID(self.0, &mut id) != 0
                || id == 0
            {
                return None;
            }
            CStr::from_ptr(buf.as_ptr()).to_str().ok()?
        };
        let name = path.strip_prefix("/dev/cu.")?;
        (!name.is_empty() && !name.contains('/')).then(|| (pid, path.into(), id))
    }
}

pub(crate) fn enumerate() -> Result<Vec<(u16, PathBuf, u64)>> {
    let mut iter = 0;
    // SAFETY: the dictionary is consumed once by IOServiceGetMatchingServices.
    unsafe {
        let filter = IOServiceMatching(c"IOSerialBSDClient".as_ptr());
        ensure!(
            !filter.is_null()
                && IOServiceGetMatchingServices(0, filter, &mut iter) == 0
                && iter != 0,
            "No serial device list"
        );
    }
    let iter = Object(iter);
    let mut found = Vec::new();
    loop {
        // SAFETY: iterator retained in this scope, each returned object is owned.
        let next = unsafe { IOIteratorNext(iter.0) };
        if next == 0 {
            break;
        }
        if let Some(port) = Object(next).port() {
            found.push(port);
        }
    }
    Ok(found)
}
