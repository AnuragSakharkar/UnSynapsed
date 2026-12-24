//! PipeWire input stream worker for Wayland ScreenCast frames.
//! All `unsafe` in `screencast` lives in this module (FFI buffer dequeue/queue,
//! mapped pixel slice bounds check, and `SPA_META_VideoTransform` lookup).

use super::{
    Shared,
    frame::{FrameView, PixelFormat, Transform, area_rect},
    portal::StreamTarget,
};
use anyhow::{Context as _, Result, anyhow};
use pipewire as pw;
use pw::{
    properties::properties,
    spa::{
        self,
        param::{
            ParamType,
            format::{FormatProperties, MediaSubtype, MediaType},
            format_utils,
            video::{VideoFormat, VideoInfoRaw},
        },
        pod::{ChoiceValue, Object, Pod, Property, PropertyFlags, Value, serialize::PodSerializer},
        utils::{Choice, ChoiceEnum, ChoiceFlags, Direction, Fraction, Id, Rectangle, SpaTypes},
    },
    stream::{Stream, StreamBox, StreamFlags, StreamState},
};
use std::{
    cell::{Cell, RefCell},
    io::Cursor,
    os::fd::OwnedFd,
    rc::Rc,
    sync::{Arc, Once, atomic::Ordering},
    thread::JoinHandle,
};

static PW_INIT: Once = Once::new();

#[derive(Clone, Copy)]
struct VideoSpec {
    width: u32,
    height: u32,
    format: PixelFormat,
}

#[derive(Default)]
struct StreamData {
    video: Option<VideoSpec>,
    had_stream: bool,
}

/// Outcome of the PipeWire stream worker when its loop exits.
pub(super) struct StreamExit {
    pub(super) had_stream: bool,
    pub(super) error: Option<String>,
}

/// Handle returned to the portal coordinator to stop and join the PipeWire thread.
pub(super) struct RunningStream {
    stop: pw::channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl RunningStream {
    pub(super) fn stop(mut self) {
        let _ = self.stop.send(());
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for RunningStream {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

struct RawBufferGuard<'a> {
    stream: &'a Stream,
    raw: *mut pw::sys::pw_buffer,
}

impl Drop for RawBufferGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: `self.raw` was returned non-null by `stream.dequeue_raw_buffer()`
        // and has not yet been re-queued; `self.stream` outlives this guard.
        unsafe {
            self.stream.queue_raw_buffer(self.raw);
        }
    }
}

fn serialize_object(obj: Object) -> Result<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::new());
    PodSerializer::serialize(&mut cursor, &Value::Object(obj))
        .map_err(|e| anyhow!("Could not build PipeWire parameter pod: {e:?}"))?;
    Ok(cursor.into_inner())
}

fn build_format_pod() -> Result<Vec<u8>> {
    let obj = Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: vec![
            Property {
                key: FormatProperties::MediaType.as_raw(),
                flags: PropertyFlags::empty(),
                value: Value::Id(Id(MediaType::Video.as_raw())),
            },
            Property {
                key: FormatProperties::MediaSubtype.as_raw(),
                flags: PropertyFlags::empty(),
                value: Value::Id(Id(MediaSubtype::Raw.as_raw())),
            },
            Property {
                key: FormatProperties::VideoFormat.as_raw(),
                flags: PropertyFlags::empty(),
                value: Value::Choice(ChoiceValue::Id(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Enum {
                        default: Id(VideoFormat::BGRx.as_raw()),
                        alternatives: vec![
                            Id(VideoFormat::BGRx.as_raw()),
                            Id(VideoFormat::BGRA.as_raw()),
                            Id(VideoFormat::RGBx.as_raw()),
                            Id(VideoFormat::RGBA.as_raw()),
                        ],
                    },
                ))),
            },
            Property {
                key: FormatProperties::VideoSize.as_raw(),
                flags: PropertyFlags::empty(),
                value: Value::Choice(ChoiceValue::Rectangle(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range {
                        default: Rectangle {
                            width: 1920,
                            height: 1080,
                        },
                        min: Rectangle {
                            width: 1,
                            height: 1,
                        },
                        max: Rectangle {
                            width: 16384,
                            height: 16384,
                        },
                    },
                ))),
            },
            Property {
                key: FormatProperties::VideoFramerate.as_raw(),
                flags: PropertyFlags::empty(),
                value: Value::Choice(ChoiceValue::Fraction(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range {
                        default: Fraction { num: 15, denom: 1 },
                        min: Fraction { num: 0, denom: 1 },
                        max: Fraction { num: 240, denom: 1 },
                    },
                ))),
            },
        ],
    };
    serialize_object(obj)
}

fn build_meta_pod(meta_type: u32, size: i32) -> Result<Vec<u8>> {
    let obj = Object {
        type_: SpaTypes::ObjectParamMeta.as_raw(),
        id: ParamType::Meta.as_raw(),
        properties: vec![
            Property {
                key: spa::sys::SPA_PARAM_META_type,
                flags: PropertyFlags::empty(),
                value: Value::Id(Id(meta_type)),
            },
            Property {
                key: spa::sys::SPA_PARAM_META_size,
                flags: PropertyFlags::empty(),
                value: Value::Int(size),
            },
        ],
    };
    serialize_object(obj)
}

