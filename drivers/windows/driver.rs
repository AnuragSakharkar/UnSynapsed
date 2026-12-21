//! Freestanding entry points for the KMDF adapter. All storage is supplied
//! by KMDF. Calls into a given state are serialized by the device spin lock.
#![cfg_attr(not(test), no_std)]
#![deny(unsafe_op_in_unsafe_fn, warnings)]

mod policy;
mod protocol;
use policy::State;
use protocol::{IOCTL, KEYPAD_WHEEL, Reply, Request, Source};

// Keep the C allocation opaque. The build must fail if either side grows.
const _: () = assert!(size_of::<State>() == 1056 && align_of::<State>() == 8);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn us_source(ids: *const u16, words: u32, wheel: u32) -> u32 {
    if ids.is_null() || !(2..=1024).contains(&words) {
        return 0;
    }
    // SAFETY: DevicePropertyHardwareID is an aligned MULTI_SZ in the
    // adapter's local buffer. The checked count includes both terminators.
    let ids = unsafe { core::slice::from_raw_parts(ids, words as usize) };
    if !ids.ends_with(&[0, 0]) {
        return 0;
    }
    let mut source = Source(0);
    for id in ids.split(|&w| w == 0) {
        if let Some(candidate) = policy::identify(id) {
            let is_wheel = candidate.allowed() & KEYPAD_WHEEL != 0;
            if is_wheel != (wheel != 0) || (source.0 != 0 && candidate != source) {
                return 0;
            }
            source = candidate;
        }
    }
    source.0
}

#[unsafe(no_mangle)]
pub extern "C" fn us_reset(state: &mut State) {
    *state = State::IDLE;
}

#[unsafe(no_mangle)]
pub extern "C" fn us_close(state: &mut State) {
    state.stop();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn us_exchange(
    state: &mut State,
    source: Source,
    ioctl: u32,
    buffer: *mut u8,
    input: usize,
    output: usize,
    now: u64,
) -> u32 {
    if ioctl != IOCTL
        || input != size_of::<Request>()
        || output != size_of::<Reply>()
        || buffer.is_null()
        || !buffer.cast::<Reply>().is_aligned()
    {
        return 0;
    }
    // SAFETY: a single kernel METHOD_BUFFERED allocation of max(input,
    // output) bytes. Copy the request *before* writing the aliased reply.
    // All fields are unsigned integers with no padding or invalid values.
    let request = unsafe { buffer.cast::<Request>().read() };
    let reply = unsafe {
        buffer.cast::<Reply>().write(Reply::EMPTY);
        &mut *buffer.cast::<Reply>()
    };
    if state.exchange(source, request, now, reply) {
        size_of::<Reply>() as u32
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn us_button(
    state: &mut State,
    source: Source,
    make: u16,
    flags: u16,
    now: u64,
) -> u32 {
    state.button(source, make, flags, now) as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn us_wheel(
    state: &mut State,
    source: Source,
    flags: u16,
    delta: i16,
    now: u64,
) -> u32 {
    state.mouse_flags(source, flags, delta, now) as u32
}

#[cfg(test)]
mod abi_tests {
    use super::*;
    use protocol::{BEGIN, POLL, ROTATION, UP, VERSION};

    fn source(multi: &str, wheel: bool) -> u32 {
        let ids = multi.encode_utf16().collect::<Vec<_>>();
        // SAFETY: the entire test buffer and its actual count are supplied.
        unsafe { us_source(ids.as_ptr(), ids.len() as u32, u32::from(wheel)) }
    }

    #[test]
    fn raw_identity_requires_both_the_class_and_the_exact_instance() {
        let wheel = "HID\\VID_1532&PID_0226&MI_02";
        let numbers = "HID\\VID_1532&PID_0050&MI_02";
        let list =
            format!("HID\\VID_1532&PID_0226&REV_0011&MI_02\0{wheel}\0HID_DEVICE_SYSTEM_MOUSE\0\0");
        assert_eq!(source(&list, true), Source::new(0x226, 2).0);
        assert_eq!(source(&list, false), 0);
        assert_eq!(source(&format!("{wheel}\0"), true), 0);
        assert_eq!(
            source(&format!("{numbers}\0\0"), false),
            Source::new(0x50, 2).0
        );
        assert_eq!(source(&format!("{numbers}\0\0"), true), 0);
        assert_eq!(source(&format!("{numbers}\0{wheel}\0\0"), true), 0);
        assert_eq!(source("HID_DEVICE_SYSTEM_KEYBOARD\0\0", false), 0);
    }

    #[test]
    fn buffered_io_uses_the_actual_layout_and_rejects_short_or_unrelated_calls() {
        let mut s = State::IDLE;
        let src = Source::new(0x226, 2);
        let mut memory = Reply::EMPTY;
        let mut ioctl = |state: &mut State, op, sequence, code, input, output| {
            let buffer = core::ptr::from_mut(&mut memory);
            // SAFETY: a Reply is correctly aligned and larger than a Request.
            // Only the input prefix is significant, matching METHOD_BUFFERED.
            unsafe {
                buffer.cast::<Request>().write(Request {
                    version: VERSION,
                    source: src,
                    action: op,
                    mask: ROTATION,
                    sequence,
                });
                us_exchange(state, src, code, buffer.cast(), input, output, 10)
            }
        };
        for (code, input, output) in [
            (0, 20, 1048),
            (IOCTL, 19, 1048),
            (IOCTL, 20, 0),
            (IOCTL, 20, 1047),
            (IOCTL, 20, 1049),
        ] {
            assert_eq!(ioctl(&mut s, BEGIN, 0, code, input, output), 0);
        }
        assert_eq!(ioctl(&mut s, BEGIN, 0, IOCTL, 20, 1048), 1048);
        assert_eq!(us_wheel(&mut s, src, 0x400, 360, 10), 0x400);
        assert_eq!(ioctl(&mut s, POLL, 1, IOCTL, 20, 1048), 1048);
        assert_eq!(
            (memory.version, memory.source, memory.sequence, memory.count),
            (VERSION, src, 2, 1)
        );
        assert_eq!((memory.events[0].position, memory.events[0].value), (UP, 3));
        us_close(&mut s);
        assert_eq!(us_wheel(&mut s, src, 0x400, 120, 10), 0);
    }
}
