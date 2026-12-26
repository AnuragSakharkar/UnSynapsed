use super::*;

fn keyboard() -> Editor {
    let mut e = Editor::default();
    e.draft.layers[0].target = Some(Output::Product(619));
    e
}
fn pointer(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    }
}
fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}
fn run(ctx: &Context, editor: &mut Editor, events: Vec<Event>, modifiers: Modifiers) -> FullOutput {
    let input = RawInput {
        events: [Event::ModifiersChanged(modifiers)]
            .into_iter()
            .chain(events)
            .collect(),
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1030., 1200.))),
        ..Default::default()
    };
    crate::ui::offscreen_frame(ctx, input, |ui| {
        let target = Output::Product(619);
        let zones = [(target, vec![(5, "Backlight")])].into();
        let maps = [(
            target,
            StudioMap {
                id: Some(1),
                frames: Ok(()),
                ports: None,
            },
        )]
        .into();
        editor.draw(ui, &zones, &maps, None, &mut Vec::new(), false);
    })
}
fn label(f: &FullOutput, name: &str) -> Pos2 {
    f.shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == name => Some(t.visual_bounding_rect().center()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing key {name}"))
}
fn label_last(f: &FullOutput, name: &str) -> Pos2 {
    f.shapes
        .iter()
        .rev()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == name => Some(t.visual_bounding_rect().center()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing key {name}"))
}
fn right_pointer(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}
fn right_click(ctx: &Context, e: &mut Editor, p: Pos2) {
    let m = Modifiers::NONE;
    run(
        ctx,
        e,
        vec![Event::PointerMoved(p), right_pointer(p, true)],
        m,
    );
    run(ctx, e, vec![right_pointer(p, false)], m);
}
fn menu_action(ctx: &Context, e: &mut Editor, name: &str) {
    let m = Modifiers::NONE;
    let frame = run(ctx, e, vec![], m);
    let w = label(&frame, "W");
    right_click(ctx, e, w);
    let frame = run(ctx, e, vec![], m);
    let item = label_last(&frame, name);
    click(ctx, e, item, m);
}
fn click(ctx: &Context, e: &mut Editor, p: Pos2, m: Modifiers) {
    run(ctx, e, vec![Event::PointerMoved(p), pointer(p, true, m)], m);
    run(ctx, e, vec![pointer(p, false, m)], m);
}
fn selected(e: &Editor) -> Vec<u8> {
    let map = layout::find(619, 1).unwrap();
    let layer = &e.draft.layers[e.selected];
    let mask = &layer.pixels.as_ref().unwrap().cells;
    map.visible()
        .filter(|c| mask.contains(&c.id))
        .filter_map(|c| c.key)
        .collect()
}
#[test]
fn move_uses_the_connected_edition_and_keeps_offline_defaults_offline() {
    let target = Output::Product(0x226);
    let mut canvas = Canvas::default();
    canvas.variants.insert(target, 3);
    let mut maps = Maps::new();
    assert_eq!(
        canvas.arrangement_map(target, &maps),
        layout::find(0x226, 3)
    );
    maps.insert(
        target,
        StudioMap {
            id: Some(1),
            frames: Ok(()),
            ports: None,
        },
    );
    assert_eq!(
        canvas.arrangement_map(target, &maps),
        layout::find(0x226, 1)
    );
    maps.get_mut(&target).unwrap().id = None;
    assert!(canvas.arrangement_map(target, &maps).is_none());
}

#[test]
fn saved_led_selection_warns_only_for_a_different_map_or_unverified_frames() {
    let target = Output::Product(0x026c);
    let zones = [(target, vec![(5, "Backlight")])].into();
    let mut e = Editor::default();
    e.draft.layers[0].target = Some(target);
    e.draft.layers[0].pixels = Some(Selection {
        layout: 1,
        cells: layout::find(0x026c, 1).unwrap().all(),
    });
    let original = e.draft.clone();
    let ctx = Context::default();
    for (edition, live, warning) in [
        (1, true, None),
        (5, true, None),
        (6, true, Some("UK (6)")),
        (1, false, Some("individual LED control")),
        (5, false, Some("individual LED control")),
    ] {
        let maps = [(
            target,
            StudioMap {
                id: Some(edition),
                frames: if live {
                    Ok(())
                } else {
                    Err(FrameIssue::NoCustomFrame)
                },
                ports: None,
            },
        )]
        .into();
        let mut draw = |events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(480., 900.))),
                events,
                ..Default::default()
            };
            crate::ui::offscreen_frame(&ctx, input, |ui| e.canvas(ui, &zones, &maps, None))
        };
        let out = draw(vec![]);
        let notice = out.shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text().contains("Preview only") => Some(t.galley.text()),
            _ => None,
        });
        assert_eq!(notice.is_some(), warning.is_some(), "{edition} {live}");
        if let Some(text) = warning {
            assert!(notice.unwrap().contains(text));
        }
        if !live {
            let p = label(&out, "Check lighting again");
            draw(vec![
                Event::PointerMoved(p),
                pointer(p, true, Modifiers::NONE),
            ]);
            draw(vec![pointer(p, false, Modifiers::NONE)]);
        }
        assert_eq!(e.canvas.retry_lighting.take(), (!live).then_some(0x026c));
        assert_eq!(e.draft, original);
    }
}

