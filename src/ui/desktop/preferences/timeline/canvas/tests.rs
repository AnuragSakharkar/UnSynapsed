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
        let mut preview = crate::ui::ambient_picker::AmbientPreview::default();
        editor.draw(ui, &zones, &maps, None, &mut preview);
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
            crate::ui::offscreen_frame(&ctx, input, |ui| e.canvas(ui, &zones, &maps, None, None))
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
            let mut preview = crate::ui::ambient_picker::AmbientPreview::default();
            e.draw(ui, &zones, &maps, None, &mut preview);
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

#[test]
fn multi_device_studio_opens_unified_canvas_with_direct_drag_and_target_following() {
    let ctx = Context::default();
    let mut e = Editor::default();
    assert_eq!(e.draft.layers[0].target, None);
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
            let mut preview = crate::ui::ambient_picker::AmbientPreview::default();
            e.draw(ui, &zones, &maps, None, &mut preview);
        })
    };

    // Opens directly onto unified multi-device canvas in default Tool::Select.
    draw(&mut e, vec![]);
    let frame = draw(&mut e, vec![]);
    assert_eq!(e.canvas.tool, Tool::Select);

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

    // Union bounding box is stroked around both devices.
    let expected_union = dev_rects[0].union(dev_rects[1]);
    let has_union = frame.shapes.iter().any(|s| match &s.shape {
        Shape::Rect(r) => {
            r.stroke == Stroke::new(1., GREEN.gamma_multiply(0.35))
                && (r.rect.min - expected_union.min).length() < 3.
                && (r.rect.max - expected_union.max).length() < 3.
        }
        _ => false,
    });
    assert!(has_union, "missing union bounding box on unified canvas");

    // Drag the leftmost device (Mouse) by its top move handle without leaving Tool::Select
    // and without clobbering "All devices" (l.target == None).
    let handle = pos2(dev_rects[0].center().x, dev_rects[0].top() + 7.);
    let dest = handle + vec2(40., 20.);
    draw(
        &mut e,
        vec![Event::PointerMoved(handle), pointer(handle, true, plain)],
    );
    draw(&mut e, vec![Event::PointerMoved(dest)]);
    let frame = draw(&mut e, vec![pointer(dest, false, plain)]);
    assert_ne!(
        e.draft.positions.get(&mouse).copied(),
        Some([-500, 0]),
        "handle drag should move Mouse"
    );
    assert!(e.draft.positions.contains_key(&mouse));
    assert_eq!(
        e.draft.layers[0].target, None,
        "handle drag must keep All devices"
    );

    // Click the second device (keyboard 619) body: current and l.target follow immediately.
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
    let kb_body = pos2(dev_rects[1].center().x, dev_rects[1].center().y + 4.);
    draw(
        &mut e,
        vec![Event::PointerMoved(kb_body), pointer(kb_body, true, plain)],
    );
    draw(&mut e, vec![pointer(kb_body, false, plain)]);
    assert_eq!(e.canvas.current, Some(kb));
    assert_eq!(e.draft.layers[0].target, Some(kb));
}

