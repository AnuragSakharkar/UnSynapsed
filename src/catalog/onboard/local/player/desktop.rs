//! Explicit macro shortcuts only. Never turn a newly imported or modified
//! macro into a running shortcut merely because a library name matches.
use super::*;
use crate::{foreground, hotkeys::Chord};
use ring::digest::{SHA256, digest};

#[cfg(target_os = "linux")]
mod x11;

pub(crate) mod assignments;
pub(crate) mod controls;

#[cfg(target_os = "linux")]
fn desktop_output(_program: &Program) -> Result<x11::Desktop> {
    x11::Desktop::open()
}

#[cfg(not(target_os = "linux"))]
fn desktop_output(p: &Program) -> Result<Option<output::Output>> {
    output::Output::open(p.pointer(), p.absolute()).map(Some)
}

/// Keyboard-only voices for dynamic strokes. Reuse shared modifier ownership
/// and the player's unconditional release on error, disconnect and shutdown.
pub(crate) fn key_voices(
    count: usize,
    _window: u64,
    _muted: &[u8],
) -> Result<impl FnMut(usize, &[u8]) -> Result<()> + use<>> {
    let desktop = desktop_output(&Program::Disabled)?;
    #[cfg(target_os = "linux")]
    let desktop = desktop.game(_window, _muted)?;
    let mut bank = Player::new(desktop, count);
    Ok(move |index: usize, keys: &[u8]| {
        ensure!(index < count, "Unknown dynamic action");
        bank.release(index)?;
        for &key in keys {
            bank.change(index, Key::Keyboard(key), true)?;
        }
        Ok(())
    })
}
/// Validate the actual timeline before it has a saved name or a shortcut.
pub(crate) fn check_draft(draft: &Sequence, library: &[Sequence]) -> Result<()> {
    draft.local_steps(library, validate_steps).map(drop)
}
fn program(name: &str, library: &[Sequence]) -> Result<Program> {
    Ok(Program::Macro(
        ActionKind::MacroRepeat,
        1,
        macro_steps(name, library)?,
    ))
}
fn revision_of(p: &Program) -> Result<[u8; 32]> {
    let Program::Macro(_, _, steps) = p else {
        bail!("Choose a macro.")
    };
    Ok(digest(&SHA256, &serde_json::to_vec(steps)?)
        .as_ref()
        .try_into()?)
}
pub(crate) fn revision(name: &str, library: &[Sequence]) -> Result<[u8; 32]> {
    revision_of(&program(name, library)?)
}
pub(crate) fn check(
    name: &str,
    library: &[Sequence],
    approved: [u8; 32],
    triggers: &[Chord],
) -> Result<()> {
    reviewed(name, library, approved, triggers).map(drop)
}
fn reviewed(
    name: &str,
    library: &[Sequence],
    approved: [u8; 32],
    triggers: &[Chord],
) -> Result<Program> {
    let p = program(name, library)?;
    ensure!(
        revision_of(&p)? == approved,
        "“{name}” changed. Review and save its global shortcut again."
    );
    let Program::Macro(_, _, steps) = &p else {
        bail!("Invalid macro")
    };
    ensure!(
        !steps
            .iter()
            .any(|s| matches!(s, Step::Down(k) if triggers.iter().any(|c|c.usage==*k))),
        "Choose trigger keys that the macro never presses."
    );
    ensure!(
        !cfg!(target_os = "linux")
            || !triggers.contains(&PASTE)
            || !steps.iter().any(|s| matches!(s, Step::Text(_))),
        "Remove the Ctrl+V shortcut before pasting Unicode text."
    );
    Ok(p)
}
/// The event clock and output belong to a short-lived worker. A minimized
/// window or a slow paint must never keep an action pressed. Dropping the
/// handle signals cancellation and joins the worker before another starts.
pub(crate) struct Session {
    pub method: Playback,
    pub target: foreground::Target,
    pub trigger: Option<Chord>,
    pub combined: Option<crate::bindings::combined::Combined>,
    pub revision: [u8; 32],
    next: usize,
    requests: std::sync::mpsc::Receiver<controls::Request>,
    stop: std::sync::mpsc::Sender<()>,
    join: Option<std::thread::JoinHandle<Result<bool>>>,
}
fn advance(program: &Program, next: usize) -> usize {
    if let Program::Macro(_, _, steps) = program
        && matches!(steps.first(), Some(Step::Part(MacroPart::Sequence)))
    {
        let end = boundary(steps, next + 1);
        if end < steps.len() {
            return end;
        }
    }
    0
}
use crate::bindings::playback::Playback;

pub(crate) enum Progress {
    Playing,
    Done,
    Interrupted,
}

fn configure(program: &mut Program, method: Playback) -> Result<()> {
    let Program::Macro(kind, count, steps) = program else {
        bail!("Choose a macro.")
    };
    ensure!(method.valid(), "Choose a repeat count from 2 to 255.");
    ensure!(
        method == Playback::Once || layout(steps)? == Layout::Standard,
        "This macro has its own press and release behavior."
    );
    // The shortcut scheduler runs each queued item once, with focus and
    // approval checks at the start of every item.
    (*kind, *count) = if method == Playback::Queue {
        Playback::Once.pair()
    } else {
        method.pair()
    };
    Ok(())
}

