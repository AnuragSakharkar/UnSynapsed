//! Editing is local to the draft. The device canvas never opens a transport.
use super::*;
use crate::studio::layout::{self, Cell, GROUPS, Layout, Selection};
use std::collections::BTreeSet;

pub(super) type Maps = BTreeMap<Output, (u8, bool, Option<Layout>)>;
type Set = BTreeSet<u16>;

#[cfg(test)]
mod tests;
/// Canvas shortcut rows, listed on hover over the toolbar's shortcuts icon.
const SHORTCUTS: [&str; 11] = [
    "Undo — Ctrl+Z · Redo — Ctrl+Shift+Z or Ctrl+Y",
    "Copy — Ctrl+C · Copy all layers — Ctrl+Shift+C",
    "Paste — Ctrl+V · Paste all layers — Ctrl+Shift+V",
    "Duplicate layer — Ctrl+D · Delete layer — Delete",
    "Save — Ctrl+S or Enter · Rename layer — Ctrl+E",
    "Selector S · Pen P · Paint Bucket B · Move M · Clear Selection C",
    "Exit Move — Esc · Fit all — Ctrl+Shift+F · Actual size — Ctrl+F",
    "Device names — Ctrl+L · Pan — Space + drag · Zoom — Ctrl + wheel",
    "Select lights — drag or Ctrl-click · Shift-drag adds · Alt-drag removes",
    "Select all or invert — All and Invert above the canvas",
    "Move device — drag the handle · Resize — drag a corner",
];
fn shortcuts_panel(ui: &mut Ui) {
    ui.set_max_width(380.);
    ui.label(RichText::new(tr("Canvas shortcuts")).strong());
    ui.separator();
    for row in SHORTCUTS {
        ui.label(tr(row));
    }
}
/// Zone 0 is not a device zone. A mask containing only this value means the
/// layer is not applied to any light: an empty mask selects every zone.
const CLEARED_ZONE: u8 = 0;
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Tool {
    #[default]
    Select,
    Pen,
    Bucket,
    Move,
    Clear,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum CanvasAction {
    Copy,
    Paste,
    Move,
    Reset,
    Clear,
    Refresh,
}
fn canvas_menu(response: &Response, can_paste: bool) -> Option<CanvasAction> {
    let mut action = None;
    response.clone().context_menu(|ui| {
        if ui.button(tr("Copy Selected Effect")).clicked() {
            action = Some(CanvasAction::Copy);
        }
        if ui
            .add_enabled(can_paste, Button::new(tr("Paste")))
            .clicked()
        {
            action = Some(CanvasAction::Paste);
        }
        if ui
            .button(tr("Move"))
            .on_hover_text(tr(
                "Make all devices repositionable. Press ESC to exit this mode.",
            ))
            .clicked()
        {
            action = Some(CanvasAction::Move);
        }
        if ui.button(tr("Reset to Default")).clicked() {
            action = Some(CanvasAction::Reset);
        }
        if ui.button(tr("Clear Selection")).clicked() {
            action = Some(CanvasAction::Clear);
        }
        if ui.button(tr("Refresh")).clicked() {
            action = Some(CanvasAction::Refresh);
        }
        if action.is_some() {
            ui.close();
        }
    });
    action
}
#[derive(Clone, Copy, PartialEq)]
enum Op {
    Set,
    Add,
    Remove,
    Toggle,
}
impl Op {
    fn from(m: Modifiers, pen: bool) -> Self {
        if m.alt {
            Self::Remove
        } else if m.command {
            Self::Toggle
        } else if m.shift || pen {
            Self::Add
        } else {
            Self::Set
        }
    }
    fn apply(self, prior: &Set, hits: &Set) -> Set {
        match self {
            Self::Set => hits.clone(),
            Self::Add => prior.union(hits).copied().collect(),
            Self::Remove => prior.difference(hits).copied().collect(),
            Self::Toggle => prior.symmetric_difference(hits).copied().collect(),
        }
    }
}

struct StrokeState {
    target: Output,
    origin: Pos2,
    last: Pos2,
    hits: Set,
    initial: Set,
    op: Op,
}
#[derive(Default)]
pub(super) struct Canvas {
    // Preview only the canvas pointer. No keyboard input in the editor.
    pulse: Option<(Output, u16, Instant, Rgb)>,
    hover_key: Option<(Output, u16)>,
    tool: Tool,
    pub(super) current: Option<Output>,
    arranged: Option<Output>,
    pub(super) connected: BTreeSet<Output>,
    search: String,
    variants: BTreeMap<Output, u8>,
    zoom: f32,
    pan: Vec2,
    fit: f32,
    /// Multi-device canvas framing: fitted zoom and the virtual point it centres on.
    /// Frozen while a pointer button is held so dragging or resizing never rescales.
    scene_fit: Option<(f32, Vec2)>,
    hand: bool,
    pub(super) center: bool,
    drawing: Option<StrokeState>,
    no_names: bool,
    pub(super) rename: bool,
    clipboard: Vec<Layer>,
    pub(super) save: bool,
    pub(super) retry_lighting: Option<u16>,
    notice: String,
}
fn model(t: Output) -> u16 {
    match t {
        Output::Product(id) => id,
        Output::Mouse => crate::model::WIRED,
        Output::Dock => crate::model::DOCK,
    }
}
fn locale(id: u8) -> &'static str {
    match id {
        1 => "US",
        2 => "Greek",
        3 => "German",
        4 => "French",
        5 => "Russian",
        6 => "UK",
        7 => "Nordic",
        8 => "Traditional Chinese",
        9 => "Korean",
        10 => "Turkish",
        11 => "Thai",
        12 => "Japanese",
        13 => "Brazilian",
        14 => "Latin American",
        15 => "Swiss",
        16 => "Spanish",
        17 => "Italian",
        18 => "Portuguese",
        _ => "Layout",
    }
}
fn layout_name(id: u8) -> String {
    format!("{} ({id})", tr(locale(id)))
}
fn zone(c: &Cell, z: &[(u8, &str)]) -> u8 {
    if z.iter().any(|p| p.0 == c.region) {
        c.region
    } else if z.iter().any(|p| p.0 == 5) {
        5
    } else {
        z.first().map_or(0, |p| p.0)
    }
}
fn bucket(c: &Cell, map: &Layout) -> Set {
    let first = c.groups.trailing_zeros();
    map.visible()
        .filter(|p| {
            if first < 32 {
                p.groups & (1 << first) != 0
            } else {
                p.region == c.region
            }
        })
        .map(|p| p.id)
        .collect()
}

