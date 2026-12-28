//! One explicit input source per workspace. No automatic fallback after
//! refusal, lock or disconnect. Switching drops previous presses and holds.
use super::*;
use crate::catalog::units::Unit;
use crate::ui::wayland::input_choice;

impl App {
    fn switch_source(&mut self, source: Option<Unit>) {
        self.shortcuts.suspend();
        self.shortcuts.registry.set_wayland_source(source);
        self.shortcuts.source_choice = source;
    }

    pub(super) fn wayland_sources(&mut self, ui: &mut Ui) {
        let active = self.shortcuts.registry.wayland_source();
        if active.is_none() {
            caption(ui, tr(crate::hotkeys::wayland::NOTICE));
        }
        let mut choices = self.usb_inputs(false);
        choices.extend(self.usb_inputs(true));
        if let Some(unit) = active {
            let name = choices
                .iter()
                .find(|(u, _)| *u == unit)
                .map_or(tr("Device unavailable"), |(_, n)| n.as_str());
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} · {name}", tr("USB device")));
                if small(ui, tr("Use desktop portals")).clicked() {
                    self.switch_source(None);
                }
            });
        }
        eframe::egui::CollapsingHeader::new(tr("Wayland without desktop portals"))
            .id_salt("wayland-usb").show(ui,|ui|{
            caption(ui,tr("For this session, listen only for selected F13–F24 shortcuts on one Razer USB device. The key also reaches other apps. Choose an unused key."));
            caption(ui,tr("Requires read access to that device’s input. Playback also needs a verified window and write access to /dev/uinput."));
            let source=&mut self.shortcuts.source_choice;
            if source.is_some_and(|v|!choices.iter().any(|(u,_)|*u==v)){
                *source=None;
            }
            ui.horizontal_wrapped(|ui|{
                input_choice(ui,tr("USB device"),source,&choices);
            });
            let source=self.shortcuts.source_choice;
            if source.is_some() && source!=active &&
                small(ui,tr("Use this device for this session")).clicked(){
                self.switch_source(source);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selecting_a_device_is_not_authorization_and_replug_does_not_transfer_approval() {
        let ctx = Context::default();
        let mut app = App::workspace(&ctx);
        let first = Unit::new(0x0228, b"keyboard", 1);
        let replugged = Unit::new(0x0228, b"keyboard", 2);
        app.shortcuts.source_choice = Some(first);
        assert_eq!(app.shortcuts.registry.wayland_source(), None);
        app.switch_source(Some(first));
        app.shortcuts.suspend();
        assert_eq!(app.shortcuts.registry.wayland_source(), Some(first));
        assert_ne!(app.shortcuts.registry.wayland_source(), Some(replugged));
        app.switch_source(None);
        assert_eq!(app.shortcuts.registry.wayland_source(), None);
        assert_eq!(app.shortcuts.source_choice, None);
    }
}