#[test]
fn studio_ambient_layer_adds_edits_region_and_fps_and_validates() {
    let ctx = Context::default();
    let mut e = keyboard();
    let plain = Modifiers::NONE;

    run(&ctx, &mut e, vec![], plain);
    let frame = run(&ctx, &mut e, vec![], plain);
    click(&ctx, &mut e, label(&frame, "Ambient Awareness"), plain);
    assert_eq!(e.draft.layers[e.selected].kind, Kind::Ambient);

    let frame = run(&ctx, &mut e, vec![], plain);
    let _ = label(&frame, "Edit region");
    let _ = label(&frame, "Blend");
    let _ = label(&frame, "Region");
    let _ = label(&frame, "Frame rate");

    // Drag Left DragValue rightward to change screen.0[0].
    let left_cap = label(&frame, "Left");
    let left_val = frame
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == "0" || t.galley.text() == "0%" => {
                let c = t.visual_bounding_rect().center();
                (c.x > left_cap.x && (c.y - left_cap.y).abs() < 12.).then_some(c)
            }
            _ => None,
        })
        .min_by(|a, b| a.x.total_cmp(&b.x))
        .expect("Missing Left DragValue");
    run(
        &ctx,
        &mut e,
        vec![
            Event::PointerMoved(left_val),
            pointer(left_val, true, plain),
        ],
        plain,
    );
    run(
        &ctx,
        &mut e,
        vec![Event::PointerMoved(left_val + vec2(25., 0.))],
        plain,
    );
    let frame = run(
        &ctx,
        &mut e,
        vec![pointer(left_val + vec2(25., 0.), false, plain)],
        plain,
    );
    assert!(
        e.draft.layers[e.selected].motion.screen.0[0] > 0,
        "Left percent should increase after drag"
    );

    // Drag Frame rate numeric DragValue to adjust fps.
    let fps_cap = label(&frame, "Frame rate");
    let fps_val = frame
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == "15" || t.galley.text().contains("fps") => {
                let c = t.visual_bounding_rect().center();
                ((c.y - fps_cap.y).abs() < 14.).then_some(c)
            }
            _ => None,
        })
        .min_by(|a, b| a.x.total_cmp(&b.x))
        .expect("Missing Frame rate value");
    run(
        &ctx,
        &mut e,
        vec![Event::PointerMoved(fps_val), pointer(fps_val, true, plain)],
        plain,
    );
    run(
        &ctx,
        &mut e,
        vec![Event::PointerMoved(fps_val + vec2(20., 0.))],
        plain,
    );
    run(
        &ctx,
        &mut e,
        vec![pointer(fps_val + vec2(20., 0.), false, plain)],
        plain,
    );
    assert_ne!(e.draft.layers[e.selected].motion.fps, 15);

    // Drag the Blend slider to raise temporal smoothing.
    let frame = run(&ctx, &mut e, vec![], plain);
    let blend_cap = label(&frame, "Blend");
    let blend_val = frame
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text().starts_with('0') => {
                let c = t.visual_bounding_rect().center();
                ((c.y - blend_cap.y).abs() < 14.).then_some(c)
            }
            _ => None,
        })
        .min_by(|a, b| a.x.total_cmp(&b.x))
        .expect("Missing Blend value");
    run(
        &ctx,
        &mut e,
        vec![
            Event::PointerMoved(blend_val),
            pointer(blend_val, true, plain),
        ],
        plain,
    );
    run(
        &ctx,
        &mut e,
        vec![Event::PointerMoved(blend_val + vec2(30., 0.))],
        plain,
    );
    run(
        &ctx,
        &mut e,
        vec![pointer(blend_val + vec2(30., 0.), false, plain)],
        plain,
    );
    assert!(
        e.draft.layers[e.selected].motion.blend > 0,
        "Blend should increase after drag"
    );
    e.draft.validate().unwrap();
}

/// A product whose only lighting layouts are zone-based (no per-LED frames),
/// like many laptop, stand and keyboard-zone layouts.
fn zone_only_model() -> u16 {
    layout::models()
        .find(|&m| {
            layout::variants(m).next().is_some()
                && layout::variants(m).all(|(_, l)| !l.frames && l.visible().next().is_some())
        })
        .expect("a zone-based lighting layout")
}

fn cards(f: &FullOutput) -> Vec<Rect> {
    let mut cards: Vec<Rect> = f
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Rect(r) if r.fill == Color32::from_gray(30) => Some(r.rect),
            _ => None,
        })
        .collect();
    cards.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
    cards
}

/// Light cells (meshes from the illustration, or rectangles) painted inside `card`.
fn cells_in(f: &FullOutput, card: Rect, color: Option<Color32>) -> usize {
    f.shapes
        .iter()
        .filter(|s| match &s.shape {
            Shape::Mesh(m) => {
                !m.vertices.is_empty()
                    && m.vertices.iter().all(|v| card.expand(1.).contains(v.pos))
                    && color.is_none_or(|c| m.vertices.iter().all(|v| v.color == c))
            }
            Shape::Rect(r) => {
                card.contains_rect(r.rect)
                    && r.rect != card
                    && r.fill != Color32::TRANSPARENT
                    && r.fill != Color32::from_gray(38)
                    && r.fill != Color32::from_gray(58)
                    && color.is_none_or(|c| r.fill == c)
            }
            _ => false,
        })
        .count()
}

