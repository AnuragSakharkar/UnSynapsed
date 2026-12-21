//! Menu callbacks only queue a choice. Resolve the device, slot identity
//! and app state again on the eframe thread before dispatch.
use super::Item;
#[cfg(target_os = "linux")]
use super::linux::Platform;
#[cfg(target_os = "macos")]
use super::macos::Platform;
use eframe::egui::{Context, ViewportCommand, ViewportId};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Actions {
    available: bool,
    hidden: bool,
    exit: bool,
    chosen: Option<Item>,
}
pub(super) struct Signals {
    ctx: Context,
    state: Mutex<Actions>,
}
impl Signals {
    fn new(ctx: &Context) -> Arc<Self> {
        Arc::new(Self {
            ctx: ctx.clone(),
            state: Mutex::default(),
        })
    }
    fn state(&self) -> std::sync::MutexGuard<'_, Actions> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn available(&self, yes: bool) {
        let mut state = self.state();
        state.available = yes;
        let reveal = !yes && state.hidden;
        drop(state);
        if reveal {
            self.show();
        }
    }
    pub fn show(&self) {
        self.state().hidden = false;
        for command in [
            ViewportCommand::Visible(true),
            ViewportCommand::Minimized(false),
            ViewportCommand::Focus,
        ] {
            self.ctx.send_viewport_cmd_to(ViewportId::ROOT, command);
        }
        self.ctx.request_repaint();
    }
    pub fn exit(&self) {
        self.state().exit = true;
        // A dirty editor may require the user's decision.
        self.show();
    }
    pub fn choose(&self, item: Item) {
        let open = item.key.is_none();
        self.state().chosen = Some(item);
        if open {
            self.show();
        } else {
            self.ctx.request_repaint();
        }
    }
}
pub(crate) struct Tray {
    actions: Arc<Signals>,
    platform: Option<Platform>,
    items: std::cell::RefCell<Vec<Item>>,
}
impl Tray {
    pub(crate) fn new(cc: &eframe::CreationContext<'_>) -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        let actions = Signals::new(&cc.egui_ctx);
        let platform = Some(Platform::new(actions.clone())?);
        Some(Self {
            actions,
            platform,
            items: Default::default(),
        })
    }
    pub(crate) fn hide(&self) -> bool {
        let mut state = self.actions.state();
        if !state.available || state.exit {
            return false;
        }
        state.hidden = true;
        self.actions
            .ctx
            .send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(false));
        true
    }
    pub(crate) fn notify(&self, title: &str, message: &str) {
        if let Some(p) = &self.platform {
            p.notify(title, message);
        }
    }
    #[cfg(target_os = "macos")]
    pub(crate) fn clear_notice(&self) {
        if let Some(p) = &self.platform {
            p.clear_notice();
        }
    }
    pub(crate) fn take_exit(&self) -> bool {
        std::mem::take(&mut self.actions.state().exit)
    }
    pub(crate) fn take_item(&self) -> Option<Item> {
        self.actions.state().chosen.take()
    }
    pub(crate) fn set_items(&self, items: Vec<Item>) {
        if *self.items.borrow() == items {
            return;
        }
        if let Some(p) = &self.platform {
            p.set_items(&items);
        }
        self.items.replace(items);
    }
    #[cfg(test)]
    pub(crate) fn mock(ctx: &Context, available: bool, exit: bool) -> Self {
        let actions = Signals::new(ctx);
        actions.available(available);
        actions.state().exit = exit;
        Self {
            actions,
            platform: None,
            items: Default::default(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn losing_the_tray_reveals_the_hidden_window() {
        let ctx = Context::default();
        let tray = Tray::mock(&ctx, true, false);
        let _ = ctx.run_logic(&Default::default(), |_| assert!(tray.hide()));
        let out = ctx.run_logic(&Default::default(), |_| tray.actions.available(false));
        assert!(out.viewport_commands[&ViewportId::ROOT].contains(&ViewportCommand::Visible(true)));
        assert!(!tray.hide());
    }
}
