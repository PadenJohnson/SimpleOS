//! Recording Studio: record the screen, the camera and your voice into a video, kept on this
//! computer (Videos > Recordings), never sent anywhere. Made the way OBS Studio is laid out,
//! simplified: scenes on the right (a scene is what the recording shows: the whole screen, a
//! window, the camera in a corner, a title, a colour), what's in the chosen scene under them,
//! a preview to move and size those things in, the sound (microphone and computer) with
//! level meters along the bottom, and the big record button.
//!
//! Recording goes on with the window minimized or behind others (Ctrl+Alt+R or Windows+Alt+R
//! starts and stops it from anywhere; Ctrl+Alt+P pauses). The pictures are made and coded
//! on another core (`studiorec.rs`); the sound is mixed here, a few times a second: the
//! microphone (`hda::record_take`) and what the computer plays (`hda::tap_take`), each placed
//! at the moment it was heard.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::Ordering::SeqCst;

use crate::desktop::App;
use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::hda::{InputInfo, RATE};
use crate::image::Image;
use crate::interrupts::HZ;
use crate::library::Storage;
use crate::math::diff::TileMap;
use crate::studiorec::{Capture, Engine, Layer, Patch, Worker};
use crate::textfield::{TextEvent, TextField};
use crate::usb::Usb;
use crate::video::{flac, mp4};

const BG: u32 = rgb(28, 30, 36);
const PANEL: u32 = rgb(38, 41, 48);
const PANEL2: u32 = rgb(52, 56, 65);
const LINE: u32 = rgb(62, 66, 76);
const TEXT: u32 = rgb(234, 236, 242);
const DIM: u32 = rgb(150, 156, 168);
const RED: u32 = rgb(224, 58, 58);
const GREEN: u32 = rgb(70, 200, 110);
const YELLOW: u32 = rgb(240, 196, 60);

/// The recording's size: as the screen, or one of these.
const SIZES: [(&str, usize, usize); 3] = [("Same as the screen", 0, 0), ("1280 x 720", 1280, 720), ("1920 x 1080", 1920, 1080)];
/// Quality: the coder's quantizer.
const QUALITY: [(&str, i32); 3] = [("Smaller file", 31), ("Balanced", 27), ("Best", 23)];
const RATES: [u32; 3] = [30, 24, 15];
/// Colours for titles' backgrounds and colour sources.
const COLOURS: [(&str, u32); 6] = [("Dark", rgb(24, 26, 32)), ("White", rgb(248, 248, 250)), ("Blue", rgb(40, 110, 220)), ("Red", rgb(210, 50, 60)), ("Green", rgb(40, 160, 90)), ("Black", rgb(0, 0, 0))];
const TITLE_SIZES: [(&str, usize); 3] = [("Small", 22), ("Medium", 14), ("Large", 9)];
/// The longest file kept in memory before it's saved by itself (an MP4's sizes are 32-bit).
const MAX_BYTES: u64 = 2 << 30;
/// A file is written this much at a time (a tick each), so the desktop keeps going.
const PIECE: u64 = 4 << 20;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Screen,
    Window(App),
    Camera,
    Title,
    Colour,
}

#[derive(Clone)]
struct Source {
    kind: Kind,
    /// Where it goes in the picture, as parts of its width and height.
    at: (f32, f32, f32, f32),
    shown: bool,
    mirror: bool,
    round: bool,
    text: String,
    size: usize,
    colour: usize,
    /// A title made into a picture, for this text, size, colour and picture height.
    made: Option<(Arc<Image>, String, usize, usize, usize)>,
}

impl Source {
    fn new(kind: Kind, at: (f32, f32, f32, f32)) -> Source {
        Source { kind, at, shown: true, mirror: true, round: false, text: String::from("My recording"), size: 1, colour: 0, made: None }
    }

    fn name(&self) -> String {
        match self.kind {
            Kind::Screen => String::from("Whole screen"),
            Kind::Window(a) => format!("Window: {}", a.name()),
            Kind::Camera => String::from("Camera"),
            Kind::Title => format!("Title: {}", self.text),
            Kind::Colour => format!("Colour: {}", COLOURS[self.colour].0),
        }
    }
}

#[derive(Clone)]
struct Scene {
    name: String,
    /// Bottom first (the list shows the front one first).
    sources: Vec<Source>,
}

fn default_scenes() -> Vec<Scene> {
    let full = (0.0, 0.0, 1.0, 1.0);
    let corner = (0.70, 0.66, 0.27, 0.30);
    let mut brb = Source::new(Kind::Title, (0.30, 0.44, 0.4, 0.1));
    brb.text = String::from("Back in a moment");
    brb.size = 2;
    brb.colour = 2;
    vec![
        Scene { name: String::from("Screen"), sources: vec![Source::new(Kind::Screen, full)] },
        Scene { name: String::from("Screen and camera"), sources: vec![Source::new(Kind::Screen, full), Source::new(Kind::Camera, corner)] },
        Scene { name: String::from("Camera"), sources: vec![Source::new(Kind::Camera, full)] },
        Scene { name: String::from("Back in a moment"), sources: vec![{ let mut s = Source::new(Kind::Colour, full); s.colour = 0; s }, brb] },
    ]
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Btn {
    Record,
    Pause,
    Settings,
    SceneAdd,
    SceneDel,
    SceneRename,
    Scene(usize),
    SrcAdd,
    SrcDel,
    SrcUp,
    SrcDown,
    Src(usize),
    Eye(usize),
    Opt(u8),
    MicInput,
    MicMute,
    DeskMute,
    MicVol,
    DeskVol,
    Add(u8),
    Set(u8, u8),
    Close,
    Ok,
    Cancel,
}

#[derive(Clone, Copy, PartialEq)]
enum Dialog {
    Settings,
    Add,
    /// Typing a title's text (or, with None, the scene's name).
    Text(Option<usize>),
}

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    Move(usize, f32, f32),
    Size(usize),
    Vol(bool),
}

/// The sound being recorded: the mix from frame `base` on (stereo, not yet coded), where
/// the microphone's next sample goes, the coder.
struct Mix {
    base: u64,
    buf: alloc::collections::VecDeque<[i32; 2]>,
    mic_pos: u64,
    flac: flac::Encoder,
    coded: u64,
}

impl Mix {
    fn new() -> Mix {
        Mix { base: 0, buf: alloc::collections::VecDeque::new(), mic_pos: 0, flac: flac::Encoder::new(RATE), coded: 0 }
    }

    /// Add frames from `pos` on (one channel each, or two).
    fn add(&mut self, pos: u64, frames: impl Iterator<Item = [i32; 2]>) {
        let mut p = pos;
        for f in frames {
            if p >= self.base {
                let i = (p - self.base) as usize;
                if i >= self.buf.len() {
                    if i > RATE as usize * 30 {
                        break; // (far ahead: something's wrong with the clock)
                    }
                    self.buf.resize(i + 1, [0, 0]);
                }
                let s = &mut self.buf[i];
                s[0] += f[0];
                s[1] += f[1];
            }
            p += 1;
        }
    }

