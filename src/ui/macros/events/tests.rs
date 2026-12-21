use super::*;
use Step::*;

fn sequence(steps: Vec<Step>) -> Sequence {
    Sequence {
        steps,
        ..Default::default()
    }
}

#[test]
fn moving_mouse_edges_replays_only_the_changed_bit() {
    let mut editor = Editor::default();
    let mut seq = sequence(vec![Buttons(1), Buttons(3), Buttons(2), Buttons(0)]);
    let pairs = Pairs::new(&seq.steps);
    editor.move_to(&mut seq.steps, [2].into(), 1, &pairs);
    assert_eq!(seq.steps, [Buttons(1), Buttons(0), Buttons(2), Buttons(0)]);
    assert_eq!(editor.selection(4), Some(1..2));
    let pairs = Pairs::new(&seq.steps);
    editor.move_to(&mut seq.steps, [0, 1].into(), 3, &pairs);
    assert_eq!(seq.steps, [Buttons(2), Buttons(3), Buttons(2), Buttons(0)]);
    assert_eq!(editor.selection(4), Some(1..3));
    assert!(seq.encode().is_ok());
}

#[test]
fn copy_delete_and_duplicate_keep_interleaved_clicks_independent() {
    let mut editor = Editor::default();
    let mut seq = sequence(vec![
        Buttons(1),
        Buttons(3),
        Delay(7),
        Buttons(2),
        Buttons(0),
    ]);
    editor.focus_event(0);
    assert_eq!(editor.copy_rows(&seq.steps), [Buttons(1), Buttons(0)]);
    editor.focus_event(4);
    assert_eq!(editor.copy_rows(&seq.steps), [Buttons(2), Buttons(0)]);
    editor.focus_event(0);
    editor.row_action(&mut seq.steps, RowAction::Duplicate);
    assert_eq!(editor.selection(7), Some(4..6));
    assert_eq!(
        seq.steps,
        [
            Buttons(1),
            Buttons(3),
            Delay(7),
            Buttons(2),
            Buttons(3),
            Buttons(2),
            Buttons(0)
        ]
    );
    editor.focus_event(1);
    editor.row_action(&mut seq.steps, RowAction::Delete);
    assert_eq!(
        seq.steps,
        [
            Buttons(1),
            Delay(7),
            Buttons(0),
            Buttons(1),
            Buttons(0),
            MouseEdge(2, false)
        ]
    );
    assert!(seq.encode().is_err());
    editor.focus_event(5);
    editor.row_action(&mut seq.steps, RowAction::Delete);
    assert!(seq.encode().is_ok());
}

#[test]
fn compound_reports_keep_all_linked_edges_together() {
    let mut editor = Editor::default();
    let mut seq = sequence(vec![
        Buttons(4),
        Buttons(7),
        Buttons(6),
        Buttons(4),
        Buttons(0),
    ]);
    editor.focus_event(2);
    assert_eq!(
        editor.copy_rows(&seq.steps),
        [Buttons(3), Buttons(2), Buttons(0)]
    );
    editor.row_action(&mut seq.steps, RowAction::Delete);
    assert_eq!(seq.steps, [Buttons(4), Buttons(0)]);
    assert!(seq.encode().is_ok());
}

#[test]
fn paste_rebases_masks_and_conflicting_inputs_leave_selection_untouched() {
    let mut editor = Editor::default();
    let mut seq = sequence(vec![
        Down(4),
        Buttons(1),
        Media(0xcd),
        Media(0),
        Buttons(0),
        Up(4),
    ]);
    editor.focus_event(2);
    let before = seq.clone();
    for bad in [
        vec![Buttons(1), Buttons(0)],
        vec![Buttons(2), Buttons(3), Buttons(0)],
        vec![Down(4), Up(4)],
        vec![Media(0xb5), Media(0)],
        vec![Buttons(2)],
    ] {
        assert!(!editor.insert_at_gap(&mut seq, 3, bad));
        assert_eq!(seq, before);
        assert_eq!(editor.selection(6), Some(2..3));
    }
    assert!(editor.insert_at_gap(&mut seq, 3, vec![Down(5), Buttons(2), Buttons(0), Up(5)]));
    assert_eq!(&seq.steps[3..7], &[Down(5), Buttons(3), Buttons(1), Up(5)]);
    assert!(seq.encode().is_ok());
}

#[test]
fn rejected_moves_cannot_swap_partners_or_nest_the_same_pressed_input() {
    for steps in [
        vec![Down(4), Up(4), Down(4), Up(4)],
        vec![Buttons(1), Buttons(0), Buttons(1), Buttons(0)],
        vec![Media(0xcd), Media(0), Media(0xb5), Media(0)],
    ] {
        let pairs = Pairs::new(&steps);
        for (rows, at) in [([0].into(), 2), ([1].into(), 3), ([2, 3].into(), 1)] {
            assert!(move_order(&steps, &rows, at, &pairs).is_none());
        }
        assert!(move_order(&steps, &[0, 1].into(), 4, &pairs).is_some());
    }
    for steps in [
        vec![LoopStart(2), LoopStart(3), LoopEnd, LoopEnd],
        vec![Down(0), Down(0), Up(0), Up(0)],
        vec![
            UnassignedMouse(true),
            UnassignedMouse(true),
            UnassignedMouse(false),
            UnassignedMouse(false),
        ],
    ] {
        let pairs = Pairs::new(&steps);
        assert!(move_order(&steps, &[2].into(), 4, &pairs).is_none());
    }
}

#[test]
fn keyboard_deletion_is_individual_and_loop_markers_delete_as_a_pair() {
    let mut editor = Editor::default();
    let mut rows = vec![LoopStart(3), Down(4), Up(4), LoopEnd];
    editor.focus_event(1);
    editor.row_action(&mut rows, RowAction::Delete);
    assert_eq!(rows, [LoopStart(3), Up(4), LoopEnd]);
    editor.focus_event(2);
    editor.row_action(&mut rows, RowAction::Delete);
    assert_eq!(rows, [Up(4)]);
}

#[test]
fn removing_only_a_release_preserves_other_buttons_and_blocks_incomplete_playback() {
    let mut seq = sequence(vec![
        Buttons(1),
        Buttons(3),
        Delay(33),
        Buttons(2),
        Buttons(0),
        Buttons(1),
        Buttons(0),
    ]);
    let mut e = Editor::default();
    e.focus_event(3);
    e.row_action(&mut seq.steps, RowAction::Delete);
    assert_eq!(
        seq.steps,
        [
            MouseEdge(1, true),
            Buttons(2),
            Delay(33),
            Buttons(0),
            Buttons(1),
            Buttons(0)
        ]
    );
    assert_eq!(mouse_delta(&seq.steps, 0), Some((1, true)));
    assert!(seq.validate_structure().is_ok());
    assert!(seq.encode().is_err());
    let saved = serde_json::to_string(&seq).unwrap();
    assert_eq!(serde_json::from_str::<Sequence>(&saved).unwrap(), seq);
    e.focus_event(0);
    e.row_action(&mut seq.steps, RowAction::Duplicate);
    assert_eq!(seq.steps[..3], [MouseEdge(1, true), Buttons(1), Buttons(0)]);
}
