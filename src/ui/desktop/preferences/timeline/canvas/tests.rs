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
        let maps = [(target, (1, true, None))].into();
        editor.draw(ui, &zones, &maps, None);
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
        let maps = [(target, (edition, live, None))].into();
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
fn arrange_resize_handle_and_numeric_extents_update_draft() {
    let ctx = Context::default();
    let mut e = keyboard();
    let mouse = Output::Mouse;
    let kb = Output::Product(619);
    let zones: Zones = [(mouse, vec![(1, "Logo")]), (kb, vec![(5, "Backlight")])].into();
    let maps: Maps = [(kb, (1, true, None))].into();
    let plain = Modifiers::NONE;

    let draw = |e: &mut Editor, events: Vec<Event>| {
        let input = RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1030., 1200.))),
            ..Default::default()
        };
        crate::ui::offscreen_frame(&ctx, input, |ui| {
            e.draw(ui, &zones, &maps, None);
        })
    };

    // Switch to Move mode.
    draw(&mut e, vec![]);
    draw(&mut e, vec![key(Key::M, plain)]);
    assert_eq!(e.canvas.tool, Tool::Move);
    let frame = draw(&mut e, vec![]);
    let selected = e.canvas.arranged.expect("selected arranged output");
    assert_eq!(selected, mouse);

    // Find device rects (filled with gray 30) and pick the first (leftmost) device's resize grip.
    let mut dev_rects: Vec<Rect> = frame
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Rect(r) if r.fill == Color32::from_gray(30) => Some(r.rect),
            _ => None,
        })
        .collect();
    dev_rects.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
    assert_eq!(dev_rects.len(), 2);
    let grip = dev_rects[0].right_bottom() - vec2(4., 4.);
    let target = grip + vec2(40., 25.);

    draw(
        &mut e,
        vec![Event::PointerMoved(grip), pointer(grip, true, plain)],
    );
    draw(&mut e, vec![Event::PointerMoved(target)]);
    let frame = draw(&mut e, vec![pointer(target, false, plain)]);

    let after_drag_ext = *e
        .draft
        .extents
        .get(&selected)
        .expect("extent updated by corner drag");
    let positions_after_drag = e.draft.positions.clone();
    assert_eq!(positions_after_drag.get(&selected), Some(&[-500, 0]));
    assert_ne!(after_drag_ext, crate::studio::default_extent(selected));

    // Edit Width and Height via DragValue without shifting positions.
    let value_near = |f: &FullOutput, caption: &str| -> Pos2 {
        let cap = label(f, caption);
        f.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t)
                    if t.galley.text().chars().all(|c| c.is_ascii_digit())
                        && !t.galley.text().is_empty() =>
                {
                    let c = t.visual_bounding_rect().center();
                    (c.x > cap.x && (c.y - cap.y).abs() < 12.).then_some(c)
                }
                _ => None,
            })
            .min_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap_or_else(|| panic!("Missing DragValue next to {caption}"))
    };

    let w_pos = value_near(&frame, "Width");
    draw(
        &mut e,
        vec![Event::PointerMoved(w_pos), pointer(w_pos, true, plain)],
    );
    draw(&mut e, vec![Event::PointerMoved(w_pos + vec2(30., 0.))]);
    let frame = draw(&mut e, vec![pointer(w_pos + vec2(30., 0.), false, plain)]);
    let after_width = e.draft.extents[&selected];
    assert_ne!(after_width[0], after_drag_ext[0]);
    assert_eq!(e.draft.positions, positions_after_drag);

    let h_pos = value_near(&frame, "Height");
    draw(
        &mut e,
        vec![Event::PointerMoved(h_pos), pointer(h_pos, true, plain)],
    );
    draw(&mut e, vec![Event::PointerMoved(h_pos + vec2(30., 0.))]);
    let frame = draw(&mut e, vec![pointer(h_pos + vec2(30., 0.), false, plain)]);
    let after_height = e.draft.extents[&selected];
    assert_ne!(after_height[1], after_width[1]);
    assert_eq!(e.draft.positions, positions_after_drag);

    // Click "Reset sizes" and verify extents are cleared.
    let reset = label(&frame, "Reset sizes");
    draw(
        &mut e,
        vec![Event::PointerMoved(reset), pointer(reset, true, plain)],
    );
    draw(&mut e, vec![pointer(reset, false, plain)]);
    assert!(e.draft.extents.is_empty());
}