pub(crate) struct Shortcut<'a> {
    pub method: Playback,
    pub target: Option<&'a foreground::Target>,
    pub name: &'a str,
    pub library: &'a [Sequence],
    pub approved: [u8; 32],
    pub triggers: &'a [Chord],
}
/// Linux needs a persistent clipboard owner. Native text events on
/// Windows and macOS leave the clipboard alone.
#[derive(Clone, Default)]
pub(crate) struct Writer {
    #[cfg(target_os = "linux")]
    clipboard: std::sync::Arc<std::sync::Mutex<Option<arboard::Clipboard>>>,
}
impl Writer {
    fn enter(&self, value: &str, target: &foreground::Target) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            let mut owner = self
                .clipboard
                .lock()
                .map_err(|_| anyhow::anyhow!("Clipboard unavailable"))?;
            paste_into(value, &mut owner, target)
        }
        #[cfg(not(target_os = "linux"))]
        {
            allow_text(target)?;
            output::Output::unicode(value)
        }
    }
}
impl Session {
    pub fn start(
        trigger: Chord,
        call: Shortcut<'_>,
        writer: &Writer,
        next: usize,
        ctx: &eframe::egui::Context,
    ) -> Result<Self> {
        ensure!(
            trigger.mods == 0 && trigger.valid(),
            "Choose a free function key for macro playback."
        );
        Self::start_with(Some(trigger), call, writer, next, ctx)
    }
    /// A headset sensor sends a single action, with no keyboard trigger to poll.
    pub fn on_event(
        call: Shortcut<'_>,
        writer: &Writer,
        ctx: &eframe::egui::Context,
    ) -> Result<Self> {
        ensure!(
            call.method == Playback::Once,
            "Choose single playback for a headset action."
        );
        Self::start_with(None, call, writer, 0, ctx)
    }
    fn start_with(
        trigger: Option<Chord>,
        call: Shortcut<'_>,
        writer: &Writer,
        next: usize,
        ctx: &eframe::egui::Context,
    ) -> Result<Self> {
        let target = foreground::target().context("Focus the target application first.")?;
        ensure!(
            call.target.is_none_or(|t| *t == target),
            "The queued application's focus changed."
        );
        let running_target = target.clone();
        let Shortcut {
            method,
            name,
            library,
            approved,
            triggers,
            ..
        } = call;
        let mut program = reviewed(name, library, approved, triggers)?;
        configure(&mut program, method)?;
        let writer = writer.clone();
        let command = advance(&program, next);
        let (stop, cancel) = std::sync::mpsc::channel();
        let (device, requests) = controls::channel(ctx);
        let ctx = ctx.clone();
        let join = std::thread::Builder::new()
            .name("shortcut playback".into())
            .spawn(move || {
                let result = play(
                    program,
                    running_target,
                    trigger,
                    next,
                    cancel,
                    writer,
                    device,
                );
                ctx.request_repaint();
                result
            })?;
        Ok(Self {
            trigger,
            method,
            target,
            combined: None,
            revision: approved,
            next: command,
            requests,
            stop,
            join: Some(join),
        })
    }
    pub fn request(&self) -> Option<controls::Request> {
        let request = self.requests.try_recv().ok()?;
        if request.expired() || self.join.as_ref().is_none_or(|thread| thread.is_finished()) {
            return None;
        }
        Some(request)
    }
    pub fn next_command(&self) -> usize {
        self.next
    }
    pub fn tick(&mut self) -> Result<Progress> {
        if self.join.as_ref().is_some_and(|t| !t.is_finished()) {
            return Ok(Progress::Playing);
        }
        if let Some(t) = self.join.take()
            && t.join()
                .map_err(|_| anyhow::anyhow!("Playback stopped unexpectedly."))??
        {
            return Ok(Progress::Done);
        }
        Ok(Progress::Interrupted)
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.join.take() {
            let _ = t.join();
        }
    }
}

