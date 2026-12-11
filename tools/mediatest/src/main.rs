//! Host tests for Theos's media engine (src/media), compared with FFmpeg's results.
//!
//!   mediatest info <file>                      container, codecs, packet counts and times
//!   mediatest video <file> <ref.yuv> [frames]  decode every picture, compare with FFmpeg's
//!                                              yuv420p frames (ffmpeg -i f -f rawvideo -pix_fmt yuv420p ref.yuv)
//!   mediatest audio <file> <ref.raw>           decode the sound at 48 kHz stereo and compare with
//!                                              ffmpeg -i f -f s16le -ar 48000 -ac 2 ref.raw
//!   mediatest speed <file>                     decoding speed

extern crate alloc;

macro_rules! kprintln {
    ($($t:tt)*) => { println!($($t)*) };
}

#[path = "../../../src/video/bits.rs"]
#[allow(dead_code)]
pub mod bits;
#[path = "../../../src/video/tables.rs"]
pub mod tables;
#[path = "../../../src/video/h264d.rs"]
#[allow(dead_code)]
pub mod h264d;
#[path = "../../../src/video/h264cavlc.rs"]
pub mod h264cavlc;
#[path = "../../../src/video/h264cabac.rs"]
#[allow(dead_code)]
pub mod h264cabac;
#[path = "../../../src/video/h264.rs"]
#[allow(dead_code)]
pub mod h264;
#[path = "../../../src/video/aac.rs"]
#[allow(dead_code)]
pub mod aac;
#[path = "../../../src/video/mp4src.rs"]
#[allow(dead_code)]
pub mod mp4src;
#[path = "../../../src/video/mp4read.rs"]
#[allow(dead_code)]
pub mod mp4read;
#[path = "../../../src/video/avi.rs"]
#[allow(dead_code)]
pub mod avi;
#[path = "../../../src/math/mod.rs"]
#[allow(dead_code)]
mod math;
#[path = "../../../src/image.rs"]
#[allow(dead_code)]
pub mod image;
#[path = "../../../src/media/mod.rs"]
#[allow(dead_code)]
mod media;
#[path = "../../../src/imgfmt/mod.rs"]
mod imgfmt;

/// Stand-ins for the kernel's other cores (decoding on another core) and clock: the tests
/// decode on the calling thread.
mod smp {
    pub fn can_spawn() -> bool {
        false
    }
    pub fn spawn(t: Box<dyn FnOnce() + Send>) -> Result<(), Box<dyn FnOnce() + Send>> {
        Err(t)
    }
    pub fn sleep_on(_w: &core::sync::atomic::AtomicU64, _seen: u64) {}
    pub fn threads() -> usize {
        1
    }
    pub fn run(n: usize, f: &(dyn Fn(usize) + Sync)) {
        (0..n).for_each(f)
    }
}

/// A few threads for the work the kernel spreads over its cores (a picture's tile columns
/// in VP9): as tools/mathtest's. `MT_THREADS=1` decodes on the calling thread alone.
mod pool {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::{Condvar, Mutex, Once};

    struct Job {
        f: *const (dyn Fn(usize) + Sync),
        n: usize,
    }
    unsafe impl Send for Job {}
    static JOB: Mutex<(u64, Option<Job>)> = Mutex::new((0, None));
    static WAKE: Condvar = Condvar::new();
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    static DONE: AtomicUsize = AtomicUsize::new(0);
    static ACTIVE: AtomicUsize = AtomicUsize::new(0);
    static START: Once = Once::new();

    fn work(f: &(dyn Fn(usize) + Sync), n: usize) {
        loop {
            let i = NEXT.fetch_add(1, SeqCst);
            if i >= n {
                break;
            }
            f(i);
            DONE.fetch_add(1, SeqCst);
        }
    }

