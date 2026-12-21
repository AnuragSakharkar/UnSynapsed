//! The window strip follows the dashboard inventory, including devices
//! reached through a paired receiver. Keep an offline editor reachable
//! while it is open. Overflow never competes with the window buttons.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Open {
    #[cfg(target_os = "linux")]
    Raptor(usize),
    Module(Screen),
    Device(u16),
    Physical(units::Destination),
}
struct Item {
    destination: Open,
    text: String,
    icon: &'static str,
    selected: bool,
    width: f32,
}
impl Item {
    fn module(page: Screen, name: &str, icon: &'static str, width: f32, selected: bool) -> Self {
        Self {
            destination: Open::Module(page),
            text: name.into(),
            icon,
            selected,
            width,
        }
    }
    fn dedicated(page: Screen, name: &str, selected: bool) -> Self {
        let (icon, width) = if page == Screen::Pairing {
            ("usb", 176.)
        } else {
            ("mouse", 131.)
        };
        Self::module(page, &name.to_uppercase(), icon, width, selected)
    }
    fn device(pid: u16, selected: bool) -> Self {
        let p = &PRODUCTS[&pid];
        Self {
            destination: Open::Device(pid),
            text: p.name.to_uppercase(),
            icon: p.family,
            selected,
            width: 0.,
        }
    }
}

fn split(mut items: Vec<Item>, available: f32) -> (Vec<Item>, Vec<Item>) {
    const MORE: f32 = 42.;
    let total = items.iter().map(|t| t.width + 3.).sum::<f32>();
    if total <= available {
        return (items, vec![]);
    }
    let room = (available - MORE).max(0.);
    let mut left = room;
    // Reserve a visible place for the selected tab wherever it sits.
    for item in items.iter_mut().filter(|t| t.selected) {
        item.width = item.width.min((room - 3.).max(1.));
        left -= item.width + 3.;
    }
    let mut visible = vec![];
    let mut hidden = vec![];
    for item in items {
        if item.selected || item.width + 3. <= left {
            if !item.selected {
                left -= item.width + 3.;
            }
            visible.push(item);
        } else {
            hidden.push(item);
        }
    }
    (visible, hidden)
}

impl App {
    fn window_items(&self) -> Vec<Item> {
        let group = self.page.group();
        let mut items = vec![
            Item::module(
                Screen::Dashboard,
                crate::APP_NAME,
                "home",
                132.,
                group == Workspace::Dashboard,
            ),
            Item::module(
                Screen::Macro,
                "MACRO",
                "macro",
                97.,
                group == Workspace::Macros,
            ),
            Item::module(
                Screen::Games,
                "LINKED GAMES",
                "games",
                144.,
                group == Workspace::Games,
            ),
            Item::module(
                Screen::Settings,
                "SETTINGS",
                "gear",
                112.,
                group == Workspace::Settings,
            ),
        ];
        let active = self
            .product
            .position()
            .filter(|_| group == Workspace::Product)
            .map(|v| v.pid);
        for card in &self.devices.cards {
            let selected = self.devices.current.is_some_and(|(u, _)| u == card.unit)
                && (active == Some(card.pid)
                    || Screen::dedicated(card.pid).is_some_and(|screen| screen.group() == group));
            let mut item = Item::device(card.pid, selected);
            item.destination = Open::Physical(units::Destination::Device(card.unit, card.pid));
            item.text = card.title();
            items.push(item);
        }
        let tiles = if self.devices.current.is_some() {
            self.devices
                .primary
                .iter()
                .map(|&pid| Tile::Product(pid, None))
                .collect()
        } else {
            device_tiles(&self.hardware)
        };
        for tile in tiles {
            let pid = match tile {
                #[cfg(target_os = "linux")]
                Tile::Raptor(index) => {
                    let pid = crate::catalog::display::FAST;
                    let usb = &self.hardware.raptors.usb[index];
                    let selected =
                        active == Some(pid) && self.hardware.raptor.as_ref() == Some(usb);
                    let mut item = Item::device(pid, selected);
                    item.destination = Open::Raptor(index);
                    item.text = raptor_title(index);
                    items.push(item);
                    continue;
                }
                Tile::Product(pid, _) => pid,
                Tile::Module(_) | Tile::Unit(..) => continue,
            };
            let Some(p) = PRODUCTS.get(&pid).filter(|p| p.variant != "Shared") else {
                continue;
            };
            if self.devices.current.is_some() {
                let mut item = Item::device(pid, false);
                item.destination = Open::Physical(units::Destination::Primary(Some(pid)));
                items.push(item);
            } else if let Some(screen) = Screen::dedicated(pid) {
                items.push(Item::dedicated(screen, p.name, screen.group() == group));
            } else {
                let target = active
                    .filter(|id| PRODUCTS[id].model == p.model)
                    .unwrap_or(pid);
                items.push(Item::device(target, active == Some(target)));
            }
        }
        // Retain a tab for a disconnected device only while its editor is open.
        if !items.iter().any(|item| item.selected) {
            if let Some(id) = active {
                items.push(Item::device(id, true));
            } else if group == Workspace::Dock {
                items.push(Item::dedicated(
                    Screen::Pairing,
                    self.profile_device_name(Target::Dock),
                    true,
                ));
            } else if group == Workspace::Mouse {
                items.push(Item::dedicated(
                    Screen::Customize,
                    self.profile_device_name(Target::Mouse),
                    true,
                ));
            }
        }
        items
    }