#[test]
fn a_new_scene_explains_a_zone_only_connection_and_can_preview_individual_keys() {
    let target = Output::Product(0x0228);
    let zones = [(target, vec![(5, "Backlight")])].into();
    let issue = FrameIssue::NoCustomFrame;
    let maps = [(
        target,
        StudioMap {
            id: Some(1),
            frames: Err(issue),
            ports: None,
        },
    )]
    .into();
    let ctx = Context::default();
    let mut e = Editor::default();
    let draw = |e: &mut Editor, events| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1030., 1200.))),
            events,
            ..Default::default()
        };
        crate::ui::offscreen_frame(&ctx, input, |ui| e.canvas(ui, &zones, &maps, None))
    };
    let click = |e: &mut Editor, p| {
        draw(
            e,
            vec![Event::PointerMoved(p), pointer(p, true, Modifiers::NONE)],
        );
        draw(e, vec![pointer(p, false, Modifiers::NONE)]);
    };
    draw(&mut e, vec![]);
    let out = draw(&mut e, vec![]);
    label(&out, &frame_issue(issue));
    label(&out, "Check lighting again");
    click(&mut e, label(&out, "W"));
    assert_eq!(e.draft.layers[0].mask, [5].into());
    assert!(e.draft.layers[0].pixels.is_none());
    click(&mut e, label(&out, "Offline preview"));
    let preview = draw(&mut e, vec![]);
    label(
        &preview,
        "Preview only. Could not verify individual LED control.",
    );
    click(&mut e, label(&preview, "W"));
    assert_eq!(e.canvas.retry_lighting, None);
    let layer = &e.draft.layers[0];
    assert_eq!(layer.target, Some(target));
    let selection = layer.pixels.as_ref().unwrap();
    assert_eq!(selection.layout, 1);
    let key = layout::find(0x0228, 1)
        .unwrap()
        .visible()
        .find(|c| c.key == Some(26))
        .unwrap();
    assert_eq!(selection.cells, [key.id].into());
}