    pub fn run(n: usize, f: &(dyn Fn(usize) + Sync)) {
        START.call_once(|| {
            for _ in 0..3 {
                std::thread::spawn(|| {
                    let mut seen = 0;
                    loop {
                        let (f, n) = {
                            let mut g = JOB.lock().unwrap();
                            while g.0 == seen || g.1.is_none() {
                                seen = g.0.max(seen);
                                if g.1.is_none() {
                                    seen = g.0;
                                }
                                g = WAKE.wait(g).unwrap();
                            }
                            seen = g.0;
                            ACTIVE.fetch_add(1, SeqCst);
                            let j = g.1.as_ref().unwrap();
                            (j.f, j.n)
                        };
                        work(unsafe { &*f }, n);
                        ACTIVE.fetch_sub(1, SeqCst);
                    }
                });
            }
        });
        let f: &'static (dyn Fn(usize) + Sync) = unsafe { std::mem::transmute(f) };
        NEXT.store(0, SeqCst);
        DONE.store(0, SeqCst);
        {
            let mut g = JOB.lock().unwrap();
            g.0 += 1;
            g.1 = Some(Job { f, n });
        }
        WAKE.notify_all();
        work(f, n);
        while DONE.load(SeqCst) < n {
            std::hint::spin_loop();
        }
        JOB.lock().unwrap().1 = None;
        while ACTIVE.load(SeqCst) != 0 {
            std::hint::spin_loop();
        }
    }
}

/// The kernel's clock (how long decoding takes).
mod cpu {
    pub fn now_us() -> u64 {
        static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        T0.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64
    }
}

/// The kernel's module layout, for `crate::video::...` paths.
mod video {
    pub use super::{aac, avi, bits, h264d, mp4read, mp4src, tables};
}

use std::fs::File;
use std::io::{Read as _, Seek, SeekFrom};
use std::time::Instant;

