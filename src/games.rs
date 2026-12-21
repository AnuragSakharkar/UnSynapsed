//! Process-lifetime links. Keep only configured names or paths and never run an
//! executable. A failed scan is unknown rather than a game exit.
use crate::model::Slot;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::mpsc,
    time::{Duration, Instant},
};
pub(crate) mod installed;
/// A named, local input profile is separate from an onboard slot.
/// Names can be changed offline, permission to play never survives exit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LocalKeys {
    pub model: u16,
    pub profile: String,
}
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Game {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<[u8; 32]>,
    pub removed: bool,
    pub devices: BTreeMap<u16, Slot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<LocalKeys>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mouse: Option<LocalKeys>,
    pub scenes: BTreeMap<crate::studio::Output, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub audio: crate::catalog::game_audio::Rules,
}
impl Game {
    pub fn title<'a>(&'a self, key: &'a str) -> &'a str {
        if self.title.is_empty() {
            self.filename(key)
        } else {
            &self.title
        }
    }
    pub fn filename<'a>(&'a self, key: &'a str) -> &'a str {
        self.program
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .unwrap_or(key)
    }
    /// A name-only rule listens for all copies of that executable. Two specific
    /// programs may share a filename when their resolved paths differ.
    pub fn unique_key(&self, name: &str, games: &Games) -> Result<String> {
        let mut collision = false;
        for (key, game) in games {
            if game.filename(key).eq_ignore_ascii_case(name) {
                let (Some(new), Some(old)) = (&self.program, &game.program) else {
                    anyhow::bail!(
                        "A link already uses {name}. Choose an exact file for both programs, or edit the existing link."
                    )
                };
                ensure!(
                    !same_path(old, new),
                    "This application is already in Linked Games. Check Removed games too."
                );
                collision = true;
            }
        }
        Ok(if collision {
            self.executable(name)
        } else {
            name.into()
        })
    }
    pub fn local_inputs(&self) -> impl Iterator<Item = &LocalKeys> {
        self.keyboard.iter().chain(&self.mouse)
    }
    pub fn linked(&self) -> bool {
        !self.removed
            && (!self.devices.is_empty()
                || !self.scenes.is_empty()
                || !self.audio.is_empty()
                || self.local_inputs().next().is_some())
    }
    pub fn executable(&self, name: &str) -> String {
        self.program
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| name.into())
    }
    pub fn target(&mut self, input: &str) -> Result<String> {
        let input = input.trim().trim_matches('"');
        let path = Path::new(input);
        let resolved = if input.contains(['\\', '/']) {
            Some(crate::launcher::application(&crate::launcher::resolve(
                path,
            )?)?)
        } else {
            None
        };
        let name = basename(
            resolved
                .as_deref()
                .unwrap_or(path)
                .to_str()
                .context("Choose an application with a readable file name.")?,
        )
        .context("Enter an executable name.")?;
        self.program = resolved;
        Ok(name)
    }
    pub fn valid(&self, name: &str) -> bool {
        self.title.len() <= 256
            && !self.title.chars().any(char::is_control)
            && self.audio.iter().all(|(&model, item)| item.valid(model))
            && self.devices.values().all(|s| (1..=8).contains(&s.id))
            && self.local_inputs().all(|k| {
                self.program.is_some()
                    && !k.profile.trim().is_empty()
                    && k.profile.len() <= 1024
                    && !k.profile.chars().any(char::is_control)
            })
            && match &self.program {
                Some(p) => {
                    p.is_absolute()
                        && p.to_str().is_some_and(|v| {
                            v.len() <= 4096 && basename(v).is_some_and(|n| name == n || name == v)
                        })
                }
                None => basename(name).as_deref() == Some(name),
            }
    }
}
pub(crate) fn same_path(expected: &Path, actual: &Path) -> bool {
    if cfg!(windows) {
        expected
            .to_string_lossy()
            .replace('/', "\\")
            .eq_ignore_ascii_case(&actual.to_string_lossy().replace('/', "\\"))
    } else {
        expected == actual
    }
}
pub(crate) type Games = BTreeMap<String, Game>;

pub(crate) fn basename(s: &str) -> Option<String> {
    let n = s
        .trim()
        .trim_matches('"')
        .rsplit(['\\', '/'])
        .next()?
        .trim();
    if n.is_empty()
        || n == "."
        || n == ".."
        || n.len() > 255
        || n.chars()
            .any(|c| c.is_control() || matches!(c, '*' | '?' | ','))
    {
        return None;
    }
    Some(n.to_owned())
}