#[test]
fn select_toggle_paint_undo_and_bucket_follow_rendered_keys() {
    let ctx = Context::default();
    let mut e = keyboard();
    let plain = Modifiers::NONE;
    run(&ctx, &mut e, vec![], plain);
    let f = run(&ctx, &mut e, vec![], plain);
    let (w, a, d) = (label(&f, "W"), label(&f, "A"), label(&f, "D"));
    click(&ctx, &mut e, w, plain);
    assert_eq!(selected(&e), [26]);
    click(&ctx, &mut e, a, Modifiers::COMMAND);
    assert_eq!(selected(&e), [26, 4]);
    click(&ctx, &mut e, a, Modifiers::COMMAND);
    assert_eq!(selected(&e), [26]);
    run(&ctx, &mut e, vec![key(Key::P, plain)], plain);
    assert_eq!(e.canvas.tool, Tool::Pen);
    run(
        &ctx,
        &mut e,
        vec![Event::PointerMoved(a), pointer(a, true, plain)],
        plain,
    );
    run(&ctx, &mut e, vec![Event::PointerMoved(d)], plain);
    run(&ctx, &mut e, vec![pointer(d, false, plain)], plain);
    assert_eq!(selected(&e), [26, 4, 22, 7]);
    run(
        &ctx,
        &mut e,
        vec![key(Key::Z, Modifiers::COMMAND)],
        Modifiers::COMMAND,
    );
    assert_eq!(selected(&e), [26]);
    run(&ctx, &mut e, vec![key(Key::B, plain)], plain);
    assert_eq!(e.canvas.tool, Tool::Bucket);
    click(&ctx, &mut e, d, plain);
    assert_eq!(selected(&e), [26, 4, 22, 7]);
}
#[test]
fn reactive_can_be_added_previewed_and_edited_without_opening_the_keyboard() {
    let ctx = Context::default();
    let mut e = keyboard();
    let m = Modifiers::NONE;
    run(&ctx, &mut e, vec![], m);
    let frame = run(&ctx, &mut e, vec![], m);
    click(&ctx, &mut e, label(&frame, "Reactive"), m);
    assert_eq!(e.draft.layers[e.selected].kind, Kind::Reactive);
    let frame = run(&ctx, &mut e, vec![], m);
    let w = label(&frame, "W");
    let before = e.draft.clone();
    run(&ctx, &mut e, vec![Event::PointerMoved(w)], m);
    let (target, cell, _, _) = e.canvas.pulse.unwrap();
    assert_eq!(target, Output::Product(619));
    assert!(
        layout::find(619, 1)
            .unwrap()
            .visible()
            .any(|c| c.id == cell && c.key == Some(26))
    );
    assert_eq!(e.draft, before);
    click(&ctx, &mut e, w, m);
    assert_eq!(selected(&e), [26]);
    let frame = run(&ctx, &mut e, vec![], m);
    click(&ctx, &mut e, label(&frame, "Fast"), m);
    assert_eq!(e.draft.layers[e.selected].motion.period, Some(500));
    let frame = run(&ctx, &mut e, vec![], m);
    click(&ctx, &mut e, label(&frame, "All"), m);
    assert!(e.draft.layers[e.selected].pixels.is_none());
    let frame = run(&ctx, &mut e, vec![], m);
    click(&ctx, &mut e, label(&frame, "Random color"), m);
    assert!(e.draft.layers[e.selected].motion.random_color);
    e.draft.validate().unwrap();
}
#[test]
fn invalid_maps_and_visual_ids_do_not_reach_hardware() {
    let mut d = keyboard().draft;
    let l = &mut d.layers[0];
    l.pixels = Some(Selection {
        layout: 1,
        cells: [u16::MAX].into(),
    });
    assert!(d.validate().is_err());
    d.layers[0].pixels.as_mut().unwrap().cells = layout::find(619, 1).unwrap().all();
    d.validate().unwrap();
    let mut next = d.layers[0].clone();
    next.pixels.as_mut().unwrap().layout = 3;
    d.layers.push(next);
    assert!(d.validate().is_err());
    d.layers.pop();
    d.layers[0].target = None;
    assert!(d.validate().is_err());
}
#[test]
fn arrangement_is_scoped_and_survives_saving_a_timeline() {
    let mut d = Timeline::default();
    d.layers[0].kind = Kind::Wave;
    d.positions.insert(Output::Mouse, [0, 0]);
    d.positions.insert(Output::Dock, [230, 0]);
    let round: Timeline = serde_json::from_slice(&serde_json::to_vec(&d).unwrap()).unwrap();
    let color = |out| round.selected(out).sample(750, 1, 0, None, 0.).unwrap();
    assert_ne!(color(Output::Mouse), color(Output::Dock));
    assert_eq!(color(Output::Mouse), color(Output::Product(619)));
}