fn reader(path: &str) -> (impl FnMut(u64, usize) -> Option<Vec<u8>>, u64) {
    let mut f = File::open(path).expect("can't open the file");
    let size = f.metadata().unwrap().len();
    (
        move |off: u64, len: usize| {
            f.seek(SeekFrom::Start(off)).ok()?;
            let mut buf = vec![0u8; len];
            let mut got = 0;
            while got < len {
                match f.read(&mut buf[got..]) {
                    Ok(0) => break,
                    Ok(n) => got += n,
                    Err(_) => return None,
                }
            }
            buf.truncate(got);
            Some(buf)
        },
        size,
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if std::env::var("MT_THREADS").map_or(true, |v| v != "1") {
        math::par::set_runner(pool::run, 4);
    }
    match args.get(1).map(|s| s.as_str()) {
        Some("info") => info(&args[2]),
        Some("video") => video(&args[2], &args[3], args.get(4).and_then(|s| s.parse().ok()).unwrap_or(usize::MAX)),
        Some("audio") => audio(&args[2], &args[3]),
        Some("native") => audio_native(&args[2], &args[3]),
        Some("alac") => alac_exact(&args[2], &args[3]),
        Some("speed") => speed(&args[2]),
        Some("seek") => seek(&args[2]),
        Some("mkheic") => mkheic(&args[2..]),
        Some("mkpsd") => mkpsd(&args[2], &args[3]),
        Some("mkico") => mkico(&args[2], &args[3], &args[4]),
        Some("image") => image_test(&args[2], args.get(3).map(|s| s.as_str())),
        Some("tags") => tags(&args[2]),
        _ => eprintln!("usage: mediatest info|video|audio|speed <file> ..."),
    }
}

/// What a song file says about itself (media::tags).
fn tags(path: &str) {
    let (mut read, size) = reader(path);
    let t = media::tags::read(&mut read, size);
    println!(
        "title {:?} | artist {:?} | album {:?} | album artist {:?} | year {:?} | track {:?} | disc {:?} | genre {:?} | comment {:?} | cover {}",
        t.title, t.artist, t.album, t.album_artist, t.year, t.track, t.disc, t.genre, t.comment,
        t.cover.as_ref().map(|c| format!("{} bytes", c.len())).unwrap_or_else(|| String::from("none"))
    );
}

fn info(path: &str) {
    let (mut read, size) = reader(path);
    let mut d = match media::open_demux(&mut read, size) {
        Ok(d) => d,
        Err(e) => return println!("can't open: {}", e),
    };
    let i = d.info();
    println!("duration {} ms", i.duration_ms);
    if let Some(v) = &i.video {
        println!("video {} {}x{} rot {}", v.codec.name(), v.width, v.height, v.rotation);
    }
    if let Some(a) = &i.audio {
        println!("audio {} {} Hz {} ch", a.codec.name(), a.rate, a.channels);
    }
    let (mut n, mut keys, mut bytes, mut first, mut last) = (0, 0, 0usize, None, 0i64);
    while let Some(p) = d.next_video(&mut read) {
        n += 1;
        keys += p.key as usize;
        bytes += p.data.len();
        if first.is_none() {
            first = p.pts;
        }
        last = p.pts.unwrap_or(last);
        if n <= 5 {
            println!("  v pts {:?} key {} {} bytes", p.pts, p.key, p.data.len());
        }
    }
    println!("video packets {} keys {} bytes {} first {:?} last {}", n, keys, bytes, first, last);
    let (mut n, mut bytes, mut last) = (0, 0usize, 0i64);
    while let Some(p) = d.next_audio(&mut read) {
        n += 1;
        bytes += p.data.len();
        last = p.pts.unwrap_or(last);
        if n <= 3 {
            println!("  a pts {:?} {} bytes", p.pts, p.data.len());
        }
    }
    println!("audio packets {} bytes {} last {}", n, bytes, last);
}

/// Decode all pictures in order (as playing does) and compare with FFmpeg's.
fn video(path: &str, reference: &str, max: usize) {
    let (mut read, size) = reader(path);
    let mut d = media::open_demux(&mut read, size).expect("open");
    let vi = d.info().video.as_ref().expect("no video");
    let mut dec = match media::dec::video(vi) {
        Ok(v) => v,
        Err(e) => return println!("no decoder: {}", e),
    };
    let refdata = std::fs::read(reference).unwrap_or_default();
    let mut frames: Vec<(media::dec::Pic, i64)> = Vec::new();
    let mut pending = std::collections::BinaryHeap::new();
    let t0 = Instant::now();
    let mut out = Vec::new();
    loop {
        let p = d.next_video(&mut read);
        match &p {
            Some(p) => {
                if !p.data.is_empty() {
                    pending.push(std::cmp::Reverse(p.pts.unwrap_or(0)));
                    dec.decode(&p.data);
                }
            }
            None => dec.flush(),
        }
        while let Some(pic) = dec.pop() {
            let pts = pending.pop().map(|r| r.0).unwrap_or(0);
            frames.push((pic, pts));
        }
        for f in frames.drain(..) {
            out.push(f);
        }
        if p.is_none() || out.len() >= max {
            break;
        }
    }
    let secs = t0.elapsed().as_secs_f64();
    println!("decoded {} pictures in {:.2} s ({:.1} fps)", out.len(), secs, out.len() as f64 / secs.max(1e-9));
    // MT_DUMP=<file>: also write the pictures as raw 4:2:0 (as FFmpeg's -pix_fmt yuv420p).
    if let Ok(name) = std::env::var("MT_DUMP") {
        let mut raw = Vec::new();
        for (pic, _) in &out {
            let media::dec::Pic::Yuv(f) = pic else { continue };
            let (cw, ch) = (f.width.div_ceil(2), f.height.div_ceil(2));
            for y in 0..f.height {
                raw.extend_from_slice(&f.y[(f.crop_y + y) * f.stride + f.crop_x..][..f.width]);
            }
            for plane in [&f.u, &f.v] {
                for y in 0..ch {
                    raw.extend_from_slice(&plane[(f.crop_y / 2 + y) * (f.stride / 2) + f.crop_x / 2..][..cw]);
                }
            }
        }
        std::fs::write(name, raw).unwrap();
    }
    let mut worst = f64::MAX;
    let mut sum = 0.0;
    let mut n = 0;
    let mut off = 0;
    for (k, (pic, _)) in out.iter().enumerate() {
        let media::dec::Pic::Yuv(f) = pic else { continue };
        let (w, h) = (f.width, f.height);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        // Pictures may change size (FFmpeg writes each at its own size with -noautoscale).
        let fs = w * h + 2 * cw * ch;
        let Some(r) = refdata.get(off..off + fs) else { break };
        off += fs;
        // Compare Y, U and V.
        let mut se = 0f64;
        for y in 0..h {
            for x in 0..w {
                let a = f.y[(f.crop_y + y) * f.stride + f.crop_x + x] as f64;
                let b = r[y * w + x] as f64;
                se += (a - b) * (a - b);
            }
        }
        let cs = f.stride / 2;
        for plane in 0..2 {
            let src = if plane == 0 { &f.u } else { &f.v };
            let base = w * h + plane * cw * ch;
            for y in 0..ch {
                for x in 0..cw {
                    let a = src[(f.crop_y / 2 + y) * cs + f.crop_x / 2 + x] as f64;
                    let b = r[base + y * cw + x] as f64;
                    se += (a - b) * (a - b);
                }
            }
        }
        let mse = se / fs as f64;
        let psnr = if mse == 0.0 { 99.0 } else { 10.0 * (255.0 * 255.0 / mse).log10() };
        if psnr < worst {
            worst = psnr;
        }
        let limit = if std::env::var("MT_WHERE").is_ok() { 98.0 } else { 30.0 };
        if psnr < limit && n < 400 {
            println!("  frame {} PSNR {:.1}", k, psnr);
            // MT_MB=x,y,frame: print that macroblock's luma differences (ours - FFmpeg's).
            if let Ok(spec) = std::env::var("MT_MB") {
                let v: Vec<usize> = spec.split(',').filter_map(|s| s.parse().ok()).collect();
                if v.len() == 3 && v[2] == k {
                    for y in v[1] * 16..v[1] * 16 + 16 {
                        let row: Vec<String> = (v[0] * 16..v[0] * 16 + 16).map(|x| format!("{:3}", f.y[(f.crop_y + y) * f.stride + f.crop_x + x] as i32 - r[y * w + x] as i32)).collect();
                        println!("    {}", row.join(""));
                    }
                }
            }
            // MT_WHERE=1: which macroblocks differ (luma), as a map: '.' same, '+' close, '#' wrong.
            if std::env::var("MT_WHERE").is_ok() && psnr < 90.0 {
                for my in 0..h.div_ceil(16) {
                    let mut line = String::new();
                    for mx in 0..w.div_ceil(16) {
                        let mut worst_px = 0f64;
                        for y in my * 16..(my * 16 + 16).min(h) {
                            for x in mx * 16..(mx * 16 + 16).min(w) {
                                let a = f.y[(f.crop_y + y) * f.stride + f.crop_x + x] as f64;
                                worst_px = worst_px.max((a - r[y * w + x] as f64).abs());
                            }
                        }
                        // Chroma ('c' when only chroma differs).
                        let mut chroma = false;
                        for plane in 0..2 {
                            let src = if plane == 0 { &f.u } else { &f.v };
                            let base = w * h + plane * (w / 2) * (h / 2);
                            for y in my * 8..(my * 8 + 8).min(h / 2) {
                                for x in mx * 8..(mx * 8 + 8).min(w / 2) {
                                    chroma |= src[(f.crop_y / 2 + y) * (f.stride / 2) + f.crop_x / 2 + x] != r[base + y * (w / 2) + x];
                                }
                            }
                        }
                        line.push(if worst_px == 0.0 { if chroma { 'c' } else { '.' } } else if worst_px < 8.0 { '+' } else { '#' });
                    }
                    println!("    {}", line);
                }
            }
        }
        sum += psnr;
        n += 1;
    }
    if n > 0 {
        println!("compared {} frames: average PSNR {:.2} dB, worst {:.2} dB", n, sum / n as f64, worst);
    }
}

fn audio(path: &str, reference: &str) {
    let (mut read, size) = reader(path);
    let mut e = match media::Engine::open(&mut read, size) {
        Ok(e) => e,
        Err(err) => return println!("can't open: {}", err),
    };
    if let Some(p) = &e.sound_problem {
        return println!("sound: {}", p);
    }
    let refdata: Vec<i16> = std::fs::read(reference).unwrap_or_default().chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
    let total = refdata.len() / 2;
    let t0 = Instant::now();
    let mut ours = Vec::with_capacity(refdata.len());
    let mut pos = 0u64;
    while (pos as usize) < total {
        let n = 2048.min(total - pos as usize);
        ours.extend(e.sound(&mut read, pos, n));
        pos += n as u64;
    }
    println!("decoded {:.2} s of sound in {:.2} s", total as f64 / 48000.0, t0.elapsed().as_secs_f64());
    // MEDIATEST_DUMP=<file>: also write what Theos decoded (48 kHz stereo s16le).
    if let Ok(out) = std::env::var("MEDIATEST_DUMP") {
        let bytes: Vec<u8> = ours.iter().flat_map(|s| s.to_le_bytes()).collect();
        std::fs::write(out, bytes).unwrap();
    }
    // Signal to noise, allowing a small time offset (resampling and decoder delay differ).
    let mut best = (f64::MIN, 0i64);
    let mut shifts: Vec<i64> = (-2400i64..=2400).step_by(8).collect();
    let mut refine = true;
    while let Some(shift) = shifts.pop() {
        if shifts.is_empty() && refine {
            refine = false;
            let b = best.1;
            shifts.extend(b - 8..=b + 8);
        }
        let (mut sig, mut noise) = (0f64, 0f64);
        for i in (4800..total.saturating_sub(4800)).step_by(7) {
            let j = i as i64 + shift;
            if j < 0 || j as usize >= total {
                continue;
            }
            for ch in 0..2 {
                let a = refdata[i * 2 + ch] as f64;
                let b = ours[j as usize * 2 + ch] as f64;
                sig += a * a;
                noise += (a - b) * (a - b);
            }
        }
        let snr = if noise == 0.0 { 99.0 } else { 10.0 * (sig / noise).log10() };
        if snr > best.0 {
            best = (snr, shift);
        }
    }
    println!("sound SNR {:.1} dB (best at an offset of {} samples)", best.0, best.1);
    let _ = std::fs::write(format!("{}.theos.raw", reference), ours.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>());
}

fn speed(path: &str) {
    let (mut read, size) = reader(path);
    let mut d = media::open_demux(&mut read, size).expect("open");
    let vi = d.info().video.as_ref().expect("no video");
    let mut dec = media::dec::video(vi).expect("decoder");
    let t0 = Instant::now();
    let mut n = 0;
    while let Some(p) = d.next_video(&mut read) {
        dec.decode(&p.data);
        while dec.pop().is_some() {
            n += 1;
        }
    }
    dec.flush();
    while dec.pop().is_some() {
        n += 1;
    }
    let s = t0.elapsed().as_secs_f64();
    println!("{} pictures in {:.2} s = {:.1} fps", n, s, n as f64 / s);
}

/// Jump around (as dragging the position does) and check the picture shown is the one
/// at or just before each time.
fn seek(path: &str) {
    let (mut read, size) = reader(path);
    let mut e = media::Engine::open(&mut read, size).expect("open");
    let dur = e.duration_ms;
    let times = [0, dur / 2, dur / 4, dur * 3 / 4, 1000, dur.saturating_sub(500), 40, dur / 3];
    for &t in &times {
        let t0 = Instant::now();
        let r = e.picture(&mut read, t, 64, 36, 2000, None);
        let ms = t0.elapsed().as_millis();
        match r {
            Some((id, _)) => {
                let shown = id / 1000;
                let ok = shown as i64 <= t as i64 + 1 && (t as i64 - shown as i64) < 100;
                println!("  at {:>6} ms: picture from {:>6} ms {} ({} ms)", t, shown, if ok { "ok" } else { "WRONG" }, ms);
            }
            None => println!("  at {:>6} ms: no picture", t),
        }
    }
}

/// Decode a photo with Theos's decoders; compare with an RGBA reference (FFmpeg) if given.
fn image_test(path: &str, reference: Option<&str>) {
    let bytes = std::fs::read(path).expect("read");
    let t0 = Instant::now();
    let r = image::decode(&bytes);
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let img = match r {
        Ok(i) => i,
        Err(e) => return println!("{:?}: can't decode: {}", image::sniff(&bytes), e),
    };
    println!("{:?} {}x{} opaque {} in {:.1} ms", image::sniff(&bytes), img.w, img.h, img.opaque, ms);
    if std::env::var("MT_PREVIEW").is_ok() {
        let t0 = Instant::now();
        match image::decode_preview(&bytes, 160) {
            Ok((p, (w, h))) => println!("preview {}x{} of {}x{} in {:.1} ms", p.w, p.h, w, h, t0.elapsed().as_secs_f64() * 1000.0),
            Err(e) => println!("preview failed: {}", e),
        }
    }
    if let Ok(name) = std::env::var("MT_PNG") {
        std::fs::write(name, image::encode_png(&img)).ok();
    }
    let Some(rf) = reference else { return };
    let refd = std::fs::read(rf).unwrap_or_default();
    if refd.len() != img.w * img.h * 4 {
        return println!("reference is {} bytes, expected {} ({}x{})", refd.len(), img.w * img.h * 4, img.w, img.h);
    }
    let (mut se, mut maxd, mut n) = (0f64, 0i32, 0usize);
    let mut alpha_diff = 0usize;
    for (i, p) in img.px.iter().enumerate() {
        let ours = [(p >> 16) as u8, (p >> 8) as u8, *p as u8];
        let a = (p >> 24) as u8;
        let rr = &refd[i * 4..i * 4 + 4];
        if (a as i32 - rr[3] as i32).abs() > 1 {
            alpha_diff += 1;
        }
        if a == 0 && rr[3] == 0 {
            continue;
        }
        for c in 0..3 {
            let d = ours[c] as i32 - rr[c] as i32;
            se += (d * d) as f64;
            maxd = maxd.max(d.abs());
            n += 1;
        }
    }
    let psnr = if se == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 * n as f64 / se).log10() };
    println!("PSNR {:.2} dB, max diff {}, alpha mismatches {}", psnr, maxd, alpha_diff);
}
include!("mkheic.rs");
include!("mkpsd.rs");

