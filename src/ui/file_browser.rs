//! Local-only file selection shared by shortcut, game and artwork editors.
use super::*;
use std::path::{Path, PathBuf};
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Program,
    Cover,
    Emote,
    Display,
    Report,
    Running,
    Profiles,
    Lighting,
    Folder,
}
impl Kind {
    pub fn accepts(self, p: &Path) -> bool {
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match self {
            Self::Report => ext == "csv",
            Self::Display => matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "bmp"),
            Self::Emote => matches!(ext.as_str(), "png" | "gif"),
            Self::Cover => matches!(ext.as_str(), "jpg" | "jpeg" | "png"),
            Self::Program => !cfg!(windows) || ext == "exe",
            Self::Profiles => crate::profile_file::accepts(p),
            Self::Lighting => crate::studio::exchange::accepts(p),
            Self::Folder => false,
            Self::Running => true,
        }
    }
    fn home(self) -> PathBuf {
        let dirs = directories::UserDirs::new();
        if matches!(
            self,
            Self::Profiles | Self::Lighting | Self::Folder | Self::Report
        ) {
            if let Some(folder) = dirs
                .as_ref()
                .and_then(|d| d.download_dir())
                .filter(|p| local(p) && p.is_dir())
            {
                return folder.to_owned();
            }
        } else if matches!(self, Self::Cover | Self::Emote | Self::Display) {
            if let Some(pictures) = dirs.as_ref().and_then(|d| d.picture_dir()) {
                return pictures.to_owned();
            }
        } else {
            if cfg!(target_os = "macos") {
                return PathBuf::from("/Applications");
            }
            #[cfg(windows)]
            if let Some(dir) = std::env::var_os("ProgramFiles") {
                return dir.into();
            }
        }
        dirs.map(|d| d.home_dir().into())
            .unwrap_or_else(|| PathBuf::from("/"))
    }
}
#[derive(Default)]
pub(super) struct Browser {
    mode: Option<Kind>,
    directory: PathBuf,
    files: Vec<(String, bool)>,
    query: String,
    message: String,
}
/// Paths copied from a file manager can include surrounding quotes.
pub(super) fn input_path(text: &str) -> &Path {
    Path::new(text.trim().trim_matches('"'))
}

