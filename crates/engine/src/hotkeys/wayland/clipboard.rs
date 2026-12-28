//! Offer only an approved text block. No SelectionRead, clipboard history,
//! or text sent as key sequences (in particular no synthesized Return).
//! https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Clipboard.html
use super::*;
use std::{io::Write, os::fd::OwnedFd};

const CLIP: &str = "org.freedesktop.portal.Clipboard";
const FORMATS: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
pub(super) const DENIED: &str = "Approve clipboard access for text shortcuts.";

#[derive(Clone)]
pub(super) struct Offer {
    current: Arc<Mutex<Option<Arc<str>>>>,
    transfers: Arc<tokio::sync::Semaphore>,
}

impl Default for Offer {
    fn default() -> Self {
        Self {
            current: Arc::default(),
            transfers: Arc::new(tokio::sync::Semaphore::new(8)),
        }
    }
}

impl Offer {
    pub(super) async fn request(portal: &Portal, remote: &Path) -> bool {
        portal
            .bus
            .call_method(
                Some(portal.owner.as_str()),
                ROOT,
                Some(CLIP),
                "RequestClipboard",
                &(remote, Options::new()),
            )
            .await
            .is_ok()
    }

    fn content(&self, format: &str) -> Option<Arc<str>> {
        if !FORMATS.contains(&format) {
            return None;
        }
        self.current.lock().ok()?.clone()
    }

    pub(super) fn signal(&self, message: &Message, access: &Access) -> Result<()> {
        let hdr = message.header();
        if hdr.interface().is_none_or(|s| s != CLIP)
            || hdr.path().is_none_or(|p| p != ROOT)
            || !access.active()
        {
            return Ok(());
        }
        let Some("SelectionTransfer") = hdr.member().map(|m| m.as_str()) else {
            return Ok(());
        };
        let (path, format, serial): (Path, String, u32) = message.body().deserialize()?;
        if path != access.remote {
            return Ok(());
        }
        let Ok(permit) = self.transfers.clone().try_acquire_owned() else {
            // A stuck clipboard consumer cannot grow our worker queue.
            return Ok(());
        };
        let content = self.content(&format);
        let access = access.clone();
        // Keep draining key releases and session revocations even if the
        // destination is slow. A normal UTF-8 text block fits in one pipe.
        tokio::spawn(async move {
            let _permit = permit;
            let sent = if let Some(body) = content {
                transfer(&access, serial, body).await.is_ok()
            } else {
                false
            };
            let _ = access
                .bus
                .call_method(
                    Some(access.owner.as_str()),
                    ROOT,
                    Some(CLIP),
                    "SelectionWriteDone",
                    &(&access.remote, serial, sent),
                )
                .await;
        });
        Ok(())
    }
}

async fn transfer(access: &Access, serial: u32, text: Arc<str>) -> Result<()> {
    let reply = access
        .bus
        .call_method(
            Some(access.owner.as_str()),
            ROOT,
            Some(CLIP),
            "SelectionWrite",
            &(&access.remote, serial),
        )
        .await?;
    let raw: zbus::zvariant::OwnedFd = reply.body().deserialize()?;
    ensure!(access.active(), DENIED);
    write_text(OwnedFd::from(raw), &text)
}

pub(super) fn write_text(fd: OwnedFd, body: &str) -> Result<()> {
    use std::os::fd::AsRawFd;
    let mut pipe = std::fs::File::from(fd);
    // Never follow an arbitrary regular file or block the event loop when
    // a clipboard consumer stops reading.
    use std::os::unix::fs::FileTypeExt;
    ensure!(pipe.metadata()?.file_type().is_fifo());
    let raw = pipe.as_raw_fd();
    // SAFETY: raw borrows the live file. Neither command consumes the fd.
    let flags = unsafe { libc::fcntl(raw, libc::F_GETFL) };
    ensure!(
        flags >= 0 && unsafe { libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK) } >= 0
    );
    pipe.write_all(body.as_bytes())?;
    Ok(())
}

impl Access {
    pub(crate) fn check_text(&self) -> Result<()> {
        ensure!(
            self.has_window(),
            "This action needs a window-aware desktop."
        );
        ensure!(self.clipboard.is_some(), DENIED);
        Ok(())
    }

    pub(crate) fn offer(&self, text: &str) -> Result<()> {
        self.check_text()?;
        let offer = self.clipboard.as_ref().context(DENIED)?;
        let options = Options::from([("mime_types", Value::from(FORMATS.to_vec()))]);
        let bus = zbus::blocking::Connection::from(self.bus.clone());
        {
            let mut current = offer.current.lock().unwrap();
            *current = Some(Arc::from(text));
        }
        if let Err(error) = bus.call_method(
            Some(self.owner.as_str()),
            ROOT,
            Some(CLIP),
            "SetSelection",
            &(&self.remote, options),
        ) {
            offer.current.lock().unwrap().take();
            return Err(error).context("Could not set the clipboard");
        }
        self.check_text()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_bytes_for_unknown_clipboard_types_or_before_the_first_offer() {
        let offer = Offer::default();
        assert!(offer.content("text/plain").is_none());
        let sample = "a\nб 🐱";
        *offer.current.lock().unwrap() = Some(sample.into());
        assert_eq!(
            offer.content("text/plain;charset=utf-8").as_deref(),
            Some(sample)
        );
        assert!(offer.content("text/html").is_none());
        assert!(offer.content("application/octet-stream").is_none());
    }
}
