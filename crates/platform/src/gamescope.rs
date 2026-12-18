//! Capture from gamescope's PipeWire stream.
//!
//! Under gamescope the game's frames never reach X: `XGetImage` on the `steam_app_*` window
//! (on gamescope's nested Xwayland) returns black, and gamescope's own window on the host
//! is a Wayland surface. But gamescope publishes its composited output as a PipeWire
//! `Video/Source` node named `gamescope`, at its `-W`×`-H` size: exactly the game's client
//! area, with no window frame. Reading it needs no portal dialog. It also can't contain an
//! overlay drawn on the host desktop, so the overlay never feeds back into the vision code.
//!
//! The node is looked up by name and connected to by its serial, with reconnecting off, so
//! the stream can't fall back to some other video source (a webcam) when gamescope is gone.

use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use image::RgbaImage;
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};
use pw::spa::pod::Pod;

use crate::{CaptureState, Frame};

/// `node.name` of gamescope's output stream.
pub const NODE_NAME: &str = "gamescope";

/// How long `start` waits for PipeWire to list its nodes.
const START_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug)]
struct Shared {
    latest: Option<Arc<Frame>>,
    state: CaptureState,
}

/// A running capture. Frames are copied on PipeWire's thread, at most `max_fps` per second;
/// `latest` hands out the newest one.
pub struct GamescopeCapture {
    shared: Arc<Mutex<Shared>>,
    quit: pw::channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl GamescopeCapture {
    /// Connects to gamescope's stream. Fails when no gamescope node exists (the game isn't
    /// running under gamescope) or PipeWire can't be reached.
    pub fn start(max_fps: f32) -> Result<Self, String> {
        let min_interval = Duration::from_secs_f32(1.0 / max_fps.max(0.1));
        let shared = Arc::new(Mutex::new(Shared {
            latest: None,
            state: CaptureState::Connecting,
        }));
        let (ready_tx, ready_rx) = mpsc::channel();
        let (quit_tx, quit_rx) = pw::channel::channel();
        let thread_shared = shared.clone();
        let thread = std::thread::Builder::new()
            .name("pipewire-capture".into())
            .spawn(move || {
                if let Err(e) = run(thread_shared.clone(), min_interval, &ready_tx, quit_rx) {
                    // Before `ready` this reaches `start`; after it, the reader sees `Lost`.
                    let _ = ready_tx.send(Err(e.clone()));
                    thread_shared.lock().unwrap().state = CaptureState::Lost(e);
                }
            })
            .map_err(|e| format!("can't start the capture thread: {e}"))?;
        let mut capture = Self {
            shared,
            quit: quit_tx,
            thread: Some(thread),
        };
        match ready_rx.recv_timeout(START_TIMEOUT) {
            Ok(Ok(())) => Ok(capture),
            Ok(Err(e)) => {
                capture.stop();
                Err(e)
            }
            Err(_) => {
                capture.stop();
                Err("PipeWire didn't answer in time".into())
            }
        }
    }

    /// Where the frames come from, for the log.
    pub fn describe(&self) -> String {
        "gamescope's PipeWire stream".into()
    }

    /// The newest frame, if any arrived yet.
    pub fn latest(&self) -> Option<Arc<Frame>> {
        self.shared.lock().unwrap().latest.clone()
    }

    pub fn state(&self) -> CaptureState {
        self.shared.lock().unwrap().state.clone()
    }

    fn stop(&mut self) {
        let _ = self.quit.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for GamescopeCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// gamescope's node: (global id, object.serial).
fn find_node(
    mainloop: &pw::main_loop::MainLoopRc,
    core: &pw::core::CoreRc,
) -> Result<Option<(u32, String)>, String> {
    use std::cell::RefCell;
    use std::rc::Rc;

    let registry = core.get_registry_rc().map_err(|e| e.to_string())?;
    let found: Rc<RefCell<Option<(u32, String)>>> = Rc::default();
    let done = Rc::new(std::cell::Cell::new(false));
    let pending = core.sync(0).map_err(|e| e.to_string())?;
    let _core_listener = core
        .add_listener_local()
        .done({
            let done = done.clone();
            let mainloop = mainloop.clone();
            move |id, seq| {
                if id == pw::core::PW_ID_CORE && seq == pending {
                    done.set(true);
                    mainloop.quit();
                }
            }
        })
        .register();
    let _reg_listener = registry
        .add_listener_local()
        .global({
            let found = found.clone();
            move |g| {
                if g.type_ != pw::types::ObjectType::Node {
                    return;
                }
                let Some(props) = g.props else { return };
                let is_gamescope = props.get(*pw::keys::NODE_NAME) == Some(NODE_NAME)
                    && props.get(*pw::keys::MEDIA_CLASS) == Some("Video/Source");
                if is_gamescope && found.borrow().is_none() {
                    let serial = props
                        .get("object.serial")
                        .map_or_else(|| g.id.to_string(), str::to_string);
                    *found.borrow_mut() = Some((g.id, serial));
                }
            }
        })
        .register();
    let started = Instant::now();
    while !done.get() {
        if started.elapsed() > START_TIMEOUT {
            return Err("PipeWire didn't list its nodes in time".into());
        }
        mainloop.run();
    }
    Ok(found.take())
}

/// The format we ask for: packed 8-bit RGB in any channel order, any size. No modifier
/// property, so gamescope sends shared-memory buffers we can map, not DMA-BUFs.
fn format_param() -> Vec<u8> {
    let obj = spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        spa::pod::property!(
            spa::param::format::FormatProperties::MediaType,
            Id,
            spa::param::format::MediaType::Video
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::MediaSubtype,
            Id,
            spa::param::format::MediaSubtype::Raw
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            spa::utils::Rectangle {
                width: 1280,
                height: 720
            },
            spa::utils::Rectangle {
                width: 1,
                height: 1
            },
            spa::utils::Rectangle {
                width: 8192,
                height: 8192
            }
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction {
                num: 1000,
                denom: 1
            }
        ),
    );
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(obj),
    )
    .expect("a fixed format pod serializes")
    .0
    .into_inner()
}

struct StreamData {
    format: Option<VideoInfoRaw>,
    shared: Arc<Mutex<Shared>>,
    min_interval: Duration,
    last_copy: Option<Instant>,
    seq: u64,
}

impl StreamData {
    fn lose(&self, why: String) {
        self.shared.lock().unwrap().state = CaptureState::Lost(why);
    }
}

/// Copies a mapped buffer into an RGBA image. `None` if the format or buffer is unusable.
fn to_rgba(fmt: &VideoInfoRaw, bytes: &[u8], offset: usize, stride: usize) -> Option<RgbaImage> {
    let (w, h) = (fmt.size().width, fmt.size().height);
    // Byte index of R, G and B in each 4-byte pixel.
    let (r, g, b) = match fmt.format() {
        VideoFormat::BGRx | VideoFormat::BGRA => (2, 1, 0),
        VideoFormat::RGBx | VideoFormat::RGBA => (0, 1, 2),
        _ => return None,
    };
    let stride = if stride == 0 { w as usize * 4 } else { stride };
    let needed = offset + stride * (h as usize - 1) + w as usize * 4;
    if w == 0 || h == 0 || bytes.len() < needed {
        return None;
    }
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h as usize {
        let row = &bytes[offset + y * stride..][..w as usize * 4];
        for px in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[px[r], px[g], px[b], 255]);
        }
    }
    RgbaImage::from_raw(w, h, out)
}

