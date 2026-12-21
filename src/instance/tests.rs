use super::*;
use std::{cell::Cell, sync::mpsc, time::Duration};

fn acquire(path: &Path, restart: bool) -> Instance {
    Instance::start_at(path.into(), restart, |_| panic!("unexpected activation"))
        .unwrap()
        .unwrap()
}

#[test]
fn duplicate_launch_activates_once_and_never_acquires_a_worker() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let mut first = acquire(path, false);
    assert!(file(path, "start.lock").unwrap().try_lock().is_err());
    first.starting = None;
    let shown = Cell::new(0);
    let second = Instance::start_at(path.into(), false, |_| {
        shown.set(shown.get() + 1);
        Ok(())
    })
    .unwrap();
    assert!(second.is_none());
    assert_eq!(shown.get(), 1);
    assert!(Instance::start_at(path.into(), true, |_| unreachable!()).is_err());
    assert!(diagnostic_at(path).is_err());
    drop(first);
    let (_owner, _guard) = diagnostic_at(path).unwrap();
    assert!(diagnostic_at(path).is_err());
    assert!(claim(path).unwrap().is_none());
    for command in [
        "--inventory",
        "--catalog",
        "--check-drafts",
        "--check-macros",
    ] {
        assert!(diagnostic(command).unwrap().is_none());
    }
}

#[test]
fn updater_keeps_normal_launchers_out_until_child_owns_the_device() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut first = acquire(root, false);
    first.starting = None;
    let supervisor = first.handoff().unwrap();
    assert!(diagnostic_at(root).is_err());
    let path = root.to_owned();
    let (tx, rx) = mpsc::channel();
    let launch = std::thread::spawn(move || {
        Instance::start_at(path, false, |_| {
            tx.send(()).unwrap();
            Ok(())
        })
        .unwrap()
        .is_none()
    });
    let replacement = acquire(root, true);
    assert!(rx.try_recv().is_err());
    drop(supervisor);
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(launch.join().unwrap());
    assert!(diagnostic_at(root).is_err());
    drop(replacement);
    drop(acquire(root, false));
}

#[test]
fn failed_child_does_not_leave_a_lock_after_rollback() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let supervisor = acquire(root, false).handoff().unwrap();
    drop(acquire(root, true));
    assert!(diagnostic_at(root).is_err());
    drop(supervisor);
    drop(acquire(root, false));
}

#[cfg(unix)]
#[test]
fn deep_data_path_uses_a_short_private_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("a".repeat(120));
    fs::create_dir(&root).unwrap();
    let endpoint = platform::endpoint(&root).unwrap();
    assert!(endpoint.as_os_str().len() < 104);
    let listener = platform::bind(
        &root,
        eframe::egui::Context::default(),
        crate::tray::WindowMode::Hide,
    )
    .unwrap();
    platform::activate(&root).unwrap();
    drop(listener);
    assert!(!endpoint.exists());
    fs::remove_dir(endpoint.parent().unwrap()).unwrap();
}

#[cfg(unix)]
#[test]
fn local_activation_restores_viewport_and_cleans_up_after_exit() {
    use crate::tray::WindowMode;
    use eframe::egui::{Context, ViewportCommand, ViewportId};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let ctx = Context::default();
    // A killed instance can leave a socket file behind.
    drop(std::os::unix::net::UnixDatagram::bind(root.join("show.sock")).unwrap());
    let listener = platform::bind(root, ctx.clone(), WindowMode::Hide).unwrap();
    platform::activate(root).unwrap();
    let mut commands = Vec::new();
    for _ in 0..100 {
        let out = ctx.run_logic(&Default::default(), |_| {});
        if let Some(c) = out.viewport_commands.get(&ViewportId::ROOT) {
            commands.extend(c.iter().cloned());
        }
        if commands.len() == 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        commands,
        [
            ViewportCommand::Visible(true),
            ViewportCommand::Minimized(false),
            ViewportCommand::Focus
        ]
    );
    drop(listener);
    assert!(!root.join("show.sock").exists());
    fs::write(root.join("show.sock"), "unrelated").unwrap();
    assert!(platform::bind(root, ctx, WindowMode::Hide).is_err());
    assert_eq!(
        fs::read_to_string(root.join("show.sock")).unwrap(),
        "unrelated"
    );
}

#[cfg(windows)]
#[test]
fn activation_rejects_a_stale_or_missing_window() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    assert!(platform::activate(path).is_err());
    fs::write(path.join("window"), "0 0").unwrap();
    assert!(platform::activate(path).is_err());
}

#[cfg(windows)]
#[test]
fn activation_posts_to_the_registered_window() {
    use windows_sys::{Win32::UI::WindowsAndMessaging::*, core::w};
    let temp = tempfile::tempdir().unwrap();
    // A message-only window has no surface, input focus or entry in the tray.
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        fs::write(
            temp.path().join("window"),
            format!("{} {}", std::process::id(), hwnd as isize),
        )
        .unwrap();
        let result = platform::activate(temp.path());
        let mut message = MSG::default();
        let queued = PeekMessageW(
            &mut message,
            hwnd,
            crate::tray::ACTIVATE,
            crate::tray::ACTIVATE,
            PM_REMOVE,
        );
        DestroyWindow(hwnd);
        result.unwrap();
        assert_ne!(queued, 0);
        assert_eq!(message.message, crate::tray::ACTIVATE);
    }
}