#[test]
fn device_without_zones_or_maps_still_resolves_its_layout_preview() {
    let c = Canvas::default();
    let t = Timeline::default();
    let (zones, maps) = (Zones::new(), Maps::new());

    // Zone-based layout, nothing live: the layout is still resolved for drawing.
    let m = zone_only_model();
    let target = Output::Product(m);
    let r = c.resolve(target, &t, &zones, &maps);
    let b = r.board.expect("zone-based layout resolves a board");
    let (first, layout) = layout::variants(m).next().unwrap();
    assert_eq!(b.id, first);
    assert!(std::ptr::eq(b.layout, layout));
    assert!(!b.pixels);
    assert!(!b.editable, "no readable zones: preview only");
    assert!(!r.online);

    // Per-LED layout, nothing live: unchanged offline design board.
    let kb = Output::Product(619);
    let r = c.resolve(kb, &t, &zones, &maps);
    let b = r.board.expect("frame layout resolves a board");
    assert!(b.pixels && b.editable && !r.online);
    assert_eq!(
        Some(b.id),
        layout::variants(619).find(|p| p.1.frames).map(|p| p.0)
    );
}

#[test]
fn zone_based_device_with_live_zones_but_no_map_is_editable_on_its_layout() {
    let c = Canvas::default();
    let t = Timeline::default();
    let m = zone_only_model();
    let target = Output::Product(m);
    let (_, layout) = layout::variants(m).next().unwrap();
    let region = layout.visible().next().unwrap().region;
    let zones: Zones = [(target, vec![(region, "Logo")])].into();
    let maps = Maps::new();
    let r = c.resolve(target, &t, &zones, &maps);
    let b = r.board.expect("zone layout with live zones");
    assert!(r.online && b.editable && !b.pixels);
    assert_eq!(b.zones, &[(region, "Logo")]);
}

#[test]
fn live_map_resolution_is_unchanged() {
    let c = Canvas::default();
    let t = Timeline::default();
    let kb = Output::Product(619);
    let zones: Zones = [(kb, vec![(5, "Backlight")])].into();
    let maps: Maps = [(kb, (1, true, None))].into();
    let r = c.resolve(kb, &t, &zones, &maps);
    let b = r.board.expect("live per-LED map");
    assert_eq!(
        (b.id, b.pixels, b.editable, r.online),
        (1, true, true, true)
    );
    assert_eq!(r.live, Some((1, true)));
    assert!(r.playable);

    // Unverified frames fall back to the device's live zones, as before.
    let maps: Maps = [(kb, (1, false, None))].into();
    let r = c.resolve(kb, &t, &zones, &maps);
    let b = r.board.expect("live zone map");
    assert_eq!((b.id, b.pixels, b.editable), (1, false, true));
    assert!(!r.playable);
}

#[test]
fn canvas_draws_device_illustrations_including_offline_devices() {
    let ctx = Context::default();
    let mut e = Editor::default();
    let kb = Output::Product(619);
    let other = Output::Product(zone_only_model());
    // The second device is connected but its lights cannot be read (no zones/map).
    e.canvas.connected = [kb, other].into();
    let zones: Zones = [(kb, vec![(5, "Backlight")])].into();
    let maps: Maps = [(kb, (1, true, None))].into();
    let plain = Modifiers::NONE;
    let draw = |e: &mut Editor, events: Vec<Event>| {
        let input = RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1030., 1200.))),
            ..Default::default()
        };
        crate::ui::offscreen_frame(&ctx, input, |ui| {
            e.canvas.connected = [kb, other].into();
            let mut preview = crate::ui::ambient_picker::AmbientPreview::default();
            e.draw(ui, &zones, &maps, None, &mut preview);
        })
    };
    draw(&mut e, vec![]);
    let frame = draw(&mut e, vec![]);
    let rects = cards(&frame);
    assert_eq!(rects.len(), 2);
    let offline = label(&frame, "Offline");
    let (dim, live): (Vec<Rect>, Vec<Rect>) = rects.iter().partition(|r| r.contains(offline));
    let (dim, live) = (dim[0], live[0]);

    // The live keyboard is drawn as its illustration with every light, not a name box.
    let lights = layout::find(619, 1).unwrap().visible().count();
    assert!(
        cells_in(&frame, live, None) >= lights,
        "keyboard lights drawn"
    );
    assert_eq!(cells_in(&frame, live, Some(OFFLINE_CELL)), 0);

    // The unreadable device shows its layout in the dimmed offline state.
    let (_, map) = layout::variants(zone_only_model()).next().unwrap();
    assert!(cells_in(&frame, dim, Some(OFFLINE_CELL)) >= map.visible().count());

    // It stays draggable from its handle.
    let handle = pos2(dim.center().x, dim.top() + 6.);
    let dest = handle + vec2(30., 15.);
    draw(
        &mut e,
        vec![Event::PointerMoved(handle), pointer(handle, true, plain)],
    );
    draw(&mut e, vec![Event::PointerMoved(dest)]);
    draw(&mut e, vec![pointer(dest, false, plain)]);
    assert!(e.draft.positions.contains_key(&other));
    assert_ne!(
        e.draft.positions[&other],
        crate::studio::default_positions(&[kb, other].into())[&other]
    );
}

