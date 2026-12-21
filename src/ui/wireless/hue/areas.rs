use super::*;
use crate::studio::{Kind, Layer};

#[derive(PartialEq, Clone)]
enum Scene {
    Effect(Kind),
    Studio(String),
}

impl Scene {
    fn label(&self) -> &str {
        match self {
            Self::Effect(kind) => kind.label(),
            Self::Studio(name) => name,
        }
    }
    fn timeline(
        &self,
        color: [u8; 3],
        saved: &BTreeMap<String, Timeline>,
    ) -> anyhow::Result<Timeline> {
        match self {
            Self::Effect(kind) => {
                let mut layer = Layer::new(*kind, 4000);
                if *kind == Kind::Static {
                    layer.stops = BTreeMap::from([(0, color), (1000, color)]);
                }
                Ok(Timeline {
                    layers: vec![layer],
                    level: 100,
                    ..Default::default()
                })
            }
            Self::Studio(name) => saved
                .get(name)
                .filter(|t| Area::supports(t))
                .cloned()
                .ok_or_else(|| {
                    anyhow::anyhow!("Choose a Studio scene without device or key selections.")
                }),
        }
    }
}

pub(super) struct Entertainment {
    areas: Vec<Area>,
    selected: Option<String>,
    loaded: bool,
    level: u8,
    color: [u8; 3],
    scene: Scene,
    pub session: Option<Session>,
}

impl Default for Entertainment {
    fn default() -> Self {
        Self {
            areas: vec![],
            selected: None,
            loaded: false,
            level: 50,
            color: [63, 232, 30],
            scene: Scene::Effect(Kind::Wave),
            session: None,
        }
    }
}
impl Entertainment {
    pub fn update(&mut self, areas: Vec<Area>) {
        if !areas.iter().any(|a| Some(&a.id) == self.selected.as_ref()) {
            self.selected = None;
        }
        if self.selected.is_none() && areas.len() == 1 {
            self.selected = Some(areas[0].id.clone());
        }
        self.areas = areas;
        self.loaded = true;
    }
    fn choose(&mut self, ui: &mut Ui, saved: &BTreeMap<String, Timeline>) -> bool {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Effect");
            ComboBox::from_id_salt("hue-effect")
                .width(212.)
                .truncate()
                .selected_text(self.scene.label())
                .show_ui(ui, |ui| {
                    for kind in Kind::ALL {
                        if kind == Kind::Battery || (kind == Kind::Audio && !crate::meter::AVAILABLE) {
                            continue;
                        }
                        changed |= ui
                            .selectable_value(&mut self.scene, Scene::Effect(kind), kind.label())
                            .clicked();
                    }
                    if !saved.is_empty() {
                        ui.separator();
                        caption(ui, "Studio");
                        for (name, t) in saved {
                            let option = Scene::Studio(name.clone());
                            ui.add_enabled_ui(Area::supports(t), |ui| {
                                changed |= ui.selectable_value(&mut self.scene, option, name.as_str()).clicked();
                            })
                            .response
                            .on_disabled_hover_text(
                                "Use layers without device, key or zone selections, battery effects or unavailable audio.",
                            );
                        }
                    }
                });
            if self.scene == Scene::Effect(Kind::Static) {
                changed |= ui.color_edit_button_srgb(&mut self.color).changed();
            }
        });
        if let Some(s) = &self.session
            && changed
        {
            match self
                .scene
                .timeline(self.color, saved)
                .and_then(|t| s.effect(t))
            {
                Ok(()) => {}
                Err(e) => {
                    ui.label(e.to_string());
                }
            }
        }
        ui.label("Global brightness");
        if amount(ui, "stream-level", &mut self.level, 0..=100, 1, "%", true)
            && let Some(s) = &self.session
        {
            s.level(self.level);
        }
        let valid = match &self.scene {
            Scene::Studio(name) => saved.get(name).is_some_and(Area::supports),
            _ => true,
        };
        if !valid {
            caption(
                ui,
                "That scene is no longer available for this area. Choose another effect.",
            );
        }
        valid
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        bridge: &Bridge,
        saved: &BTreeMap<String, Timeline>,
    ) -> anyhow::Result<()> {
        if !bridge.can_stream() {
            caption(
                ui,
                "Disconnect and pair again with the bridge link button to enable Entertainment.",
            );
            return Ok(());
        }
        if self.areas.is_empty() {
            if self.loaded {
                ui.label("Create an Entertainment area in the Philips Hue app, then refresh.");
            }
            return Ok(());
        }
        let name = self
            .areas
            .iter()
            .find(|a| Some(&a.id) == self.selected.as_ref())
            .map_or("Select an area", |a| a.name.as_str());
        ui.add_enabled_ui(self.session.is_none(), |ui| {
            ComboBox::from_id_salt("hue-area")
                .width(300.)
                .truncate()
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for area in &self.areas {
                        let state = if area.busy { "  ·  In use" } else { "" };
                        ui.selectable_value(
                            &mut self.selected,
                            Some(area.id.clone()),
                            format!("{}  ·  {} channels{state}", area.name, area.points.len()),
                        );
                    }
                });
        });
        let Some(area) = self
            .areas
            .iter()
            .find(|a| Some(&a.id) == self.selected.as_ref())
        else {
            return Ok(());
        };
        if area.busy {
            caption(
                ui,
                "Another app is using this area. Stop its stream and refresh to try again.",
            );
            return Ok(());
        }
        if area.points.is_empty() {
            caption(
                ui,
                "Add color lights to this Entertainment area in the Philips Hue app, then refresh.",
            );
            return Ok(());
        }
        let size = area.points.len();
        let stopping = self.session.as_ref().is_some_and(Session::stopping);
        let valid = ui
            .add_enabled_ui(!stopping, |ui| self.choose(ui, saved))
            .inner;
        ui.add_space(6.);
        if let Some(s) = &self.session {
            if stopping {
                ui.label("Stopping the area…");
            } else {
                ui.horizontal_wrapped(|ui| {
                    if primary(ui, "Stop", true) {
                        s.stop();
                    }
                    ui.label(if s.active() {
                        "Streaming"
                    } else {
                        "Connecting…"
                    });
                });
            }
            caption(
                ui,
                "Closing this panel keeps the effect running. Stop it here or exit UnSynapsed.",
            );
        } else {
            caption(
                ui,
                format!(
                    "Start takes control of {size} channels in this area until you stop streaming. Studio scenes use the saved layers and the bridge’s light positions."
                ),
            );
            if primary(ui, "Start streaming", valid) {
                let Some(area) = self
                    .areas
                    .iter()
                    .find(|a| Some(&a.id) == self.selected.as_ref())
                else {
                    return Ok(());
                };
                self.session = Some(Session::begin(
                    bridge.clone(),
                    area.clone(),
                    self.scene.timeline(self.color, saved)?,
                    self.level,
                )?);
            }
        }
        Ok(())
    }
}
