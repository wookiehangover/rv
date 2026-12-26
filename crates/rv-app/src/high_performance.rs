//! Both transports feed the same GPUI SessionView. Apple video has a single
//! replaceable frame slot; a slow paint must never queue old desktop frames.
use rv_apple::{
    HardwareDecode, RgbaFrame,
    backend::{self, Command, Event},
};
use rv_core::{ConnectRequest, ViewerMode};
use rv_session::{SessionEvent, SessionHandle};
use std::sync::{Arc, atomic::Ordering};

pub enum Transport {
    Vnc(SessionHandle),
    Apple {
        worker: Box<backend::Backend>,
        nvdec: Option<bool>,
        latency: Option<std::time::Duration>,
    },
}

impl Transport {
    pub fn apple(
        req: &ConnectRequest,
        mode: ViewerMode,
        notify: async_channel::Sender<()>,
    ) -> Self {
        let worker = backend::start(Arc::new(move || {
            let _ = notify.try_send(());
        }));
        let options = backend::ConnectOptions {
            host: req.host.clone(),
            port: req.port,
            username: req.username.clone().unwrap_or_default(),
            password: req.password.clone().unwrap_or_default(),
            width: 1920,
            height: 1080,
            fps: 60,
            hardware_decode: if mode == ViewerMode::AppleSoftware {
                HardwareDecode::Off
            } else {
                HardwareDecode::Nvdec
            },
            audio: false,
        };
        let _ = worker.commands.send(Command::Connect(options));
        Self::Apple {
            worker: Box::new(worker),
            nvdec: None,
            latency: None,
        }
    }
    pub fn drain(&mut self) -> Vec<SessionEvent> {
        let (worker, nvdec, latency) = match self {
            Self::Vnc(v) => return v.drain(),
            Self::Apple {
                worker,
                nvdec,
                latency,
            } => (worker, nvdec, latency),
        };
        let mut events = Vec::new();
        for event in worker.events.try_iter() {
            match event {
                Event::Status(s) => events.push(SessionEvent::Status(s)),
                Event::NetworkRtt(rtt) => *latency = rtt,
                Event::Decoder(gpu) => *nvdec = Some(gpu),
                Event::RemoteClipboard(text) => events.push(SessionEvent::Clipboard(text)),
                Event::Connected { width, height } => events.push(SessionEvent::Connected {
                    width: width as u16,
                    height: height as u16,
                }),
                Event::Disconnected(msg) => {
                    if msg != "Disconnected" {
                        events.push(SessionEvent::Error(msg));
                    }
                    events.push(SessionEvent::Disconnected);
                }
            }
        }
        events
    }
    pub fn take_frame(&self) -> Option<RgbaFrame> {
        let Self::Apple { worker, .. } = self else {
            return None;
        };
        let mut frame = worker.latest.lock().ok()?.take()?;
        // FFmpeg supplies RGBA. GPUI's Windows image atlas expects BGRA.
        for p in frame.pixels.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        worker.presented.fetch_add(1, Ordering::Relaxed);
        Some(frame)
    }
    pub fn decoder(&self) -> Option<&'static str> {
        match self {
            Self::Vnc(_) => None,
            Self::Apple { nvdec, .. } => Some(match nvdec {
                Some(true) => "HEVC · NVDEC",
                Some(false) => "HEVC · CPU",
                None => "Apple · HEVC",
            }),
        }
    }
    pub fn pointer(&self, x: u16, y: u16, buttons: u8) {
        match self {
            Self::Vnc(v) => v.pointer(x, y, buttons),
            Self::Apple { worker, .. } => {
                let _ = worker.commands.send(Command::Pointer { x, y, buttons });
            }
        }
    }
    pub fn key(&self, keysym: u32, down: bool) {
        match self {
            Self::Vnc(v) => v.key(keysym, down),
            Self::Apple { worker, .. } => {
                let _ = worker.commands.send(Command::Key { keysym, down });
            }
        }
    }
    pub fn copy_text(&self, text: String) {
        match self {
            Self::Vnc(v) => v.copy_text(text),
            Self::Apple { worker, .. } => {
                let _ = worker.commands.send(Command::Clipboard(text));
            }
        }
    }
    pub fn close(&self) {
        match self {
            Self::Vnc(v) => v.close(),
            Self::Apple { worker, .. } => {
                let _ = worker.commands.send(Command::Disconnect);
            }
        }
    }
}