impl Browser {
    pub fn path_row(&mut self, ui: &mut Ui, text: &mut String, mode: Kind, hint: &str) {
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 108.).max(80.);
            path_field(ui, text, hint, width);
            let label = if self.mode.is_some() {
                "Hide"
            } else {
                "Browse…"
            };
            if command(ui, label).clicked() {
                self.toggle(mode, Some(input_path(text)));
            }
        });
        if let Some(path) = self.show(ui) {
            *text = path.display().to_string();
        }
    }

    pub fn kind(&self) -> Option<Kind> {
        self.mode
    }
    pub fn close(&mut self) {
        *self = Self::default();
    }
    pub fn toggle(&mut self, mode: Kind, origin: Option<&Path>) {
        if self.mode == Some(mode) {
            self.close();
            return;
        }
        self.mode = Some(mode);
        let folder = origin
            .filter(|s| local(s))
            .and_then(|s| {
                if mode == Kind::Folder && s.is_dir() {
                    Some(s)
                } else {
                    s.parent()
                }
            })
            .map(Path::to_owned)
            .unwrap_or_else(|| mode.home());
        self.browse(folder);
    }
    pub fn programs_in(&mut self, folder: PathBuf) {
        self.mode = Some(Kind::Program);
        self.browse(folder);
    }
    fn browse(&mut self, path: PathBuf) {
        let Some(mode) = self.mode else { return };
        self.query.clear();
        self.message.clear();
        self.files.clear();
        self.directory = path;
        if mode == Kind::Running {
            match crate::games::running_programs() {
                Ok(files) => self.files = files.into_iter().map(|n| (n, false)).collect(),
                Err(e) => self.message = e.to_string(),
            }
            return;
        }
        if !local(&self.directory) {
            self.message = "Open a local folder.".into();
            return;
        }
        let it = match std::fs::read_dir(&self.directory) {
            Ok(files) => files,
            Err(e) => {
                self.message = e.to_string();
                return;
            }
        };
        self.files = it
            .flatten()
            .filter_map(|entry| {
                let typ = entry.file_type().ok()?;
                let name = entry.file_name().into_string().ok()?;
                let bundle = cfg!(target_os = "macos") && name.ends_with(".app");
                let dir = typ.is_dir() && !bundle;
                if !dir && !mode.accepts(&entry.path()) {
                    return None;
                }
                Some((name, dir))
            })
            .collect();
        self.files
            .sort_by_cached_key(|(name, dir)| (!dir, name.to_lowercase()));
    }
    pub fn show(&mut self, ui: &mut Ui) -> Option<PathBuf> {
        let mode = self.mode?;
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            if mode == Kind::Running {
                if small(ui, "Refresh list").clicked() {
                    self.browse(PathBuf::new())
                }
            } else {
                if let Some(p) = self.directory.parent()
                    && small(ui, "Up").clicked()
                {
                    pick = Some((p.to_owned(), true));
                }
                if small(ui, "Home").clicked()
                    && let Some(d) = directories::UserDirs::new()
                {
                    pick = Some((d.home_dir().to_owned(), true));
                }
                if mode == Kind::Folder
                    && self.message.is_empty()
                    && small(ui, "Select folder").clicked()
                {
                    pick = Some((self.directory.clone(), false));
                }
                let path = self.directory.display().to_string();
                ui.add(Label::new(&path).truncate()).on_hover_text(path);
            }
        });
        if !self.message.is_empty() {
            ui.colored_label(Color32::LIGHT_RED, &self.message);
        }
        let hint = if mode == Kind::Running {
            "Search running programs"
        } else {
            "Filter this folder"
        };
        ui.add(
            TextEdit::singleline(&mut self.query)
                .hint_text(hint)
                .desired_width(ui.available_width()),
        );
        let query = self.query.to_lowercase();
        let rows = self
            .files
            .iter()
            .filter(|(s, _)| query.is_empty() || s.to_lowercase().contains(&query))
            .collect::<Vec<_>>();
        ScrollArea::vertical()
            .id_salt("local-browser")
            .max_height(144.)
            .show_rows(ui, 22., rows.len(), |ui, range| {
                for i in range {
                    let (name, dir) = rows[i];
                    let label = if *dir {
                        format!("› {name}")
                    } else {
                        name.clone()
                    };
                    if ui
                        .add_sized(
                            [ui.available_width(), 22.],
                            Button::selectable(false, label).truncate(),
                        )
                        .on_hover_text(name)
                        .clicked()
                    {
                        let path = if mode == Kind::Running {
                            PathBuf::from(name)
                        } else {
                            self.directory.join(name)
                        };
                        pick = Some((path, *dir));
                    }
                }
            });
        if let Some((path, dir)) = pick {
            if dir {
                self.browse(path);
            } else {
                self.close();
                return Some(path);
            }
        }
        None
    }
}
pub(super) use crate::storage::local;

/// Always expose the destination end of long paths. Clicking returns to the
/// unabridged editable path, including when the whole path is pasted.
pub(super) fn path_field(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    let id = ui.make_persistent_id(("file-path", hint));
    let font = TextStyle::Body.resolve(ui.style());
    let fits = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.into(), font.clone(), INK)
            .size()
            .x
            + 14.
            <= width
    };
    if value.is_empty() || ui.memory(|m| m.has_focus(id)) || fits(value) {
        return ui.add(
            TextEdit::singleline(value)
                .id(id)
                .hint_text(hint)
                .desired_width(width),
        );
    }
    let suffix = abbreviate(value, fits);
    // Keep one real editor in the keyboard focus order, even when abbreviated.
    let response = ui.add(
        TextEdit::singleline(value)
            .id(id)
            .text_color(Color32::TRANSPARENT)
            .desired_width(width),
    );
    ui.painter()
        .with_clip_rect(response.rect.intersect(ui.clip_rect()))
        .text(
            response.rect.left_center() + vec2(5., 0.),
            Align2::LEFT_CENTER,
            suffix,
            font,
            INK,
        );
    if response.gained_focus() {
        let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(text::CCursorRange::one(text::CCursor::new(
                value.chars().count(),
            ))));
        state.store(ui.ctx(), id);
        ui.ctx().request_repaint();
    }
    response.on_hover_text(&*value)
}
fn abbreviate(s: &str, fits: impl Fn(&str) -> bool) -> String {
    let mut lo = 0;
    let mut hi = s.len();
    while lo < hi {
        let mid = (lo + hi) / 2;
        if fits(&format!("…{}", &s[s.ceil_char_boundary(mid)..])) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    format!("…{}", &s[s.ceil_char_boundary(lo)..])
}

#[cfg(test)]
#[test]
fn abbreviated_path_keeps_unicode_name_and_extension() {
    let path = "C:/Some exceptionally long folder/子目录/⚙.unsynapsed";
    let short = abbreviate(path, |v| v.chars().count() <= 16);
    assert!(
        short.starts_with('…') && short.ends_with("⚙.unsynapsed") && short.chars().count() <= 16
    );
}
