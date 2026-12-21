use super::*;
use crate::link::{Link, Transport};
use std::{cell::RefCell, rc::Rc};

fn measured() -> Sample {
    Sample::Laser {
        base: [40000; 12],
        mean: 6800,
        thresholds: [574; 10],
    }
}
fn choice(model: u16, key: &str, level: u8) -> Setting {
    let sensor = spec(model).unwrap();
    sensor
        .setting(&Mat {
            key: key.into(),
            level,
            sample: sensor.laser().then(measured),
        })
        .unwrap()
}
#[test]
fn each_mat_and_level_is_specific_to_the_sensor() {
    assert_eq!(DB.art.len(), 26);
    let mut n = 0;
    for (&model, s) in &DB.models {
        assert!(
            PRODUCTS[&model]
                .controls
                .contains(&super::super::super::Control::Surface)
        );
        for key in &s.mats {
            n += 1;
            assert!(art(key).is_some());
            assert_ne!(name(key), key);
            for step in 1..=10 {
                assert!(s.valid(choice(model, key, step)), "{model} {key} {step}");
            }
        }
    }
    assert_eq!(n, 594);
    assert!(
        spec(92)
            .unwrap()
            .setting(&Mat {
                key: "invictaspeed".into(),
                level: 0,
                sample: None
            })
            .is_err()
    );
    assert_eq!(
        choice(92, "invictaspeed", 3),
        Setting::Optical([10, 16, 131, 0, 0, 0, 0, 56])
    );
    assert_eq!(
        choice(98, "invictaspeed", 3),
        Setting::Optical([0, 0, 0, 0, 0, 0, 0, 38])
    );
    assert!(
        spec(163)
            .unwrap()
            .valid(Setting::Optical([3, 0, 0, 0, 0, 0, 0, 0]))
    );
}
type Log = Rc<RefCell<Vec<(u8, Vec<u8>)>>>;
struct Sim {
    target: [u8; 2],
    active: bool,
    delay_active: bool,
    pending_active: Option<bool>,
    measuring: bool,
    values: BTreeMap<u8, Vec<u8>>,
    ack: [u8; 90],
    fail: Option<u8>,
    writes: Log,
}
fn sensor(pid: u16, target: [u8; 2], fail: Option<u8>) -> (Link, Log) {
    mock_sensor(pid, target, fail, None, false)
}
pub(super) fn measuring_sensor(config: Vec<u8>) -> (Link, Log) {
    mock_sensor(0x78, [0, 4], None, Some(config), false)
}
fn mock_sensor(
    pid: u16,
    target: [u8; 2],
    fail: Option<u8>,
    config: Option<Vec<u8>>,
    delay_active: bool,
) -> (Link, Log) {
    let writes = Log::default();
    let s = Sim {
        target,
        active: false,
        delay_active,
        pending_active: None,
        measuring: config.is_some(),
        ack: [0; 90],
        fail,
        writes: writes.clone(),
        values: BTreeMap::from([
            (5, config.unwrap_or_else(|| vec![0; 8])),
            (6, vec![134, 0, 21, 36, 72]),
            (11, vec![1, 1]),
            (8, 40000u32.to_be_bytes().repeat(12)),
            (2, vec![0; 6]),
        ]),
    };
    (
        Link {
            pid,
            io: Box::new(s),
        },
        writes,
    )
}
impl Transport for Sim {
    fn send(&mut self, b: &[u8; 90]) -> anyhow::Result<()> {
        assert_eq!(b[6], 11);
        let op = b[7];
        self.ack = *b;
        self.ack[0] = 2;
        if op == 0x80 {
            self.ack[8..10].copy_from_slice(&[1, self.target[1]]);
        } else {
            assert_eq!(b[8..10], self.target);
            let bytes = 10..8 + usize::from(b[5]);
            if op < 128 {
                let v = b[bytes].to_vec();
                self.writes.borrow_mut().push((op, v.clone()));
                if op == 3 {
                    if self.delay_active {
                        self.pending_active = Some(v == [1]);
                    } else {
                        self.active = v == [1];
                    }
                } else {
                    self.values.insert(op, v);
                }
                if self.fail == Some(op) {
                    self.fail = None;
                    anyhow::bail!("Lost acknowledgement");
                }
            } else if op == 131 {
                self.ack[10] = u8::from(self.active && !self.measuring);
                if let Some(next) = self.pending_active.take() {
                    self.active = next;
                }
            } else {
                let value = &self.values[&(op & 127)];
                if self.measuring && op == 0x85 {
                    assert_eq!(b[5], 10);
                    self.ack[5] = (2 + value.len()) as u8;
                }
                let end = 8 + usize::from(self.ack[5]);
                self.ack[10..end].copy_from_slice(value);
            }
        }
        self.ack[88] = self.ack[2..88].iter().fold(0, |a, b| a ^ b);
        Ok(())
    }
    fn recv(&mut self) -> anyhow::Result<[u8; 90]> {
        Ok(self.ack)
    }
}
#[test]
fn rollback_waits_for_both_delayed_activation_and_deactivation() {
    let (mut l, log) = mock_sensor(92, [0, 4], Some(5), None, true);
    let next = choice(92, "invictaspeed", 3);
    let err = change(&mut l, Setting::Automatic, next).unwrap_err();
    assert_eq!(err.to_string(), "Lost acknowledgement");
    let writes = log.borrow();
    assert_eq!(writes.last(), Some(&(3, vec![0])));
    assert_eq!(writes.iter().filter(|p| p.0 == 3).count(), 2);
    assert_eq!(read(&mut l).unwrap(), Setting::Automatic);
}
#[test]
fn restores_registers_after_a_lost_acknowledgement() {
    let (mut l, log) = sensor(92, [0, 4], Some(5));
    let next = choice(92, "invictaspeed", 3);
    assert!(change(&mut l, Setting::Automatic, next).is_err());
    assert_eq!(
        *log.borrow(),
        vec![
            (3, vec![1]),
            (5, vec![10, 16, 131, 0, 0, 0, 0, 56]),
            (5, vec![0; 8]),
            (3, vec![0])
        ]
    );
    assert_eq!(read(&mut l).unwrap(), Setting::Automatic);
    change(&mut l, Setting::Automatic, next).unwrap();
    assert_eq!(read(&mut l).unwrap(), next);
}
#[test]
fn smart_and_height_apply_only_their_own_modes() {
    for (pid, model, class, commands) in [(114, 115, 0, vec![3, 11, 5]), (163, 163, 1, vec![3, 5])]
    {
        let key = &spec(model).unwrap().mats[0];
        let v = choice(model, key, 3);
        let (mut l, log) = sensor(pid, [class, 4], None);
        change(&mut l, Setting::Automatic, v).unwrap();
        let cmds = log.borrow().iter().map(|p| p.0).collect::<Vec<_>>();
        assert_eq!(cmds, commands);
        assert_eq!(read(&mut l).unwrap(), v);
        assert!(change(&mut l, Setting::Automatic, choice(model, key, 9)).is_err());
        assert_eq!(log.borrow().len(), commands.len());
    }
}
#[test]
fn laser_never_copies_another_units_factory_coefficients() {
    let (mut l, log) = sensor(70, [0, 5], None);
    let v = choice(70, "goliathusspeed", 3);
    let Setting::Laser {
        mut coefficients,
        threshold,
    } = v
    else {
        unreachable!()
    };
    assert_eq!(threshold, 357);
    assert_eq!(coefficients[11], 35250);
    coefficients[2] += 1;
    assert!(
        change(
            &mut l,
            Setting::Automatic,
            Setting::Laser {
                coefficients,
                threshold
            }
        )
        .is_err()
    );
    assert!(log.borrow().is_empty());
    change(&mut l, Setting::Automatic, v).unwrap();
    assert_eq!(log.borrow().last(), Some(&(2, vec![1, 101, 0, 0, 0, 0])));
    assert_eq!(read(&mut l).unwrap(), v);
    change(&mut l, v, Setting::Automatic).unwrap();
    assert_eq!(read(&mut l).unwrap(), Setting::Automatic);
}