    /// Code what's before `until` (whole blocks, or all of it at the end) into `mux`.
    fn code(&mut self, until: u64, all: bool, mux: &mut mp4::Muxer) {
        loop {
            let ready = until.saturating_sub(self.base) as usize;
            let n = if ready >= flac::BLOCK { flac::BLOCK } else if all && ready > 0 { ready } else { break };
            let mut pcm = Vec::with_capacity(n * 2);
            for k in 0..n {
                let f = self.buf.get(k).copied().unwrap_or([0, 0]);
                pcm.push(f[0].clamp(-32768, 32767) as i16);
                pcm.push(f[1].clamp(-32768, 32767) as i16);
            }
            let data = self.flac.frame(&pcm);
            mux.add_audio(&data, n as u32);
            self.buf.drain(..n.min(self.buf.len()));
            self.base += n as u64;
            self.coded += n as u64;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Ready,
    Recording,
    /// Stopped: waiting for the last pictures to be coded.
    Finishing,
}

/// A file being written: its name, the bytes, and how far.
struct Saving {
    name: String,
    head: Vec<u8>,
    payload: Vec<u8>,
    pending: Option<crate::fs::Pending>,
    off: u64,
}

pub enum StudioAction {
    Redraw,
}

pub struct Studio {
    scenes: Vec<Scene>,
    scene: usize,
    selected: Option<usize>,
    /// The scene faded from, and when the fade began (us).
    fade: Option<(usize, u64)>,
    // Settings.
    size: usize,
    quality: usize,
    rate: usize,
    pointer: bool,
    clicks: bool,
    gate: bool,
    // Sound.
    mic_on: bool,
    desk_on: bool,
    mic_vol: u32,
    desk_vol: u32,
    mic_level: u32,
    desk_level: u32,
    mic_choice: u32,
    mic_name: String,
    mic_running: bool,
    inputs: Vec<InputInfo>,
    gate_env: f32,
    gate_gain: f32,
    // The engine.
    engine: Option<Arc<Engine>>,
    worker: Option<Worker>,
    state: State,
    started: u64,
    paused_at: Option<u64>,
    paused: u64,
    mix: Mix,
    last_sent: Option<u64>,
    last_preview: u64,
    /// What changed of the main screen since the last picture sent (from the desktop's
    /// change map), or all of it; how much of it was sent, in how many pictures.
    dirty: TileMap,
    screen_full: bool,
    screen_bytes: u64,
    screen_pics: u64,
    main: Rect,
    windows: Vec<(App, Rect)>,
    clicks_seen: Vec<(i32, i32, u64)>,
    // The window.
    visible: bool,
    body: Rect,
    dialog: Option<Dialog>,
    field: TextField,
    grab: Option<Grab>,
    preview: Option<Image>,
    preview_seen: u64,
    message: Option<(String, u64)>,
    saving: Option<Saving>,
    part: u32,
    rec_name: String,
    clock_shown: u64,
    camera_seq: u64,
    /// When recording stopped (us), and whether the next part starts at once (the file
    /// grew too big).
    ended: u64,
    next_part: bool,
    /// Where the computer's sound would go on, if it carries on without a break.
    desk_next: Option<u64>,
    /// Start as soon as the engine is ready (the shortcut pressed with the window closed).
    start_soon: bool,
}

impl Studio {
    pub fn new() -> Studio {
        Studio {
            scenes: default_scenes(),
            scene: 1,
            selected: None,
            fade: None,
            size: 0,
            quality: 1,
            rate: 0,
            pointer: true,
            clicks: true,
            gate: false,
            mic_on: true,
            desk_on: true,
            mic_vol: 100,
            desk_vol: 100,
            mic_level: 0,
            desk_level: 0,
            mic_choice: crate::hda::AUTO,
            mic_name: String::new(),
            mic_running: false,
            inputs: Vec::new(),
            gate_env: 0.0,
            gate_gain: 1.0,
            engine: None,
            worker: None,
            state: State::Ready,
            started: 0,
            paused_at: None,
            paused: 0,
            mix: Mix::new(),
            last_sent: None,
            last_preview: 0,
            dirty: TileMap::new(0, 0),
            screen_full: true,
            screen_bytes: 0,
            screen_pics: 0,
            main: Rect::new(0, 0, 0, 0),
            windows: Vec::new(),
            clicks_seen: Vec::new(),
            visible: false,
            body: Rect::new(0, 0, 0, 0),
            dialog: None,
            field: TextField::any("", 60, false),
            grab: None,
            preview: None,
            preview_seen: 0,
            message: None,
            saving: None,
            part: 1,
            rec_name: String::new(),
            clock_shown: 0,
            camera_seq: 0,
            desk_next: None,
            ended: 0,
            next_part: false,
            start_soon: false,
        }
    }

    /// Recording (or finishing or saving one): it goes on with the window closed.
    pub fn busy(&self) -> bool {
        self.state != State::Ready || self.saving.is_some()
    }

    pub fn recording(&self) -> bool {
        self.state == State::Recording
    }

    /// Seconds recorded (pauses left out), for the dock's badge.
    pub fn seconds(&self) -> u64 {
        if self.state != State::Recording {
            return 0;
        }
        self.elapsed_us(crate::cpu::now_us()) / 1_000_000
    }

    /// The window opened: the preview starts, and the sound's levels.
    pub fn opened(&mut self) {
        self.inputs = crate::hda::inputs();
        self.listen(true);
    }

    /// The window closed: the preview stops (a recording goes on).
    pub fn closed(&mut self) {
        self.visible = false;
        self.dialog = None;
        if !self.busy() {
            self.listen(false);
            self.stop_engine();
        }
    }

    /// The microphone and the computer's sound listened to (for the meters and the
    /// recording), or not.
    fn listen(&mut self, on: bool) {
        crate::hda::tap_on(on && self.desk_on);
        if on && self.mic_on && !self.mic_running {
            match crate::hda::record_start(self.mic_choice) {
                Ok(name) => {
                    self.mic_name = name;
                    self.mic_running = true;
                }
                Err(e) => {
                    self.mic_name = String::from(e);
                }
            }
        } else if (!on || !self.mic_on) && self.mic_running {
            crate::hda::record_stop();
            self.mic_running = false;
        }
        if on && self.engine.is_some() {
            crate::uvc::CAMERA.lock().want = self.uses_camera();
        }
    }

    fn uses_camera(&self) -> bool {
        self.scenes[self.scene].sources.iter().any(|s| s.shown && s.kind == Kind::Camera) || self.fade.is_some_and(|(f, _)| self.scenes.get(f).is_some_and(|sc| sc.sources.iter().any(|s| s.shown && s.kind == Kind::Camera)))
    }

    fn stop_engine(&mut self) {
        if let Some(e) = self.engine.take() {
            e.stop.store(true, SeqCst);
            e.bell.fetch_add(1, SeqCst);
            crate::smp::ring();
        }
        self.worker = None;
        self.preview = None;
        crate::uvc::CAMERA.lock().want = false;
    }

    /// The recording's size for a main screen this big (even numbers).
    fn out_size(&self, main: Rect) -> (usize, usize) {
        let (_, w, h) = SIZES[self.size];
        let (w, h) = if w == 0 { (main.w.max(64) as usize, main.h.max(64) as usize) } else { (w, h) };
        (w & !1, h & !1)
    }

    fn elapsed_us(&self, now_us: u64) -> u64 {
        let paused = self.paused + self.paused_at.map_or(0, |p| now_us.saturating_sub(p));
        now_us.saturating_sub(self.started).saturating_sub(paused)
    }

    /// A click on the desktop (drawn in the recording for a moment).
    pub fn clicked(&mut self, x: i32, y: i32) {
        if self.engine.is_some() && self.clicks {
            self.clicks_seen.push((x, y, crate::cpu::now_us()));
            if self.clicks_seen.len() > 8 {
                self.clicks_seen.remove(0);
            }
        }
    }

    /// After each turn of the desktop's loop: the screen as drawn (`canvas`; `main`: the main
    /// screen's part of it), the pointer, what changed this turn (the desktop's change map,
    /// canvas coordinates), the windows open (front last). Sends the engine a picture when one
    /// is due, with only the tiles of the screen that changed since the last.
    #[allow(clippy::too_many_arguments)]
    pub fn capture(&mut self, canvas: &Canvas, main: Rect, pointer: Option<(i32, i32)>, changes: &TileMap, windows: &[(App, Rect)], visible: bool, now_us: u64) {
        self.visible = visible;
        if self.engine.is_none() && !self.busy() && !visible && !self.start_soon {
            return;
        }
        // What changed of the main screen: added up until a picture takes it.
        let (mw, mh) = (main.w.max(0) as usize, main.h.max(0) as usize);
        if main != self.main || (self.dirty.w, self.dirty.h) != (mw, mh) {
            self.dirty = TileMap::new(mw, mh);
            self.screen_full = true;
        }
        if changes.any() {
            for (x, y, cw, ch) in changes.rects() {
                self.dirty.mark(x as i64 - main.x as i64, y as i64 - main.y as i64, cw as i64, ch as i64);
            }
        }
        // The engine for this size (made again when the size changes, between recordings).
        let (w, h) = self.out_size(main);
        if self.engine.as_ref().is_some_and(|e| (e.w, e.h) != (w, h)) && self.state == State::Ready {
            self.stop_engine();
        }
        if self.engine.is_none() {
            let e = Arc::new(Engine::new(w, h));
            self.worker = crate::studiorec::spawn(e.clone()).err();
            if self.worker.is_some() {
                kprintln!("studio: no core free for the pictures; made between the desktop's turns");
            }
            self.engine = Some(e);
            self.screen_full = true;
            crate::uvc::CAMERA.lock().want = self.uses_camera();
        }
        let Some(eng) = self.engine.clone() else { return };
        self.main = main;
        self.windows = windows.to_vec();
        if self.start_soon && self.state == State::Ready && self.saving.is_none() {
            self.start_soon = false;
            self.start();
        }
        // Which picture is due.
        let index = if self.state == State::Recording && self.paused_at.is_none() {
            let i = self.elapsed_us(now_us) * RATES[self.rate] as u64 / 1_000_000;
            if self.last_sent.is_some_and(|l| i <= l) {
                return;
            }
            Some(i)
        } else {
            if !visible || now_us < self.last_preview + 100_000 {
                return;
            }
            None
        };
        if index.is_none() {
            self.last_preview = now_us;
        }
        // The camera's newest picture.
        if self.uses_camera() {
            let frame = {
                let mut c = crate::uvc::CAMERA.lock();
                c.want = true;
                if c.seq == self.camera_seq {
                    None
                } else {
                    self.camera_seq = c.seq;
                    c.frame.clone()
                }
            };
            if let Some((kind, fw, fh, data)) = frame {
                if let Some(img) = crate::uvc::decode(kind, fw, fh, &data) {
                    *eng.camera.lock() = Some(Arc::new(img));
                }
            }
        }
        // What changed of the main screen (all of it the first time): those pixels only.
        let screen = if self.screen_full || self.dirty.any() {
            let rects: Vec<(usize, usize, usize, usize)> = if self.screen_full { vec![(0, 0, mw, mh)] } else { self.dirty.rects() };
            let mut out = Vec::with_capacity(rects.len());
            for (x, y, rw, rh) in rects {
                let (cx, cy) = (main.x.max(0) as usize + x, main.y.max(0) as usize + y);
                let rw = rw.min(canvas.w.saturating_sub(cx));
                let rh = rh.min(canvas.h.saturating_sub(cy));
                let mut px = Vec::with_capacity(rw * rh);
                for yy in cy..cy + rh {
                    px.extend_from_slice(&canvas.px[yy * canvas.w + cx..yy * canvas.w + cx + rw]);
                }
                out.push((Rect::new(x as i32, y as i32, rw as i32, rh as i32), px));
            }
            Some(Patch { w: mw, h: mh, full: self.screen_full, rects: out })
        } else {
            None
        };
        let bytes: u64 = screen.as_ref().map_or(0, |p| p.rects.iter().map(|r| r.1.len() as u64 * 4).sum());
        let pointer = pointer.filter(|_| self.pointer).map(|(x, y)| (x - main.x, y - main.y));
        self.clicks_seen.retain(|c| now_us - c.2 < 450_000);
        let clicks = self.clicks_seen.iter().map(|&(x, y, t)| (x - main.x, y - main.y, ((now_us - t) / 1000) as u32)).collect();
        let layers = self.layers(self.scene, w, h);
        let fade = self.fade.and_then(|(from, t0)| {
            let t = (now_us.saturating_sub(t0) * 256 / 300_000) as u32;
            (t < 256 && from < self.scenes.len()).then(|| (self.layers(from, w, h), t))
        });
        if fade.is_none() {
            self.fade = None;
        }
        let sent = eng.send(Capture { index, screen, pointer, clicks, layers, fade });
        if sent {
            if index.is_some() {
                self.last_sent = index;
                self.screen_bytes += bytes;
                self.screen_pics += 1;
            }
            self.dirty.clear();
            self.screen_full = false;
        }
        // (Not taken: what changed goes with the next one.)
        if let Some(wk) = &mut self.worker {
            wk.step();
        }
    }

    /// A scene's things as the engine draws them into a w x h picture.
    fn layers(&mut self, scene: usize, w: usize, h: usize) -> Vec<Layer> {
        let main = self.main;
        let windows = self.windows.clone();
        let mut out = Vec::new();
        for s in self.scenes[scene].sources.iter_mut() {
            if !s.shown {
                continue;
            }
            let d = Rect::new((s.at.0 * w as f32) as i32, (s.at.1 * h as f32) as i32, (s.at.2 * w as f32).max(2.0) as i32, (s.at.3 * h as f32).max(2.0) as i32);
            match s.kind {
                Kind::Screen => out.push(Layer::Screen { src: Rect::new(0, 0, main.w, main.h), dst: fit(main.w, main.h, d) }),
                Kind::Window(app) => {
                    if let Some(&(_, r)) = windows.iter().rev().find(|(a, _)| *a == app) {
                        let src = Rect::new(r.x - main.x, r.y - main.y, r.w, r.h);
                        out.push(Layer::Screen { src, dst: fit(r.w, r.h, d) });
                    }
                }
                Kind::Camera => {
                    let d = if s.round {
                        let m = d.w.min(d.h);
                        Rect::new(d.x + (d.w - m) / 2, d.y + (d.h - m) / 2, m, m)
                    } else {
                        d
                    };
                    out.push(Layer::Camera { dst: d, mirror: s.mirror, round: s.round });
                }
                Kind::Colour => out.push(Layer::Fill { color: COLOURS[s.colour].1, dst: d }),
                Kind::Title => {
                    let px = (h / TITLE_SIZES[s.size].1).max(12);
                    let fresh = s.made.as_ref().is_some_and(|m| m.1 == s.text && m.2 == s.size && m.3 == s.colour && m.4 == h);
                    if !fresh {
                        s.made = Some((Arc::new(title_picture(&s.text, px, s.colour)), s.text.clone(), s.size, s.colour, h));
                    }
                    if let Some(m) = &s.made {
                        out.push(Layer::Picture { img: m.0.clone(), dst: d });
                    }
                }
            }
        }
        out
    }

    // ---- recording --------------------------------------------------------------------

    /// Start or stop recording (the button, or Ctrl+Alt+R from anywhere).
    pub fn toggle_record(&mut self) {
        match self.state {
            State::Ready if self.saving.is_none() => self.start(),
            State::Recording => self.stop(),
            _ => {}
        }
    }

    /// The shortcut with the window closed: start once the engine is going.
    pub fn start_soon(&mut self) {
        self.start_soon = true;
    }

    /// Pause or carry on (Ctrl+Alt+P).
    pub fn toggle_pause(&mut self) {
        if self.state != State::Recording {
            return;
        }
        let now = crate::cpu::now_us();
        match self.paused_at.take() {
            Some(p) => {
                self.paused += now - p;
                kprintln!("studio: carrying on");
            }
            None => {
                self.paused_at = Some(now);
                kprintln!("studio: paused");
            }
        }
    }

    fn start(&mut self) {
        let Some(eng) = self.engine.clone() else {
            // (The engine comes with the next picture of the screen.)
            self.start_soon = true;
            return;
        };
        let bands = crate::smp::threads().clamp(1, 8);
        eng.begin(RATES[self.rate], QUALITY[self.quality].1, bands);
        self.listen(true);
        // (What was heard before now isn't part of it.)
        let _ = crate::hda::tap_take();
        let _ = crate::hda::record_take();
        self.mix = Mix::new();
        self.desk_next = None;
        self.state = State::Recording;
        self.started = crate::cpu::now_us();
        self.paused = 0;
        self.paused_at = None;
        self.last_sent = None;
        self.screen_full = true;
        self.screen_bytes = 0;
        self.screen_pics = 0;
        let (y, m, d) = crate::rtc::date();
        let (hh, mm, ss) = crate::rtc::time();
        self.rec_name = format!("Recording {:04}-{:02}-{:02} at {:02}.{:02}.{:02}", y, m, d, hh, mm, ss);
        self.part = 1;
        kprintln!("studio: recording {}x{} at {} pictures a second, quality {}, {} bands, scene \"{}\"", eng.w, eng.h, RATES[self.rate], QUALITY[self.quality].0, bands, self.scenes[self.scene].name);
    }

    fn stop(&mut self) {
        let now = crate::cpu::now_us();
        if let Some(p) = self.paused_at.take() {
            self.paused += now - p;
        }
        self.ended = now;
        self.state = State::Finishing;
        kprintln!("studio: stopping after {} s", self.elapsed_us(crate::cpu::now_us()) / 1_000_000);
    }

    /// The sound since the last time: levels, and into the recording.
    fn sound(&mut self, now_us: u64) {
        let recording = self.state == State::Recording && self.paused_at.is_none();
        let wall = self.elapsed_us(now_us) * RATE as u64 / 1_000_000;
        // The microphone.
        let mic = if self.mic_running { crate::hda::record_take() } else { Vec::new() };
        if !mic.is_empty() {
            let vol = if self.mic_on { self.mic_vol as i32 } else { 0 };
            let mut peak = 0i32;
            let gate = self.gate;
            let (mut env, mut gain) = (self.gate_env, self.gate_gain);
            let frames: Vec<[i32; 2]> = mic
                .iter()
                .map(|&s| {
                    let mut v = s as i32 * vol / 100;
                    if gate {
                        // A gate: quiet between words fades out (about -45 dB), opening fast.
                        env = (v.abs() as f32).max(env * 0.9993);
                        let target = if env > 190.0 { 1.0 } else { 0.0 };
                        gain += (target - gain) * if target > gain { 0.02 } else { 0.0015 };
                        v = (v as f32 * gain) as i32;
                    }
                    peak = peak.max(v.abs());
                    [v, v]
                })
                .collect();
            self.gate_env = env;
            self.gate_gain = gain;
            self.mic_level = self.mic_level.max(peak as u32);
            if recording {
                // Kept in step with the clock: a late microphone catches up, a fast one waits.
                if self.mix.mic_pos + RATE as u64 / 4 < wall {
                    self.mix.mic_pos = wall.saturating_sub(RATE as u64 / 10);
                }
                if self.mix.mic_pos <= wall + RATE as u64 / 2 {
                    let p = self.mix.mic_pos;
                    self.mix.add(p, frames.into_iter());
                    self.mix.mic_pos += mic.len() as u64;
                }
            }
        }
        // The computer's own sound.
        for (at, pcm) in crate::hda::tap_take() {
            let vol = if self.desk_on { self.desk_vol as i32 } else { 0 };
            let mut peak = 0i32;
            let frames: Vec<[i32; 2]> = pcm
                .chunks_exact(2)
                .map(|f| {
                    let (l, r) = (f[0] as i32 * vol / 100, f[1] as i32 * vol / 100);
                    peak = peak.max(l.abs()).max(r.abs());
                    [l, r]
                })
                .collect();
            self.desk_level = self.desk_level.max(peak as u32);
            if recording && at >= self.started {
                let mut pos = (at - self.started).saturating_sub(self.paused) * RATE as u64 / 1_000_000;
                // What's played is one stream, queued piece after piece: each goes right
                // after the last. Only a real break (the song paused or started again, half a
                // second or more from where the stream had got to) places it by its own time.
                // (When it will be heard is only known as well as the sound device says how
                // far it has played: QEMU's USB one moves in steps of up to 90 ms, and pieces
                // placed by that overlapped and left gaps.)
                if let Some(next) = self.desk_next {
                    if pos.abs_diff(next) < RATE as u64 / 2 {
                        pos = next;
                    }
                }
                self.desk_next = Some(pos + frames.len() as u64);
                if vol > 0 {
                    self.mix.add(pos, frames.into_iter());
                }
            }
        }
        // Coded once it can't change any more (the computer's sound arrives up to a few
        // tenths of a second before it's heard).
        if recording {
            if let Some(eng) = &self.engine {
                if let Some(m) = eng.mux.lock().as_mut() {
                    self.mix.code(wall.saturating_sub(RATE as u64 * 6 / 10), false, m);
                }
            }
        }
    }

    /// Every tick: the sound, the preview, finishing and saving a recording. True: redraw.
    pub fn tick(&mut self, now: u64, storage: &mut Storage, usb: &mut Usb) -> bool {
        let now_us = crate::cpu::now_us();
        let mut redraw = false;
        let (ml, dl) = (self.mic_level, self.desk_level);
        if self.engine.is_some() && self.uses_camera() {
            crate::uvc::test_frame(now);
        }
        self.sound(now_us);
        if let Some(eng) = &self.engine {
            let n = eng.previews.load(SeqCst);
            if n != self.preview_seen && self.visible {
                self.preview_seen = n;
                self.preview = eng.preview.lock().take();
                redraw = true;
            }
            // Too big for one file: saved as it is, and a new part begins.
            if self.state == State::Recording && eng.bytes.load(SeqCst) >= MAX_BYTES && self.saving.is_none() {
                kprintln!("studio: the recording reached {} MB: saved as a part, and the next part begins", MAX_BYTES >> 20);
                self.stop();
                self.next_part = true;
            }
        }
        // Stopped: once the last pictures are coded, the sound to the end and the file.
        if self.state == State::Finishing && self.saving.is_none() && self.engine.as_ref().is_none_or(|e| e.idle()) {
            let wall = self.elapsed_us(self.ended) * RATE as u64 / 1_000_000;
            let eng = self.engine.clone();
            let mux = eng.as_ref().and_then(|e| {
                if let Some(m) = e.mux.lock().as_mut() {
                    self.mix.code(wall, true, m);
                }
                e.end()
            });
            self.state = State::Ready;
            if let (Some(mut mux), Some(e)) = (mux, eng) {
                if self.mix.coded > 0 {
                    mux.audio = Some(mp4::AudioFormat { rate: RATE, channels: 2, bits: 16, streaminfo: self.mix.flac.streaminfo() });
                }
                kprintln!(
                    "studio: {} pictures ({} coded, {} again while the coder caught up; {} ms each on average), {} s of sound",
                    mux.video_frames(),
                    e.coded.load(SeqCst),
                    e.repeated.load(SeqCst),
                    e.busy_us.load(SeqCst) / e.coded.load(SeqCst).max(1) / 1000,
                    self.mix.coded / RATE as u64
                );
                kprintln!(
                    "studio: the screen's changes taken: {} KB in all, {} KB a picture (all of it would be {} KB); {}% of the pictures' pixels drawn; the change map missed {} block(s) in {} whole-picture checks",
                    self.screen_bytes / 1024,
                    self.screen_bytes / 1024 / self.screen_pics.max(1),
                    self.main.w.max(0) as u64 * self.main.h.max(0) as u64 * 4 / 1024,
                    e.drawn.load(SeqCst) * 100 / e.all.load(SeqCst).max(1),
                    e.missed.load(SeqCst),
                    e.checks.load(SeqCst)
                );
                let name = if self.part > 1 || self.next_part { format!("{} (part {}).mp4", self.rec_name, self.part) } else { format!("{}.mp4", self.rec_name) };
                self.saving = Some(Saving { name, head: mux.header(), payload: mux.take_payload(), pending: None, off: 0 });
            }
            if self.next_part {
                // (The same name, the next part number.)
                self.next_part = false;
                let (name, part) = (self.rec_name.clone(), self.part + 1);
                self.start();
                self.rec_name = name;
                self.part = part;
            } else if !self.visible {
                self.listen(false);
            }
            redraw = true;
        }
        if self.saving.is_some() {
            redraw |= self.save_piece(storage, usb);
        }
        // The meters fall slowly.
        self.mic_level = self.mic_level * 7 / 8;
        self.desk_level = self.desk_level * 7 / 8;
        if self.visible && (ml / 300 != self.mic_level / 300 || dl / 300 != self.desk_level / 300) {
            redraw = true;
        }
        if self.message.as_ref().is_some_and(|m| now >= m.1) {
            self.message = None;
            redraw = true;
        }
        // The clock on the record button.
        let secs = self.seconds();
        if self.state == State::Recording && self.visible && secs != self.clock_shown {
            self.clock_shown = secs;
            redraw = true;
        }
        redraw
    }

    /// Write the next piece of the file being saved (Videos > Recordings). True: redraw.
    fn save_piece(&mut self, storage: &mut Storage, usb: &mut Usb) -> bool {
        let Some(sv) = self.saving.as_mut() else { return false };
        let total = sv.head.len() as u64 + sv.payload.len() as u64;
        let r = (|| -> Result<bool, crate::fs::FsError> {
            if sv.pending.is_none() {
                let root = storage.root(usb)?;
                let videos = match storage.list(usb, &root)?.into_iter().find(|e| e.is_dir && e.name.eq_ignore_ascii_case("Videos")) {
                    Some(e) => e,
                    None => storage.mkdir_in(usb, &root, "Videos")?,
                };
                let dir = match storage.list(usb, &videos)?.into_iter().find(|e| e.is_dir && e.name == "Recordings") {
                    Some(e) => e,
                    None => storage.mkdir_in(usb, &videos, "Recordings")?,
                };
                let names = storage.names_in(usb, &dir)?;
                sv.name = crate::library::unique_name(&names, &sv.name, total).unwrap_or_else(|| sv.name.replace(".mp4", " (2).mp4"));
                sv.pending = Some(storage.begin_file(usb, &dir, &sv.name, total)?);
            }
            let p = sv.pending.as_ref().unwrap();
            let off = sv.off;
            let n = PIECE.min(total - off) as usize;
            let hl = sv.head.len() as u64;
            let mut piece = Vec::with_capacity(n);
            if off < hl {
                piece.extend_from_slice(&sv.head[off as usize..hl.min(off + n as u64) as usize]);
            }
            let ps = off.max(hl) - hl;
            let pe = (off + n as u64).saturating_sub(hl).min(sv.payload.len() as u64);
            if pe > ps {
                piece.extend_from_slice(&sv.payload[ps as usize..pe as usize]);
            }
            storage.write_part(usb, p, off, &piece)?;
            sv.off += n as u64;
            Ok(sv.off >= total)
        })();
        let now = crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed);
        match r {
            Ok(false) => false,
            Ok(true) => {
                let sv = self.saving.take().unwrap();
                match sv.pending.map(|p| storage.finish_file(usb, p)) {
                    Some(Ok(_)) => {
                        kprintln!("studio: saved Videos/Recordings/{} ({} KB)", sv.name, total / 1024);
                        self.message = Some((format!("Saved \"{}\" in Videos > Recordings", sv.name), now + 8 * HZ));
                    }
                    _ => self.message = Some((String::from("The recording couldn't be saved (is the disk full?)"), now + 8 * HZ)),
                }
                true
            }
            Err(e) => {
                let sv = self.saving.take().unwrap();
                if let Some(p) = sv.pending {
                    let _ = storage.abort_file(usb, p);
                }
                kprintln!("studio: saving failed: {:?}", e);
                let why = if storage.library.is_none() { "there's no Solon storage (set it up in Disks)" } else { "is the disk full?" };
                self.message = Some((format!("The recording couldn't be saved: {}", why), now + 10 * HZ));
                true
            }
        }
    }

    fn say(&mut self, s: &str) {
        let now = crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed);
        self.message = Some((String::from(s), now + 5 * HZ));
    }