#[test]
fn canvas_tools_use_synapse_labels_and_clear_selection_removes_lights() {
    let ctx = Context::default();
    let mut e = keyboard();
    let plain = Modifiers::NONE;
    run(&ctx, &mut e, vec![], plain);
    let frame = run(&ctx, &mut e, vec![], plain);
    for name in [
        "Selector",
        "Pen",
        "Paint Bucket",
        "Move",
        "Clear Selection",
        "Fit all",
    ] {
        let _ = label(&frame, name);
    }
    let w = label(&frame, "W");
    click(&ctx, &mut e, w, plain);
    assert_eq!(selected(&e), [26]);
    run(&ctx, &mut e, vec![key(Key::C, plain)], plain);
    assert_eq!(e.canvas.tool, Tool::Clear);
    let frame = run(&ctx, &mut e, vec![], plain);
    let w = label(&frame, "W");
    click(&ctx, &mut e, w, plain);
    let layer = &e.draft.layers[e.selected];
    assert!(layer.pixels.is_none());
    assert_eq!(layer.mask, BTreeSet::from([CLEARED_ZONE]));
    assert!(!layer.contains(5));
    e.draft.validate().unwrap();
    // The existing Selector shortcut still works.
    run(&ctx, &mut e, vec![key(Key::S, plain)], plain);
    assert_eq!(e.canvas.tool, Tool::Select);
}

#[test]
fn canvas_shortcuts_icon_shows_shortcuts_on_hover() {
    let ctx = Context::default();
    ctx.global_style_mut(|s| s.interaction.tooltip_delay = 0.);
    let mut e = keyboard();
    let plain = Modifiers::NONE;
    run(&ctx, &mut e, vec![], plain);
    let frame = run(&ctx, &mut e, vec![], plain);
    let icon = label(&frame, "?");
    run(&ctx, &mut e, vec![Event::PointerMoved(icon)], plain);
    let frame = run(&ctx, &mut e, vec![], plain);
    let _ = label(&frame, "Canvas shortcuts");
    for row in SHORTCUTS {
        let _ = label(&frame, row);
    }
}

#[test]
fn shade_slider_changes_the_active_color_live() {
    let ctx = Context::default();
    let mut e = keyboard();
    let plain = Modifiers::NONE;
    e.draft.layers[0].kind = Kind::Static;
    let base = e.draft.layers[0].gradient(0);
    run(&ctx, &mut e, vec![], plain);
    let frame = run(&ctx, &mut e, vec![], plain);
    let shade = label(&frame, "Shade");
    let pos = pos2(shade.x + 70., shade.y);
    run(
        &ctx,
        &mut e,
        vec![Event::PointerMoved(pos), pointer(pos, true, plain)],
        plain,
    );
    run(&ctx, &mut e, vec![pointer(pos, false, plain)], plain);
    let shaded_color = e.draft.layers[e.selected].gradient(0);
    assert_ne!(shaded_color, base);
    let frame = run(&ctx, &mut e, vec![], plain);
    let shade = label(&frame, "Shade");
    let left = frame
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == "Shade" => Some(t.visual_bounding_rect().right()),
            _ => None,
        })
        .unwrap();
    let far_left = pos2(left + 10., shade.y);
    run(
        &ctx,
        &mut e,
        vec![
            Event::PointerMoved(far_left),
            pointer(far_left, true, plain),
        ],
        plain,
    );
    run(&ctx, &mut e, vec![pointer(far_left, false, plain)], plain);
    let darker = e.draft.layers[e.selected].gradient(0);
    assert!(
        darker.iter().zip(shaded_color).all(|(&d, l)| d < l),
        "{darker:?} {shaded_color:?}"
    );
    e.draft.validate().unwrap();
}

#[test]
fn fit_all_dropdown_restores_the_fitted_view() {
    let ctx = Context::default();
    let mut e = keyboard();
    let plain = Modifiers::NONE;
    run(&ctx, &mut e, vec![], plain);
    e.canvas.zoom = 2.;
    e.canvas.pan = vec2(40., -25.);
    let frame = run(&ctx, &mut e, vec![], plain);
    let button = label(&frame, "Fit all");
    click(&ctx, &mut e, button, plain);
    let frame = run(&ctx, &mut e, vec![], plain);
    let item = label_last(&frame, "Fit all");
    click(&ctx, &mut e, item, plain);
    assert_eq!(e.canvas.zoom, 0.);
    assert_eq!(e.canvas.pan, Vec2::ZERO);
    assert!(e.canvas.fit > 0.);
}

