//! Keep an ordinary window close separate from a deliberate app exit.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Startup {
    Normal,
    AwaitFrame,
    ToTray(Option<std::time::Instant>),
    Drawing(u64),
}

impl Startup {
    fn advance(&mut self, frame: u64) -> bool {
        match *self {
            Self::AwaitFrame => *self = Self::Drawing(frame),
            Self::Drawing(first) if first != frame => {
                *self = Self::Normal;
                return true;
            }
            _ => {}
        }
        false
    }
}

impl App {
    // A layout pass may be discarded. Wait for eframe to return on a
    // different frame before allowing the supervisor to remove the backup.
    pub(super) fn confirm_restart(&mut self, ctx: &Context) {
        if !matches!(self.startup, Startup::AwaitFrame | Startup::Drawing(_))
            || self.closing
            || ctx.input(|i| i.viewport().close_requested())
        {
            return;
        }
        if !self.startup.advance(ctx.cumulative_frame_nr()) {
            ctx.request_repaint();
        } else if crate::update::ready().is_err() {
            self.finish_exit(ctx);
        }
    }

    /// Desktop hosts may register asynchronously. Give the tray a brief
    /// opportunity to appear, and never hide a window the user has started using.
    pub(super) fn try_start_in_tray(&mut self, ctx: &Context) {
        let Startup::ToTray(since) = self.startup else {
            return;
        };
        self.startup = Startup::Normal;
        if self.welcome.is_some()
            || self.load_error.is_some()
            || self.tray.is_none()
            || self.closing
            || !self.notice.is_empty()
            || self.recorder.is_some()
            || ctx.input(|i| {
                i.viewport().close_requested()
                    || i.events.iter().any(|e| {
                        matches!(
                            e,
                            Event::PointerButton { pressed: true, .. }
                                | Event::Key { pressed: true, .. }
                                | Event::MouseWheel { .. }
                        )
                    })
            })
        {
            return;
        }
        let start = since.unwrap_or_else(std::time::Instant::now);
        if start.elapsed() >= Duration::from_secs(2) {
            return;
        }
        if since.is_none() || !self.hide_to_tray() {
            self.startup = Startup::ToTray(Some(start));
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    fn end_capture(&mut self) {
        self.freyja.stop();
        self.mixer.close_desk();
        if let Some(s) = &self.mixer.session {
            s.stop();
        }
        if let Some(s) = &self.surround
            && s.mode == crate::catalog::levels::surround::Mode::Mic
        {
            s.stop();
        }
        self.product.stop_video();
        self.product.oled.leave();
        self.editor.game_take = None;
        if let Some(mut recorder) = self.recorder.take() {
            recorder.stop(&mut self.seq.steps);
            self.finish_recording();
        }
    }

    fn hide_to_tray(&mut self) -> bool {
        if self.tray.as_ref().is_some_and(crate::tray::Tray::hide) {
            self.end_capture();
            return true;
        }
        false
    }

    // Custom X on the title bar.
    pub(super) fn close_window(&mut self, ctx: &Context) {
        if !self.hide_to_tray() {
            self.request_exit(ctx);
        }
    }

    // Also runs for a platform close request such as Alt+F4.
    pub(super) fn guard_window_close(&mut self, ctx: &Context) {
        if self.closing || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if self.hide_to_tray() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        } else if self.dirty()
            || self.recorder.is_some()
            || self.wifi.hue.streaming()
            || self.wifi.controlling_room()
            || self.wifi.busy()
            || self.studio_dirty()
            || self.studio_writing()
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.request_exit(ctx);
        }
    }