    fn switch_scene(&mut self, k: usize) {
        if k == self.scene || k >= self.scenes.len() {
            return;
        }
        if self.engine.is_some() {
            self.fade = Some((self.scene, crate::cpu::now_us()));
        }
        self.scene = k;
        self.selected = None;
        kprintln!("studio: scene \"{}\"", self.scenes[k].name);
        crate::uvc::CAMERA.lock().want = self.uses_camera();
    }

    // ---- the window ---------------------------------------------------------------------

    fn layout(&self, r: Rect) -> Lay {
        let right = 270;
        let bottom = 132;
        let side = Rect::new(r.x + r.w - right, r.y, right, r.h - bottom);
        let area = Rect::new(r.x, r.y, r.w - right, r.h - bottom);
        let (ow, oh) = self.engine.as_ref().map(|e| (e.w as i32, e.h as i32)).unwrap_or((16, 9));
        let pv = fit(ow, oh, Rect::new(area.x + 14, area.y + 14, area.w - 28, area.h - 28));
        let scenes = Rect::new(side.x + 8, side.y + 10, side.w - 16, side.h * 2 / 5 - 10);
        let sources = Rect::new(side.x + 8, scenes.y + scenes.h + 10, side.w - 16, side.y + side.h - scenes.y - scenes.h - 20);
        let bar = Rect::new(r.x, r.y + r.h - bottom, r.w, bottom);
        Lay { pv, scenes, sources, bar }
    }

