//! A dedicated Wayland queue with interruptible reads. A compositor that
//! stops replying must never strand the tray worker or an input session.
use anyhow::{Context as _, Result};
use std::{io, os::fd::AsFd as _};
use tokio::{io::Interest, net::UnixStream};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, protocol::wl_registry};

pub(crate) struct Queue<D> {
    pub state: D,
    pub bus: Connection,
    pub queue: EventQueue<D>,
    fd: UnixStream,
}

impl<D: Dispatch<wl_registry::WlRegistry, ()> + 'static> Queue<D> {
    pub fn open(socket: UnixStream, state: D) -> Result<Self> {
        let bus = Connection::from_socket(socket.as_fd().try_clone_to_owned()?.into())?;
        let queue = bus.new_event_queue();
        let fd = socket;
        bus.display().get_registry(&queue.handle(), ());
        Ok(Self {
            state,
            bus,
            queue,
            fd,
        })
    }

    pub fn handle(&self) -> QueueHandle<D> {
        self.queue.handle()
    }

    pub async fn dispatch(&mut self) -> Result<()> {
        self.queue.flush()?;
        if self.queue.dispatch_pending(&mut self.state)? != 0 {
            return Ok(());
        }
        loop {
            let Some(read) = self.queue.prepare_read() else {
                self.queue.dispatch_pending(&mut self.state)?;
                return Ok(());
            };
            self.fd.readable().await?;
            // libwayland reads through a duplicate of the stream. Let Tokio
            // clear readiness only when the shared socket is actually drained.
            let result = self.fd.try_io(Interest::READABLE, || {
                read.read().map_err(|e| match e {
                    wayland_client::backend::WaylandError::Io(e) => e,
                    other => io::Error::other(other),
                })
            });
            if let Err(e) = result {
                if e.kind() == io::ErrorKind::WouldBlock {
                    continue;
                }
                return Err(e).context("Reading compositor events");
            }
            self.queue.dispatch_pending(&mut self.state)?;
            return Ok(());
        }
    }
}