fn process_buffer(stream: &Stream, spec: VideoSpec, shared: &Shared) {
    // SAFETY: `stream` is a live connected PipeWire stream inside its `process` callback.
    let raw = unsafe { stream.dequeue_raw_buffer() };
    if raw.is_null() {
        return;
    }
    let guard = RawBufferGuard { stream, raw };

    // Rate-limit consumption: skip touching pixel memory unless a refresh asked for a sample.
    if !shared.need_sample.swap(false, Ordering::AcqRel) {
        return;
    }

    // SAFETY: `guard.raw` is non-null and valid until `guard` drops and queues it back.
    let spa_buf = unsafe { (*guard.raw).buffer };
    if spa_buf.is_null() {
        return;
    }
    // SAFETY: `spa_buf` is non-null and owned by the dequeued buffer for this callback.
    let (n_datas, datas_ptr) = unsafe { ((*spa_buf).n_datas, (*spa_buf).datas) };
    if n_datas == 0 || datas_ptr.is_null() {
        return;
    }
    // SAFETY: `n_datas >= 1` and `datas_ptr` is non-null.
    let data = unsafe { &*datas_ptr };
    if data.data.is_null() || data.chunk.is_null() {
        return;
    }
    // SAFETY: `data.chunk` is non-null and valid for the dequeued buffer.
    let chunk = unsafe { &*data.chunk };
    let Ok(stride) = u32::try_from(chunk.stride) else {
        return;
    };
    if stride == 0 || chunk.size == 0 {
        return;
    }
    let Ok(offset) = usize::try_from(chunk.offset) else {
        return;
    };
    let Ok(size) = usize::try_from(chunk.size) else {
        return;
    };
    let Ok(maxsize) = usize::try_from(data.maxsize) else {
        return;
    };
    if offset.checked_add(size).is_none_or(|end| end > maxsize) {
        return;
    }

    // SAFETY: `data.data` points to a mapped buffer of at least `data.maxsize` bytes
    // (`StreamFlags::MAP_BUFFERS`), and `offset + size <= maxsize`.
    let slice = unsafe { std::slice::from_raw_parts(data.data.cast::<u8>().add(offset), size) };

    // SAFETY: `spa_buf` is non-null and valid for this callback; `spa_buffer_find_meta_data`
    // returns null or a pointer valid for `size_of::<spa_meta_videotransform>()` bytes.
    let transform = unsafe {
        let meta = spa::sys::spa_buffer_find_meta_data(
            spa_buf,
            spa::sys::SPA_META_VideoTransform,
            std::mem::size_of::<spa::sys::spa_meta_videotransform>(),
        ) as *const spa::sys::spa_meta_videotransform;
        if meta.is_null() {
            Transform::Normal
        } else {
            Transform::from_spa(meta.read_unaligned().transform)
        }
    };

    let Ok(view) = FrameView::new(
        slice,
        spec.width,
        spec.height,
        stride,
        spec.format,
        transform,
    ) else {
        return;
    };
    let [lw, lh] = view.logical_size();
    let mut state = shared.state.lock().unwrap();
    let areas: Vec<_> = state.areas.iter().copied().collect();
    for area in areas {
        if let Ok(rect) = area_rect(area, lw, lh)
            && let Ok(rgb) = view.mean_rect(rect)
        {
            state.colors.insert(area, rgb);
        }
    }
}