#[test]
fn lone_unreadable_device_is_drawn_on_the_device_canvas() {
    let ctx = Context::default();
    let mut e = Editor::default();
    let other = Output::Product(zone_only_model());
    let (zones, maps) = (Zones::new(), Maps::new());
    let draw = |e: &mut Editor| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1030., 1200.))),
            ..Default::default()
        };
        crate::ui::offscreen_frame(&ctx, input, |ui| {
            e.canvas.connected = [other].into();
            let mut preview = crate::ui::ambient_picker::AmbientPreview::default();
            e.draw(ui, &zones, &maps, None, &mut preview);
        })
    };
    draw(&mut e);
    let frame = draw(&mut e);
    let rects = cards(&frame);
    assert_eq!(rects.len(), 1);
    let (_, map) = layout::variants(zone_only_model()).next().unwrap();
    assert!(cells_in(&frame, rects[0], Some(OFFLINE_CELL)) >= map.visible().count());
}

#[test]
fn canvas_tools_use_synapse_labels_and_clear_selection_removes_lights() {
    let ctx = Context::default();
    let mut e = keyboard();
    let plain = Modifiers::NONE;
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
    e.draft.layers[0].change(Kind::Static);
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

    e.draft.layers[0].change(Kind::Wave);
    menu_action(&ctx, &mut e, "Copy Selected Effect");
    assert_eq!(e.canvas.clipboard.len(), 1);
    assert_eq!(e.canvas.clipboard[0].kind, Kind::Wave);
    assert_eq!(e.canvas.notice, "Copied effect");

    e.draft.layers[0].change(Kind::Static);
    menu_action(&ctx, &mut e, "Paste");
    assert_eq!(e.draft.layers[0].kind, Kind::Wave);
    assert_eq!(e.draft.layers[0].target, Some(Output::Product(619)));
    assert_eq!(e.canvas.notice, "Pasted onto selection");

    e.draft.layers[0].opacity = 40;
    e.draft.layers[0].motion.blend = 50;
    menu_action(&ctx, &mut e, "Reset to Default");
    assert_eq!(e.draft.layers[0].opacity, 100);
    assert_eq!(e.draft.layers[0].motion.blend, 0);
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
fn multi_device_canvas_right_click_targets_device_menu_move_and_clear() {
    let ctx = Context::default();
    let mut e = Editor::default();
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
            let mut preview = crate::ui::ambient_picker::AmbientPreview::default();
            e.draw(ui, &zones, &maps, None, &mut preview);
        })
    };
    let right = |pos: Pos2, pressed: bool| Event::PointerButton {
        pos,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };

    draw(&mut e, vec![]);
    let frame = draw(&mut e, vec![]);
    let rects = cards(&frame);
    assert_eq!(rects.len(), 2);
    let kb_card = pos2(rects[1].center().x, rects[1].center().y);

    // Right-click the keyboard card and choose Clear Selection.
    e.draft.layers[0].target = Some(kb);
    e.draft.layers[0].pixels = Some(Selection {
        layout: 1,
        cells: layout::find(619, 1).unwrap().all(),
    });
    draw(
        &mut e,
        vec![Event::PointerMoved(kb_card), right(kb_card, true)],
    );
    draw(&mut e, vec![right(kb_card, false)]);
    let frame = draw(&mut e, vec![]);
    let _ = label(&frame, "Copy Selected Effect");
    let clear = label_last(&frame, "Clear Selection");
    draw(
        &mut e,
        vec![Event::PointerMoved(clear), pointer(clear, true, plain)],
    );
    draw(&mut e, vec![pointer(clear, false, plain)]);
    assert_eq!(e.canvas.current, Some(kb));
    let layer = &e.draft.layers[0];
    assert!(layer.pixels.is_none());
    assert_eq!(layer.mask, BTreeSet::from([CLEARED_ZONE]));
    assert_eq!(layer.target, Some(kb));
    e.draft.validate().unwrap();

    // Right-click again, choose Move, then leave Move with Escape.
    let frame = draw(&mut e, vec![]);
    let rects = cards(&frame);
    assert_eq!(rects.len(), 2);
    let mouse_card = pos2(rects[0].center().x, rects[0].center().y);
    draw(
        &mut e,
        vec![Event::PointerMoved(mouse_card), right(mouse_card, true)],
    );
    draw(&mut e, vec![right(mouse_card, false)]);
    let frame = draw(&mut e, vec![]);
    let item = label_last(&frame, "Move");
    draw(
        &mut e,
        vec![Event::PointerMoved(item), pointer(item, true, plain)],
    );
    draw(&mut e, vec![pointer(item, false, plain)]);
    assert_eq!(e.canvas.tool, Tool::Move);
    draw(&mut e, vec![key(Key::Escape, plain)]);
    assert_eq!(e.canvas.tool, Tool::Select);
}

