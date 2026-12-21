//! Wine and Proton use shared loaders. Linked Games follows the mapped PE
//! image when one is identifiable. This never grants permission to launch it.
use anyhow::{Result, ensure};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

fn windows_image(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

pub(super) fn application(file: &Path) -> Result<PathBuf> {
    if !windows_image(file) {
        return crate::launcher::application(file);
    }
    let info = file.symlink_metadata()?;
    ensure!(info.is_file(), "Choose a local game executable.");
    let mut image = File::open(file)?;
    let mut header = [0; 64];
    if image.read_exact(&mut header).is_ok() && header.starts_with(b"MZ") {
        let offset = u32::from_le_bytes(header[60..64].try_into().unwrap());
        if offset >= 64 && u64::from(offset) + 4 <= info.len() {
            image.seek(SeekFrom::Start(u64::from(offset)))?;
            let mut signature = [0; 4];
            image.read_exact(&mut signature)?;
            ensure!(&signature == b"PE\0\0", "Choose a Windows game executable.");
            return Ok(file.to_owned());
        }
    }
    // An ELF can have an .exe suffix too.
    crate::launcher::application(file)
}

pub(crate) fn process_path(pid: u32) -> Option<PathBuf> {
    let dir = PathBuf::from(format!("/proc/{pid}"));
    let file = fs::read_link(dir.join("exe")).ok()?;
    if matches!(
        file.file_name().and_then(|name| name.to_str()),
        Some("wine" | "wine64" | "wine-preloader" | "wine64-preloader")
    ) && let Ok(maps) = File::open(dir.join("maps"))
        && let Some(image) = mapped_image(maps)
    {
        return Some(image);
    }
    Some(file)
}

// Wine maps PE headers privately at file offset zero. The text section can
// be anonymous. Never infer a game from command lines, titles or arguments.
fn mapped_image(maps: impl Read) -> Option<PathBuf> {
    let mut found: Option<PathBuf> = None;
    let mut lines = BufReader::new(maps.take(1024 * 1024));
    let mut line = Vec::new();
    while lines.read_until(b'\n', &mut line).ok()? > 0 {
        if !line.ends_with(b"\n") {
            return None;
        }
        if let Ok(s) = std::str::from_utf8(&line[..line.len() - 1])
            && let Some(slash) = s.find('/')
            && windows_image(Path::new(&s[slash..]))
        {
            let path = Path::new(&s[slash..]);
            let mut fields = s[..slash].split_ascii_whitespace();
            if matches!(fields.nth(1), Some("r--p" | "r-xp" | "rw-p"))
                && fields.next().is_some_and(|n| n.bytes().all(|v| v == b'0'))
            {
                // Multiple images cannot identify the main program reliably.
                if found.as_deref().is_some_and(|old| old != path) {
                    return None;
                }
                found = Some(path.to_owned());
            }
        }
        line.clear();
    }
    (lines.into_inner().limit() > 0).then_some(found).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wine_link_accepts_a_pe_without_an_execute_bit_and_cannot_launch_it() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("Arena.EXE");
        let mut data = [0; 68];
        data[..2].copy_from_slice(b"MZ");
        data[60] = 64;
        data[64..].copy_from_slice(b"PE\0\0");
        fs::write(&file, data)?;
        let mut game = crate::games::Game::default();
        let text = file.to_str().unwrap();
        assert_eq!(game.target(text)?, "Arena.EXE");
        assert!(game.matches_focus("Arena.EXE", &file.canonicalize()?));
        assert!(crate::launcher::Launch::approve(text, false).is_err());
        fs::write(&file, &data[..64])?;
        assert!(game.target(text).is_err());
        Ok(())
    }

    #[test]
    fn wine_loader_uses_only_an_unambiguous_mapped_header() {
        let maps = "100-200 r-xp 00000000 08:01 1 /usr/bin/wine64\n\
                    200-300 r--p 00000000 08:01 2 /games/My Game/Arena.EXE\n\
                    300-400 r-xp 00001000 08:01 2 /games/My Game/Arena.EXE\n\
                    400-500 r--p 00000000 08:01 3 /games/old.exe (deleted)\n";
        assert_eq!(
            mapped_image(maps.as_bytes()),
            Some("/games/My Game/Arena.EXE".into())
        );
        let two = format!("{maps}500-600 r--p 00000000 08:01 4 /games/other.exe\n");
        assert_eq!(mapped_image(two.as_bytes()), None);
        assert_eq!(
            mapped_image(&b"400-500 r--p 00000100 08:01 3 /games/other.exe\n"[..]),
            None
        );
    }
}