    fn buttons(&self, r: Rect) -> Vec<(Btn, Rect)> {
        let l = self.layout(r);
        let mut v = Vec::new();
        // Scenes.
        let rows = l.scenes.y + 30;
        for (k, _) in self.scenes.iter().enumerate() {
            let y = rows + k as i32 * 30;
            if y + 28 > l.scenes.y + l.scenes.h - 34 {
                break;
            }
            v.push((Btn::Scene(k), Rect::new(l.scenes.x, y, l.scenes.w, 28)));
        }
        let by = l.scenes.y + l.scenes.h - 30;
        v.push((Btn::SceneAdd, Rect::new(l.scenes.x, by, 34, 26)));
        v.push((Btn::SceneDel, Rect::new(l.scenes.x + 40, by, 34, 26)));
        v.push((Btn::SceneRename, Rect::new(l.scenes.x + 80, by, 80, 26)));
        // What's in the scene (the front one first).
        let src = &self.scenes[self.scene].sources;
        let n = src.len();
        let opts = self.options();
        let list_bottom = l.sources.y + l.sources.h - 34 - if opts.is_empty() { 0 } else { 32 };
        for k in 0..n {
            let i = n - 1 - k;
            let y = l.sources.y + 30 + k as i32 * 30;
            if y + 28 > list_bottom {
                break;
            }
            v.push((Btn::Eye(i), Rect::new(l.sources.x, y, 28, 28)));
            v.push((Btn::Src(i), Rect::new(l.sources.x + 30, y, l.sources.w - 30, 28)));
        }
        if !opts.is_empty() {
            let oy = l.sources.y + l.sources.h - 66;
            let mut x = l.sources.x;
            for (k, label) in opts.iter().enumerate() {
                let w = text_width(label, Size::Small, false) + 16;
                v.push((Btn::Opt(k as u8), Rect::new(x, oy, w, 26)));
                x += w + 5;
            }
        }
        let by = l.sources.y + l.sources.h - 30;
        v.push((Btn::SrcAdd, Rect::new(l.sources.x, by, 60, 26)));
        v.push((Btn::SrcDel, Rect::new(l.sources.x + 66, by, 34, 26)));
        v.push((Btn::SrcUp, Rect::new(l.sources.x + 106, by, 34, 26)));
        v.push((Btn::SrcDown, Rect::new(l.sources.x + 146, by, 34, 26)));
        // The sound.
        let b = l.bar;
        v.push((Btn::MicInput, Rect::new(b.x + 16, b.y + 26, 150, 28)));
        // (The sliders narrower on a narrow screen, so the record button keeps its room.)
        let sw = slider_w(b);
        v.push((Btn::MicVol, Rect::new(b.x + 176, b.y + 34, sw, 12)));
        v.push((Btn::MicMute, Rect::new(b.x + 186 + sw, b.y + 26, 64, 28)));
        v.push((Btn::DeskVol, Rect::new(b.x + 176, b.y + 82, sw, 12)));
        v.push((Btn::DeskMute, Rect::new(b.x + 186 + sw, b.y + 74, 64, 28)));
        // The controls.
        let cx = b.x + b.w - 330;
        v.push((Btn::Record, Rect::new(cx, b.y + 22, 200, 44)));
        if self.state == State::Recording {
            v.push((Btn::Pause, Rect::new(cx + 210, b.y + 22, 104, 44)));
        }
        v.push((Btn::Settings, Rect::new(cx + 210, b.y + 76, 104, 32)));
        // A dialog over it all.
        if let Some(d) = self.dialog {
            let dr = self.dialog_rect(r, d);
            match d {
                Dialog::Add => {
                    for k in 0..5u8 {
                        v.push((Btn::Add(k), Rect::new(dr.x + 16, dr.y + 46 + k as i32 * 38, dr.w - 32, 32)));
                    }
                    v.push((Btn::Close, Rect::new(dr.x + dr.w - 100, dr.y + dr.h - 44, 84, 30)));
                }
                Dialog::Settings => {
                    for (row, (_, n)) in self.setting_rows().iter().enumerate() {
                        let mut x = dr.x + 190;
                        for k in 0..*n {
                            let label = self.setting_label(row, k);
                            let w = text_width(&label, Size::Small, false) + 20;
                            v.push((Btn::Set(row as u8, k as u8), Rect::new(x, dr.y + 50 + row as i32 * 40, w, 30)));
                            x += w + 6;
                        }
                    }
                    v.push((Btn::Close, Rect::new(dr.x + dr.w - 100, dr.y + dr.h - 44, 84, 30)));
                }
                Dialog::Text(_) => {
                    v.push((Btn::Ok, Rect::new(dr.x + dr.w - 196, dr.y + dr.h - 44, 84, 30)));
                    v.push((Btn::Cancel, Rect::new(dr.x + dr.w - 100, dr.y + dr.h - 44, 84, 30)));
                }
            }
        }
        v
    }