    pub(super) fn poll_tray(&mut self, ctx: &Context) {
        self.tray_choices();
        if self.tray.as_ref().is_some_and(crate::tray::Tray::take_exit) {
            self.exit_after_io = true;
        }
        if !self.exit_after_io || self.closing {
            return;
        }
        if self.writing_import() || self.wifi.busy() || self.studio_writing() {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        self.exit_after_io = false;
        self.updates.cancel();
        self.request_exit(ctx);
    }

    pub(super) fn request_exit(&mut self, ctx: &Context) {
        self.end_capture();
        if self.studio_writing() {
            self.exit_after_io = true;
            return;
        }
        if self.dirty() {
            self.confirm_macro_exit();
        } else {
            self.exit_after_macros(ctx);
        }
    }

    pub(super) fn exit_after_macros(&mut self, ctx: &Context) {
        if self.studio_dirty() {
            self.confirm_studio_exit();
        } else {
            self.finish_exit(ctx);
        }
    }

    pub(super) fn finish_exit(&mut self, ctx: &Context) {
        let room = self.wifi.stop_room();
        if self.wifi.hue.stop() || room || self.wifi.busy() {
            self.exit_after_io = true;
            ctx.request_repaint_after(Duration::from_millis(90));
            return;
        }
        self.closing = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acknowledgement_requires_a_completed_frame_and_runs_once() {
        let mut startup = Startup::AwaitFrame;
        assert!(!startup.advance(4));
        assert!(!startup.advance(4));
        assert!(startup.advance(5));
        assert!(!startup.advance(6));
        assert!(!Startup::Normal.advance(1));
    }

    fn close_event() -> RawInput {
        let mut input = RawInput::default();
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .events
            .push(ViewportEvent::Close);
        input
    }

    #[test]
    fn no_tray_falls_back_to_normal_quit_and_protects_dirty_macros() {
        let ctx = Context::default();
        let mut app = App::workspace(&ctx);
        app.seq.steps.push(Step::Delay(100));
        let output = ctx.run_logic(&close_event(), |ctx| app.guard_window_close(ctx));
        assert_eq!(
            output.viewport_commands[&ViewportId::ROOT].as_slice(),
            &[ViewportCommand::CancelClose]
        );
        assert!(!app.closing);
        app.seq.steps.clear();
        let output = ctx.run_logic(&RawInput::default(), |ctx| app.close_window(ctx));
        assert_eq!(
            output.viewport_commands[&ViewportId::ROOT].as_slice(),
            &[ViewportCommand::Close]
        );
    }

    #[test]
    fn start_in_tray_waits_for_a_host_and_never_hides_errors_or_setup() {
        let ctx = Context::default();
        let mut app = App::workspace(&ctx);
        app.startup = Startup::ToTray(None);
        app.tray = Some(crate::tray::Tray::mock(&ctx, false, false));
        let run = |a: &mut App| {
            ctx.run_logic(&RawInput::default(), |ctx| a.try_start_in_tray(ctx))
                .viewport_commands
                .get(&ViewportId::ROOT)
                .is_some_and(|v| v.contains(&ViewportCommand::Visible(false)))
        };
        assert!(!run(&mut app));
        assert!(!run(&mut app));
        app.tray = Some(crate::tray::Tray::mock(&ctx, true, false));
        assert!(run(&mut app));
        assert!(!run(&mut app));
        app.startup = Startup::ToTray(Some(std::time::Instant::now()));
        app.load_error = Some("Read failed".into());
        assert!(!run(&mut app));
        app.load_error = None;
        app.startup = Startup::ToTray(Some(std::time::Instant::now()));
        app.welcome = Some(welcome::Welcome::new());
        assert!(!run(&mut app));
        app.welcome = None;
        app.startup = Startup::AwaitFrame;
        assert!(!run(&mut app));
        assert!(app.startup == Startup::AwaitFrame);
    }

    #[test]
    fn x_and_alt_f4_keep_drafts_but_tray_exit_really_quits() {
        use crate::tray::Tray;
        let ctx = Context::default();
        let mut app = App::workspace(&ctx);
        app.tray = Some(Tray::mock(&ctx, true, false));
        app.seq.steps.push(Step::Delay(100));
        let output = ctx.run_logic(&RawInput::default(), |ctx| app.close_window(ctx));
        assert_eq!(
            output.viewport_commands[&ViewportId::ROOT].as_slice(),
            &[ViewportCommand::Visible(false)]
        );
        let output = ctx.run_logic(&close_event(), |ctx| app.guard_window_close(ctx));
        assert_eq!(
            output.viewport_commands[&ViewportId::ROOT].as_slice(),
            &[
                ViewportCommand::Visible(false),
                ViewportCommand::CancelClose
            ]
        );
        app.tray = Some(Tray::mock(&ctx, true, true));
        let _ = ctx.run_logic(&RawInput::default(), |ctx| app.poll_tray(ctx));
        assert!(!app.closing && app.dirty());
        app.seq.steps.clear();
        app.tray = Some(Tray::mock(&ctx, true, true));
        let output = ctx.run_logic(&RawInput::default(), |ctx| app.poll_tray(ctx));
        assert_eq!(
            output.viewport_commands[&ViewportId::ROOT].as_slice(),
            &[ViewportCommand::Close]
        );
        let output = ctx.run_logic(&close_event(), |ctx| app.guard_window_close(ctx));
        assert!(output.viewport_commands.is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wayland_minimizes_for_both_close_paths_only_with_a_tray_host() {
        use crate::tray::{Tray, WindowMode};
        let ctx = Context::default();
        let mut app = App::workspace(&ctx);
        app.tray = Some(Tray::mock_window(&ctx, true, false, WindowMode::Minimize));
        app.startup = Startup::ToTray(Some(std::time::Instant::now()));
        let out = ctx.run_logic(&RawInput::default(), |ctx| app.try_start_in_tray(ctx));
        assert_eq!(
            out.viewport_commands[&ViewportId::ROOT],
            [ViewportCommand::Minimized(true)]
        );
        app.seq.steps.push(Step::Delay(100));
        let out = ctx.run_logic(&RawInput::default(), |ctx| app.close_window(ctx));
        assert_eq!(
            out.viewport_commands[&ViewportId::ROOT],
            [ViewportCommand::Minimized(true)]
        );
        let out = ctx.run_logic(&close_event(), |ctx| app.guard_window_close(ctx));
        assert_eq!(
            out.viewport_commands[&ViewportId::ROOT],
            [
                ViewportCommand::Minimized(true),
                ViewportCommand::CancelClose
            ]
        );
        assert!(app.dirty() && !app.closing);
        app.tray = Some(Tray::mock_window(&ctx, false, false, WindowMode::Minimize));
        let out = ctx.run_logic(&close_event(), |ctx| app.guard_window_close(ctx));
        assert_eq!(
            out.viewport_commands[&ViewportId::ROOT],
            [ViewportCommand::CancelClose]
        );
        assert!(app.dirty() && !app.closing);
        app.seq.steps.clear();
        let out = ctx.run_logic(&close_event(), |ctx| app.guard_window_close(ctx));
        assert!(out.viewport_commands.is_empty());
        let out = ctx.run_logic(&RawInput::default(), |ctx| app.close_window(ctx));
        assert_eq!(
            out.viewport_commands[&ViewportId::ROOT],
            [ViewportCommand::Close]
        );
    }
}