#[cfg(windows)]
pub(crate) fn process_path(pid: u32) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    // SAFETY: Query only the image path for a matching process. Release
    // our limited-query handle before returning on either result.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut data = vec![0u16; 32768];
        let mut n = data.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, data.as_mut_ptr(), &mut n);
        CloseHandle(h);
        (ok != 0).then(|| std::ffi::OsString::from_wide(&data[..n as usize]).into())
    }
}
#[cfg(windows)]
fn list(mut visit: impl FnMut(&str, u32, Option<&Path>)) -> Option<()> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_NO_MORE_FILES, GetLastError, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::*,
    };
    // SAFETY: The snapshot belongs to this thread. Each call uses the
    // documented structure size and only reads the fixed filename field.
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(h, &mut e);
        while ok != 0 {
            let len = e
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(e.szExeFile.len());
            if let Ok(s) = String::from_utf16(&e.szExeFile[..len]) {
                visit(&s, e.th32ProcessID, None);
            }
            ok = Process32NextW(h, &mut e);
        }
        let end = GetLastError();
        CloseHandle(h);
        (end == ERROR_NO_MORE_FILES).then_some(())
    }
}
#[cfg(target_os = "linux")]
fn list(mut visit: impl FnMut(&str, u32, Option<&Path>)) -> Option<()> {
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        if !entry
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
        {
            continue;
        }
        if let Ok(path) = std::fs::read_link(entry.path().join("exe"))
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
        {
            visit(name, 0, Some(&path));
        }
    }
    Some(())
}
#[cfg(target_os = "macos")]
pub(crate) fn process_path(pid: i32) -> Option<PathBuf> {
    unsafe extern "C" {
        fn proc_pidpath(pid: i32, buf: *mut std::ffi::c_void, size: u32) -> i32;
    }
    let mut buf = [0u8; 4096];
    // SAFETY: proc_pidpath writes at most the buffer length supplied.
    let size = unsafe { proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    Some(PathBuf::from(
        std::str::from_utf8(buf.get(..usize::try_from(size).ok()?)?)
            .ok()?
            .trim_end_matches('\0'),
    ))
}
#[cfg(target_os = "macos")]
fn list(mut visit: impl FnMut(&str, u32, Option<&Path>)) -> Option<()> {
    unsafe extern "C" {
        fn proc_listallpids(buf: *mut std::ffi::c_void, size: i32) -> i32;
    }
    // SAFETY: libproc takes lengths in bytes. Bound the returned process
    // count and use the final path component only for matching.
    unsafe {
        let count = proc_listallpids(std::ptr::null_mut(), 0);
        if !(1..=1000000).contains(&count) {
            return None;
        }
        let mut pids = vec![0i32; count as usize + 64];
        let n = proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * 4) as i32);
        if n <= 0 || n as usize >= pids.len() {
            return None;
        }
        for pid in &pids[..n as usize] {
            if let Some(path) = process_path(*pid)
                && let Some(name) = path.file_name().and_then(|s| s.to_str())
            {
                visit(name, *pid as u32, Some(&path));
            }
        }
    }
    Some(())
}

#[derive(Default)]
pub(crate) struct Monitor {
    next: Option<Instant>,
    pending: Option<mpsc::Receiver<Option<BTreeSet<String>>>>,
    watch: BTreeSet<String>,
    paths: BTreeMap<String, PathBuf>,
    pub stats: BTreeMap<String, (u64, u64)>,
    serial: u64,
    pub failed: bool,
    /// Two consecutive misses tolerate transient permission and process races.
    last: BTreeSet<String>,
    pub running: Vec<String>,
}

