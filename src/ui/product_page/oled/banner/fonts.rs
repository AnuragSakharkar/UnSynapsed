//! Load names only when the user opens the font list. Keep platform file
//! names out of profiles, which store the final pixels on the display.
use anyhow::{Context, Result, ensure};
use eframe::egui::{FontData, FontDefinitions, FontFamily};
use skrifa::{FontRef, MetadataProvider, string::StringId};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::OnceLock,
};
const MAX_BYTES: u64 = 32 * 1024 * 1024;
pub(super) struct Face {
    pub name: String,
    file: PathBuf,
    index: u32,
}
fn directories() -> Vec<PathBuf> {
    #[cfg(windows)]
    let roots = [
        std::env::var_os("WINDIR").map(|base| PathBuf::from(base).join("Fonts")),
        std::env::var_os("LOCALAPPDATA")
            .map(|base| PathBuf::from(base).join("Microsoft/Windows/Fonts")),
    ];
    #[cfg(target_os = "linux")]
    let roots = [
        Some(PathBuf::from("/usr/share/fonts")),
        Some(PathBuf::from("/usr/local/share/fonts")),
        std::env::var_os("HOME").map(|base| PathBuf::from(base).join(".local/share/fonts")),
        std::env::var_os("HOME").map(|base| PathBuf::from(base).join(".fonts")),
    ];
    #[cfg(target_os = "macos")]
    let roots = [
        Some(PathBuf::from("/System/Library/Fonts")),
        Some(PathBuf::from("/Library/Fonts")),
        std::env::var_os("HOME").map(|base| PathBuf::from(base).join("Library/Fonts")),
    ];
    roots.into_iter().flatten().collect()
}
fn enumerate(dir: &Path, depth: u8, paths: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if paths.len() >= 4096 {
            return;
        }
        let Ok(t) = e.file_type() else { continue };
        let p = e.path();
        if t.is_dir() {
            enumerate(&p, depth - 1, paths);
        } else if t.is_file()
            && p.extension()
                .and_then(|v| v.to_str())
                .is_some_and(|v| matches!(&*v.to_ascii_lowercase(), "ttf" | "otf" | "ttc" | "otc"))
        {
            paths.push(p);
        }
    }
}
fn load(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(path)?;
    let info = f.metadata()?;
    ensure!(
        info.is_file() && info.len() <= MAX_BYTES,
        "Unsupported font size"
    );
    let mut bytes = Vec::new();
    f.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "Font is too large");
    Ok(bytes)
}
fn name(font: &FontRef<'_>, id: StringId) -> Option<String> {
    let n = font.localized_strings(id).english_or_first()?.to_string();
    (!n.is_empty() && n.len() <= 192 && !n.chars().any(char::is_control)).then_some(n)
}
fn list() -> Vec<Face> {
    let mut paths = vec![];
    for dir in directories() {
        enumerate(&dir, 6, &mut paths);
    }
    paths.sort_unstable();
    let mut faces = BTreeMap::new();
    for file in paths {
        let Ok(bytes) = load(&file) else { continue };
        for index in 0..128 {
            if index > 0 && !bytes.starts_with(b"ttcf") {
                break;
            }
            let Ok(font) = FontRef::from_index(&bytes, index) else {
                break;
            };
            let Some(family) = name(&font, StringId::FAMILY_NAME) else {
                continue;
            };
            if family.starts_with('.') {
                continue;
            }
            let regular = name(&font, StringId::SUBFAMILY_NAME)
                .is_some_and(|s| matches!(s.as_str(), "Regular" | "Roman" | "Normal" | "Book"));
            let key = family.to_lowercase();
            let f = Face {
                name: family,
                file: file.clone(),
                index,
            };
            if regular {
                faces.insert(key, f);
            } else {
                faces.entry(key).or_insert(f);
            }
        }
    }
    faces.into_values().collect()
}

pub(super) fn installed(start: bool) -> Option<&'static [Face]> {
    static FACES: OnceLock<Vec<Face>> = OnceLock::new();
    static LAUNCH: std::sync::Once = std::sync::Once::new();
    if start {
        LAUNCH.call_once(|| {
            if std::thread::Builder::new()
                .name("display-fonts".into())
                .spawn(|| {
                    let _ = FACES.set(list());
                })
                .is_err()
            {
                let _ = FACES.set(vec![]);
            }
        });
    }
    FACES.get().map(Vec::as_slice)
}

pub(super) fn definitions(index: usize) -> Result<FontDefinitions> {
    let face = installed(false)
        .and_then(|l| l.get(index))
        .context("Choose a font")?;
    let bytes = load(&face.file)?;
    let font = FontRef::from_index(&bytes, face.index)
        .ok()
        .context("Could not read this font")?;
    ensure!(
        name(&font, StringId::FAMILY_NAME).as_ref() == Some(&face.name),
        "The font changed. Choose another font."
    );
    let mut fonts = FontDefinitions::default();
    let mut data = FontData::from_owned(bytes);
    data.index = face.index;
    fonts.font_data.insert("display".into(), data.into());
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "display".into());
    Ok(fonts)
}