impl Canvas {
    fn input(&mut self, ui: &mut Ui, t: &mut Timeline, active: &mut usize) {
        self.save = false;
        if !ui.is_enabled()
            || ui.ctx().memory(|m| m.focused().is_some())
            || ui.input(|i| i.pointer.any_down())
        {
            return;
        }
        let ctrl = Modifiers::COMMAND;
        let both = ctrl | Modifiers::SHIFT;
        let key = |m, k| ui.input_mut(|i| i.consume_key(m, k));
        if self.tool == Tool::Move && key(Modifiers::NONE, Key::Escape) {
            self.tool = Tool::Select;
        }
        if key(both, Key::F) {
            self.reset_view();
        } else if key(ctrl, Key::F) {
            self.reset_view();
            self.zoom = 1.;
        }
        if key(ctrl, Key::L) {
            self.no_names = !self.no_names
        }
        if key(ctrl, Key::E) {
            self.rename = true;
        }
        if key(ctrl, Key::S) || key(Modifiers::NONE, Key::Enter) {
            self.save = true;
        }
        if key(ctrl, Key::D) && t.layers.len() < 32 {
            t.layers.insert(*active, t.layers[*active].clone());
        }
        if (key(Modifiers::NONE, Key::Delete) || key(Modifiers::NONE, Key::Backspace))
            && t.layers.len() > 1
        {
            t.layers.remove(*active);
            *active = (*active).min(t.layers.len() - 1);
        }
        for (k, tool) in [
            (Key::S, Tool::Select),
            (Key::P, Tool::Pen),
            (Key::B, Tool::Bucket),
            (Key::M, Tool::Move),
            (Key::C, Tool::Clear),
        ] {
            if key(Modifiers::NONE, k) {
                self.tool = tool;
                self.hand = false;
            }
        }
        if key(both, Key::C) {
            self.clipboard = t.layers.clone();
            self.notice = format!("Copied {} layers", t.layers.len());
        } else if key(ctrl, Key::C) || ui.input(|i| i.events.contains(&Event::Copy)) {
            self.clipboard = vec![t.layers[*active].clone()];
            self.notice = "Copied effect".into();
        }
        let all = key(both, Key::V);
        if all
            || key(ctrl, Key::V)
            || ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Paste(_))))
        {
            self.paste(t, *active, None, all);
        }
    }

    fn paste(&mut self, t: &mut Timeline, active: usize, target: Option<Output>, all: bool) {
        if self.clipboard.is_empty() {
            return;
        }
        let count = if all { self.clipboard.len() } else { 1 };
        if t.layers.len() - 1 + count > 32 {
            self.notice = "A timeline can contain up to 32 layers.".into();
            return;
        }
        let dst_folder = t.layers[active].folder.clone();
        let dst_target = t.layers[active].target;
        let dst_mask = t.layers[active].mask.clone();
        let dst_pixels = t.layers[active].pixels.clone();
        let length = t.length;
        let layers = self
            .clipboard
            .iter()
            .take(count)
            .cloned()
            .map(|mut l| {
                l.folder.clone_from(&dst_folder);
                match target {
                    Some(id) => {
                        l.target = Some(id);
                        if dst_target == Some(id) {
                            l.mask.clone_from(&dst_mask);
                            l.pixels.clone_from(&dst_pixels);
                        } else {
                            l.mask.clear();
                            l.pixels = None;
                        }
                    }
                    None => {
                        l.target = dst_target;
                        l.mask.clone_from(&dst_mask);
                        l.pixels.clone_from(&dst_pixels);
                    }
                }
                l.end = l.end.min(length);
                l.start = l.start.min(l.end - 1);
                l
            })
            .collect::<Vec<_>>();
        t.layers.splice(active..=active, layers);
        self.notice = "Pasted onto selection".into();
    }

    fn apply_action(
        &mut self,
        action: CanvasAction,
        t: &mut Timeline,
        active: usize,
        target: Output,
    ) {
        match action {
            CanvasAction::Copy => {
                self.clipboard = vec![t.layers[active].clone()];
                self.notice = "Copied effect".into();
            }
            CanvasAction::Paste => self.paste(t, active, Some(target), false),
            CanvasAction::Move => {
                self.tool = Tool::Move;
                self.hand = false;
            }
            CanvasAction::Reset => {
                t.layers[active].reset();
                self.notice = "Reset effect".into();
            }
            CanvasAction::Clear => {
                let layer = &mut t.layers[active];
                if layer.target.is_none_or(|t| t == target) {
                    layer.target = Some(target);
                    layer.pixels = None;
                    layer.mask = BTreeSet::from([CLEARED_ZONE]);
                }
            }
            CanvasAction::Refresh => self.retry_lighting = Some(model(target)),
        }
    }

    pub(super) fn reset_view(&mut self) {
        self.zoom = 0.;
        self.fit = 0.;
        self.scene_fit = None;
        self.pan = Vec2::ZERO;
        self.drawing = None;
    }

    fn covered(&self, t: &Timeline, zones: &Zones) -> BTreeSet<Output> {
        let mut ids: BTreeSet<Output> = zones
            .keys()
            .copied()
            .chain(self.connected.iter().copied())
            .chain(t.layers.iter().filter_map(|l| l.target))
            .chain(t.positions.keys().copied())
            .chain(t.extents.keys().copied())
            .collect();
        ids.extend(self.current);
        ids
    }

    fn choose(
        &mut self,
        ui: &mut Ui,
        l: &mut Layer,
        zones: &Zones,
        covered: &BTreeSet<Output>,
    ) -> Option<Output> {
        let old = l.target;
        let known: BTreeSet<Output> = zones
            .keys()
            .copied()
            .chain(self.connected.iter().copied())
            .collect();
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Device"));
            ComboBox::from_id_salt("layer-output")
                .width(230.)
                .truncate()
                .selected_text(l.target.map_or(tr("All devices"), output_name))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut l.target, None, tr("All devices"));
                    if l.target.is_none() && covered.len() > 1 {
                        ui.menu_button(tr("Show on canvas"), |ui| {
                            for &t in covered {
                                if layout::variants(model(t)).next().is_some()
                                    && ui
                                        .selectable_value(
                                            &mut self.current,
                                            Some(t),
                                            output_name(t),
                                        )
                                        .clicked()
                                {
                                    self.arranged = Some(t);
                                    ui.close();
                                }
                            }
                        });
                    }
                    for &t in &known {
                        ui.selectable_value(&mut l.target, Some(t), output_name(t));
                    }
                });
            crate::ui::style::editable_menu(ui, tr("Design offline"), |ui| {
                ui.add(
                    TextEdit::singleline(&mut self.search)
                        .hint_text(tr("Find a lighting layout"))
                        .desired_width(250.),
                );
                let filter = self.search.trim().to_lowercase();
                let mut models = layout::models()
                    .map(Output::model)
                    .filter(|t| {
                        !known.contains(t)
                            && (output_name(*t).to_lowercase().contains(&filter)
                                || t.name().to_lowercase().contains(&filter))
                            && (matches!(t, Output::Mouse | Output::Dock)
                                || layout::variants(model(*t)).any(|(_, m)| m.frames))
                    })
                    .collect::<Vec<_>>();
                models.sort_by_key(|t| output_name(*t));
                ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                    if models.is_empty() {
                        ui.weak(tr("No matching layouts"));
                    }
                    for t in models {
                        if ui
                            .selectable_value(&mut l.target, Some(t), output_name(t))
                            .clicked()
                        {
                            self.search.clear();
                            ui.close();
                        }
                    }
                });
            });
            if old != l.target {
                l.mask.clear();
                l.pixels = None;
            }
        });
        let target = l
            .target
            .or_else(|| self.current.filter(|v| covered.contains(v)))
            .or_else(|| {
                covered
                    .iter()
                    .find(|t| layout::variants(model(**t)).next().is_some())
                    .copied()
            })
            .or_else(|| covered.iter().next().copied());
        if self.current != target {
            self.current = target;
            if covered.len() <= 1 {
                self.reset_view();
            }
        }
        target
    }

    fn tools(&mut self, ui: &mut Ui, t: &mut Timeline, multi_or_move: bool) {
        ui.horizontal_wrapped(|ui| {
            for (tool, name, tip) in [
                (
                    Tool::Select,
                    tr("Selector"),
                    tr("S · Drag a box or Ctrl-click individual lights"),
                ),
                (
                    Tool::Pen,
                    tr("Pen"),
                    tr("P · Draw onto lights. Alt-drag to erase"),
                ),
                (
                    Tool::Bucket,
                    tr("Paint Bucket"),
                    tr("B · Fill the highlighted group"),
                ),
                (
                    Tool::Move,
                    tr("Move"),
                    tr("M · Arrange devices to direct traveling effects"),
                ),
                (
                    Tool::Clear,
                    tr("Clear Selection"),
                    tr("C · Remove the applied effect from selected lights"),
                ),
            ] {
                if ui
                    .selectable_label(!self.hand && self.tool == tool, name)
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.tool = tool;
                    self.hand = false;
                }
            }
            ui.separator();
            let zoom = if self.zoom > 0. {
                self.zoom
            } else {
                self.fit.max(0.1)
            };
            let steps = [0.1, 0.25, 0.5, 1., 2., 3., 4.];
            if small(ui, "−").clicked() {
                self.zoom = steps
                    .into_iter()
                    .rev()
                    .find(|&s| s < zoom - 0.001)
                    .unwrap_or(0.1);
            }
            if ui
                .small_button(format!("{:.0}%", zoom * 100.))
                .on_hover_text(tr("Actual size · Ctrl + F"))
                .clicked()
            {
                self.reset_view();
                self.zoom = 1.;
            }
            if small(ui, "+").clicked() {
                self.zoom = steps.into_iter().find(|&s| s > zoom + 0.001).unwrap_or(4.);
            }
            ui.menu_button(tr("Fit all"), |ui| {
                if ui.button(tr("Fit all")).clicked() {
                    self.reset_view();
                    ui.close();
                }
                if ui.button(tr("Actual size · Ctrl + F")).clicked() {
                    self.reset_view();
                    self.zoom = 1.;
                    ui.close();
                }
            })
            .response
            .on_hover_text(tr("Fit to canvas · Ctrl + Shift + F"));
            ui.toggle_value(&mut self.hand, tr("Pan"))
                .on_hover_text(tr("Space + drag to pan · Ctrl + wheel to zoom"));
            ui.separator();
            small(ui, "?").on_hover_ui(shortcuts_panel);
            if multi_or_move {
                ui.separator();
                let mut show = !self.no_names;
                if ui.checkbox(&mut show, tr("Device names")).changed() {
                    self.no_names = !show;
                }
                if ui
                    .add_enabled_ui(!t.positions.is_empty(), |ui| {
                        small(ui, tr("Reset positions"))
                    })
                    .inner
                    .clicked()
                {
                    t.positions.clear();
                }
                if ui
                    .add_enabled_ui(!t.extents.is_empty(), |ui| small(ui, tr("Reset sizes")))
                    .inner
                    .clicked()
                {
                    t.extents.clear();
                }
            }
            if !self.notice.is_empty() && ui.small_button(notice(&self.notice)).clicked() {
                self.notice.clear();
            }
        });
    }
}
struct Board<'a> {
    target: Output,
    id: u8,
    layout: &'a Layout,
    pixels: bool,
    zones: &'a [(u8, &'static str)],
    /// Lights can be selected and edited. Otherwise the board is a preview of the
    /// device illustration only (no readable zones for its zone-based layout).
    editable: bool,
}
/// Cell fill for a device whose lights cannot be read (disconnected, blocked by
/// another lighting controller, or not probed yet).
const OFFLINE_CELL: Color32 = Color32::from_gray(64);
impl Board<'_> {
    fn initial(&self, l: &Layer) -> Set {
        if self.pixels {
            l.pixels.as_ref().map_or_else(Set::new, |p| p.cells.clone())
        } else {
            self.layout
                .visible()
                .filter(|c| l.mask.contains(&zone(c, self.zones)))
                .map(|c| c.id)
                .collect()
        }
    }
    fn selection(&self, l: &Layer) -> Set {
        if l.mask.is_empty() && l.pixels.is_none() {
            self.layout.all()
        } else if !l.mask.is_empty() {
            self.layout
                .visible()
                .filter(|c| l.mask.contains(&zone(c, self.zones)))
                .map(|c| c.id)
                .collect()
        } else {
            self.initial(l)
        }
    }
    fn set(&self, l: &mut Layer, cells: Set) {
        if self.pixels
            && l.kind == Kind::Reactive
            && !cells.is_empty()
            && cells == self.layout.all()
        {
            // Selecting All should restore the native preset path.
            l.pixels = None;
            l.mask.clear();
        } else if self.pixels {
            if cells.is_empty() {
                l.pixels = None;
                l.mask = BTreeSet::from([CLEARED_ZONE]);
            } else {
                l.pixels = Some(Selection {
                    layout: self.id,
                    cells,
                });
                l.mask.clear();
            }
        } else {
            let mask = self
                .layout
                .visible()
                .filter(|c| cells.contains(&c.id))
                .map(|c| zone(c, self.zones))
                .filter(|&id| id != 0)
                .collect::<BTreeSet<_>>();
            l.pixels = None;
            l.mask = if mask.is_empty() {
                BTreeSet::from([CLEARED_ZONE])
            } else {
                mask
            };
        }
        l.target = Some(self.target);
    }
    fn quick(&self, ui: &mut Ui, l: &mut Layer) {
        let bits = self.layout.visible().fold(0, |bits, c| bits | c.groups);
        if !self.pixels {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let all = self.layout.all();
            let n = self.selection(l).len();
            ui.label(trf!("{0} / {1} lights", n, all.len()));
            if small(ui, tr("All")).clicked() {
                self.set(l, all.clone())
            }
            if small(ui, tr("Invert")).clicked() {
                self.set(l, all.difference(&self.selection(l)).copied().collect())
            }
            if bits != 0 {
                ui.menu_button(tr("Quick selections"), |ui| {
                    for (i, &label) in GROUPS.iter().enumerate() {
                        if bits & (1 << i) != 0 && ui.button(label).clicked() {
                            let hits = self
                                .layout
                                .visible()
                                .filter(|c| c.groups & (1 << i) != 0)
                                .map(|c| c.id)
                                .collect();
                            self.set(
                                l,
                                Op::from(ui.input(|i| i.modifiers), false)
                                    .apply(&self.initial(l), &hits),
                            );
                            ui.close();
                        }
                    }
                });
            }
        });
    }
    fn color(
        &self,
        t: &Timeline,
        cell: &Cell,
        ms: u32,
        battery: Option<u8>,
        press: Option<crate::studio::Press>,
    ) -> Option<Rgb> {
        let z = zone(cell, self.zones);
        let rank = self.zones.iter().position(|(id, _)| *id == z).unwrap_or(0);
        if t.reactive() {
            t.pixel_with_press(ms, z, self.layout, cell, 0., press).ok()
        } else if t.matrix_layout().is_some() || t.screen() {
            t.pixel(ms, z, self.layout, cell, 0.).ok()
        } else {
            t.sample(ms, z, rank, battery, 0.).ok()
        }
    }
}
fn chip(cell: &Cell, r: Rect, scale: f32) -> Rect {
    let [x, y, w, h] = cell.bounds.map(f32::from);
    Rect::from_center_size(
        r.min + vec2(x, y) * scale,
        vec2((w * scale).max(3.), (h * scale).max(3.)),
    )
}

