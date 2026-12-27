//! Right-column dispatch for the selected layer. One table row per `Kind`
//! decides which COLOR, PROPERTIES and PLAYBACK controls render, so the
//! three sections never drift apart from the effect's own capabilities.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ColorMode {
    None,
    Solid,
    Gradient,
    Reactive,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReverseRule {
    Hidden,
    Reverse,
    Counterclockwise,
}

#[derive(Clone, Copy)]
pub(super) struct KindUi {
    pub(super) color: ColorMode,
    pub(super) color_palette: ColorMode,
    pub(super) reverse: ReverseRule,
    pub(super) angle: bool,
    pub(super) reactive: bool,
    pub(super) speed: bool,
    pub(super) width: bool,
    pub(super) split: bool,
    pub(super) pause: bool,
    pub(super) center: bool,
    pub(super) gain: bool,
    pub(super) duration: bool,
    pub(super) playback: bool,
    pub(super) density: bool,
    pub(super) custom_gradient: bool,
}

impl KindUi {
    pub(super) fn color(self, palette: bool) -> ColorMode {
        if palette {
            self.color_palette
        } else {
            self.color
        }
    }
}

const fn ui(color: ColorMode, color_palette: ColorMode, reverse: ReverseRule) -> KindUi {
    KindUi {
        color,
        color_palette,
        reverse,
        angle: false,
        reactive: false,
        speed: false,
        width: false,
        split: false,
        pause: false,
        center: false,
        gain: false,
        duration: false,
        playback: false,
        density: false,
        custom_gradient: false,
    }
}

use ColorMode::{Gradient, None as NoColor, Reactive, Solid};
use ReverseRule::{Counterclockwise, Hidden, Reverse as ReverseLabel};

pub(super) const TABLE: [(Kind, KindUi); 13] = [
    (
        Kind::Gradient,
        KindUi {
            duration: true,
            playback: true,
            ..ui(Gradient, Gradient, ReverseLabel)
        },
    ),
    (
        Kind::Static,
        KindUi {
            ..ui(Solid, Solid, Hidden)
        },
    ),
    (
        Kind::Breathing,
        KindUi {
            duration: true,
            playback: true,
            ..ui(Gradient, Gradient, ReverseLabel)
        },
    ),
    (
        Kind::Spectrum,
        KindUi {
            duration: true,
            playback: true,
            custom_gradient: true,
            ..ui(NoColor, Gradient, ReverseLabel)
        },
    ),
    (
        Kind::Wave,
        KindUi {
            angle: true,
            speed: true,
            width: true,
            split: true,
            pause: true,
            duration: true,
            playback: true,
            custom_gradient: true,
            ..ui(NoColor, Gradient, ReverseLabel)
        },
    ),
    (
        Kind::Wheel,
        KindUi {
            speed: true,
            center: true,
            duration: true,
            playback: true,
            custom_gradient: true,
            ..ui(NoColor, Gradient, Counterclockwise)
        },
    ),
    (
        Kind::Reactive,
        KindUi {
            reactive: true,
            ..ui(Reactive, Reactive, Hidden)
        },
    ),
    (
        Kind::Ripple,
        KindUi {
            speed: true,
            width: true,
            center: true,
            duration: true,
            playback: true,
            ..ui(Gradient, Gradient, ReverseLabel)
        },
    ),
    (
        Kind::Starlight,
        KindUi {
            duration: true,
            playback: true,
            density: true,
            ..ui(Gradient, Gradient, ReverseLabel)
        },
    ),
    (
        Kind::Fire,
        KindUi {
            angle: true,
            duration: true,
            playback: true,
            ..ui(Solid, Gradient, ReverseLabel)
        },
    ),
    (
        Kind::Tidal,
        KindUi {
            angle: true,
            speed: true,
            split: true,
            center: true,
            duration: true,
            playback: true,
            ..ui(Solid, Gradient, ReverseLabel)
        },
    ),
    (
        Kind::Battery,
        KindUi {
            ..ui(NoColor, NoColor, Hidden)
        },
    ),
    (
        Kind::Audio,
        KindUi {
            gain: true,
            custom_gradient: true,
            ..ui(Solid, Gradient, Hidden)
        },
    ),
];

pub(super) fn spec(kind: Kind) -> KindUi {
    TABLE
        .iter()
        .find_map(|&(candidate, spec)| (candidate == kind).then_some(spec))
        .expect("every Kind has a right-column dispatch row")
}