/// Decode the sound at its own rate (no resampling) and compare with
/// ffmpeg -i f -f s16le -ac 2 ref.raw (sample for sample, small offsets allowed).
/// Apple Lossless at full precision against FFmpeg's (`-f s32le`, all channels): lossless
/// means every sample the same.
fn alac_exact(path: &str, reference: &str) {
    let (mut read, size) = reader(path);
    let mut d = media::open_demux(&mut read, size).expect("open");
    let ai = d.info().audio.as_ref().expect("no sound");
    let media::ACodec::Alac { cookie } = &ai.codec else { return println!("not Apple Lossless: {}", ai.codec.name()) };
    let mut dec = media::alac::AlacDec::new(cookie, ai.rate).expect("settings");
    let refdata: Vec<i32> = std::fs::read(reference).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let shift = 32 - dec.bits();
    let (mut at, mut wrong, mut frames, mut bad_frames) = (0usize, 0usize, 0, 0);
    while let Some(p) = d.next_audio(&mut read) {
        frames += 1;
        let Some(n) = dec.frame_raw(&p.data) else {
            bad_frames += 1;
            continue;
        };
        let ch = dec.channels();
        // FFmpeg's order for 5.1: left, right, centre, low, back left, back right; ALAC's:
        // centre, left, right, back left, back right, low.
        let order: Vec<usize> = if ch.len() == 6 { vec![1, 2, 0, 5, 3, 4] } else { (0..ch.len()).collect() };
        for i in 0..n {
            for c in order.iter().map(|&k| &ch[k]) {
                // FFmpeg's samples are in the top bits of 32.
                if refdata.get(at).map(|&r| r >> shift) != Some(c[i]) {
                    if wrong < 5 {
                        println!("differs at sample {} (frame {}): {} vs FFmpeg {:?}", at, frames - 1, c[i], refdata.get(at).map(|&r| r >> shift));
                    }
                    wrong += 1;
                }
                at += 1;
            }
        }
    }
    println!("{} frames ({} unreadable), {} samples (FFmpeg {}), {} different", frames, bad_frames, at, refdata.len(), wrong);
}

