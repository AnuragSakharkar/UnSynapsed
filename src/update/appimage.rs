//! Our AppDir runs the unmodified Linux binary at its root as AppRun.
//! A terminal or another launcher may export AppImage variables too.
//! Ignore them unless our executable is the entry point in that mount.
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub(super) const ASSET: &str = "UnSynapsed-Linux-x64.AppImage";
const MAGIC: &[u8; 11] = b"\x7fELF\x02\x01\x01\0AI\x02";
const INVALID: &str = "Could not locate the running app.";

fn location(exe: &Path, mount: &Path, image: PathBuf) -> Option<PathBuf> {
    (mount.is_absolute()
        && exe == mount.join("AppRun")
        && image.is_absolute()
        && !image.starts_with(mount))
    .then_some(image)
}

pub(super) fn active() -> Option<&'static Path> {
    static IMAGE: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
        location(
            &env::current_exe().ok()?,
            Path::new(&env::var_os("APPDIR")?),
            env::var_os("APPIMAGE")?.into(),
        )
    });
    IMAGE.as_deref()
}

// The pinned type 2 runtime consumes this flag before invoking AppRun.
// Preserve it for sign-in, update and rollback on hosts without FUSE.
fn extraction_mode(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|name| name.starts_with("appimage_extracted_"))
}

pub(super) fn launch_argument() -> Option<&'static str> {
    active()?;
    let exe = env::current_exe().ok()?;
    extraction_mode(exe.parent()?).then_some("--appimage-extract-and-run")
}

/// Also check the staged file before replacing a portable installation.
/// The signed manifest and hash checks remain mandatory for every format.
pub(super) fn verify(path: &Path) -> Result<()> {
    ensure!(path.symlink_metadata().context(INVALID)?.is_file(), INVALID);
    let mut header = [0; MAGIC.len()];
    fs::File::open(path)
        .context(INVALID)?
        .read_exact(&mut header)
        .context(INVALID)?;
    ensure!(&header == MAGIC, INVALID);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_mounted_entry_point_can_choose_an_external_image() {
        assert!(extraction_mode(Path::new("/tmp/appimage_extracted_0123")));
        assert!(!extraction_mode(Path::new("/tmp/.mount_UnSyna123456")));
        let mount = Path::new("/tmp/UnSynapsed mount");
        let path = PathBuf::from("/home/user/My Apps").join(ASSET);
        let exe = mount.join("AppRun");
        assert_eq!(location(&exe, mount, path.clone()), Some(path.clone()));
        for other in [
            Path::new("/opt/UnSynapsed"),
            Path::new("/other/AppRun"),
            &mount.join("UnSynapsed"),
        ] {
            assert_eq!(location(other, mount, path.clone()), None);
        }
        assert_eq!(location(&exe, mount, mount.join(ASSET)), None);
        assert_eq!(location(&exe, mount, PathBuf::from(ASSET)), None);
    }

    #[test]
    fn a_renamed_raw_binary_or_link_is_never_an_update_target() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(ASSET);
        fs::write(&path, b"\x7fELF\x02\x01\x01\0\0\0\0")?;
        assert!(verify(&path).is_err());
        fs::write(&path, MAGIC)?;
        verify(&path)?;
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(path, &link)?;
        assert!(verify(&link).is_err());
        Ok(())
    }
}