impl Monitor {
    fn observe(&mut self, found: BTreeSet<String>) {
        self.running
            .retain(|n| self.watch.contains(n) && (found.contains(n) || self.last.contains(n)));
        for name in found.intersection(&self.watch) {
            if !self.running.contains(name) {
                self.running.push(name.clone());
                self.serial = self.serial.saturating_add(1);
                let (last, count) = self.stats.entry(name.clone()).or_default();
                *last = self.serial;
                *count = count.saturating_add(1);
            }
        }
        self.last = found;
    }
    pub fn poll(&mut self, ctx: &eframe::egui::Context, games: &Games) {
        let mut watch = BTreeSet::new();
        let mut paths = BTreeMap::new();
        for (name, g) in games.iter().filter(|(_, g)| !g.removed) {
            watch.insert(name.clone());
            if let Some(p) = &g.program {
                paths.insert(name.clone(), p.clone());
            }
        }
        if self.watch != watch || self.paths != paths {
            self.watch = watch;
            self.running
                .retain(|name| self.paths.get(name) == paths.get(name));
            self.paths = paths;
            self.pending = None;
            self.last.retain(|name| self.watch.contains(name));
            self.running.retain(|n| self.watch.contains(n));
            self.next = None;
        }
        if self.watch.is_empty() {
            self.failed = false;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(600));
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Some(found)) => {
                    self.failed = false;
                    self.observe(found);
                }
                Err(mpsc::TryRecvError::Empty) => return,
                _ => self.failed = true,
            }
            self.pending = None;
        }
        if self.next.is_some_and(|t| t > Instant::now()) {
            return;
        }
        self.next = Some(Instant::now() + Duration::from_millis(950));
        let mut watch: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for key in &self.watch {
            watch
                .entry(games[key].filename(key).to_lowercase())
                .or_default()
                .push(key.clone());
        }
        let paths = self.paths.clone();
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let mut found = BTreeSet::new();
            let ok = list(|name, _pid, path| {
                let Some(keys) = watch.get(&name.to_lowercase()) else {
                    return;
                };
                #[cfg(windows)]
                let handle_path = keys
                    .iter()
                    .any(|n| paths.contains_key(n))
                    .then(|| process_path(_pid))
                    .flatten();
                #[cfg(windows)]
                let path = path.or(handle_path.as_deref());
                for n in keys {
                    if paths
                        .get(n)
                        .is_none_or(|expected| path.is_some_and(|p| same_path(expected, p)))
                    {
                        found.insert(n.clone());
                    }
                }
            });
            let _ = tx.send(ok.map(|_| found));
            repaint.request_repaint();
        });
    }
}

/// Only the user-initiated picker requests a list of application names.
/// Never include window titles, arguments, or directories in this list.
pub(crate) fn running_programs() -> Result<Vec<String>> {
    let mut names = BTreeSet::new();
    list(|n, _, _| {
        if let Some(name) = basename(n)
            && !name.eq_ignore_ascii_case("UnSynapsed.exe")
            && !name.eq_ignore_ascii_case("UnSynapsed")
        {
            if cfg!(windows) && !name.to_ascii_lowercase().ends_with(".exe") {
                return;
            }
            names.insert(name);
        }
    })
    .context("Could not list running programs")?;
    let mut names = names.into_iter().collect::<Vec<_>>();
    names.sort_by_cached_key(|s| s.to_lowercase());
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_files_with_the_same_name_do_not_overlap() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base = dir.path();
        let name = "arena.exe";
        let game = |part: &str| Game {
            program: Some(base.join(part).join(name)),
            ..Default::default()
        };
        let a = game("games");
        let b = game("tools");
        let mut games = Games::from([(name.into(), a.clone())]);
        let key = b.unique_key(name, &games)?;
        assert!(key != name && b.valid(&key));
        assert_eq!(b.filename(&key), name);
        games.insert(key, b.clone());
        assert!(b.unique_key(name, &games).is_err());
        assert!(Game::default().unique_key(name, &games).is_err());
        assert!(a.unique_key(name, &games).is_err());
        assert!(!same_path(
            a.program.as_ref().unwrap(),
            b.program.as_ref().unwrap()
        ));
        Ok(())
    }
    #[test]
    fn dropped_documents_cannot_be_treated_as_games() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("demo.exe");
        std::fs::write(&file, "A document")?;
        assert!(Game::default().target(file.to_str().unwrap()).is_err());
        Ok(())
    }
    #[test]
    fn launch_order_survives_alt_tab_and_ends_only_after_confirmed_exit() {
        let a = "one".to_string();
        let b = "two".to_string();
        let mut m = Monitor {
            watch: BTreeSet::from([a.clone(), b.clone()]),
            ..Default::default()
        };
        m.observe(BTreeSet::from([b.clone()]));
        m.observe(m.watch.clone());
        assert_eq!(m.running, [b.clone(), a]);
        m.observe(BTreeSet::from([b.clone()]));
        assert_eq!(m.running.len(), 2);
        m.observe(BTreeSet::from([b.clone()]));
        assert_eq!(m.running, [b]);
        assert_eq!(basename(r"C:\A Dir\one.exe").as_deref(), Some("one.exe"));
        assert_eq!(basename("/opt/games/my game").as_deref(), Some("my game"));
        assert_eq!(basename("*"), None);
    }
}