fn play(
    program: Program,
    target: foreground::Target,
    trigger: Option<Chord>,
    next: usize,
    cancel: std::sync::mpsc::Receiver<()>,
    writer: Writer,
    device: controls::Sender,
) -> Result<bool> {
    #[cfg(windows)]
    super::super::replacement::check_desktop()?;
    ensure!(target.focused(), "The target application changed.");
    let mut player = Player::new(desktop_output(&program)?, 1);
    player.voices[0].next_command = next;
    player.event(0, &program, true)?;
    let since = Instant::now();
    let mut down = true;
    loop {
        #[cfg(windows)]
        super::super::replacement::check_desktop()?;
        ensure!(
            since.elapsed() < Duration::from_secs(120),
            "Local shortcut stopped after two minutes."
        );
        if cancel.try_recv().is_ok() || !target.focused() {
            return Ok(false);
        }
        if down
            && !match trigger {
                Some(chord) => crate::controls::pressed(chord.usage)?,
                None => false,
            }
        {
            player.event(0, &program, false)?;
            down = false;
        }
        player.tick_with(0, &program, Instant::now(), |s| match s {
            Step::Text(v) => writer.enter(v, &target),
            Step::Audio(a) => a.run().map(drop),
            Step::Switch(action) => device.switch(action, &cancel, || target.focused()),
            _ => bail!("Unsupported desktop action"),
        })?;
        let v = &player.voices[0];
        if !v.running && (!down || !matches!(v.phase, Some(MacroPart::Hold))) {
            return Ok(true);
        }
        let wait = v.due.map_or(Duration::from_millis(1), |d| {
            d.saturating_duration_since(Instant::now())
                .min(Duration::from_millis(4))
        });
        if !matches!(
            cancel.recv_timeout(wait),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ) {
            return Ok(false);
        }
    }
}
/// Synapse's Text Function is a clipboard operation, independent of the US
/// keyboard expansion used for onboard macro rows. Never request or store
/// the old clipboard contents. On X11 the owner must remain alive.
pub(crate) const PASTE: Chord = Chord {
    usage: 25,
    mods: if cfg!(target_os = "macos") { 8 } else { 1 },
};
pub(crate) fn paste(text: &str, owner: &mut Option<arboard::Clipboard>) -> Result<()> {
    #[cfg(windows)]
    super::super::replacement::check_desktop()?;
    let target = foreground::target().context("Focus the target application first.")?;
    paste_into(text, owner, &target)
}
fn allow_text(target: &foreground::Target) -> Result<()> {
    let modifiers = crate::controls::read(&[224, 225, 226, 227, 228, 229, 230, 231], false)?;
    ensure!(
        modifiers.keys == 0,
        "Release the modifier keys before typing text."
    );
    ensure!(target.focused(), "The target application changed.");
    Ok(())
}
fn paste_into(
    text: &str,
    owner: &mut Option<arboard::Clipboard>,
    target: &foreground::Target,
) -> Result<()> {
    let program = Program::Chord(vec![if PASTE.mods == 8 { 227 } else { 224 }, PASTE.usage]);
    let mut player = Player::new(desktop_output(&program)?, 1);
    if owner.is_none() {
        *owner = Some(arboard::Clipboard::new().context("Clipboard unavailable")?);
    }
    allow_text(target)?;
    owner
        .as_mut()
        .context("Clipboard unavailable")?
        .set_text(text.to_owned())
        .context("Could not set the clipboard")?;
    ensure!(
        target.focused(),
        "Focus changed before pasting. The text is on the clipboard."
    );
    player.event(0, &program, true)?;
    player.event(0, &program, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approval_does_not_permit_repeating_a_part_based_macro() -> Result<()> {
        let mut standard = Program::Macro(ActionKind::MacroRepeat, 1, vec![Step::Wheel(false)]);
        configure(&mut standard, Playback::Multiple(7))?;
        assert!(matches!(
            standard,
            Program::Macro(ActionKind::MacroRepeat, 7, _)
        ));
        configure(&mut standard, Playback::Queue)?;
        assert!(matches!(
            standard,
            Program::Macro(ActionKind::MacroRepeat, 1, _)
        ));
        let mut parts = Program::Macro(
            ActionKind::MacroRepeat,
            1,
            vec![Step::Part(MacroPart::Sequence), Step::Wheel(false)],
        );
        assert!(configure(&mut parts, Playback::Held).is_err());
        assert!(configure(&mut parts, Playback::Toggle).is_err());
        assert!(configure(&mut parts, Playback::Queue).is_err());
        configure(&mut parts, Playback::Once)
    }

    #[test]
    fn sequence_cursor_moves_once_per_trigger_then_wraps() -> Result<()> {
        let command = Step::Part(MacroPart::Sequence);
        let items = [Sequence {
            name: "cycle".into(),
            steps: vec![
                command.clone(),
                Step::Down(6),
                Step::Up(6),
                command,
                Step::Wheel(true),
            ],
        }];
        let p = program("cycle", &items)?;
        assert_eq!(advance(&p, 0), 3);
        assert_eq!(advance(&p, 3), 0);
        Ok(())
    }
    #[test]
    fn editing_a_dependency_revokes_shortcut_approval_and_feedback_is_rejected() -> Result<()> {
        use Step::*;
        let mut library = [
            Sequence {
                name: "a".into(),
                steps: vec![Macro("b".into())],
            },
            Sequence {
                name: "b".into(),
                steps: vec![Down(58), Up(58)],
            },
        ];
        let approval = revision("a", &library)?;
        assert!(reviewed("a", &library, approval, &[]).is_ok());
        assert!(reviewed("a", &library, approval, &[Chord { usage: 58, mods: 0 }]).is_err());
        library[1].steps = vec![Wheel(false)];
        assert!(reviewed("a", &library, approval, &[]).is_err());
        library[1].steps = vec![RunCommand("inert".into())];
        assert!(revision("a", &library).is_err());
        Ok(())
    }
}