    fn dialog_rect(&self, r: Rect, d: Dialog) -> Rect {
        let (w, h) = match d {
            Dialog::Add => (320, 290),
            Dialog::Settings => (620, 340),
            Dialog::Text(_) => (440, 150),
        };
        Rect::new(r.x + (r.w - w) / 2, r.y + (r.h - h) / 2, w, h)
    }

    fn setting_rows(&self) -> [(&'static str, usize); 6] {
        [("Size", SIZES.len()), ("Quality", QUALITY.len()), ("Pictures a second", RATES.len()), ("The pointer", 2), ("Clicks shown", 2), ("Background noise", 2)]
    }

    fn setting_label(&self, row: usize, k: usize) -> String {
        match row {
            0 => String::from(SIZES[k].0),
            1 => String::from(QUALITY[k].0),
            2 => format!("{}", RATES[k]),
            3 | 4 => String::from(if k == 0 { "Shown" } else { "Not shown" }),
            _ => String::from(if k == 0 { "As it is" } else { "Quietened" }),
        }
    }

    fn setting_on(&self, row: usize, k: usize) -> bool {
        match row {
            0 => self.size == k,
            1 => self.quality == k,
            2 => self.rate == k,
            3 => self.pointer == (k == 0),
            4 => self.clicks == (k == 0),
            _ => self.gate == (k == 1),
        }
    }

    /// The selected thing's own settings (their labels).
    fn options(&self) -> Vec<String> {
        let Some(s) = self.selected.and_then(|i| self.scenes[self.scene].sources.get(i)) else { return Vec::new() };
        let mut v = match s.kind {
            Kind::Camera => vec![String::from(if s.mirror { "Mirrored" } else { "Not mirrored" }), String::from(if s.round { "Round" } else { "Square" })],
            Kind::Title => vec![String::from("Text..."), String::from(TITLE_SIZES[s.size].0), String::from(COLOURS[s.colour].0)],
            Kind::Colour => vec![String::from(COLOURS[s.colour].0)],
            Kind::Window(_) => vec![String::from("Other window")],
            Kind::Screen => Vec::new(),
        };
        v.push(String::from("Fill"));
        v.push(String::from("Corner"));
        v
    }

    pub fn draw(&mut self, c: &mut Canvas, r: Rect) {
        self.body = r;
        if let Some(e) = &self.engine {
            let l = self.layout(r);
            let mut ps = e.preview_size.lock();
            *ps = (l.pv.w.max(16) as usize, l.pv.h.max(16) as usize);
        }
        let l = self.layout(r);
        let btns = self.buttons(r);
        let at = |b: Btn| btns.iter().find(|x| x.0 == b).map(|x| x.1);
        c.fill_rect(r.x, r.y, r.w, r.h, BG);
        // The preview.
        c.fill_rect(l.pv.x - 2, l.pv.y - 2, l.pv.w + 4, l.pv.h + 4, LINE);
        match &self.preview {
            Some(img) if img.w as i32 == l.pv.w && img.h as i32 == l.pv.h => c.draw_image(img, l.pv.x, l.pv.y),
            Some(img) => {
                let mut px = vec![0u32; (l.pv.w * l.pv.h).max(0) as usize];
                crate::studiorec::scale(&img.px, img.w, img.h, Rect::new(0, 0, img.w as i32, img.h as i32), &mut px, l.pv.w as usize, l.pv.h as usize, Rect::new(0, 0, l.pv.w, l.pv.h), false, Rect::new(0, 0, l.pv.w, l.pv.h));
                c.draw_image(&Image { w: l.pv.w as usize, h: l.pv.h as usize, px, opaque: true }, l.pv.x, l.pv.y);
            }
            None => {
                c.fill_rect(l.pv.x, l.pv.y, l.pv.w, l.pv.h, rgb(14, 15, 18));
                c.text_centered(l.pv.x + l.pv.w / 2, l.pv.y + l.pv.h / 2 - 8, "Getting the preview ready...", Size::Small, false, DIM);
            }
        }
        // The selected thing's outline and its corner handle.
        if let Some(s) = self.selected.and_then(|i| self.scenes[self.scene].sources.get(i)) {
            let rr = frac_rect(s.at, l.pv);
            for (x, y, w, h) in [(rr.x, rr.y, rr.w, 2), (rr.x, rr.y + rr.h - 2, rr.w, 2), (rr.x, rr.y, 2, rr.h), (rr.x + rr.w - 2, rr.y, 2, rr.h)] {
                c.fill_rect(x, y, w, h, YELLOW);
            }
            c.fill_rect(rr.x + rr.w - 10, rr.y + rr.h - 10, 10, 10, YELLOW);
        }
        // Recording: a red frame and the time.
        if self.state == State::Recording {
            let col = if self.paused_at.is_some() { YELLOW } else { RED };
            for (x, y, w, h) in [(l.pv.x - 2, l.pv.y - 2, l.pv.w + 4, 2), (l.pv.x - 2, l.pv.y + l.pv.h, l.pv.w + 4, 2), (l.pv.x - 2, l.pv.y, 2, l.pv.h), (l.pv.x + l.pv.w, l.pv.y, 2, l.pv.h)] {
                c.fill_rect(x, y, w, h, col);
            }
        }
        // Scenes.
        panel(c, l.scenes, "Scenes");
        for (k, sc) in self.scenes.iter().enumerate() {
            let Some(b) = at(Btn::Scene(k)) else { continue };
            let on = k == self.scene;
            c.round_rect(b.x, b.y, b.w, b.h, 6, if on { crate::gfx::accent() } else { PANEL2 });
            c.text(b.x + 10, b.y + 6, &crate::photos::ellipsize(&sc.name, b.w - 20, Size::Small, on), Size::Small, on, TEXT);
        }
        for (b, label) in [(Btn::SceneAdd, "+"), (Btn::SceneDel, "-"), (Btn::SceneRename, "Rename")] {
            if let Some(r) = at(b) {
                button(c, r, label, false, b != Btn::SceneDel || self.scenes.len() > 1);
            }
        }
        // What's in the scene.
        panel(c, l.sources, "In this scene");
        for (i, s) in self.scenes[self.scene].sources.iter().enumerate() {
            let (Some(eb), Some(b)) = (at(Btn::Eye(i)), at(Btn::Src(i))) else { continue };
            let on = self.selected == Some(i);
            c.round_rect(eb.x, eb.y, eb.w, eb.h, 6, PANEL2);
            // An eye: open (shown) or a line through it.
            c.circle(eb.x + 14, eb.y + 14, 7, if s.shown { TEXT } else { DIM });
            c.circle(eb.x + 14, eb.y + 14, 5, PANEL2);
            c.circle(eb.x + 14, eb.y + 14, 3, if s.shown { TEXT } else { DIM });
            if !s.shown {
                c.line_thick(eb.x + 6, eb.y + 22, eb.x + 22, eb.y + 6, 2, DIM);
            }
            c.round_rect(b.x, b.y, b.w, b.h, 6, if on { crate::gfx::accent() } else { PANEL2 });
            c.text(b.x + 10, b.y + 6, &crate::photos::ellipsize(&s.name(), b.w - 20, Size::Small, false), Size::Small, false, if s.shown { TEXT } else { DIM });
        }
        if self.scenes[self.scene].sources.is_empty() {
            c.text(l.sources.x + 10, l.sources.y + 36, "Empty: add something with +", Size::Small, false, DIM);
        }
        for (k, label) in self.options().iter().enumerate() {
            if let Some(b) = at(Btn::Opt(k as u8)) {
                button(c, b, label, false, true);
            }
        }
        for (b, label) in [(Btn::SrcAdd, "+ Add"), (Btn::SrcDel, "-"), (Btn::SrcUp, "Up"), (Btn::SrcDown, "Dn")] {
            if let Some(r) = at(b) {
                button(c, r, label, b == Btn::SrcAdd, b == Btn::SrcAdd || self.selected.is_some());
            }
        }
        // The sound.
        let b = l.bar;
        c.fill_rect(b.x, b.y, b.w, b.h, PANEL);
        c.fill_rect(b.x, b.y, b.w, 1, LINE);
        c.text(b.x + 16, b.y + 6, "Microphone", Size::Small, true, DIM);
        c.text(b.x + 16, b.y + 56, "Computer sound", Size::Small, true, DIM);
        if let Some(r) = at(Btn::MicInput) {
            let name = if self.mic_running { self.mic_name.clone() } else if self.mic_on { String::from("No microphone") } else { String::from("Off") };
            button(c, r, &crate::photos::ellipsize(&name, r.w - 16, Size::Small, true), false, true);
        }
        c.text(b.x + 16, b.y + 80, "All it plays", Size::Small, false, TEXT);
        for (vol_b, mute_b, vol, on, level) in [(Btn::MicVol, Btn::MicMute, self.mic_vol, self.mic_on, self.mic_level), (Btn::DeskVol, Btn::DeskMute, self.desk_vol, self.desk_on, self.desk_level)] {
            let (Some(vr), Some(mr)) = (at(vol_b), at(mute_b)) else { continue };
            // The meter above the slider (green, then yellow, then red near the top).
            let lv = if on { (level as f32 / 32767.0).min(1.0) } else { 0.0 };
            let db = if lv > 0.0 { (20.0 * libm::log10f(lv) + 60.0).max(0.0) / 60.0 } else { 0.0 };
            let mw = vr.w;
            c.round_rect(vr.x, vr.y - 14, mw, 8, 3, rgb(24, 26, 30));
            let fill = (mw as f32 * db) as i32;
            for (from, to, col) in [(0.0, 0.7, GREEN), (0.7, 0.9, YELLOW), (0.9, 1.0, RED)] {
                let (x0, x1) = ((mw as f32 * from) as i32, ((mw as f32 * to) as i32).min(fill));
                if x1 > x0 {
                    c.fill_rect(vr.x + x0, vr.y - 13, x1 - x0, 6, col);
                }
            }
            c.round_rect(vr.x, vr.y + 4, vr.w, 4, 2, rgb(80, 86, 98));
            let k = vr.x + (vr.w - 12) * vol as i32 / 200;
            c.round_rect(vr.x, vr.y + 4, k - vr.x + 6, 4, 2, crate::gfx::accent());
            c.circle(k + 6, vr.y + 6, 7, TEXT);
            c.text(vr.x + vr.w + 2 - 40, vr.y + 16, &format!("{}%", vol), Size::Small, false, DIM);
            button(c, mr, if on { "On" } else { "Muted" }, on, true);
        }
        // The controls.
        if let Some(rb) = at(Btn::Record) {
            match self.state {
                State::Recording => {
                    c.round_rect(rb.x, rb.y, rb.w, rb.h, 10, rgb(70, 74, 84));
                    c.fill_rect(rb.x + 18, rb.y + 15, 14, 14, RED);
                    let s = self.elapsed_us(crate::cpu::now_us()) / 1_000_000;
                    c.text(rb.x + 44, rb.y + 13, &format!("Stop  {}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60), Size::Small, true, TEXT);
                }
                State::Finishing => {
                    c.round_rect(rb.x, rb.y, rb.w, rb.h, 10, rgb(70, 74, 84));
                    c.text_centered(rb.x + rb.w / 2, rb.y + 13, "Finishing...", Size::Small, true, TEXT);
                }
                State::Ready => {
                    let busy = self.saving.is_some();
                    c.round_rect(rb.x, rb.y, rb.w, rb.h, 10, if busy { rgb(70, 74, 84) } else { RED });
                    if busy {
                        let pct = self.saving.as_ref().map_or(0, |s| s.off * 100 / (s.head.len() as u64 + s.payload.len() as u64).max(1));
                        c.text_centered(rb.x + rb.w / 2, rb.y + 13, &format!("Saving... {}%", pct), Size::Small, true, TEXT);
                    } else {
                        c.circle(rb.x + 26, rb.y + 22, 8, TEXT);
                        c.text(rb.x + 44, rb.y + 13, "Start recording", Size::Small, true, TEXT);
                    }
                }
            }
        }
        if let Some(pb) = at(Btn::Pause) {
            button(c, pb, if self.paused_at.is_some() { "Carry on" } else { "Pause" }, self.paused_at.is_some(), true);
        }
        if let Some(sb) = at(Btn::Settings) {
            button(c, sb, "Settings", false, self.state == State::Ready);
        }
        // What's being made, under the record button.
        let info_x = b.x + b.w - 330;
        let info = match (&self.engine, self.state) {
            (Some(e), State::Recording) => format!("{:.1} MB so far", e.bytes.load(SeqCst) as f32 / 1_048_576.0),
            (Some(e), _) => format!("{} x {}, {} a second", e.w, e.h, RATES[self.rate]),
            _ => String::new(),
        };
        c.text(info_x + 4, b.y + 84, &crate::photos::ellipsize(&info, 200, Size::Small, false), Size::Small, false, DIM);
        // The shortcuts, where there's room for them.
        let hx = b.x + 270 + slider_w(b);
        let room = info_x - hx - 12;
        for (k, hint) in ["Ctrl+Alt+R: start or stop from anywhere", "Ctrl+Alt+P: pause", "Saved in Videos > Recordings"].iter().enumerate() {
            let shown = if text_width(hint, Size::Small, false) <= room { String::from(*hint) } else if k == 0 && text_width("Ctrl+Alt+R: start, stop", Size::Small, false) <= room { String::from("Ctrl+Alt+R: start, stop") } else { continue };
            c.text(hx, b.y + 30 + k as i32 * 22, &shown, Size::Small, false, DIM);
        }
        if let Some((m, _)) = &self.message {
            let w = text_width(m, Size::Small, false) + 32;
            c.round_rect(l.pv.x + (l.pv.w - w) / 2, l.pv.y + l.pv.h - 44, w, 32, 8, rgb(20, 22, 26));
            c.text_centered(l.pv.x + l.pv.w / 2, l.pv.y + l.pv.h - 37, m, Size::Small, false, TEXT);
        }
        // A dialog.
        if let Some(d) = self.dialog {
            c.fill_rect_alpha(r.x, r.y, r.w, r.h, 0, 120);
            let dr = self.dialog_rect(r, d);
            c.round_rect(dr.x, dr.y, dr.w, dr.h, 12, PANEL);
            match d {
                Dialog::Add => {
                    c.text(dr.x + 16, dr.y + 14, "Add to this scene", Size::Medium, true, TEXT);
                    for (k, label) in ["The whole screen", "A window", "The camera", "A title", "A colour"].iter().enumerate() {
                        if let Some(bb) = at(Btn::Add(k as u8)) {
                            button(c, bb, label, false, true);
                        }
                    }
                }
                Dialog::Settings => {
                    c.text(dr.x + 16, dr.y + 14, "Recording settings", Size::Medium, true, TEXT);
                    for (row, (name, n)) in self.setting_rows().iter().enumerate() {
                        c.text(dr.x + 16, dr.y + 56 + row as i32 * 40, name, Size::Small, true, DIM);
                        for k in 0..*n {
                            if let Some(bb) = at(Btn::Set(row as u8, k as u8)) {
                                button(c, bb, &self.setting_label(row, k), self.setting_on(row, k), true);
                            }
                        }
                    }
                }
                Dialog::Text(which) => {
                    c.text(dr.x + 16, dr.y + 14, if which.is_some() { "The title's words" } else { "The scene's name" }, Size::Medium, true, TEXT);
                    self.field.draw(c, Rect::new(dr.x + 16, dr.y + 50, dr.w - 32, 32));
                }
            }
            for (bb, label) in [(Btn::Close, "Close"), (Btn::Ok, "OK"), (Btn::Cancel, "Cancel")] {
                if let Some(rr) = at(bb) {
                    button(c, rr, label, bb == Btn::Ok, true);
                }
            }
        }
    }

    pub fn on_press(&mut self, x: i32, y: i32, body: Rect) -> StudioAction {
        self.body = body;
        let btns = self.buttons(body);
        let hit = btns.iter().rev().find(|(_, r)| r.contains(x, y)).map(|b| b.0);
        if let Some(d) = self.dialog {
            match hit {
                Some(Btn::Close) | Some(Btn::Cancel) => self.dialog = None,
                Some(Btn::Ok) => self.text_done(),
                Some(Btn::Add(k)) => self.add_source(k),
                Some(Btn::Set(row, k)) => self.set(row as usize, k as usize),
                _ => {
                    if !self.dialog_rect(body, d).contains(x, y) {
                        self.dialog = None;
                    }
                }
            }
            return StudioAction::Redraw;
        }
        let l = self.layout(body);
        match hit {
            Some(Btn::Record) => self.toggle_record(),
            Some(Btn::Pause) => self.toggle_pause(),
            Some(Btn::Settings) if self.state == State::Ready => self.dialog = Some(Dialog::Settings),
            Some(Btn::Scene(k)) => self.switch_scene(k),
            Some(Btn::SceneAdd) => {
                let n = self.scenes.len() + 1;
                self.scenes.push(Scene { name: format!("Scene {}", n), sources: vec![Source::new(Kind::Screen, (0.0, 0.0, 1.0, 1.0))] });
                self.switch_scene(self.scenes.len() - 1);
            }
            Some(Btn::SceneDel) if self.scenes.len() > 1 => {
                self.scenes.remove(self.scene);
                self.scene = self.scene.min(self.scenes.len() - 1);
                self.selected = None;
                self.fade = None;
            }
            Some(Btn::SceneRename) => {
                self.field = TextField::any(&self.scenes[self.scene].name, 40, false).selected();
                self.dialog = Some(Dialog::Text(None));
            }
            Some(Btn::Src(i)) => self.selected = Some(i),
            Some(Btn::Eye(i)) => {
                if let Some(s) = self.scenes[self.scene].sources.get_mut(i) {
                    s.shown = !s.shown;
                }
                crate::uvc::CAMERA.lock().want = self.uses_camera();
            }
            Some(Btn::SrcAdd) => self.dialog = Some(Dialog::Add),
            Some(Btn::SrcDel) => {
                if let Some(i) = self.selected.take() {
                    if i < self.scenes[self.scene].sources.len() {
                        self.scenes[self.scene].sources.remove(i);
                    }
                }
            }
            Some(Btn::SrcUp) | Some(Btn::SrcDown) => {
                if let Some(i) = self.selected {
                    let n = self.scenes[self.scene].sources.len();
                    // (Up the list is nearer the front: later in the drawing order.)
                    let j = if hit == Some(Btn::SrcUp) { (i + 1).min(n - 1) } else { i.saturating_sub(1) };
                    self.scenes[self.scene].sources.swap(i, j);
                    self.selected = Some(j);
                }
            }
            Some(Btn::Opt(k)) => self.option(k as usize),
            Some(Btn::MicInput) => self.next_input(),
            Some(Btn::MicMute) => {
                self.mic_on = !self.mic_on;
                self.listen(true);
            }
            Some(Btn::DeskMute) => {
                self.desk_on = !self.desk_on;
                crate::hda::tap_on(self.desk_on);
            }
            Some(Btn::MicVol) | Some(Btn::DeskVol) => {
                let mic = hit == Some(Btn::MicVol);
                self.grab = Some(Grab::Vol(mic));
                self.on_drag(x, y, body);
            }
            _ => {
                // In the preview: pick what's under the pointer (the front first), then move or
                // size it by dragging.
                if l.pv.contains(x, y) {
                    let src = &self.scenes[self.scene].sources;
                    if let Some(i) = self.selected.filter(|&i| i < src.len()) {
                        let rr = frac_rect(src[i].at, l.pv);
                        if Rect::new(rr.x + rr.w - 14, rr.y + rr.h - 14, 18, 18).contains(x, y) {
                            self.grab = Some(Grab::Size(i));
                            return StudioAction::Redraw;
                        }
                    }
                    let picked = (0..src.len()).rev().find(|&i| src[i].shown && frac_rect(src[i].at, l.pv).contains(x, y));
                    self.selected = picked;
                    if let Some(i) = picked {
                        let (fx, fy) = ((x - l.pv.x) as f32 / l.pv.w as f32, (y - l.pv.y) as f32 / l.pv.h as f32);
                        self.grab = Some(Grab::Move(i, fx - src[i].at.0, fy - src[i].at.1));
                    }
                }
            }
        }
        StudioAction::Redraw
    }

    pub fn on_drag(&mut self, x: i32, y: i32, body: Rect) -> bool {
        let l = self.layout(body);
        let btns = self.buttons(body);
        match self.grab {
            Some(Grab::Vol(mic)) => {
                let Some(r) = btns.iter().find(|b| b.0 == if mic { Btn::MicVol } else { Btn::DeskVol }).map(|b| b.1) else { return false };
                let v = (((x - r.x) * 200 / r.w.max(1)).clamp(0, 200) as u32 + 2) / 5 * 5;
                if mic {
                    self.mic_vol = v;
                } else {
                    self.desk_vol = v;
                }
                true
            }
            Some(Grab::Move(i, ox, oy)) => {
                let (fx, fy) = ((x - l.pv.x) as f32 / l.pv.w as f32, (y - l.pv.y) as f32 / l.pv.h as f32);
                if let Some(s) = self.scenes[self.scene].sources.get_mut(i) {
                    // (Edges snap to the picture's edges.)
                    let snap = |v: f32, size: f32| if v.abs() < 0.015 { 0.0 } else if (v + size - 1.0).abs() < 0.015 { 1.0 - size } else { v };
                    s.at.0 = snap((fx - ox).clamp(-s.at.2 + 0.05, 0.95), s.at.2);
                    s.at.1 = snap((fy - oy).clamp(-s.at.3 + 0.05, 0.95), s.at.3);
                }
                true
            }
            Some(Grab::Size(i)) => {
                let (fx, fy) = ((x - l.pv.x) as f32 / l.pv.w as f32, (y - l.pv.y) as f32 / l.pv.h as f32);
                if let Some(s) = self.scenes[self.scene].sources.get_mut(i) {
                    let w = (fx - s.at.0).clamp(0.05, 2.0);
                    // Screens and cameras keep their shape.
                    let h = match s.kind {
                        Kind::Camera | Kind::Screen | Kind::Window(_) => w * s.at.3 / s.at.2.max(0.01),
                        _ => (fy - s.at.1).clamp(0.03, 2.0),
                    };
                    s.at.2 = w;
                    s.at.3 = h;
                }
                true
            }
            None => false,
        }
    }

    pub fn on_release(&mut self) -> bool {
        self.grab.take().is_some()
    }

    pub fn on_key(&mut self, sc: u8) -> Option<StudioAction> {
        if let Some(Dialog::Text(_)) = self.dialog {
            match self.field.on_key(sc) {
                TextEvent::Submit => self.text_done(),
                TextEvent::Cancel => self.dialog = None,
                _ => {}
            }
            return Some(StudioAction::Redraw);
        }
        if self.dialog.is_some() && sc == 0x01 {
            self.dialog = None;
            return Some(StudioAction::Redraw);
        }
        // Delete removes the selected thing.
        if sc == 0x53 && self.dialog.is_none() {
            if let Some(i) = self.selected.take() {
                if i < self.scenes[self.scene].sources.len() {
                    self.scenes[self.scene].sources.remove(i);
                }
                return Some(StudioAction::Redraw);
            }
        }
        None
    }

    fn text_done(&mut self) {
        let t = self.field.text.trim();
        if !t.is_empty() {
            match self.dialog {
                Some(Dialog::Text(Some(i))) => {
                    if let Some(s) = self.scenes[self.scene].sources.get_mut(i) {
                        s.text = String::from(t);
                    }
                }
                Some(Dialog::Text(None)) => self.scenes[self.scene].name = String::from(t),
                _ => {}
            }
        }
        self.dialog = None;
    }

    fn add_source(&mut self, k: u8) {
        let src = match k {
            0 => Source::new(Kind::Screen, (0.0, 0.0, 1.0, 1.0)),
            1 => {
                // The window in front that isn't the studio.
                let Some(&(app, _)) = self.windows.iter().rev().find(|(a, _)| *a != App::Studio) else {
                    self.say("Open the app to record first, then add its window");
                    self.dialog = None;
                    return;
                };
                Source::new(Kind::Window(app), (0.0, 0.0, 1.0, 1.0))
            }
            2 => Source::new(Kind::Camera, (0.70, 0.66, 0.27, 0.30)),
            3 => {
                let s = Source::new(Kind::Title, (0.05, 0.82, 0.5, 0.1));
                self.field = TextField::any(&s.text, 60, false).selected();
                self.scenes[self.scene].sources.push(s);
                let i = self.scenes[self.scene].sources.len() - 1;
                self.selected = Some(i);
                self.dialog = Some(Dialog::Text(Some(i)));
                return;
            }
            _ => Source::new(Kind::Colour, (0.0, 0.0, 1.0, 1.0)),
        };
        // A colour or the screen goes at the back; the rest in front.
        let list = &mut self.scenes[self.scene].sources;
        let i = if matches!(src.kind, Kind::Colour | Kind::Screen) {
            list.insert(0, src);
            0
        } else {
            list.push(src);
            list.len() - 1
        };
        self.selected = Some(i);
        self.dialog = None;
        crate::uvc::CAMERA.lock().want = self.uses_camera();
    }

    fn option(&mut self, k: usize) {
        let opts = self.options();
        let Some(label) = opts.get(k).cloned() else { return };
        let Some(i) = self.selected else { return };
        let windows = self.windows.clone();
        let Some(s) = self.scenes[self.scene].sources.get_mut(i) else { return };
        match label.as_str() {
            "Fill" => s.at = (0.0, 0.0, 1.0, 1.0),
            "Corner" => s.at = (0.70, 0.66, 0.27, 0.30),
            "Mirrored" | "Not mirrored" => s.mirror = !s.mirror,
            "Round" | "Square" => s.round = !s.round,
            "Text..." => {
                self.field = TextField::any(&s.text, 60, false).selected();
                self.dialog = Some(Dialog::Text(Some(i)));
            }
            "Other window" => {
                if let Kind::Window(app) = s.kind {
                    let apps: Vec<App> = windows.iter().map(|w| w.0).filter(|&a| a != App::Studio).collect();
                    if let Some(p) = apps.iter().position(|&a| a == app) {
                        s.kind = Kind::Window(apps[(p + 1) % apps.len()]);
                    } else if let Some(&a) = apps.first() {
                        s.kind = Kind::Window(a);
                    }
                }
            }
            l if TITLE_SIZES.iter().any(|t| t.0 == l) => s.size = (s.size + 1) % TITLE_SIZES.len(),
            l if COLOURS.iter().any(|c| c.0 == l) => s.colour = (s.colour + 1) % COLOURS.len(),
            _ => {}
        }
    }

    fn set(&mut self, row: usize, k: usize) {
        match row {
            0 => self.size = k,
            1 => self.quality = k,
            2 => self.rate = k,
            3 => self.pointer = k == 0,
            4 => self.clicks = k == 0,
            _ => self.gate = k == 1,
        }
    }

    /// The next microphone (Automatic, then each one there is).
    fn next_input(&mut self) {
        self.inputs = crate::hda::inputs();
        let mut keys = vec![crate::hda::AUTO];
        keys.extend(self.inputs.iter().map(|i| i.key));
        let p = keys.iter().position(|&k| k == self.mic_choice).unwrap_or(0);
        self.mic_choice = keys[(p + 1) % keys.len()];
        if self.mic_running {
            crate::hda::record_stop();
            self.mic_running = false;
        }
        self.mic_on = true;
        self.listen(true);
        if self.mic_choice != crate::hda::AUTO {
            if let Some(i) = self.inputs.iter().find(|i| i.key == self.mic_choice) {
                self.mic_name = i.name.clone();
            }
        }
    }
}

/// The sound sliders' width in the bottom bar `b`: 220, less on a narrow screen.
fn slider_w(b: Rect) -> i32 {
    (b.w - 330 - 176 - 84).clamp(70, 220)
}

struct Lay {
    pv: Rect,
    scenes: Rect,
    sources: Rect,
    bar: Rect,
}

/// A w x h picture fitted inside `r` (same shape, centred).
fn fit(w: i32, h: i32, r: Rect) -> Rect {
    if w <= 0 || h <= 0 || r.w <= 0 || r.h <= 0 {
        return r;
    }
    let (fw, fh) = if r.w as i64 * h as i64 > r.h as i64 * w as i64 { ((r.h as i64 * w as i64 / h as i64) as i32, r.h) } else { (r.w, (r.w as i64 * h as i64 / w as i64) as i32) };
    Rect::new(r.x + (r.w - fw) / 2, r.y + (r.h - fh) / 2, fw.max(1), fh.max(1))
}

fn frac_rect(at: (f32, f32, f32, f32), r: Rect) -> Rect {
    Rect::new(r.x + (at.0 * r.w as f32) as i32, r.y + (at.1 * r.h as f32) as i32, (at.2 * r.w as f32) as i32, (at.3 * r.h as f32) as i32)
}

fn panel(c: &mut Canvas, r: Rect, title: &str) {
    c.round_rect(r.x - 4, r.y - 4, r.w + 8, r.h + 4, 10, PANEL);
    c.text(r.x + 4, r.y + 4, title, Size::Small, true, DIM);
}

fn button(c: &mut Canvas, b: Rect, label: &str, on: bool, enabled: bool) {
    let bg = if !enabled { rgb(46, 49, 56) } else if on { crate::gfx::accent() } else { PANEL2 };
    c.round_rect(b.x, b.y, b.w, b.h, 7, bg);
    let fg = if enabled { TEXT } else { rgb(100, 106, 116) };
    c.text_centered(b.x + b.w / 2, b.y + (b.h - 16) / 2, label, Size::Small, true, fg);
}

/// A title as a picture: the words on a coloured band, a little see-through.
fn title_picture(text: &str, px: usize, colour: usize) -> Image {
    let face = crate::font::Face::SansBold;
    let tw = (crate::font::width(text, face, px as u16) as usize).max(1);
    let (pad_x, pad_y) = (px * 3 / 5, px * 2 / 5);
    let (w, h) = (tw + pad_x * 2, px * 13 / 10 + pad_y * 2);
    let mut c = Canvas::new(w, h);
    let bg = COLOURS[colour].1;
    c.fill_rect(0, 0, w as i32, h as i32, bg);
    let light = ((bg >> 16) & 0xFF) * 3 + ((bg >> 8) & 0xFF) * 6 + (bg & 0xFF) > 255 * 7;
    let fg = if light { rgb(20, 22, 28) } else { rgb(255, 255, 255) };
    c.text_face_wait((pad_x * 64) as i32, (pad_y + px) as i32, text, face, px as u16, fg);
    let px: Vec<u32> = c.px.iter().map(|&p| (p & 0x00FF_FFFF) | 0xEB00_0000).collect();
    Image { w, h, px, opaque: false }
}
