use super::{code, media_code, scroll_step};
use anyhow::{Context, Result, ensure};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
use objc2_core_graphics::{
    CGDisplayBounds, CGEvent, CGEventField, CGEventTapLocation, CGEventType, CGMainDisplayID,
    CGMouseButton, CGScrollEventUnit,
};
use std::time::{Duration, Instant};
use std::{ffi::c_void, ptr::null};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightPostEventAccess() -> bool;
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *const c_void;
    fn CGEventSourceFlagsState(state: i32) -> u64;
    fn CGEventSetFlags(event: *const c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *const c_void);
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

pub(crate) struct Output {
    modifiers: u8,
    buttons: u8,
    click: Option<(Instant, f64, f64, bool)>,
}

pub(in crate::catalog::onboard) fn media_events(usage: u16, states: &[bool]) -> Result<()> {
    let key = media_code(usage).context("Unsupported media control")? as isize;
    objc2::rc::autoreleasepool(|_| {
        // NSSystemDefined subtype 8. Construct the complete pair before
        // posting either event when forwarding a native wheel detent.
        let events = states.iter().map(|&pressed| {
            let flags = if pressed {0x0a00} else {0x0b00};
            NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
                NSEventType::SystemDefined, Default::default(), NSEventModifierFlags(flags),
                0.0, 0, None, 8, (key << 16) | flags as isize, -1,
            ).and_then(|e| e.CGEvent()).context("Cannot send the media event")
        }).collect::<Result<Vec<_>>>()?;
        for event in events {
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
        }
        Ok(())
    })
}

pub(in crate::catalog::onboard) fn scroll(vertical: i8, horizontal: i8) -> Result<()> {
    if vertical != 0 || horizontal != 0 {
        let event = CGEvent::new_scroll_wheel_event2(
            None,
            CGScrollEventUnit::Line,
            2,
            i32::from(vertical),
            -i32::from(horizontal),
            0,
        )
        .context("Cannot send a scroll event")?;
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
    }
    Ok(())
}

fn flags(held: u8) -> u64 {
    // Quartz groups left and right modifiers into four independent masks.
    let [ctrl, shift, alt, cmd] = [0x11, 0x22, 0x44, 0x88].map(|mask| u64::from(held & mask != 0));
    ctrl << 18 | shift << 17 | alt << 19 | cmd << 20
}

impl Output {
    pub(crate) fn unicode(text: &str) -> Result<()> {
        // Keep each Unicode scalar intact. Some text fields consume only
        // the first character in a Quartz keyboard event.
        for ch in text.chars() {
            let down =
                CGEvent::new_keyboard_event(None, 0, true).context("Cannot prepare text input")?;
            let up = CGEvent::new_keyboard_event(None, 0, false)
                .context("Cannot prepare text release")?;
            let mut buf = [0u16; 2];
            let units = ch.encode_utf16(&mut buf);
            for event in [&down, &up] {
                // SAFETY: the UTF-16 slice is valid through the copying call.
                unsafe {
                    CGEvent::keyboard_set_unicode_string(
                        Some(event),
                        units.len() as _,
                        units.as_ptr(),
                    )
                };
                CGEvent::post(CGEventTapLocation::SessionEventTap, Some(event));
            }
        }
        Ok(())
    }
    pub(crate) fn open(_pointer: bool, _absolute: bool) -> Result<Self> {
        // SAFETY: This checks posting access without opening a permission dialog.
        ensure!(
            unsafe { CGPreflightPostEventAccess() },
            "Allow UnSynapsed in Privacy & Security → Accessibility for local shortcuts."
        );
        Ok(Self {
            modifiers: 0,
            buttons: 0,
            click: None,
        })
    }

    pub(crate) fn media(&mut self, usage: u16, pressed: bool) -> Result<()> {
        media_events(usage, &[pressed])
    }