fn run_loop(
    pw_fd: OwnedFd,
    target: StreamTarget,
    shared: Arc<Shared>,
    stop_rx: pw::channel::Receiver<()>,
) -> StreamExit {
    PW_INIT.call_once(pw::init);

    let mainloop = match pw::main_loop::MainLoopRc::new(None) {
        Ok(m) => m,
        Err(e) => {
            return StreamExit {
                had_stream: false,
                error: Some(format!("PipeWire main loop failed: {e}")),
            };
        }
    };
    let _stop = stop_rx.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |()| mainloop.quit()
    });
    let context = match pw::context::ContextBox::new(mainloop.loop_(), None) {
        Ok(c) => c,
        Err(e) => {
            return StreamExit {
                had_stream: false,
                error: Some(format!("PipeWire context failed: {e}")),
            };
        }
    };
    let core = match context.connect_fd(pw_fd, None) {
        Ok(c) => c,
        Err(e) => {
            return StreamExit {
                had_stream: false,
                error: Some(format!("PipeWire connection failed: {e}")),
            };
        }
    };

    let exit_error: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let had_stream = Rc::new(Cell::new(false));

    let _core_listener = core
        .add_listener_local()
        .error({
            let mainloop = mainloop.clone();
            let exit_error = exit_error.clone();
            move |id, _seq, _res, message| {
                if id == pw::core::PW_ID_CORE {
                    *exit_error.borrow_mut() = Some(message.to_string());
                    mainloop.quit();
                }
            }
        })
        .register();

    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Video",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Screen",
    };
    let target_id = match target {
        StreamTarget::Serial(serial) => {
            props.insert("target.object", serial.to_string());
            None
        }
        StreamTarget::NodeId(id) => Some(id),
    };

    let stream = match StreamBox::new(&core, "UnSynapsed Ambient", props) {
        Ok(s) => s,
        Err(e) => {
            return StreamExit {
                had_stream: false,
                error: Some(format!("PipeWire stream failed: {e}")),
            };
        }
    };

    let format_bytes = match build_format_pod() {
        Ok(b) => b,
        Err(e) => {
            return StreamExit {
                had_stream: false,
                error: Some(format!("{e:#}")),
            };
        }
    };
    let Some(format_pod) = Pod::from_bytes(&format_bytes) else {
        return StreamExit {
            had_stream: false,
            error: Some("Could not build PipeWire video format".into()),
        };
    };

    let _stream_listener = match stream
        .add_local_listener_with_user_data(StreamData::default())
        .state_changed({
            let mainloop = mainloop.clone();
            let exit_error = exit_error.clone();
            let had_stream = had_stream.clone();
            move |_, user_data, _old, new| match new {
                StreamState::Streaming => {
                    user_data.had_stream = true;
                    had_stream.set(true);
                }
                StreamState::Error(msg) => {
                    *exit_error.borrow_mut() = Some(msg.to_string());
                    mainloop.quit();
                }
                StreamState::Unconnected if user_data.had_stream => {
                    mainloop.quit();
                }
                _ => {}
            }
        })
        .param_changed(|stream, user_data, id, param| {
            let Some(param) = param else {
                return;
            };
            if id != ParamType::Format.as_raw() {
                return;
            }
            let Ok((media_type, media_subtype)) = format_utils::parse_format(param) else {
                return;
            };
            if media_type != MediaType::Video || media_subtype != MediaSubtype::Raw {
                return;
            }
            let mut info = VideoInfoRaw::new();
            if info.parse(param).is_err() {
                return;
            }
            let format = match info.format() {
                VideoFormat::BGRx | VideoFormat::BGRA => PixelFormat::Bgrx,
                VideoFormat::RGBx | VideoFormat::RGBA => PixelFormat::Rgbx,
                _ => return,
            };
            let size = info.size();
            user_data.video = Some(VideoSpec {
                width: size.width,
                height: size.height,
                format,
            });
            // Advertise SPA_META_VideoTransform and SPA_META_VideoDamage so compositors attach them.
            let transform_bytes = build_meta_pod(
                spa::sys::SPA_META_VideoTransform,
                std::mem::size_of::<spa::sys::spa_meta_videotransform>() as i32,
            );
            let damage_bytes = build_meta_pod(
                spa::sys::SPA_META_VideoDamage,
                (16 * std::mem::size_of::<spa::sys::spa_meta_region>()) as i32,
            );
            if let (Ok(t_bytes), Ok(d_bytes)) = (&transform_bytes, &damage_bytes)
                && let (Some(t_pod), Some(d_pod)) =
                    (Pod::from_bytes(t_bytes), Pod::from_bytes(d_bytes))
            {
                let mut meta_params = [t_pod, d_pod];
                let _ = stream.update_params(&mut meta_params);
            }
        })
        .process({
            let shared = shared.clone();
            move |stream, user_data| {
                let Some(spec) = user_data.video else {
                    // Drain unneeded buffers before format negotiation completes.
                    // SAFETY: `stream` is live inside its `process` callback.
                    let raw = unsafe { stream.dequeue_raw_buffer() };
                    if !raw.is_null() {
                        // SAFETY: `raw` was just dequeued from `stream`.
                        unsafe {
                            stream.queue_raw_buffer(raw);
                        }
                    }
                    return;
                };
                process_buffer(stream, spec, &shared);
            }
        })
        .register()
    {
        Ok(l) => l,
        Err(e) => {
            return StreamExit {
                had_stream: false,
                error: Some(format!("PipeWire stream listener failed: {e}")),
            };
        }
    };

    let mut connect_params = [format_pod];
    if let Err(e) = stream.connect(
        Direction::Input,
        target_id,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
        &mut connect_params,
    ) {
        return StreamExit {
            had_stream: false,
            error: Some(format!("PipeWire stream connect failed: {e}")),
        };
    }

    mainloop.run();
    StreamExit {
        had_stream: had_stream.get(),
        error: exit_error.borrow_mut().take(),
    }
}

pub(super) fn start_stream(
    pw_fd: OwnedFd,
    target: StreamTarget,
    shared: Arc<Shared>,
) -> Result<(RunningStream, tokio::sync::oneshot::Receiver<StreamExit>)> {
    let (stop_tx, stop_rx) = pw::channel::channel();
    let (exit_tx, exit_rx) = tokio::sync::oneshot::channel();
    let thread = std::thread::Builder::new()
        .name("screencast-pw".into())
        .spawn(move || {
            let outcome = run_loop(pw_fd, target, shared, stop_rx);
            let _ = exit_tx.send(outcome);
        })
        .context("Could not start PipeWire capture thread")?;
    Ok((
        RunningStream {
            stop: stop_tx,
            thread: Some(thread),
        },
        exit_rx,
    ))
}