fn audio_native(path: &str, reference: &str) {
    let (mut read, size) = reader(path);
    let mut d = media::open_demux(&mut read, size).expect("open");
    let ai = d.info().audio.as_ref().expect("no sound");
    let mut dec = match media::dec::audio(ai) {
        Ok(x) => x,
        Err(e) => return println!("sound: {}", e),
    };
    let mut ours: Vec<i16> = Vec::new();
    let t0 = Instant::now();
    while let Some(p) = d.next_audio(&mut read) {
        ours.extend(dec.decode(&p.data));
    }
    let refdata: Vec<i16> = std::fs::read(reference).unwrap_or_default().chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
    println!("decoded {} frames at {} Hz in {:.2} s (FFmpeg: {})", ours.len() / 2, dec.rate(), t0.elapsed().as_secs_f64(), refdata.len() / 2);
    let total = (refdata.len() / 2).min(ours.len() / 2);
    let mut best = (f64::MIN, 0i64);
    for shift in -2000i64..=2000 {
        let (mut sig, mut noise) = (0f64, 0f64);
        for i in 0..total {
            let j = i as i64 + shift;
            if j < 0 || j as usize >= ours.len() / 2 {
                continue;
            }
            for ch in 0..2 {
                let a = refdata[i * 2 + ch] as f64;
                let b = ours[j as usize * 2 + ch] as f64;
                sig += a * a;
                noise += (a - b) * (a - b);
            }
        }
        let snr = if noise == 0.0 { 99.0 } else { 10.0 * (sig / noise).log10() };
        if snr > best.0 {
            best = (snr, shift);
        }
    }
    let maxdiff = (0..total * 2).map(|i| {
        let j = i as i64 + best.1 * 2;
        if j < 0 || j as usize >= ours.len() { 0 } else { (refdata[i] as i32 - ours[j as usize] as i32).abs() }
    }).max().unwrap_or(0);
    println!("sound SNR {:.1} dB at offset {} (largest difference {})", best.0, best.1, maxdiff);
}