#[test]
fn led_selection_presets_drag_multi_select_and_save_apply() {
    let ctx = Context::default();
    let mut e = keyboard();
    let plain = Modifiers::NONE;
    run(&ctx, &mut e, vec![], plain);

    // Quick Selections presets select the matching keys.
    let frame = run(&ctx, &mut e, vec![], plain);
    let quick = label(&frame, "Quick selections");
    click(&ctx, &mut e, quick, plain);
    let frame = run(&ctx, &mut e, vec![], plain);
    let wasd = label(&frame, "WASD");
    click(&ctx, &mut e, wasd, plain);
    let mut keys = selected(&e);
    keys.sort_unstable();
    assert_eq!(keys, [4, 7, 22, 26]);

    // A plain click-drag marquee multi-selects the cells it covers.
    let frame = run(&ctx, &mut e, vec![], plain);
    let w = label(&frame, "W");
    let d = label(&frame, "D");
    run(
        &ctx,
        &mut e,
        vec![Event::PointerMoved(w), pointer(w, true, plain)],
        plain,
    );
    run(&ctx, &mut e, vec![Event::PointerMoved(d)], plain);
    run(&ctx, &mut e, vec![pointer(d, false, plain)], plain);
    let dragged = selected(&e);
    assert!(dragged.len() > 1, "{dragged:?}");
    assert!(dragged.contains(&26) && dragged.contains(&7), "{dragged:?}");

    // A single click sets one light, and Ctrl + click-drag adds several.
    let frame = run(&ctx, &mut e, vec![], plain);
    let p = label(&frame, "P");
    click(&ctx, &mut e, p, plain);
    let single = selected(&e);
    assert_eq!(single.len(), 1, "{single:?}");
    let frame = run(&ctx, &mut e, vec![], plain);
    let w = label(&frame, "W");
    let d = label(&frame, "D");
    let ctrl = Modifiers::COMMAND;
    run(
        &ctx,
        &mut e,
        vec![Event::PointerMoved(w), pointer(w, true, ctrl)],
        ctrl,
    );
    run(&ctx, &mut e, vec![Event::PointerMoved(d)], ctrl);
    run(&ctx, &mut e, vec![pointer(d, false, ctrl)], ctrl);
    let multi = selected(&e);
    assert!(multi.len() > 1, "{multi:?}");
    assert!(multi.contains(&single[0]), "{single:?} -> {multi:?}");
    assert!(multi.contains(&26) && multi.contains(&7), "{multi:?}");

    // Save (Ctrl+S) applies the selected lights.
    run(
        &ctx,
        &mut e,
        vec![key(Key::S, Modifiers::COMMAND)],
        Modifiers::COMMAND,
    );
    assert!(e.canvas.save);
    e.draft.validate().unwrap();
}