fn run(
    shared: Arc<Mutex<Shared>>,
    min_interval: Duration,
    ready: &mpsc::Sender<Result<(), String>>,
    quit: pw::channel::Receiver<()>,
) -> Result<(), String> {
    pw::init();
    let err = |e: pw::Error| format!("PipeWire: {e}");
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(err)?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(err)?;
    let core = context.connect_rc(None).map_err(err)?;

    let Some((node_id, serial)) = find_node(&mainloop, &core)? else {
        return Err(format!(
            "no `{NODE_NAME}` PipeWire stream: start the game under gamescope \
             (Steam launch options: gamescope -W 1280 -H 720 -- %command%)"
        ));
    };

    let stream = pw::stream::StreamBox::new(
        &core,
        "uma-over-glued",
        properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
            "target.object" => serial.as_str(),
            *pw::keys::NODE_DONT_RECONNECT => "true",
        },
    )
    .map_err(err)?;

    let data = StreamData {
        format: None,
        shared: shared.clone(),
        min_interval,
        last_copy: None,
        seq: 0,
    };
    let _listener = stream
        .add_local_listener_with_user_data(data)
        .state_changed({
            let mainloop = mainloop.clone();
            move |_, data, _old, new| match new {
                pw::stream::StreamState::Error(e) => {
                    data.lose(format!("stream error: {e}"));
                    mainloop.quit();
                }
                pw::stream::StreamState::Unconnected => {
                    data.lose("the gamescope stream closed".into());
                    mainloop.quit();
                }
                _ => {}
            }
        })
        .param_changed(|_, data, id, param| {
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let mut info = VideoInfoRaw::default();
            if info.parse(param).is_ok() {
                data.format = Some(info);
            }
        })
        .process(|stream, data| {
            // Always take the buffer, so the stream keeps flowing; copy only every
            // `min_interval`.
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let now = Instant::now();
            if data
                .last_copy
                .is_some_and(|t| now.duration_since(t) < data.min_interval)
            {
                return;
            }
            let Some(fmt) = data.format else { return };
            let datas = buffer.datas_mut();
            let Some(d) = datas.first_mut() else { return };
            let chunk = d.chunk();
            let (offset, stride) = (chunk.offset() as usize, chunk.stride().max(0) as usize);
            let Some(bytes) = d.data() else {
                data.lose("got a buffer that can't be mapped (DMA-BUF?)".into());
                return;
            };
            let Some(image) = to_rgba(&fmt, bytes, offset, stride) else {
                data.lose(format!(
                    "unusable frame: {:?} {}x{}",
                    fmt.format(),
                    fmt.size().width,
                    fmt.size().height
                ));
                return;
            };
            data.last_copy = Some(now);
            data.seq += 1;
            let frame = Arc::new(Frame {
                seq: data.seq,
                at: now,
                image,
            });
            let mut s = data.shared.lock().unwrap();
            s.state = CaptureState::Streaming {
                width: fmt.size().width,
                height: fmt.size().height,
            };
            s.latest = Some(frame);
        })
        .register()
        .map_err(err)?;

    // gamescope going away removes its node; the stream doesn't always say so itself.
    let registry = core.get_registry_rc().map_err(err)?;
    let _reg_listener = registry
        .add_listener_local()
        .global_remove({
            let shared = shared.clone();
            let mainloop = mainloop.clone();
            move |id| {
                if id == node_id {
                    shared.lock().unwrap().state =
                        CaptureState::Lost("gamescope's stream went away".into());
                    mainloop.quit();
                }
            }
        })
        .register();

    let values = format_param();
    let mut params = [Pod::from_bytes(&values).expect("pod we just serialized")];
    stream
        .connect(
            spa::utils::Direction::Input,
            None,
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(err)?;

    let _quit = quit.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |()| mainloop.quit()
    });
    let _ = ready.send(Ok(()));
    mainloop.run();
    let _ = stream.disconnect();
    Ok(())
}
