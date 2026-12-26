//! The 0.4.0 desktop preserves unknown top-level keys but rewrites each
//! timeline. Keep new editor options in that extension space on disk so
//! an unrelated setting change in an older build cannot erase them.
use super::Preferences;
use crate::studio::{
    Timeline,
    ambient::{Extents, Preset},
};
use anyhow::{Result, ensure};
use ring::digest::{SHA256, digest};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::BTreeMap};

const EXTENSION: &str = "studio_ambient_v1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    scene: [u8; 32],
    extents: Extents,
    preset: Option<Preset>,
}

// The key alone is insufficient. An older build could have replaced the
// timeline with a new one under the same name.
fn identity(t: &Timeline) -> Result<[u8; 32]> {
    let mut id = [0; 32];
    id.copy_from_slice(digest(&SHA256, &serde_json::to_vec(t)?).as_ref());
    Ok(id)
}

impl Preferences {
    pub(super) fn portable_preferences(&self) -> Result<Cow<'_, Self>> {
        if !self.timelines.values().any(Timeline::has_ambient_settings) {
            return Ok(Cow::Borrowed(self));
        }
        let mut disk = self.clone();
        let mut options = BTreeMap::new();
        for (name, t) in &mut disk.timelines {
            if t.has_ambient_settings() {
                t.validate()?;
                let extents = std::mem::take(&mut t.extents);
                let preset = t.ambient.take();
                options.insert(
                    name,
                    Options {
                        scene: identity(t)?,
                        extents,
                        preset,
                    },
                );
            }
        }
        disk.extensions
            .insert(EXTENSION.into(), serde_json::to_value(options)?);
        Ok(Cow::Owned(disk))
    }

    pub(super) fn restore_scene_options(&mut self) -> Result<()> {
        let Some(data) = self.extensions.remove(EXTENSION) else {
            return Ok(());
        };
        let options: BTreeMap<String, Options> = serde_json::from_value(data)?;
        for (name, settings) in options {
            if let Some(t) = self.timelines.get_mut(&name) {
                ensure!(!t.has_ambient_settings(), "Duplicate lighting name");
                if identity(t)? == settings.scene {
                    t.extents = settings.extents;
                    t.ambient = settings.preset;
                }
            }
        }
        // Preferences::decode validates the reassembled timelines next.
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::{Output, Program, ambient::Rate};

    #[test]
    fn ambient_survives_unrelated_legacy_edits_but_cannot_transfer_to_another_timeline()
    -> Result<()> {
        let mut t = Timeline {
            ambient: Some(Preset {
                region: [5, 8, 98, 75],
                spatial: true,
                rate: Rate::Five,
                tuning: Default::default(),
                overlay: None,
            }),
            ..Default::default()
        };
        t.positions.insert(Output::Product(0x226), [0, 0]);
        t.extents.insert(Output::Product(0x226), [300, 95]);
        let mut prefs = Preferences::default();
        prefs.timelines.insert("Sun".into(), t.clone());
        prefs
            .extensions
            .insert("unrelated".into(), serde_json::json!({"future":true}));
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("settings.json");
        prefs.save(&path, &Preferences::default())?;
        assert!(Preferences::read(&path)? == prefs);

        // Simulate the 0.4.0 round trip. It can only see the base scene and
        // keeps all unrecognized desktop fields in its flattened extensions.
        let mut old: Preferences = serde_json::from_slice(&std::fs::read(&path)?)?;
        assert!(!old.timelines["Sun"].has_ambient_settings());
        assert!(old.extensions.contains_key(EXTENSION));
        old.start_in_tray = true;
        let loaded = Preferences::decode(Some(&serde_json::to_vec(&old)?))?;
        assert!(loaded.start_in_tray);
        assert_eq!(loaded.timelines["Sun"], t);
        assert_eq!(loaded.extensions, prefs.extensions);
        assert!(!Program::Layers(loaded.timelines["Sun"].clone()).screen());
        old.timelines.get_mut("Sun").unwrap().level = 85;
        let changed = Preferences::decode(Some(&serde_json::to_vec(&old)?))?;
        assert!(!changed.timelines["Sun"].has_ambient_settings());
        assert_eq!(changed.timelines["Sun"].level, 85);
        assert!(
            !changed
                .portable_preferences()?
                .extensions
                .contains_key(EXTENSION)
        );

        // Invalid settings bound to a matching scene must fail validation.
        let mut invalid = serde_json::to_value(prefs.portable_preferences()?)?;
        invalid[EXTENSION]["Sun"]["preset"]["region"] = serde_json::json!([50, 0, 50, 95]);
        assert!(Preferences::decode(Some(&serde_json::to_vec(&invalid)?)).is_err());
        Ok(())
    }
}
