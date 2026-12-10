//! `edittest layout <folder>`: one small window laid out once, in layout pixels, drawn three
//! ways at Settings > Size's Large (1.5 times) and Extra large (2 times): at its normal size and
//! enlarged as the screen enlarges the desktop today (nearest neighbour: every other pixel
//! doubled at 1.5 times), and drawn from its layout at the screen's own pixels (`gfx::Scaled`:
//! shapes by their distance, words from their outlines at the size they'll show). Writes
//! `layout.png` (the windows side by side) and `layout-zoom.png` (a corner and a word, each
//! pixel shown 6 times wide).

use crate::drive::png;
use crate::gfx::{rgb, Canvas, Scaled, Size};
use crate::math::geom::Units;

const W: i32 = 300;
const H: i32 = 190;
const BG: u32 = rgb(236, 239, 244);
const CARD: u32 = rgb(255, 255, 255);
const INK: u32 = rgb(28, 32, 42);
const DIM: u32 = rgb(104, 110, 124);
const BLUE: u32 = rgb(46, 134, 222);

/// The window as plain canvas calls, at normal size (as the apps draw today).
fn plain(c: &mut Canvas) {
    c.fill_rect(0, 0, W, H, BG);
    c.elevation(20, 20, 260, 150, 12, 3);
    c.round_rect(20, 20, 260, 150, 12, CARD);
    c.text(40, 34, "Garden plan", Size::Medium, true, INK);
    c.text(40, 62, "Tomatoes, beans, sweet peas", Size::Small, false, DIM);
    c.circle(56, 128, 16, BLUE);
    c.line_thick(48, 128, 64, 128, 2, CARD);
    c.round_rect(176, 112, 90, 34, 17, BLUE);
    c.text(204, 120, "Open", Size::Small, true, CARD);
}

/// The same layout drawn at device pixels.
fn scaled(s: &mut Scaled) {
    s.fill_rect(0, 0, W, H, BG);
    s.elevation(20, 20, 260, 150, 12, 3);
    s.round_rect(20, 20, 260, 150, 12, CARD);
    s.text(40, 34, "Garden plan", Size::Medium, true, INK);
    s.text(40, 62, "Tomatoes, beans, sweet peas", Size::Small, false, DIM);
    s.circle(56, 128, 16, BLUE);
    s.line(48, 128, 64, 128, 2.0, CARD);
    s.round_rect(176, 112, 90, 34, 17, BLUE);
    s.text(204, 120, "Open", Size::Small, true, CARD);
}

/// A canvas enlarged by `scale` halves as `screen.rs` does it (nearest neighbour).
fn enlarge(c: &Canvas, scale: usize) -> Canvas {
    let (w, h) = (c.w * scale / 2, c.h * scale / 2);
    let mut out = Canvas::new(w, h);
    for y in 0..h {
        let sy = (y * 2 / scale).min(c.h - 1);
        for x in 0..w {
            out.px[y * w + x] = c.px[sy * c.w + (x * 2 / scale).min(c.w - 1)];
        }
    }
    out
}

fn drawn(scale: u32) -> Canvas {
    let u = Units { scale };
    let mut c = Canvas::new(u.px(W) as usize, u.px(H) as usize);
    scaled(&mut Scaled { c: &mut c, u });
    c
}

/// Part of a canvas, each pixel shown `k` times wide and high.
fn zoom(c: &Canvas, x: usize, y: usize, w: usize, h: usize, k: usize) -> Canvas {
    let mut out = Canvas::new(w * k, h * k);
    for j in 0..h * k {
        for i in 0..w * k {
            out.px[j * w * k + i] = c.px[(y + j / k).min(c.h - 1) * c.w + (x + i / k).min(c.w - 1)];
        }
    }
    out
}

/// Pictures side by side (top-aligned), with a gap.
fn side_by_side(parts: &[&Canvas]) -> Canvas {
    let gap = 16;
    let w = parts.iter().map(|p| p.w + gap).sum::<usize>() + gap;
    let h = parts.iter().map(|p| p.h).max().unwrap_or(0) + 2 * gap;
    let mut out = Canvas::new(w, h);
    out.px.fill(rgb(60, 64, 72));
    let mut x0 = gap;
    for p in parts {
        for y in 0..p.h {
            out.px[(y + gap) * w + x0..(y + gap) * w + x0 + p.w].copy_from_slice(&p.px[y * p.w..(y + 1) * p.w]);
        }
        x0 += p.w + gap;
    }
    out
}

pub fn run(out: &str) {
    std::fs::create_dir_all(out).unwrap();
    let mut one = Canvas::new(W as usize, H as usize);
    plain(&mut one);
    // The vector drawing at normal size must be the plain one's equal (the same layout).
    let same = drawn(2);
    let (e3, v3, e4, v4) = (enlarge(&one, 3), drawn(3), enlarge(&one, 4), drawn(4));
    let sheet = side_by_side(&[&one, &e3, &v3, &e4, &v4]);
    png(&format!("{}/layout.png", out), sheet.w, sheet.h, &sheet.px);
    // The card's top-left corner and the word "Open", at 1.5 times, enlarged then drawn.
    let k = 6;
    let corner = |c: &Canvas| zoom(c, 26, 26, 24, 20, k);
    let word = |c: &Canvas| zoom(c, 300, 175, 72, 28, k);
    let zsheet = side_by_side(&[&corner(&e3), &corner(&v3), &word(&e3), &word(&v3)]);
    png(&format!("{}/layout-zoom.png", out), zsheet.w, zsheet.h, &zsheet.px);
    // How different the normal-size vector drawing is from the plain one (it should look the
    // same: shapes on whole pixels come out alike, words identical).
    let diff = one.px.iter().zip(&same.px).filter(|(a, b)| a != b).count();
    let most = one.px.iter().zip(&same.px).map(|(&a, &b)| (0..3).map(|k| ((a >> (8 * k)) & 255).abs_diff((b >> (8 * k)) & 255)).max().unwrap()).max().unwrap();
    println!("layout: normal size, the layout drawn by distance vs the plain calls: {} of {} pixels differ, by at most {} of 255", diff, one.px.len(), most);
    // The shadows alone: how much darkness each casts, plain and by distance.
    let shade = |draw: &dyn Fn(&mut Canvas)| -> (f64, u32) {
        let mut c = Canvas::new(W as usize, H as usize);
        c.fill_rect(0, 0, W, H, CARD);
        draw(&mut c);
        let dark: Vec<u32> = c.px.iter().map(|&p| 255 - (p & 255)).collect();
        (dark.iter().map(|&d| d as f64).sum::<f64>(), dark.iter().copied().max().unwrap_or(0))
    };
    // (On a white page, the window drawn over its shadow as on the screen.)
    let (old, old_max) = shade(&|c| {
        c.elevation(20, 20, 260, 150, 12, 3);
        c.round_rect(20, 20, 260, 150, 12, CARD);
    });
    let (new, new_max) = shade(&|c| {
        let mut s = Scaled { c, u: Units::NORMAL };
        s.elevation(20, 20, 260, 150, 12, 3);
        s.round_rect(20, 20, 260, 150, 12, CARD);
    });
    println!("layout: a window's shadow, plain {:.0} (darkest {}), by distance {:.0} (darkest {}): {:+.1}%", old, old_max, new, new_max, (new / old - 1.0) * 100.0);
    println!("layout: wrote {}/layout.png ({}x{}: normal | 1.5x enlarged | 1.5x drawn | 2x enlarged | 2x drawn) and layout-zoom.png", out, sheet.w, sheet.h);
}