fn preview_scene(
    t: &Timeline,
    target: Output,
    layout: Option<&Layout>,
    slice: Option<unsynapsed_engine::screencast::frame::CanvasSlice>,
    preview: Option<&unsynapsed_engine::screencast::frame::PreviewFrame>,
) -> Timeline {
    let mut scene = t.selected(target).into_owned();
    if slice.is_some() {
        scene.canvas_slice = slice;
    }
    if let Some(pf) = preview
        && scene.screen()
    {
        for l in scene.layers.iter_mut().filter(|l| l.enabled()) {
            if let Some(area) = l.screen_area() {
                let layer_slice = if l.target.is_some() {
                    None
                } else {
                    scene.canvas_slice
                };
                if let Some(map) = layout {
                    l.screen_cells = pf.sample_layout(area, map, layer_slice);
                }
                if let Some(rgb) = pf.sample_mean(area, layer_slice) {
                    for v in l.stops.values_mut() {
                        *v = rgb;
                    }
                }
            }
        }
    }
    scene
}

struct Resolved<'a> {
    board: Option<Board<'a>>,
    /// The device currently reports live lighting zones.
    online: bool,
    zones: &'a [(u8, &'static str)],
    id: Option<u8>,
    live: Option<(u8, bool)>,
    available: Vec<u8>,
    saved: Option<u8>,
    playable: bool,
    dedicated: bool,
}

