//! The second connection is the worker's fresh panel after the verified
//! write. Identical brightness on two slots must not hide a profile switch.
use super::*;
use crate::catalog::{Change, Control, Value, quick_lighting::Plan};
use crate::simulation::{dimming_mouse, keyboard, with_control_links};

#[test]
fn a_reread_profile_header_cannot_confirm_a_different_bank_at_the_same_number() -> Result<()> {
    let reviewed = Slot {
        id: 2,
        label: "Work".into(),
        identity: Some([4; 16]),
    };
    for after in [
        reviewed.clone(),
        Slot {
            label: "Home".into(),
            ..reviewed.clone()
        },
        Slot {
            identity: Some([5; 16]),
            ..reviewed.clone()
        },
    ] {
        let writes = Rc::new(RefCell::new(Vec::new()));
        let seen = writes.clone();
        let first = dimming_mouse(reviewed.clone(), false, move |d| {
            if d[7] < 128 {
                seen.borrow_mut()
                    .push([d[1], d[6], d[7], d[8], d[9], d[10]]);
            }
        });
        let pid = first.pid;
        let headers = Rc::new(std::cell::Cell::new(0));
        let count = headers.clone();
        let panel = dimming_mouse(after.clone(), true, move |d| {
            assert!(d[7] >= 128);
            if d[6..11] == [5, 0x88, 2, 0, 0] {
                count.set(count.get() + 1);
            }
        });
        let mut state = Session::default();
        let events = RefCell::new(Vec::new());
        let reply = with_control_links(vec![first, panel], || -> Result<_> {
            let Reply::Controls(_, Ok(rows)) = state.dispatch(Job::Inspect(pid))? else {
                panic!("Missing initial controls")
            };
            let control = Control::SmartDimming;
            let previous = Value::SmartDimming(false, 25);
            assert!(rows.contains(&(control, Ok(previous))));
            state
                .extra
                .inspected(pid, true, &|r| events.borrow_mut().push(r));
            assert!(
                matches!(events.take().as_slice(), [Reply::CatalogSlot(_, 2, Some(key))] if key == &reviewed)
            );
            let job = Job::Change(Change {
                pid,
                control,
                previous,
                next: Value::SmartDimming(true, 25),
            });
            state.dispatch_editor(job, &|r| events.borrow_mut().push(r))
        })?;
        assert_eq!(*writes.borrow(), [[0x1f, 7, 0x13, 2, 1, 1]]);
        // Only the two checks surrounding the normal Smart Dimming GET.
        assert_eq!(headers.get(), 2);
        let Reply::Controls(_, result) = reply else {
            panic!("Wrong reply")
        };
        if reviewed == after {
            assert!(events.into_inner().is_empty());
            assert!(
                result
                    .unwrap()
                    .contains(&(Control::SmartDimming, Ok(Value::SmartDimming(true, 25))))
            );
        } else {
            assert!(result.is_err(), "Unexpected success for {after:?}");
            assert!(
                matches!(events.into_inner().as_slice(), [Reply::CatalogSlot(p, 2, Some(key))] if *p == pid && key == &after)
            );
        }
    }
    Ok(())
}

#[test]
fn a_new_slot_during_panel_refresh_cannot_confirm_an_edit() -> Result<()> {
    for quick in [false, true] {
        for after in [1, 2] {
            let writes = Rc::new(RefCell::new(Vec::new()));
            let seen = writes.clone();
            let first = keyboard(1, 127, move |d| {
                if d[7] < 128 {
                    seen.borrow_mut()
                        .push([d[1], d[6], d[7], d[8], d[9], d[10]]);
                }
            });
            let pid = first.pid;
            let panel = keyboard(after, 56, |d| {
                assert!(d[7] >= 128);
                assert_ne!(d[6..8], [5, 0x88], "no extra header read on refresh");
            });
            let mut state = Session::default();
            let events = RefCell::new(Vec::new());
            let (reply, control) = with_control_links(vec![first, panel], || -> Result<_> {
                let Reply::Controls(_, Ok(rows)) = state.dispatch(Job::Inspect(pid))? else {
                    panic!("Missing initial controls")
                };
                let actual = rows
                    .into_iter()
                    .filter_map(|(c, v)| Some((c, v.ok()?)))
                    .collect::<Vec<_>>();
                let plan = Plan::build(pid, &actual, Some(56), None)?;
                let [change] = plan.live_edits() else {
                    panic!("Expected one brightness control")
                };
                let control = change.control;
                assert!(matches!(control, Control::Brightness { .. }));
                assert_eq!(change.previous, Value::Brightness(127));
                let job = if quick {
                    Job::QuickLighting(plan)
                } else {
                    Job::Change(*change)
                };
                let reply = state.dispatch_editor(job, &|r| events.borrow_mut().push(r))?;
                Ok((reply, control))
            })?;
            assert_eq!(*writes.borrow(), [[0x1f, 15, 4, 1, 5, 56]]);
            let result = match reply {
                Reply::QuickLighting(p, None, result) if quick && p == pid => result,
                Reply::Controls(p, result) if !quick && p == pid => result,
                _ => panic!("Wrong reply"),
            };
            if after == 1 {
                assert!(events.borrow().is_empty());
                assert!(
                    result
                        .unwrap()
                        .iter()
                        .any(|(c, v)| matches!(c, Control::Brightness { .. })
                            && *v == Ok(Value::Brightness(56)))
                );
            } else {
                assert!(result.is_err(), "Slot {after} confirmed an edit of slot 1");
                assert!(
                    matches!(events.borrow().as_slice(), [Reply::CatalogSlot(p, 2, None)] if *p == pid)
                );
                let editor = state.extra.get(pid);
                assert_eq!(editor.observed(), Some((pid, after)));
                // Discarded rows must not authorize a second queued edit.
                assert!(
                    editor
                        .apply(Change {
                            pid,
                            control,
                            previous: Value::Brightness(56),
                            next: Value::Brightness(127),
                        })
                        .is_err()
                );
            }
        }
    }
    Ok(())
}
