//! Menu callbacks only queue a choice. Resolve the device, slot identity
//! and app state again on the eframe thread before dispatch.
use super::Item;
#[cfg(target_os = "linux")]
use super::linux::Platform;
#[cfg(target_os = "macos")]
use super::macos::Platform;
use eframe::egui::{Context, ViewportCommand, ViewportId};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowMode {
    Hide,
    #[cfg(target_os = "linux")]
    Minimize,
}
impl WindowMode {
    pub(crate) fn for_window(_cc: &eframe::CreationContext<'_>) -> Self {
        #[cfg(target_os = "linux")]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            // XWayland supports ordinary hide/show even in a Wayland session.
            // winit ignores set_visible on native Wayland. Keep a taskbar
            // entry if we can't identify a hideable window.
            if !matches!(
                _cc.window_handle().map(|h| h.as_raw()),
                Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_))
            ) {
                return Self::Minimize;
            }
        }
        Self::Hide
    }
    pub(crate) fn show(self, ctx: &Context) {
        match self {
            Self::Hide => {
                for command in [
                    ViewportCommand::Visible(true),
                    ViewportCommand::Minimized(false),
                    ViewportCommand::Focus,
                ] {
                    ctx.send_viewport_cmd_to(ViewportId::ROOT, command);
                }
            }
            // The compositor decides whether to activate the surface or
            // highlight it. Wayland clients cannot force an unminimize.
            #[cfg(target_os = "linux")]
            Self::Minimize => ctx.send_viewport_cmd_to(
                ViewportId::ROOT,
                ViewportCommand::RequestUserAttention(
                    eframe::egui::UserAttentionType::Informational,
                ),
            ),
        }
        ctx.request_repaint();
    }
}

#[derive(Default)]
struct Actions {
    available: bool,
    hidden: bool,
    exit: bool,
    chosen: Option<Item>,
}
pub(super) struct Signals {
    ctx: Context,
    window: WindowMode,
    state: Mutex<Actions>,
}
impl Signals {
    fn new(ctx: &Context, window: WindowMode) -> Arc<Self> {
        Arc::new(Self {
            ctx: ctx.clone(),
            window,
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
        self.window.show(&self.ctx);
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
        let actions = Signals::new(&cc.egui_ctx, WindowMode::for_window(cc));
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
        let command = match self.actions.window {
            WindowMode::Hide => ViewportCommand::Visible(false),
            #[cfg(target_os = "linux")]
            WindowMode::Minimize => ViewportCommand::Minimized(true),
        };
        self.actions
            .ctx
            .send_viewport_cmd_to(ViewportId::ROOT, command);
        true
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn uses_taskbar(&self) -> bool {
        self.actions.window == WindowMode::Minimize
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
        Self::mock_window(ctx, available, exit, WindowMode::Hide)
    }
    #[cfg(test)]
    pub(crate) fn mock_window(
        ctx: &Context,
        available: bool,
        exit: bool,
        window: WindowMode,
    ) -> Self {
        let actions = Signals::new(ctx, window);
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
    #[cfg(target_os = "linux")]
    #[test]
    fn wayland_show_and_exit_request_compositor_activation() {
        use eframe::egui::UserAttentionType;
        let ctx = Context::default();
        let tray = Tray::mock_window(&ctx, true, false, WindowMode::Minimize);
        for exit in [false, true] {
            let _ = ctx.run_logic(&Default::default(), |_| assert!(tray.hide()));
            let out = ctx.run_logic(&Default::default(), |_| {
                if exit {
                    tray.actions.exit()
                } else {
                    tray.actions.show()
                }
            });
            assert_eq!(
                out.viewport_commands[&ViewportId::ROOT],
                [ViewportCommand::RequestUserAttention(
                    UserAttentionType::Informational
                )]
            );
            assert_eq!(tray.take_exit(), exit);
            assert!(!tray.actions.state().hidden);
        }
    }
}