    pub(super) fn workspace_tabs(&mut self, ui: &mut Ui, o: Pos2, w: f32) -> f32 {
        let mut items = self.window_items();
        let font = FontId::proportional(12.);
        for item in &mut items {
            let width = ui
                .painter()
                .layout_no_wrap(item.text.clone(), font.clone(), INK)
                .size()
                .x;
            item.width = item.width.max((width.ceil() + 55.).min(232.));
        }
        let mut x = 7.;
        let (visible, hidden) = split(items, (w - x - 182.).max(0.));
        let mut action = None;
        for item in visible {
            let b = rect(o, x, 6., item.width, 35.);
            let response = hit(ui, b, ("tab", item.destination));
            if item.selected {
                ui.painter().rect_filled(b, 5, GREEN);
                ui.painter()
                    .rect_filled(b.shrink2(vec2(0.7, 1.2)).translate(vec2(0., 0.3)), 5, BG);
                ui.painter()
                    .rect_filled(rect(o, x, 34., b.width(), 8.), 0, BG);
            } else if response.hovered() {
                ui.painter().rect_filled(b, 5, PANEL);
            }
            let c = o + vec2(x + 23., 23.);
            match item.destination {
                #[cfg(target_os = "linux")]
                Open::Raptor(_) => self.artwork.device_symbol(ui, item.icon, c, 21.),
                Open::Device(_) | Open::Physical(_) => {
                    self.artwork.device_symbol(ui, item.icon, c, 21.)
                }
                Open::Module(_) => self.artwork.symbol(ui, item.icon, c, 21.),
            }
            let color = if response.hovered() { GREEN } else { INK };
            let title = input_line(ui, &item.text, 12., (b.width() - 51.).max(1.), color);
            let at = o + vec2(x + 43., 23. - title.size().y / 2.);
            ui.painter().with_clip_rect(b).galley(at, title, color);
            if response.clicked() {
                action = Some(item.destination);
            }
            response.on_hover_text(if item.destination == Open::Module(Screen::Dashboard) {
                "UnSynapsed • Local dashboard".into()
            } else {
                item.text
            });
            x += item.width + 3.;
        }
        if !hidden.is_empty() {
            let mut menu = child(ui, rect(o, x, 6., 41., 35.), "overflow-products");
            menu.menu_button(RichText::new("•••").size(14.), |ui| {
                ui.set_max_width(420.);
                ScrollArea::vertical().max_height(396.).show(ui, |ui| {
                    for item in hidden {
                        if ui.selectable_label(false, item.text).clicked() {
                            action = Some(item.destination);
                            ui.close();
                        }
                    }
                });
            })
            .response
            .on_hover_text("More tabs");
            x += 42.;
        }
        match action {
            #[cfg(target_os = "linux")]
            Some(Open::Raptor(index)) => self.open_raptor(index),
            Some(Open::Physical(dest)) => self.change_device(dest),
            Some(Open::Module(page)) => self.go(page),
            Some(Open::Device(pid))
                if self.page != Screen::Product || !self.product.opened(pid) =>
            {
                self.open_product(pid)
            }
            _ => {}
        }
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn workspace() -> App {
        let ctx = Context::default();
        App::workspace(&ctx)
    }
    #[test]
    fn header_reaches_each_connected_model_without_duplicate_transports() {
        let mut app = workspace();
        app.hardware
            .discovered(Ok(vec![0x46, 0xc0, 0xc1, 0xbe, 0xbf, 0xc4, 0xa8, 0xa7]));
        let mut items = app.window_items();
        assert_eq!(items.len(), 9);
        for item in &mut items {
            item.width = 140.;
            item.selected = item.destination == Open::Device(0xc4);
        }
        let (shown, hidden) = split(items, 770.);
        assert!(shown.iter().any(|i| i.selected));
        assert_eq!(shown.len() + hidden.len(), 9);
        assert!(shown.iter().map(|v| v.width + 3.).sum::<f32>() + 42. <= 770.);
    }
    #[test]
    fn back_and_forward_restore_a_device_subpage_and_macro_tab() {
        let mut app = workspace();
        app.open_performance(&PRODUCTS[&0xc4]);
        let start = app.product.position();
        app.open_product(0xa7);
        let other = app.product.position();
        app.go(Screen::Macro);
        app.remember_location();
        app.editor.view = 1;
        app.jump(false);
        assert_eq!(app.editor.view, 0);
        app.jump(false);
        assert_eq!(app.product.position(), other);
        app.jump(false);
        assert_eq!(app.hardware.selected, Some(0xc4));
        assert_eq!(app.product.position(), start);
        app.jump(true);
        assert_eq!(app.product.position(), other);
        app.open_product(0xc4);
        assert_eq!(app.product.position(), start);
        assert!(app.desk.forward.is_empty());
        assert!(app.pending.is_none());
        assert!(app.confirmation.is_none());
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn separate_raptor_cards_and_tabs_follow_the_physical_stand() {
    let mut app = App::workspace(&Context::default());
    let pid = crate::catalog::display::FAST;
    app.hardware.discovered(Ok(vec![pid]));
    app.hardware.raptors.usb = vec!["1-1".into(), "1-2".into()];
    assert_eq!(device_tiles(&app.hardware).len(), 2);
    let list = app.window_items();
    assert_eq!(list.len(), 6);
    assert_ne!(list[4].destination, list[5].destination);
    assert_eq!(list[4].text, "RAPTOR 27 (165HZ) (1)");
    assert_eq!(list[5].text, "RAPTOR 27 (165HZ) (2)");
    app.hardware.raptors.usb.remove(0);
    assert_eq!(device_tiles(&app.hardware).len(), 1);
}