    pub(crate) fn cursor(&mut self, x: u16, y: u16) -> Result<()> {
        let bounds = CGDisplayBounds(CGMainDisplayID());
        let mut point = bounds.origin;
        let position =
            |value: u16, extent: f64| f64::from(value) * (extent - 1.) / f64::from(u16::MAX);
        ensure!(
            bounds.size.width >= 1. && bounds.size.height >= 1.,
            "No primary display"
        );
        point.x += position(x, bounds.size.width);
        point.y += position(y, bounds.size.height);
        let (kind, button) = match self.buttons.trailing_zeros() {
            0 => (CGEventType::LeftMouseDragged, 0),
            1 => (CGEventType::RightMouseDragged, 1),
            n @ 2..=4 => (CGEventType::OtherMouseDragged, n),
            _ => (CGEventType::MouseMoved, 0),
        };
        let event = CGEvent::new_mouse_event(None, kind, point, CGMouseButton(button))
            .context("Cannot send cursor position")?;
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
        Ok(())
    }

    pub(crate) fn mouse(&mut self, button: u8, pressed: bool) -> Result<()> {
        let kind = match (button, pressed) {
            (1, true) => CGEventType::LeftMouseDown,
            (1, false) => CGEventType::LeftMouseUp,
            (2, true) => CGEventType::RightMouseDown,
            (2, false) => CGEventType::RightMouseUp,
            (3..=5, true) => CGEventType::OtherMouseDown,
            (3..=5, false) => CGEventType::OtherMouseUp,
            _ => {
                let (y, x) = scroll_step(button)
                    .filter(|_| pressed)
                    .context("Unsupported mouse event")?;
                return scroll(y, x);
            }
        };
        let cursor = CGEvent::new(None).context("Cannot read cursor position")?;
        let point = CGEvent::location(Some(&cursor));
        let event =
            CGEvent::new_mouse_event(None, kind, point, CGMouseButton(u32::from(button - 1)))
                .context("Cannot send mouse button")?;
        if button == 1 {
            if pressed {
                let double = self.click.is_some_and(|(t, x, y, prior)| {
                    !prior
                        && t.elapsed() < Duration::from_millis(400)
                        && (point.x - x).abs() < 4.
                        && (point.y - y).abs() < 4.
                });
                self.click = Some((Instant::now(), point.x, point.y, double));
            }
            let count = if self.click.is_some_and(|(_, _, _, double)| double) {
                2
            } else {
                1
            };
            CGEvent::set_integer_value_field(
                Some(&event),
                CGEventField::MouseEventClickState,
                count,
            );
        }
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
        let mask = 1 << (button - 1);
        if pressed {
            self.buttons |= mask;
        } else {
            self.buttons &= !mask;
        }
        Ok(())
    }

    pub(crate) fn key(&mut self, usage: u8, pressed: bool) -> Result<()> {
        let key = code(usage).context("Unsupported macOS keyboard usage")?;
        // SAFETY: A null source selects Quartz's default source. The event
        // has one owned reference and is released immediately after posting.
        unsafe {
            let event = CGEventCreateKeyboardEvent(null(), key, pressed);
            ensure!(!event.is_null(), "macOS could not create a keyboard event");
            if (0xe0..=0xe7).contains(&usage) {
                let bit = 1 << (usage - 0xe0);
                if pressed {
                    self.modifiers |= bit;
                } else {
                    self.modifiers &= !bit;
                }
            }
            // Keep physically held modifiers. Post only to this session so
            // our synthetic modifiers don't feed back into HID state.
            let physical = CGEventSourceFlagsState(1);
            CGEventSetFlags(event, physical | flags(self.modifiers));
            CGEventPost(1, event);
            CFRelease(event);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_share_a_flag_until_both_sides_are_released() {
        assert_eq!(flags(0x11), flags(0x10));
        assert_eq!(flags(0x11), flags(0x01));
        assert_eq!(flags(0x82), (1 << 20) | (1 << 17));
        assert_eq!(flags(0), 0);
    }
}
