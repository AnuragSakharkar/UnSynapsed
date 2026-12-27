//! Restore a temporary laptop blackout only while lighting access is ours.
use super::*;
use crate::catalog::system::banks::{Banks, Source};
use crate::simulation::{blade_backlight, with_control_links};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[test]
fn stopping_a_laptop_idle_rule_respects_a_lighting_handoff() -> Result<()> {
    #[derive(Clone, Copy, Debug)]
    enum End {
        Shutdown,
        Stop,
        Wake,
    }
    #[derive(Clone, Copy, Debug)]
    enum Access {
        Keep,
        Revoked,
        DuringRead,
    }
    for end in [End::Shutdown, End::Stop, End::Wake] {
        for access in [Access::Keep, Access::Revoked, Access::DuringRead] {
            let mut state = Session::default();
            let blocked = state.lighting_revoked.clone();
            let stopping = Rc::new(Cell::new(false));
            let armed = stopping.clone();
            let writes = Rc::new(RefCell::new(Vec::new()));
            let seen = writes.clone();
            let link = blade_backlight(127, move |d| {
                if d[7] < 128 {
                    seen.borrow_mut()
                        .push([d[1], d[6], d[7], d[8], d[9], d[10]]);
                } else if matches!(access, Access::DuringRead)
                    && armed.get()
                    && d[6..10] == [3, 0x83, 0, 5]
                {
                    blocked.store(true, Ordering::Release);
                }
            });
            let pid = link.pid;
            let editor = state.extra.get(pid);
            with_control_links(vec![link], || editor.read_via(pid, &Default::default()))?;
            let mut banks = Banks::default();
            banks.shared.off.low = Some(20);
            let power = Supply {
                source: Some(Source::Battery),
                percent: Some(15),
            };
            let mut request = follow::Request {
                pid,
                profile: "Travel".into(),
                banks,
                action: follow::Action::Off,
                expected: Vec::new(),
            };
            let mut rule =
                follow::Rule::change(None, editor, request.clone(), power, Default::default())?
                    .unwrap();
            rule.tick(editor, power, Default::default())?;
            state.extra.power.insert(pid, rule);
            assert_eq!(*writes.borrow(), [[31, 3, 3, 0, 5, 0]]);
            stopping.set(true);
            if matches!(access, Access::Revoked) {
                state.lighting_revoked.store(true, Ordering::Release);
            }
            let quiet = |_: Reply| panic!("unexpected event on {end:?} with {access:?}");
            match end {
                End::Shutdown => {
                    state
                        .extra
                        .stop_all(None, &state.lighting_revoked, &|_| None, &quiet)?
                }
                End::Stop => {
                    request.action = follow::Action::Stop;
                    let job = Job::PowerLight(Box::new(request));
                    let level = if matches!(access, Access::Keep) {
                        127
                    } else {
                        0
                    };
                    let panel = blade_backlight(level, |d| assert!(d[7] >= 128));
                    let reply =
                        with_control_links(vec![panel], || state.dispatch_editor(job, &quiet).0)?;
                    assert!(matches!(reply, Reply::Controls(p, Ok(_)) if p == pid));
                }
                End::Wake => state.update_power(
                    || {
                        assert!(!matches!(access, Access::Revoked));
                        (
                            Supply {
                                percent: Some(80),
                                ..power
                            },
                            Default::default(),
                        )
                    },
                    &quiet,
                ),
            }
            assert_eq!(
                state.extra.power_status().contains_key(&pid),
                matches!((end, access), (End::Wake, Access::Keep))
            );
            let mut expected = vec![[31, 3, 3, 0, 5, 0]];
            if matches!(access, Access::Keep) {
                expected.push([31, 3, 3, 0, 5, 127]);
            }
            assert_eq!(*writes.borrow(), expected, "{end:?} with {access:?}");
        }
    }
    Ok(())
}