#[test]
fn right_click_canvas_opens_synapse_menu_and_move_mode_exits_on_escape() {
    let ctx = Context::default();
    let mut e = keyboard();
    let plain = Modifiers::NONE;
    let frame = run(&ctx, &mut e, vec![], plain);
    let w = label(&frame, "W");
    right_click(&ctx, &mut e, w);
    let frame = run(&ctx, &mut e, vec![], plain);
    for name in [
        "Copy Selected Effect",
        "Paste",
        "Move",
        "Reset to Default",
        "Clear Selection",
        "Refresh",
    ] {
        let _ = label(&frame, name);
    }
    let item = label_last(&frame, "Move");
    click(&ctx, &mut e, item, plain);
    assert_eq!(e.canvas.tool, Tool::Move);
    run(&ctx, &mut e, vec![key(Key::Escape, plain)], plain);
    assert_eq!(e.canvas.tool, Tool::Select);
}

#[test]
fn context_menu_actions_copy_paste_reset_clear_and_refresh() {
    let ctx = Context::default();
    let mut e = keyboard();

    e.draft.layers[0].kind = Kind::Wave;
    menu_action(&ctx, &mut e, "Copy Selected Effect");
    assert_eq!(e.canvas.clipboard.len(), 1);
    assert_eq!(e.canvas.clipboard[0].kind, Kind::Wave);
    assert_eq!(e.canvas.notice, "Copied effect");

    e.draft.layers[0].kind = Kind::Static;
    menu_action(&ctx, &mut e, "Paste");
    assert_eq!(e.draft.layers[0].kind, Kind::Wave);
    assert_eq!(e.draft.layers[0].target, Some(Output::Product(619)));
    assert_eq!(e.canvas.notice, "Pasted onto selection");

    e.draft.layers[0].opacity = 40;
    e.draft.layers[0].angle = 30;
    e.draft.layers[0].motion.period = Some(500);
    menu_action(&ctx, &mut e, "Reset to Default");
    assert_eq!(e.draft.layers[0].opacity, 100);
    assert_eq!(e.draft.layers[0].angle, 0);
    assert_eq!(e.draft.layers[0].motion.period, None);
    assert_eq!(e.canvas.notice, "Reset effect");

    menu_action(&ctx, &mut e, "Clear Selection");
    let layer = &e.draft.layers[e.selected];
    assert!(layer.pixels.is_none());
    assert_eq!(layer.mask, BTreeSet::from([CLEARED_ZONE]));
    e.draft.validate().unwrap();

    menu_action(&ctx, &mut e, "Refresh");
    assert_eq!(e.canvas.retry_lighting, Some(619));
}

#[test]
fn right_click_menu_does_not_swallow_drag_select_or_paint_strokes() {
    let ctx = Context::default();
    let mut e = keyboard();
    let plain = Modifiers::NONE;
    run(&ctx, &mut e, vec![], plain);
    let frame = run(&ctx, &mut e, vec![], plain);
    let (w, a, d) = (label(&frame, "W"), label(&frame, "A"), label(&frame, "D"));
    let before = e.draft.clone();
    right_click(&ctx, &mut e, w);
    assert_eq!(e.draft, before);
    run(&ctx, &mut e, vec![key(Key::Escape, plain)], plain);
    run(&ctx, &mut e, vec![], plain);
    // Drag-select from W to A still works after the menu closes.
    run(&ctx, &mut e, vec![Event::PointerMoved(w)], plain);
    run(&ctx, &mut e, vec![pointer(w, true, plain)], plain);
    run(&ctx, &mut e, vec![Event::PointerMoved(a)], plain);
    run(&ctx, &mut e, vec![pointer(a, false, plain)], plain);
    assert!(selected(&e).contains(&26));
    // A paint stroke from A to D still adds lights.
    run(&ctx, &mut e, vec![key(Key::P, plain)], plain);
    run(&ctx, &mut e, vec![Event::PointerMoved(a)], plain);
    run(&ctx, &mut e, vec![pointer(a, true, plain)], plain);
    run(&ctx, &mut e, vec![Event::PointerMoved(d)], plain);
    run(&ctx, &mut e, vec![pointer(d, false, plain)], plain);
    assert!(selected(&e).contains(&7));
}
