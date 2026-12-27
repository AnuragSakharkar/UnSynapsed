//! Exact-path local links must release before the next game's first press.
use super::*;
use crate::{
    catalog::units::Unit,
    game_input::script,
    game_keys::{self, Pairs},
    product::{Preference, preference_key},
    ui::reconnect::workflows::editor,
};
use unsynapsed_engine::simulation::with_library_root;

#[test]
fn foreground_handover_releases_held_keys_and_preserves_the_desktop_profile() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let ctx = Context::default();
    let pid = 0x0203;
    let p = &PRODUCTS[&pid];
    let tab = game_keys::section(p).unwrap();
    let events = with_library_root(dir.path(), || {
        script::with_held_key(|| {
            let (mut app, worker) = editor(&ctx, &dir, Unit::new(pid, b"keyboard", 1));
            let mut games = crate::games::Games::new();
            let mut approvals = vec![];
            let desktop = app
                .library
                .products
                .entry(p.model)
                .or_default()
                .selected
                .clone();
            let paths = ["Arena", "Race"].map(|name| dir.path().join(name).join("game.exe"));
            for ((name, pair), path) in [("Arena", [4, 7]), ("Race", [26, 22])]
                .into_iter()
                .zip(&paths)
            {
                std::fs::create_dir(path.parent().unwrap())?;
                std::fs::write(path, [])?;
                let set = app.library.products.get_mut(&p.model).unwrap();
                set.entries.insert(name.into(), Default::default());
                set.preferences.insert(
                    name.into(),
                    [
                        (
                            game_keys::field(tab),
                            Preference::KeyPairs(Pairs(vec![pair])),
                        ),
                        (
                            preference_key(tab, game_keys::PANEL, "Enabled"),
                            Preference::Toggle(true),
                        ),
                    ]
                    .into(),
                );
                let game = Game {
                    program: Some(path.clone()),
                    keyboard: Some(LocalKeys {
                        model: p.model,
                        profile: name.into(),
                    }),
                    ..Game::new_link()
                };
                let id = game.unique_key("game.exe", &games)?;
                let (_, config) = app.linked_plan(&game)?;
                approvals.push((id.clone(), Some(config.approval(&game)?)));
                games.insert(id, game);
            }
            assert!(app.save_game_links(games));
            assert!(app.save_input_approvals(&approvals));
            let mut focus = |path: Option<&std::path::Path>, expected: Option<&str>| {
                app.games.focus = path.map(std::path::Path::to_path_buf);
                app.game_keys.check = None;
                app.poll_linked_keys(&ctx);
                let active = app
                    .game_keys
                    .linked
                    .iter()
                    .filter(|s| s.active())
                    .map(|s| s.profile.as_str());
                assert!(
                    active.eq(expected),
                    "expected foreground profile {expected:?}"
                );
                assert_eq!(app.foreground_inputs(pid), expected.is_some());
                assert_eq!(app.library.products[&p.model].selected, desktop);
                assert!(
                    worker.next_request().is_none(),
                    "a local link submitted device I/O"
                );
            };
            let [arena, race] = paths.each_ref();
            focus(Some(arena), Some("Arena"));
            focus(Some(arena), Some("Arena"));
            focus(Some(race), Some("Race"));
            focus(Some(arena), Some("Arena"));
            focus(Some(&dir.path().join("other/game.exe")), None);
            focus(None, None);
            // A failed start may already have pressed its key. Release it,
            // don't rearm while the same window stays in front, then allow
            // the next reviewed link to play.
            focus(Some(arena), Some("Arena"));
            script::fail_next_poll();
            focus(Some(race), None);
            focus(Some(race), None);
            focus(Some(arena), Some("Arena"));
            focus(None, None);
            Ok(())
        })
    })?;
    let expected = [4, 26, 4, 4, 26, 4]
        .into_iter()
        .flat_map(|k| [(k, true), (k, false)]);
    assert_eq!(events, expected.collect::<Vec<_>>());
    Ok(())
}