impl Canvas {
    fn resolve<'a>(
        &self,
        target: Output,
        t: &Timeline,
        zones: &'a Zones,
        maps: &'a Maps,
    ) -> Resolved<'a> {
        let dedicated = matches!(target, Output::Mouse | Output::Dock);
        let pid = model(target);
        let saved = t
            .layers
            .iter()
            .find(|l| l.target == Some(target) && l.pixels.is_some())
            .and_then(|l| l.pixels.as_ref().map(|p| p.layout));
        let live = maps.get(&target).map(|(id, live, _)| (*id, *live));
        let available = layout::variants(pid)
            .filter(|(_, m)| m.frames)
            .map(|p| p.0)
            .collect::<Vec<_>>();
        // Same choice as the single-device view, then any layout (including
        // zone-based keyboard, laptop and stand layouts) so the canvas always has
        // a device illustration to draw.
        let fallback = layout::variants(pid).next();
        let id = saved
            .or(live.map(|x| x.0))
            .or_else(|| self.variants.get(&target).copied())
            .or_else(|| available.first().copied())
            .or_else(|| dedicated.then_some(0))
            .or(fallback.map(|p| p.0));
        let shape = id
            .and_then(|lid| {
                maps.get(&target)
                    .and_then(|(layout_id, _, m)| m.as_ref().filter(|_| lid == *layout_id))
                    .or_else(|| layout::find(pid, lid))
                    .map(|m| (lid, m))
            })
            .or(fallback);
        let playable = live.is_none_or(|(edition, frames)| {
            frames && id.is_some_and(|lid| layout::same_frame_map(pid, lid, edition))
        });
        let items = zones
            .get(&target)
            .map(|x| x.as_slice())
            .unwrap_or_else(|| match target {
                Output::Mouse => crate::model::route(pid).model.zones,
                Output::Dock => &[(crate::model::DOCK_ZONE, "Dock")],
                _ => &[],
            });
        let board = shape.map(|(lid, layout)| {
            let pixels = layout.frames && !dedicated && (playable || saved.is_some());
            // A layout substituted for an unknown saved/live id stays a preview.
            let editable = id == Some(lid)
                && (pixels
                    || (!items.is_empty()
                        && (items.len() == 1
                            || layout
                                .visible()
                                .any(|c| items.iter().any(|p| p.0 == c.region)))));
            Board {
                target,
                id: lid,
                layout,
                pixels,
                zones: items,
                editable,
            }
        });
        Resolved {
            board,
            online: zones.contains_key(&target),
            zones: items,
            id,
            live,
            available,
            saved,
            playable,
            dedicated,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn scene_canvas(
        &mut self,
        ui: &mut Ui,
        ids: &BTreeSet<Output>,
        t: &mut Timeline,
        active: usize,
        ms: u32,
        zones: &Zones,
        maps: &Maps,
        battery: Option<u8>,
        preview_frame: Option<&unsynapsed_engine::screencast::frame::PreviewFrame>,
    ) {
        if ids.is_empty() {
            return;
        }
        ui.weak(if self.tool == Tool::Move {
            tr("Drag devices to arrange waves and shared screen regions. Drag a corner to resize.")
        } else {
            tr("Drag a device handle to move, or a corner to resize. Click a device to edit its lights.")
        });
        let h = (ui.ctx().content_rect().height() - 540.).clamp(285., 415.);
        let (frame, bg) =
            ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click_and_drag());
        ui.painter().rect_filled(frame, 5, Color32::from_gray(11));

        let panning = self.hand
            || ui.input(|i| i.key_down(Key::Space)) && ui.ctx().memory(|m| m.focused().is_none());

        let base_area = frame.shrink2(vec2(12., 12.));
        // 100 % shows the whole 2000-unit arrangement width. The scale is the same
        // on both axes so every device keeps the aspect of its illustration.
        let actual = base_area.width().max(1.) / 2000.;
        let defaults = crate::studio::default_positions(ids);
        let mut origins = BTreeMap::new();
        for &id in ids {
            origins.insert(id, t.positions.get(&id).copied().unwrap_or(defaults[&id]));
        }
        let extent = |id: Output| {
            t.extents
                .get(&id)
                .copied()
                .unwrap_or_else(|| crate::studio::default_extent(id))
        };
        let content = origins
            .iter()
            .map(|(&id, &xy)| {
                let [w, h] = extent(id).map(f32::from);
                Rect::from_center_size(pos2(xy[0].into(), xy[1].into()), vec2(w, h))
            })
            .reduce(Rect::union)
            .unwrap_or(Rect::from_center_size(Pos2::ZERO, Vec2::splat(400.)));
        let content = content.expand2(content.size() * 0.04 + vec2(24., 36.));
        if self.scene_fit.is_none() || !ui.input(|i| i.pointer.any_down()) {
            let fit = (base_area.width() / content.width())
                .min(base_area.height() / content.height())
                / actual;
            self.scene_fit = Some((fit.clamp(0.1, 4.), content.center().to_vec2()));
        }
        let (fit, focus) = self.scene_fit.unwrap_or((1., Vec2::ZERO));
        self.fit = fit;
        let mut zoom = if self.zoom > 0. { self.zoom } else { fit };
        if ui.rect_contains_pointer(frame) {
            let delta = ui.input(|i| i.zoom_delta());
            if (delta - 1.).abs() > 0.00001
                && let Some(p) = ui.input(|i| i.pointer.hover_pos())
            {
                self.zoom = (zoom * delta).clamp(0.1, 4.);
                let relative = p - frame.center();
                self.pan = relative - (relative - self.pan) * (self.zoom / zoom);
                zoom = self.zoom;
            }
        }
        if panning && bg.dragged() {
            self.pan += bg.drag_delta();
            self.drawing = None;
        }
        let limit = ((content.size() * actual * zoom - frame.size()) * 0.5 + Vec2::splat(32.))
            .max(Vec2::ZERO);
        if ui.rect_contains_pointer(frame) && ui.is_enabled() {
            ui.input_mut(|i| {
                if i.modifiers.command {
                    return;
                }
                let mut delta = i.smooth_scroll_delta();
                if i.modifiers.shift || (limit.y == 0. && limit.x > 0.) {
                    delta = vec2(delta.x + delta.y, 0.);
                }
                let next = (self.pan + delta).clamp(-limit, limit);
                if next != self.pan {
                    self.pan = next;
                    i.smooth_scroll_delta = Vec2::ZERO;
                }
            });
        }
        self.pan = self.pan.clamp(-limit, limit);

        let unit = Vec2::splat(actual * zoom);
        let origin_center = base_area.center() + self.pan - focus * unit;

        if !self.arranged.is_some_and(|id| origins.contains_key(&id)) {
            self.arranged = origins.keys().next().copied();
        }
        let effective_canvas = unsynapsed_engine::screencast::frame::VirtualRect::union(
            origins.iter().map(|(&id, &xy)| {
                unsynapsed_engine::screencast::frame::VirtualRect::from_center_extent(
                    xy,
                    extent(id),
                )
            }),
        );

        let rects: Vec<(Output, Pos2, [u16; 2], Rect)> = origins
            .iter()
            .map(|(&id, &xy)| {
                let at = origin_center + vec2(xy[0] as f32, xy[1] as f32) * unit;
                let ext = extent(id);
                let size = vec2(
                    (ext[0] as f32 * unit.x).max(28.),
                    (ext[1] as f32 * unit.y).max(24.),
                );
                (id, at, ext, Rect::from_center_size(at, size))
            })
            .collect();

        let canvas_painter = ui.painter_at(frame);
        if origins.len() > 1
            && let Some(bounds) = rects
                .iter()
                .map(|&(_, _, _, rect)| rect)
                .reduce(Rect::union)
        {
            canvas_painter.rect_stroke(
                bounds,
                4,
                Stroke::new(1., GREEN.gamma_multiply(0.35)),
                StrokeKind::Outside,
            );
        }

        let move_mode = self.tool == Tool::Move;
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let mut menu_action = None;
        for (id, at, ext, rect) in rects {
            let grip =
                Rect::from_min_max(rect.right_bottom() - vec2(10., 10.), rect.right_bottom());
            let strip_h = 14.0_f32.min(rect.height() * 0.45);
            let top_strip =
                Rect::from_min_max(rect.left_top(), pos2(rect.right(), rect.top() + strip_h));
            let body_rect =
                Rect::from_min_max(pos2(rect.left(), top_strip.bottom()), rect.right_bottom());

            let body = if move_mode {
                None
            } else {
                Some(ui.interact(
                    body_rect,
                    ui.id().with(("edit-device", id)),
                    Sense::click_and_drag(),
                ))
            };
            let handle = ui.interact(
                if move_mode { rect } else { top_strip },
                ui.id().with(("move-device", id)),
                Sense::click_and_drag(),
            );
            let resize = ui.interact(
                grip,
                ui.id().with(("resize-device", id)),
                Sense::click_and_drag(),
            );

            let can_paste = !self.clipboard.is_empty();
            let menu = canvas_menu(&handle, can_paste)
                .or_else(|| body.as_ref().and_then(|b| canvas_menu(b, can_paste)));
            if let Some(action) = menu {
                menu_action = Some((action, id));
            }

            if resize.clicked() || resize.drag_started() || resize.dragged() {
                self.arranged = Some(id);
                self.current = Some(id);
            }
            if resize.dragged()
                && !panning
                && let Some(p) = resize.interact_pointer_pos()
            {
                if t.positions.is_empty() {
                    t.positions = origins.clone();
                }
                let w = ((p.x - at.x) * 2. / unit.x).round().clamp(
                    crate::studio::EXTENT_MIN as f32,
                    crate::studio::EXTENT_MAX as f32,
                ) as u16;
                let h = ((p.y - at.y) * 2. / unit.y).round().clamp(
                    crate::studio::EXTENT_MIN as f32,
                    crate::studio::EXTENT_MAX as f32,
                ) as u16;
                t.extents.insert(id, [w, h]);
            }

            if handle.clicked() || handle.drag_started() || handle.dragged() {
                self.arranged = Some(id);
                self.current = Some(id);
            }
            if handle.dragged() && !resize.dragged() && !panning {
                let delta = handle.drag_delta();
                if delta != Vec2::ZERO {
                    if t.positions.is_empty() {
                        t.positions = origins.clone();
                    }
                    let prev = t.positions.get(&id).copied().unwrap_or(origins[&id]);
                    let nx = (f32::from(prev[0]) + delta.x / unit.x)
                        .round()
                        .clamp(-1000., 1000.) as i16;
                    let ny = (f32::from(prev[1]) + delta.y / unit.y)
                        .round()
                        .clamp(-1000., 1000.) as i16;
                    t.positions.insert(id, [nx, ny]);
                }
            }

            let resolved = self.resolve(id, t, zones, maps);
            let mut inner = Rect::from_min_max(
                pos2(
                    rect.left() + 4.,
                    rect.top() + if move_mode { 4. } else { strip_h + 2. },
                ),
                pos2(
                    rect.right() - 4.,
                    rect.bottom() - if self.no_names { 4. } else { 18. },
                ),
            );
            if inner.width() < 16. || inner.height() < 12. {
                // Too small to reserve space for the handle and name: draw the
                // illustration across the whole card instead of dropping it.
                inner = rect.shrink(3.);
            }
            let layout_view = resolved.board.as_ref().and_then(|b| {
                let art = art::get(b.layout.outline);
                let lrect = Rect::from_min_size(
                    Pos2::ZERO,
                    vec2(b.layout.size[0] as f32, b.layout.size[1] as f32),
                );
                let bounds = art.bounds.map_or(lrect, |r| r.union(lrect));
                let size = bounds.size();
                if inner.width() <= 2. || inner.height() <= 2. || size.x <= 0. || size.y <= 0. {
                    return None;
                }
                let k = (inner.width() / size.x)
                    .min(inner.height() / size.y)
                    .max(0.);
                let map = Rect::from_center_size(inner.center(), size * k)
                    .translate(-bounds.min.to_vec2() * k);
                Some((
                    art,
                    map,
                    k,
                    art::View {
                        origin: map.min,
                        scale: k,
                    },
                ))
            });

            let mut marquee_rect = None;
            let mut hover_cells = Set::new();
            if let Some(body_resp) = &body
                && ui.is_enabled()
                && !panning
                && !resize.dragged()
                && !handle.dragged()
            {
                if let (Some(b), Some((art, map, k, view))) =
                    (resolved.board.as_ref().filter(|b| b.editable), layout_view)
                {
                    let cell_rects: Vec<(&Cell, Rect)> = b
                        .layout
                        .visible()
                        .map(|cell| (cell, chip(cell, map, k)))
                        .collect();
                    let hit_at = |pt: Pos2| {
                        cell_rects
                            .iter()
                            .filter(|(c, r)| art.hit(c.id, *r, pt, view))
                            .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
                            .map(|(c, _)| *c)
                    };
                    let fill = |c: &Cell| {
                        if b.pixels {
                            bucket(c, b.layout)
                        } else {
                            b.layout
                                .visible()
                                .filter(|p| zone(c, b.zones) == zone(p, b.zones))
                                .map(|v| v.id)
                                .collect()
                        }
                    };
                    if let Some(c) = body_resp.hover_pos().and_then(hit_at) {
                        if self.tool == Tool::Bucket || !b.pixels {
                            hover_cells = fill(c);
                        } else {
                            hover_cells.insert(c.id);
                        }
                    }
                    let start = body_resp.drag_started_by(PointerButton::Primary)
                        || body_resp.clicked_by(PointerButton::Primary);
                    let layer = &mut t.layers[active];
                    if start
                        && let Some(origin) = ui.input(|i| i.pointer.press_origin()).or(pointer)
                    {
                        self.current = Some(id);
                        self.arranged = Some(id);
                        let op = if self.tool == Tool::Clear {
                            Op::Remove
                        } else {
                            Op::from(ui.input(|i| i.modifiers), self.tool == Tool::Pen)
                        };
                        let initial = if layer.target == Some(id) {
                            if op == Op::Remove {
                                b.selection(layer)
                            } else {
                                b.initial(layer)
                            }
                        } else {
                            Set::new()
                        };
                        self.drawing = Some(StrokeState {
                            target: id,
                            origin,
                            last: origin,
                            initial,
                            hits: Set::new(),
                            op,
                        });
                    }
                    let mut hit_any = false;
                    if let Some(stroke) = &mut self.drawing
                        && stroke.target == id
                        && let Some(pt) = pointer
                    {
                        match self.tool {
                            Tool::Select => {
                                let marquee = Rect::from_two_pos(stroke.origin, pt);
                                stroke.hits = if marquee.size().length() < 3. {
                                    hit_at(pt).map(|c| Set::from([c.id])).unwrap_or_default()
                                } else {
                                    marquee_rect = Some(marquee);
                                    cell_rects
                                        .iter()
                                        .filter(|(_, r)| r.intersects(marquee))
                                        .map(|(c, _)| c.id)
                                        .collect()
                                };
                            }
                            Tool::Pen | Tool::Clear => {
                                let steps =
                                    ((pt - stroke.last).length() / 2.).ceil().clamp(1., 2048.)
                                        as usize;
                                for i in 0..=steps {
                                    if let Some(cell) =
                                        hit_at(stroke.last.lerp(pt, i as f32 / steps as f32))
                                    {
                                        stroke.hits.insert(cell.id);
                                    }
                                }
                            }
                            Tool::Bucket => {
                                if let Some(c) = hit_at(pt) {
                                    stroke.hits = fill(c);
                                }
                            }
                            Tool::Move => {}
                        }
                        stroke.last = pt;
                        if !stroke.hits.is_empty() {
                            hit_any = true;
                            b.set(layer, stroke.op.apply(&stroke.initial, &stroke.hits));
                        }
                    }
                    if body_resp.clicked_by(PointerButton::Primary) && !hit_any {
                        self.current = Some(id);
                        self.arranged = Some(id);
                        if layer.target != Some(id) {
                            layer.target = Some(id);
                            layer.mask.clear();
                            layer.pixels = None;
                        }
                    }
                } else if body_resp.clicked_by(PointerButton::Primary) {
                    self.current = Some(id);
                    self.arranged = Some(id);
                    let layer = &mut t.layers[active];
                    if layer.target != Some(id) {
                        layer.target = Some(id);
                        layer.mask.clear();
                        layer.pixels = None;
                    }
                }
            }

            let selected_card = self.arranged == Some(id) || t.layers[active].target == Some(id);
            let on = handle.hovered()
                || handle.dragged()
                || resize.hovered()
                || resize.dragged()
                || body.as_ref().is_some_and(|b| b.hovered());
            canvas_painter.rect_filled(rect, 4, Color32::from_gray(if on { 42 } else { 30 }));
            canvas_painter.rect_stroke(
                rect,
                4,
                Stroke::new(1., if on || selected_card { GREEN } else { SOFT }),
                StrokeKind::Inside,
            );
            let painter = ui.painter_at(rect.intersect(frame));
            if !move_mode {
                let bar_fill = if handle.hovered() || handle.dragged() {
                    Color32::from_gray(58)
                } else {
                    Color32::from_gray(38)
                };
                painter.rect_filled(top_strip, 2, bar_fill);
                for dx in [-10., -5., 0., 5., 10.] {
                    painter.circle_filled(
                        top_strip.center() + vec2(dx, 0.),
                        1.1,
                        if handle.hovered() || handle.dragged() {
                            GREEN
                        } else {
                            SOFT
                        },
                    );
                }
            }

            let slice = effective_canvas
                .filter(|_| origins.len() > 1)
                .map(|canvas| unsynapsed_engine::screencast::frame::CanvasSlice {
                    device: unsynapsed_engine::screencast::frame::VirtualRect::from_center_extent(
                        origins[&id],
                        ext,
                    ),
                    canvas,
                });
            let scene = preview_scene(
                t,
                id,
                resolved.board.as_ref().map(|b| b.layout),
                slice,
                preview_frame,
            );

            if let (Some(b), Some((art, map, k, view))) = (&resolved.board, layout_view) {
                art.outline(&painter, view);
                let layer = &t.layers[active];
                let targeting_this = layer.target == Some(id);
                let explicit = targeting_this && (layer.pixels.is_some() || !layer.mask.is_empty());
                let selected_cells = if explicit && b.editable {
                    b.selection(layer)
                } else {
                    Set::new()
                };
                // Lights that cannot be read show as a dimmed illustration, like
                // Synapse. A layer designed for this device offline keeps its preview.
                let dim = !resolved.online && !t.layers.iter().any(|l| l.target == Some(id));
                for c in b.layout.visible() {
                    let r = chip(c, map, k);
                    let color = if dim {
                        OFFLINE_CELL
                    } else {
                        swatch(b.color(&scene, c, ms, battery, None).unwrap_or_default())
                            .gamma_multiply(0.4 + scene.level as f32 * 0.006)
                    };
                    let border = if hover_cells.contains(&c.id) {
                        Stroke::new(1.5, Color32::WHITE)
                    } else if explicit && selected_cells.contains(&c.id) {
                        Stroke::new(1., GREEN)
                    } else {
                        Stroke::NONE
                    };
                    if !art.draw(&painter, c.id, view, color, border) {
                        painter.rect_filled(r, 1, color);
                        if border != Stroke::NONE {
                            painter.rect_stroke(r, 1, border, StrokeKind::Inside);
                        }
                    }
                }
                if let Some(m) = marquee_rect {
                    painter.rect_filled(m, 0, Color32::from_rgba_unmultiplied(68, 215, 44, 40));
                    painter.rect_stroke(m, 0, Stroke::new(1., GREEN), StrokeKind::Inside);
                }
            } else if !resolved.zones.is_empty() && inner.width() > 6. && inner.height() > 6. {
                let count = resolved.zones.len();
                let gap = 4.;
                let sw = ((inner.width() - gap * (count as f32 - 1.)) / count as f32).max(6.);
                let sh = inner.height().min(28.);
                for (rank, &(zid, _)) in resolved.zones.iter().enumerate() {
                    let x0 = inner.left() + rank as f32 * (sw + gap);
                    let r =
                        Rect::from_center_size(pos2(x0 + sw * 0.5, inner.center().y), vec2(sw, sh));
                    let rgb = scene.sample(ms, zid, rank, battery, 0.).unwrap_or_default();
                    let col = swatch(rgb).gamma_multiply(0.4 + scene.level as f32 * 0.006);
                    painter.rect_filled(r, 3, col);
                    painter.rect_stroke(r, 3, Stroke::new(1., SOFT), StrokeKind::Inside);
                }
            }

            if !resolved.online && rect.width() > 60. {
                painter.text(
                    rect.right_top() + vec2(-5., if move_mode { 3. } else { strip_h + 2. }),
                    Align2::RIGHT_TOP,
                    tr("Offline"),
                    FontId::proportional(10.),
                    SOFT,
                );
            }
            if !self.no_names {
                let max = ((rect.width() - 8.) / 7.5).max(0.) as usize;
                let text = if output_name(id).chars().count() <= max {
                    output_name(id).to_owned()
                } else {
                    format!(
                        "{}…",
                        output_name(id)
                            .chars()
                            .take(max.saturating_sub(1))
                            .collect::<String>()
                    )
                };
                painter.text(
                    rect.center_bottom() - vec2(0., 4.),
                    Align2::CENTER_BOTTOM,
                    text,
                    FontId::proportional(12.),
                    INK,
                );
            }
            let grip_color = if resize.hovered() || resize.dragged() {
                GREEN
            } else {
                SOFT
            };
            let br = rect.right_bottom() - vec2(2., 2.);
            painter.line_segment(
                [br - vec2(6., 0.), br - vec2(0., 6.)],
                Stroke::new(1.2, grip_color),
            );
            painter.line_segment(
                [br - vec2(3., 0.), br - vec2(0., 3.)],
                Stroke::new(1.2, grip_color),
            );
            resize
                .on_hover_cursor(CursorIcon::ResizeNwSe)
                .on_hover_text(tr("Resize device"));
            let handle_cursor = if handle.dragged() {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Grab
            };
            handle
                .on_hover_cursor(handle_cursor)
                .on_hover_text(output_name(id));
            if let Some(body_resp) = body {
                body_resp.on_hover_cursor(if panning {
                    if bg.dragged() {
                        CursorIcon::Grabbing
                    } else {
                        CursorIcon::Grab
                    }
                } else {
                    CursorIcon::Crosshair
                });
            }
        }
        if let Some((action, id)) = menu_action {
            self.current = Some(id);
            self.arranged = Some(id);
            self.apply_action(action, t, active, id);
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.drawing = None;
        }

        if let Some(sel) = self.arranged.or(self.current) {
            let mut ext = t
                .extents
                .get(&sel)
                .copied()
                .unwrap_or_else(|| crate::studio::default_extent(sel));
            ui.horizontal_wrapped(|ui| {
                ui.label(output_name(sel));
                ui.label(tr("Width"));
                let w = ui.add(
                    DragValue::new(&mut ext[0])
                        .range(crate::studio::EXTENT_MIN..=crate::studio::EXTENT_MAX),
                );
                ui.label(tr("Height"));
                let h = ui.add(
                    DragValue::new(&mut ext[1])
                        .range(crate::studio::EXTENT_MIN..=crate::studio::EXTENT_MAX),
                );
                if w.changed() || h.changed() {
                    t.extents.insert(sel, ext);
                }
            });
        }

        if let Some(cur) = self.current.or(self.arranged) {
            let resolved = self.resolve(cur, t, zones, maps);
            if let Some(b) = resolved.board.as_ref().filter(|b| b.editable) {
                b.quick(ui, &mut t.layers[active]);
            }
            if resolved.live.is_none()
                && !resolved.dedicated
                && let Some(mut lid) = resolved.id
            {
                ui.horizontal_wrapped(|ui| {
                    ui.weak(tr("Offline preview"));
                    if resolved.available.len() > 1 {
                        ui.add_enabled_ui(resolved.saved.is_none(), |ui| {
                            ComboBox::from_id_salt(("layout", cur))
                                .selected_text(layout_name(lid))
                                .show_ui(ui, |ui| {
                                    for &n in &resolved.available {
                                        if ui
                                            .selectable_value(&mut lid, n, layout_name(n))
                                            .clicked()
                                        {
                                            self.variants.insert(cur, n);
                                        }
                                    }
                                });
                        });
                    }
                });
            }
            if resolved.saved.is_some()
                && !resolved.playable
                && let Some(lid) = resolved.id
                && let Some((edition, frames)) = resolved.live
            {
                let message = if frames {
                    trf!(
                        "Preview only. This effect uses layout {0}. The device reports {1}.",
                        layout_name(lid),
                        layout_name(edition)
                    )
                } else {
                    tr("Preview only. Could not verify individual LED control.").to_owned()
                };
                ui.colored_label(Color32::LIGHT_RED, message);
                if !frames && !resolved.dedicated && small(ui, tr("Check lighting again")).clicked()
                {
                    self.retry_lighting = Some(model(cur));
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn view(
        &mut self,
        ui: &mut Ui,
        b: &Board<'_>,
        t: &mut Timeline,
        active: usize,
        ms: u32,
        battery: Option<u8>,
        preview_frame: Option<&unsynapsed_engine::screencast::frame::PreviewFrame>,
    ) {
        b.quick(ui, &mut t.layers[active]);
        let art = art::get(b.layout.outline);
        let rect = Rect::from_min_size(
            Pos2::ZERO,
            vec2(b.layout.size[0] as f32, b.layout.size[1] as f32),
        );
        let bounds = art.bounds.map_or(rect, |r| r.union(rect));
        let size = bounds.size();
        let w = ui.available_width();
        let h = (ui.ctx().content_rect().height() - 540.).clamp(246., 415.);
        let (frame, response) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
        let menu_action = canvas_menu(&response, !self.clipboard.is_empty());
        let p = ui.painter_at(frame);
        p.rect_filled(frame, 2, Color32::from_gray(45));
        let panning = self.hand
            || ui.input(|i| i.key_down(Key::Space)) && ui.ctx().memory(|m| m.focused().is_none());
        let base = b.layout.design_size.max(1) as f32 / 4096.;
        self.fit = (((w - 34.) / size.x).min((h - 30.) / size.y) / base).clamp(0.1, 4.);
        let mut zoom = if self.zoom > 0. { self.zoom } else { self.fit };
        if response.hovered() {
            let delta = ui.input(|i| i.zoom_delta());
            if (delta - 1.).abs() > 0.00001
                && let Some(p) = response.hover_pos()
            {
                self.zoom = (zoom * delta).clamp(0.1, 4.);
                let relative = p - frame.center();
                self.pan = relative - (relative - self.pan) * (self.zoom / zoom);
                zoom = self.zoom;
            }
        }
        if panning && response.dragged() {
            self.pan += response.drag_delta();
            self.drawing = None;
        }
        let k = base * zoom;
        let limit = ((size * k - frame.size()) * 0.5 + Vec2::splat(16.)).max(Vec2::ZERO);
        if response.hovered() && ui.is_enabled() {
            ui.input_mut(|i| {
                if i.modifiers.command {
                    return;
                }
                let mut delta = i.smooth_scroll_delta();
                if i.modifiers.shift || (limit.y == 0. && limit.x > 0.) {
                    delta = vec2(delta.x + delta.y, 0.);
                }
                let next = (self.pan + delta).clamp(-limit, limit);
                if next != self.pan {
                    self.pan = next;
                    i.smooth_scroll_delta = Vec2::ZERO;
                }
            });
        }
        self.pan = self.pan.clamp(-limit, limit);
        let map = Rect::from_center_size(frame.center() + self.pan, size * k)
            .translate(-bounds.min.to_vec2() * k);
        let view = art::View {
            origin: map.min,
            scale: k,
        };
        art.outline(&p, view);
        let rects = b
            .layout
            .visible()
            .map(|cell| (cell, chip(cell, map, k)))
            .collect::<Vec<_>>();
        let hit_at = |pt: Pos2| {
            rects
                .iter()
                .filter(|(c, r)| art.hit(c.id, *r, pt, view))
                .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
                .map(|(c, _)| *c)
        };
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let hot = response.hover_pos().and_then(hit_at);
        let centering =
            self.center && t.layers[active].kind.has_center() && t.layers[active].pixels.is_some();
        if !centering || ui.input(|i| i.key_pressed(Key::Escape)) {
            self.center = false;
        }
        if centering && !panning {
            if let Some(point) = response.interact_pointer_pos()
                && (response.clicked() || response.dragged())
            {
                let offset = (point - map.min) / k;
                t.layers[active].motion.center = std::array::from_fn(|i| {
                    (offset[i] * 1000. / rect.size()[i])
                        .round()
                        .clamp(0., 1000.) as u16
                });
            }
            if response.clicked() || response.drag_stopped() {
                self.center = false;
            }
        }
        let enabled = ui.is_enabled() && !panning && !centering;
        let fill = |c: &Cell| {
            if b.pixels {
                bucket(c, b.layout)
            } else {
                b.layout
                    .visible()
                    .filter(|p| zone(c, b.zones) == zone(p, b.zones))
                    .map(|v| v.id)
                    .collect()
            }
        };
        let mut hover = Set::new();
        if enabled && let Some(c) = hot {
            if self.tool == Tool::Bucket || !b.pixels {
                hover = fill(c)
            } else {
                hover.insert(c.id);
            }
        }
        if response.hovered() || response.dragged() {
            ui.ctx().set_cursor_icon(if panning {
                if response.dragged() {
                    CursorIcon::Grabbing
                } else {
                    CursorIcon::Grab
                }
            } else {
                CursorIcon::Crosshair
            });
        }
        let start = response.drag_started_by(PointerButton::Primary)
            || response.clicked_by(PointerButton::Primary);
        let layer = &mut t.layers[active];
        if enabled
            && start
            && let Some(origin) = ui.input(|i| i.pointer.press_origin()).or(pointer)
        {
            let op = if self.tool == Tool::Clear {
                Op::Remove
            } else {
                Op::from(ui.input(|i| i.modifiers), self.tool == Tool::Pen)
            };
            let initial = if op == Op::Remove {
                b.selection(layer)
            } else {
                b.initial(layer)
            };
            self.drawing = Some(StrokeState {
                target: b.target,
                origin,
                last: origin,
                initial,
                hits: Set::new(),
                op,
            });
        }
        if enabled
            && let Some(stroke) = &mut self.drawing
            && let Some(pt) = pointer
        {
            match self.tool {
                Tool::Select => {
                    let marquee = Rect::from_two_pos(stroke.origin, pt);
                    stroke.hits = if marquee.size().length() < 3. {
                        hit_at(pt).map(|c| Set::from([c.id])).unwrap_or_default()
                    } else {
                        p.rect_filled(marquee, 0, Color32::from_rgba_unmultiplied(68, 215, 44, 40));
                        p.rect_stroke(marquee, 0, Stroke::new(1., GREEN), StrokeKind::Inside);
                        rects
                            .iter()
                            .filter(|(_, r)| r.intersects(marquee))
                            .map(|(c, _)| c.id)
                            .collect()
                    };
                }
                Tool::Pen | Tool::Clear => {
                    let steps = ((pt - stroke.last).length() / 2.).ceil().clamp(1., 2048.) as usize;
                    for i in 0..=steps {
                        if let Some(cell) = hit_at(stroke.last.lerp(pt, i as f32 / steps as f32)) {
                            stroke.hits.insert(cell.id);
                        }
                    }
                }
                Tool::Bucket => {
                    if let Some(c) = hit_at(pt) {
                        stroke.hits = fill(c);
                    }
                }
                Tool::Move => {}
            }
            stroke.last = pt;
            if !stroke.hits.is_empty() {
                b.set(layer, stroke.op.apply(&stroke.initial, &stroke.hits));
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.drawing = None;
        }
        let selected = b.selection(layer);
        let explicit = layer.pixels.is_some() || !layer.mask.is_empty();
        let scene = preview_scene(t, b.target, Some(b.layout), None, preview_frame);
        let next = hot
            .filter(|_| enabled && scene.reactive())
            .map(|c| (b.target, c.id));
        if self.hover_key != next {
            self.hover_key = next;
            if let Some((target, id)) = next {
                self.pulse = Some((
                    target,
                    id,
                    Instant::now(),
                    crate::studio::Press::random_color(),
                ));
            }
        }
        let pulse = self.pulse.and_then(|(target, id, start, color)| {
            let age = start.elapsed().as_millis();
            if target != b.target || age >= 2000 || !scene.reactive() {
                return None;
            }
            ui.ctx().request_repaint_after(Duration::from_millis(25));
            Some((
                id,
                crate::studio::Press {
                    age_ms: age as u32,
                    color,
                },
            ))
        });
        for (c, r) in rects {
            if !r.intersects(frame) {
                continue;
            }
            let press = pulse.filter(|(id, _)| *id == c.id).map(|(_, p)| p);
            let color = swatch(b.color(&scene, c, ms, battery, press).unwrap_or_default())
                .gamma_multiply(0.4 + scene.level as f32 * 0.006);
            let active = hover.contains(&c.id);
            let border = if active {
                Stroke::new(2., Color32::WHITE)
            } else if explicit && selected.contains(&c.id) {
                Stroke::new(1., GREEN)
            } else {
                Stroke::NONE
            };
            if !art.draw(&p, c.id, view, color, border) {
                p.rect_filled(r, 2, color);
                if border != Stroke::NONE {
                    p.rect_stroke(r, 2, border, StrokeKind::Inside);
                }
            }
            if r.height() > 12.
                && let Some(key) = c.key
            {
                let name = crate::bindings::key_name(key);
                let short = match key {
                    41 => "Esc",
                    42 => "Bk",
                    43 => "Tab",
                    40 | 88 => "Ent",
                    44 => "—",
                    57 => "Caps",
                    70 => "Prt",
                    71 => "Scr",
                    72 => "Pau",
                    73 => "Ins",
                    74 => "Hm",
                    75 => "Pg↑",
                    76 => "Del",
                    77 => "End",
                    78 => "Pg↓",
                    79 => "→",
                    80 => "←",
                    81 => "↓",
                    82 => "↑",
                    83 => "Num",
                    84..=99 => name.strip_prefix("Pad ").unwrap_or(name),
                    224 | 228 => "Ctrl",
                    225 | 229 => "Sh",
                    226 | 230 => "Alt",
                    227 | 231 => "OS",
                    101 => "App",
                    _ => name,
                };
                let mut font = FontId::proportional((r.height() * 0.43).clamp(9., 14.));
                let fits = |s: &str, f: &FontId| {
                    p.layout_no_wrap(s.into(), f.clone(), Color32::WHITE)
                        .size()
                        .x
                        <= r.width() - 3.
                };
                let label = if fits(name, &font) && !matches!(key,79..=82|89..=98) {
                    name
                } else {
                    short
                };
                if !fits(label, &font) {
                    font.size = 9.;
                }
                if label != "?" && fits(label, &font) {
                    let lum =
                        color.r() as u32 * 299 + color.g() as u32 * 587 + color.b() as u32 * 114;
                    p.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        label,
                        font,
                        if lum >= 118000 {
                            Color32::BLACK
                        } else {
                            Color32::WHITE
                        },
                    );
                }
            }
        }
        if centering {
            let [x, y] = t.layers[active].motion.center;
            let center =
                map.min + vec2(x as f32 * rect.width(), y as f32 * rect.height()) * (k / 1000.);
            for (width, color) in [(3., Color32::BLACK), (1.5, Color32::WHITE)] {
                let pen = Stroke::new(width, color);
                p.circle_stroke(center, 9., pen);
                p.hline(center.x - 14. ..=center.x + 14., center.y, pen);
                p.vline(center.x, center.y - 14. ..=center.y + 14., pen);
            }
            if response.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            }
        }
        if let Some(c) = hot
            && !centering
        {
            let label = c
                .key
                .map(crate::bindings::key_name)
                .filter(|s| *s != "?")
                .or_else(|| {
                    b.zones
                        .iter()
                        .find(|p| p.0 == zone(c, b.zones))
                        .map(|p| tr(p.1))
                })
                .unwrap_or("LED");
            response.on_hover_text(trf!(
                "{0} · Row {1}, column {2}",
                label,
                1 + c.id / 256,
                1 + c.id % 256
            ));
        }
        if let Some(action) = menu_action {
            self.apply_action(action, t, active, b.target);
        }
    }
}
impl Editor {
    pub(super) fn canvas(
        &mut self,
        ui: &mut Ui,
        zones: &Zones,
        maps: &Maps,
        battery: Option<u8>,
        preview_frame: Option<&unsynapsed_engine::screencast::frame::PreviewFrame>,
    ) {
        let c = &mut self.canvas;
        c.input(ui, &mut self.draft, &mut self.selected);
        let ids = c.covered(&self.draft, zones);
        let target = c.choose(ui, &mut self.draft.layers[self.selected], zones, &ids);
        let ids = c.covered(&self.draft, zones);
        // A lone device whose lights cannot be edited is still drawn as its
        // illustration on the device canvas rather than leaving the editor blank.
        let editable = target.is_some_and(|out| {
            c.resolve(out, &self.draft, zones, maps)
                .board
                .is_some_and(|b| b.editable)
        });
        let multi_or_move = ids.len() > 1 || c.tool == Tool::Move || !editable;
        c.tools(ui, &mut self.draft, multi_or_move);
        if ids.is_empty() {
            caption(
                ui,
                tr("Use Design offline to choose a lighting layout, or connect a device."),
            );
            return;
        }
        if multi_or_move {
            c.scene_canvas(
                ui,
                &ids,
                &mut self.draft,
                self.selected,
                self.position,
                zones,
                maps,
                battery,
                preview_frame,
            );
            return;
        }
        let Some(target) = target else { return };
        let dedicated = matches!(target, Output::Mouse | Output::Dock);
        let pid = model(target);
        let saved = self
            .draft
            .layers
            .iter()
            .find(|l| l.target == Some(target) && l.pixels.is_some())
            .and_then(|l| l.pixels.as_ref().map(|p| p.layout));
        let live = maps.get(&target).map(|(id, live, _)| (*id, *live));
        let available = layout::variants(pid)
            .filter(|(_, m)| m.frames)
            .map(|p| p.0)
            .collect::<Vec<_>>();
        let Some(mut id) = saved
            .or(live.map(|x| x.0))
            .or_else(|| c.variants.get(&target).copied())
            .or_else(|| available.first().copied())
            .or_else(|| dedicated.then_some(0))
            .or_else(|| layout::variants(pid).next().map(|p| p.0))
        else {
            return;
        };
        if live.is_none() && !dedicated {
            ui.horizontal_wrapped(|ui| {
                ui.weak(tr("Offline preview"));
                if available.len() > 1 {
                    ui.add_enabled_ui(saved.is_none(), |ui| {
                        ComboBox::from_id_salt("layout")
                            .selected_text(layout_name(id))
                            .show_ui(ui, |ui| {
                                for &n in &available {
                                    if ui.selectable_value(&mut id, n, layout_name(n)).clicked() {
                                        c.variants.insert(target, n);
                                        c.reset_view();
                                    }
                                }
                            });
                    });
                }
            });
        }
        let Some(map) = maps
            .get(&target)
            .and_then(|(layout_id, _, m)| m.as_ref().filter(|_| id == *layout_id))
            .or_else(|| layout::find(pid, id))
        else {
            return;
        };
        let playable =
            live.is_none_or(|(edition, frames)| frames && layout::same_frame_map(pid, id, edition));
        let pixels = map.frames && !dedicated && (playable || saved.is_some());
        let items = zones
            .get(&target)
            .map(|x| x.as_slice())
            .unwrap_or_else(|| match target {
                Output::Mouse => crate::model::route(pid).model.zones,
                Output::Dock => &[(crate::model::DOCK_ZONE, "Dock")],
                _ => &[],
            });
        if !pixels && items.is_empty() {
            return;
        }
        if saved.is_some()
            && !playable
            && let Some((edition, frames)) = live
        {
            let message = if frames {
                trf!(
                    "Preview only. This effect uses layout {0}. The device reports {1}.",
                    layout_name(id),
                    layout_name(edition)
                )
            } else {
                tr("Preview only. Could not verify individual LED control.").to_owned()
            };
            ui.colored_label(Color32::LIGHT_RED, message);
            if !frames && !dedicated && small(ui, tr("Check lighting again")).clicked() {
                c.retry_lighting = Some(pid);
            }
        }
        if !pixels
            && items.len() > 1
            && !map.visible().any(|c| items.iter().any(|p| p.0 == c.region))
        {
            return;
        }
        let board = Board {
            target,
            id,
            layout: map,
            pixels,
            zones: items,
            editable: true,
        };
        c.view(
            ui,
            &board,
            &mut self.draft,
            self.selected,
            self.position,
            battery,
            preview_frame,
        );
    }
}
