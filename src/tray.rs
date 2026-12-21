#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    pub device: String,
    pub pid: u16,
    pub title: String,
    pub key: Option<crate::model::Slot>,
    pub checked: bool,
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{ACTIVATE, Tray};
#[cfg(unix)]
mod desktop;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
pub(crate) use desktop::{Tray, WindowMode};
#[cfg(target_os = "linux")]
mod linux;
