//! Procedurally drawn app icons: a rounded tile with a gentle gradient and a white glyph;
//! folders show the apps in them.

use crate::desktop::App;
use crate::gfx::{mix, rgb, Canvas};

const WHITE: u32 = rgb(255, 255, 255);

/// Each app's tile: the colour at its top and at its bottom (a gentle gradient). Neighbours in
/// the Applications menu are given clearly different colours, and the glyphs differ too.
pub fn tile_colors(app: App) -> (u32, u32) {
    match app {
        App::Photos => (rgb(255, 170, 80), rgb(238, 80, 110)),
        App::PhotoFrame => (rgb(205, 150, 105), rgb(150, 95, 55)),
        App::Files => (rgb(95, 195, 255), rgb(25, 115, 225)),
        App::Import => (rgb(255, 205, 70), rgb(242, 145, 20)),
        App::Videos => (rgb(255, 100, 90), rgb(205, 35, 45)),
        App::Music => (rgb(255, 95, 165), rgb(200, 30, 115)),
        App::SoundEditor => (rgb(165, 120, 255), rgb(100, 60, 210)),
        App::Movie => (rgb(40, 170, 160), rgb(10, 100, 105)),
        App::Paint => (rgb(255, 255, 255), rgb(234, 237, 244)),
        App::Calendar => (rgb(255, 255, 255), rgb(232, 235, 242)),
        App::Clock => (rgb(70, 74, 88), rgb(22, 24, 30)),
        App::Contacts => (rgb(150, 210, 90), rgb(60, 150, 50)),
        App::Mail => (rgb(120, 160, 250), rgb(60, 90, 210)),
        App::Notes => (rgb(255, 230, 100), rgb(250, 188, 30)),
        App::Calculator => (rgb(255, 175, 60), rgb(240, 110, 10)),
        App::Viewer3d => (rgb(92, 104, 226), rgb(52, 58, 168)),
        App::Editor3d => (rgb(255, 150, 60), rgb(222, 88, 20)),
        App::Printers => (rgb(200, 120, 230), rgb(130, 55, 170)),
        App::Backup => (rgb(70, 130, 245), rgb(25, 60, 180)),
        App::Disks => (rgb(160, 178, 90), rgb(92, 112, 42)),
        App::Settings => (rgb(172, 180, 194), rgb(104, 113, 130)),
        App::Books => (rgb(210, 130, 70), rgb(150, 75, 35)),
        App::Encyclopedia => (rgb(255, 255, 255), rgb(234, 236, 242)),
        App::Guide => (rgb(40, 205, 225), rgb(0, 138, 170)),
        App::Writer => (rgb(80, 140, 245), rgb(30, 80, 190)),
        App::Documents => (rgb(60, 200, 120), rgb(20, 140, 70)),
        App::Pdf => (rgb(245, 85, 85), rgb(180, 30, 30)),
        App::TextEdit => (rgb(140, 150, 165), rgb(85, 95, 110)),
        App::Mines => (rgb(100, 130, 190), rgb(45, 70, 130)),
        App::Solitaire => (rgb(60, 180, 105), rgb(20, 110, 60)),
        App::FreeCell => (rgb(45, 160, 170), rgb(15, 95, 105)),
        App::Sudoku => (rgb(235, 185, 75), rgb(190, 128, 30)),
        App::Pinball => (rgb(245, 85, 95), rgb(180, 30, 50)),
        App::Shooter => (rgb(195, 85, 55), rgb(120, 40, 20)),
        App::Recorder => (rgb(255, 110, 100), rgb(205, 40, 70)),
        App::Camera => (rgb(86, 92, 108), rgb(32, 34, 42)),
    }
}

/// The colour in the middle of an app's tile (what its glyph's cut-outs and other places use).
pub fn tile_color(app: App) -> u32 {
    let (t, b) = tile_colors(app);
    mix(t, b, 128)
}

/// A 64 x 64 tile with rounded corners, a top-to-bottom gradient and a soft shadow.
pub fn tile(c: &mut Canvas, x: i32, y: i32, (top, bottom): (u32, u32)) {
    const R: i32 = 16;
    c.round_rect_alpha(x + 1, y + 3, 64, 64, R, 0, 40);
    c.round_rect_alpha(x, y + 1, 64, 64, R, 0, 30);
    for j in 0..64 {
        let col = mix(top, bottom, (j * 255 / 63) as u32);
        // How far in the rounded corners start on this row, with a smooth edge pixel.
        let d = if j < R { R - j } else if j >= 64 - R { j - (63 - R) } else { 0 };
        if d == 0 {
            c.fill_rect(x, y + j, 64, 1, col);
            continue;
        }
        for i in 0..R {
            let (dx, dy) = (R * 16 - (i * 16 + 8), (d - 1) * 16 + 8);
            let cov = (R * 16 - crate::gfx::isqrt(dx * dx + dy * dy) + 8).clamp(0, 16) as u32;
            if cov == 16 {
                c.fill_rect(x + i, y + j, 64 - 2 * i, 1, col);
                break;
            }
            if cov > 0 {
                c.blend(x + i, y + j, col, cov * 255 / 16);
                c.blend(x + 63 - i, y + j, col, cov * 255 / 16);
            }
        }
    }
    // A faint light along the top edge.
    c.fill_rect_alpha(x + R, y + 1, 64 - 2 * R, 1, WHITE, 60);
}

/// A folder in the Applications menu: a frosted tile with its first four apps, small.
fn folder(c: &mut Canvas, x: i32, y: i32, apps: &[App]) {
    tile(c, x, y, (rgb(236, 239, 246), rgb(206, 213, 226)));
    for (k, &a) in apps.iter().take(4).enumerate() {
        let img = image(Icon::App(a), 22);
        let (cx, cy) = (x + 8 + (k as i32 % 2) * 26, y + 8 + (k as i32 / 2) * 26);
        c.draw_image(&img, cx, cy);
    }
}

/// "Back" in the Games folder.
pub fn back(c: &mut Canvas, x: i32, y: i32) {
    tile(c, x, y, (rgb(165, 174, 188), rgb(110, 120, 136)));
    c.triangle([(x + 16, y + 32), (x + 34, y + 16), (x + 34, y + 48)], WHITE);
    c.fill_rect(x + 32, y + 27, 18, 10, WHITE);
}

/// Draw a 64x64 icon with its top-left at (x, y).
pub fn draw(c: &mut Canvas, app: App, x: i32, y: i32) {
    if app == App::Guide {
        crate::guide::draw_icon(c, x, y);
        return;
    }
    let bg = tile_color(app);
    tile(c, x, y, tile_colors(app));
    match app {
        App::Clock => {
            // A clock face at ten past ten.
            c.circle(x + 32, y + 32, 22, WHITE);
            c.circle(x + 32, y + 32, 19, rgb(245, 246, 250));
            for k in 0..12 {
                let a = core::f32::consts::PI * 2.0 * k as f32 / 12.0;
                let (px, py) = (x + 32 + (libm::sinf(a) * 16.0) as i32, y + 32 - (libm::cosf(a) * 16.0) as i32);
                c.circle(px, py, if k % 3 == 0 { 2 } else { 1 }, rgb(60, 64, 76));
            }
            c.line_thick(x + 32, y + 32, x + 23, y + 26, 3, rgb(40, 44, 56));
            c.line_thick(x + 32, y + 32, x + 43, y + 22, 2, rgb(40, 44, 56));
            c.circle(x + 32, y + 32, 3, rgb(230, 70, 60));
        }
        App::Editor3d => {
            // A cube's edges with its corners as points, one of them chosen, and an arrow.
            let p = |dx: i32, dy: i32| (x + 30 + dx, y + 34 + dy);
            let corners = [p(0, -18), p(16, -9), p(0, 0), p(-16, -9), p(-16, 9), p(0, 18), p(16, 9)];
            for (a, b) in [(0, 1), (1, 2), (2, 3), (3, 0), (3, 4), (4, 5), (5, 6), (6, 1), (2, 5)] {
                c.line_thick(corners[a].0, corners[a].1, corners[b].0, corners[b].1, 2, WHITE);
            }
            for (k, q) in corners.iter().enumerate() {
                c.circle(q.0, q.1, if k == 1 { 4 } else { 3 }, if k == 1 { rgb(255, 236, 120) } else { WHITE });
            }
            c.line_thick(x + 46, y + 25, x + 54, y + 13, 3, rgb(255, 236, 120));
            c.triangle([(x + 56, y + 9), (x + 50, y + 15), (x + 57, y + 17)], rgb(255, 236, 120));
        }
        App::Viewer3d => {
            // A cube seen from a corner: its top lit, one side in half shade, one in shade.
            let p = |dx: i32, dy: i32| (x + 32 + dx, y + 32 + dy);
            let quad = |c: &mut Canvas, q: [(i32, i32); 4], col: u32| {
                c.triangle([q[0], q[1], q[2]], col);
                c.triangle([q[0], q[2], q[3]], col);
            };
            quad(c, [p(0, -21), p(19, -10), p(0, 1), p(-19, -10)], WHITE);
            quad(c, [p(-19, -10), p(0, 1), p(0, 22), p(-19, 11)], rgb(205, 212, 255));
            quad(c, [p(0, 1), p(19, -10), p(19, 11), p(0, 22)], rgb(150, 162, 240));
        }
        App::Notes => {
            // A sticky note with lines on it, its corner turned up.
            c.round_rect(x + 14, y + 12, 36, 40, 3, rgb(255, 248, 200));
            for k in 0..4 {
                c.fill_rect(x + 19, y + 20 + k * 7, if k == 3 { 16 } else { 26 }, 2, rgb(200, 160, 40));
            }
            c.triangle([(x + 40, y + 52), (x + 50, y + 52), (x + 50, y + 42)], bg);
            c.triangle([(x + 40, y + 52), (x + 50, y + 42), (x + 40, y + 42)], rgb(240, 214, 120));
        }
        App::Contacts => {
            // A card with a person on it.
            c.round_rect(x + 12, y + 14, 40, 36, 5, WHITE);
            c.circle(x + 26, y + 27, 6, bg);
            c.round_rect(x + 17, y + 35, 18, 10, 5, bg);
            c.fill_rect(x + 38, y + 24, 10, 3, rgb(150, 200, 190));
            c.fill_rect(x + 38, y + 31, 10, 3, rgb(150, 200, 190));
            c.fill_rect(x + 38, y + 38, 7, 3, rgb(150, 200, 190));
        }
        App::Photos => {
            c.round_rect(x + 12, y + 16, 40, 32, 4, WHITE);
            c.fill_rect(x + 15, y + 19, 34, 26, bg);
            c.circle(x + 40, y + 26, 4, WHITE);
            c.triangle([(x + 15, y + 44), (x + 27, y + 28), (x + 39, y + 44)], WHITE);
            c.triangle([(x + 31, y + 44), (x + 39, y + 34), (x + 48, y + 44)], WHITE);
        }
        App::PhotoFrame => {
            // A framed picture on a little stand.
            c.triangle([(x + 26, y + 46), (x + 38, y + 46), (x + 32, y + 54)], WHITE);
            c.round_rect(x + 10, y + 12, 44, 36, 4, WHITE);
            c.fill_rect(x + 15, y + 17, 34, 26, rgb(120, 180, 230));
            c.circle(x + 41, y + 24, 4, rgb(255, 214, 90));
            c.triangle([(x + 15, y + 43), (x + 26, y + 27), (x + 37, y + 43)], rgb(70, 150, 90));
            c.triangle([(x + 29, y + 43), (x + 38, y + 32), (x + 49, y + 43)], rgb(50, 120, 70));
        }
        App::Backup => {
            // A circular arrow around a clock: copies kept over time.
            c.circle(x + 32, y + 33, 19, WHITE);
            c.circle(x + 32, y + 33, 15, bg);
            c.triangle([(x + 10, y + 33), (x + 32, y + 33), (x + 10, y + 52)], bg); // gap at lower left
            c.triangle([(x + 6, y + 30), (x + 20, y + 30), (x + 13, y + 40)], WHITE); // arrow head
            c.fill_rect(x + 31, y + 22, 3, 13, WHITE);
            c.fill_rect(x + 31, y + 32, 10, 3, WHITE);
        }
        App::Videos => {
            c.circle(x + 32, y + 32, 19, WHITE);
            c.circle(x + 32, y + 32, 16, bg);
            c.triangle([(x + 27, y + 22), (x + 27, y + 42), (x + 43, y + 32)], WHITE);
        }
        App::Music => crate::music::note(c, x + 34, y + 32, 64),
        App::SoundEditor => {
            // A waveform with a part of it chosen.
            c.round_rect(x + 30, y + 12, 16, 40, 3, rgb(90, 160, 235));
            let bars = [6, 14, 24, 34, 20, 30, 38, 26, 12, 22, 8];
            for (k, &h) in bars.iter().enumerate() {
                c.fill_rect(x + 9 + k as i32 * 4 + (k as i32 / 2) * 0, y + 32 - h / 2, 3, h, WHITE);
            }
        }
        App::Mines => {
            // A mine and a flag.
            c.circle(x + 26, y + 36, 12, WHITE);
            for (dx, dy) in [(16, 0), (0, 16), (12, 12), (12, -12)] {
                c.fill_rect(x + 26 - dx / 2 - 1, y + 36 - dy / 2 - 1, 3, 3, WHITE);
                c.fill_rect(x + 26 + dx / 2 - 1, y + 36 + dy / 2 - 1, 3, 3, WHITE);
            }
            c.circle(x + 22, y + 32, 3, bg);
            c.fill_rect(x + 44, y + 14, 3, 26, WHITE);
            c.triangle([(x + 47, y + 14), (x + 47, y + 26), (x + 58, y + 20)], rgb(240, 80, 70));
        }
        App::Solitaire | App::FreeCell => {
            // Two fanned cards.
            c.round_rect(x + 12, y + 14, 26, 36, 4, rgb(220, 226, 236));
            c.round_rect(x + 24, y + 18, 28, 38, 4, WHITE);
            let red = app == App::Solitaire;
            let col = if red { rgb(210, 40, 40) } else { rgb(30, 30, 34) };
            c.circle(x + 34, y + 33, 5, col);
            c.circle(x + 42, y + 33, 5, col);
            c.triangle([(x + 29, y + 35), (x + 47, y + 35), (x + 38, y + 46)], col);
        }
        App::Sudoku => {
            c.round_rect(x + 12, y + 12, 40, 40, 4, WHITE);
            for k in 1..3 {
                c.fill_rect(x + 12 + k * 13, y + 14, 2, 36, bg);
                c.fill_rect(x + 14, y + 12 + k * 13, 36, 2, bg);
            }
            c.text(x + 16, y + 14, "5", crate::gfx::Size::Small, true, bg);
            c.text(x + 42, y + 40, "9", crate::gfx::Size::Small, true, bg);
            c.text(x + 29, y + 27, "3", crate::gfx::Size::Small, true, rgb(40, 90, 200));
        }
        App::Shooter => {
            // A visor with a glowing slit, over a station corridor.
            c.triangle([(x + 8, y + 56), (x + 24, y + 30), (x + 24, y + 56)], rgb(110, 40, 20));
            c.triangle([(x + 56, y + 56), (x + 40, y + 30), (x + 40, y + 56)], rgb(110, 40, 20));
            c.round_rect(x + 14, y + 10, 36, 26, 10, WHITE);
            c.fill_rect(x + 18, y + 19, 28, 6, rgb(255, 150, 60));
            c.fill_rect(x + 24, y + 36, 16, 6, WHITE);
        }
        App::Writer => {
            // A page with a big "W" and lines of text.
            c.round_rect(x + 16, y + 10, 32, 44, 4, WHITE);
            let ink = bg;
            c.triangle([(x + 21, y + 17), (x + 25, y + 17), (x + 28, y + 33)], ink);
            c.triangle([(x + 25, y + 17), (x + 28, y + 33), (x + 31, y + 33)], ink);
            c.triangle([(x + 28, y + 33), (x + 31, y + 33), (x + 32, y + 20)], ink);
            c.triangle([(x + 32, y + 20), (x + 34, y + 33), (x + 31, y + 33)], ink);
            c.triangle([(x + 34, y + 33), (x + 37, y + 33), (x + 39, y + 17)], ink);
            c.triangle([(x + 37, y + 33), (x + 39, y + 17), (x + 43, y + 17)], ink);
            for k in 0..3 {
                c.fill_rect(x + 21, y + 39 + k * 5, if k == 2 { 14 } else { 22 }, 2, rgb(150, 170, 210));
            }
        }
        App::Pdf => {
            // A page with a folded corner and a "PDF" label.
            c.fill_rect(x + 16, y + 10, 24, 44, WHITE);
            c.fill_rect(x + 16, y + 20, 32, 34, WHITE);
            c.triangle([(x + 40, y + 10), (x + 40, y + 20), (x + 48, y + 20)], rgb(255, 200, 200));
            c.round_rect(x + 10, y + 30, 36, 16, 3, rgb(150, 20, 20));
            c.text_centered(x + 28, y + 30, "PDF", crate::gfx::Size::Small, true, WHITE);
        }
        App::TextEdit => {
            // A notepad: binding rings and lines.
            c.round_rect(x + 14, y + 12, 36, 42, 4, WHITE);
            for k in 0..4 {
                c.circle(x + 20 + k * 8, y + 12, 3, rgb(200, 205, 214));
                c.fill_rect(x + 20, y + 24 + k * 7, if k == 3 { 14 } else { 24 }, 2, bg);
            }
        }
        App::Calculator => {
            // A calculator: screen and a grid of keys.
            c.round_rect(x + 16, y + 10, 32, 44, 5, rgb(255, 255, 255));
            c.round_rect(x + 20, y + 14, 24, 9, 2, rgb(60, 60, 66));
            for row in 0..3 {
                for col in 0..3 {
                    let k = if col == 2 { rgb(255, 149, 0) } else { rgb(200, 204, 212) };
                    c.round_rect(x + 20 + col * 9, y + 27 + row * 8, 6, 6, 1, k);
                }
            }
        }
        App::Calendar => {
            // A calendar page: red band with rings, a big day number.
            c.round_rect(x + 10, y + 12, 44, 42, 6, rgb(255, 255, 255));
            c.round_rect(x + 10, y + 12, 44, 14, 6, rgb(214, 64, 64));
            c.fill_rect(x + 10, y + 20, 44, 6, rgb(214, 64, 64));
            c.round_rect(x + 20, y + 8, 4, 9, 2, rgb(90, 96, 106));
            c.round_rect(x + 40, y + 8, 4, 9, 2, rgb(90, 96, 106));
            c.text_face((x + 22) * 64, y + 49, "31", crate::font::Face::SansBold, 20, rgb(40, 44, 52));
        }
        App::Encyclopedia => {
            // A globe made of puzzle pieces: a grey ball with a W.
            c.circle(x + 32, y + 32, 22, rgb(70, 74, 82));
            c.circle(x + 32, y + 32, 20, rgb(236, 238, 242));
            c.fill_rect(x + 12, y + 31, 40, 2, rgb(190, 194, 200));
            c.fill_rect(x + 31, y + 12, 2, 40, rgb(190, 194, 200));
            c.text_face((x + 18) * 64, y + 41, "W", crate::font::Face::SerifBold, 26, rgb(40, 44, 52));
        }
        App::Books => {
            // An open book: two pages with lines of text, and a ribbon.
            c.round_rect(x + 8, y + 16, 24, 34, 3, rgb(255, 250, 240));
            c.round_rect(x + 32, y + 16, 24, 34, 3, rgb(255, 250, 240));
            c.fill_rect(x + 31, y + 16, 2, 34, rgb(214, 196, 170));
            for k in 0..5 {
                c.fill_rect(x + 12, y + 22 + k * 5, 16, 2, rgb(170, 150, 128));
                c.fill_rect(x + 36, y + 22 + k * 5, if k == 4 { 9 } else { 16 }, 2, rgb(170, 150, 128));
            }
            c.fill_rect(x + 46, y + 12, 5, 14, rgb(214, 54, 54));
        }
        App::Paint => {
            // A painter's palette with dots of colour, and a brush.
            c.circle(x + 30, y + 34, 20, rgb(236, 200, 150));
            c.circle(x + 38, y + 44, 6, rgb(255, 255, 255));
            for (dx, dy, col) in [(-10, -8, rgb(237, 28, 36)), (0, -12, rgb(255, 200, 0)), (10, -7, rgb(34, 177, 76)), (-12, 4, rgb(0, 122, 255)), (-4, 12, rgb(163, 73, 164))] {
                c.circle(x + 30 + dx, y + 34 + dy, 4, col);
            }
            for k in 0..14 {
                c.fill_rect(x + 40 + k, y + 22 - k, 3, 3, rgb(150, 100, 60));
            }
            c.circle(x + 40, y + 24, 3, rgb(60, 60, 70));
        }
        App::Pinball => {
            // A burger and a pinball: the diner table.
            c.round_rect(x + 12, y + 28, 36, 13, 6, rgb(226, 160, 80));
            for (dx, dy) in [(20, 32), (28, 31), (36, 33), (42, 31)] {
                c.fill_rect(x + dx, y + dy, 3, 2, rgb(255, 245, 210));
            }
            c.fill_rect(x + 11, y + 40, 38, 3, rgb(110, 200, 80));
            c.round_rect(x + 10, y + 43, 40, 6, 3, rgb(110, 60, 30));
            c.round_rect(x + 12, y + 49, 36, 6, 3, rgb(226, 160, 80));
            c.circle(x + 47, y + 17, 8, WHITE);
            c.circle(x + 44, y + 14, 3, rgb(200, 200, 230));
        }
        App::Movie => {
            // A film strip with a timeline under it.
            c.round_rect(x + 10, y + 12, 44, 28, 4, WHITE);
            for k in 0..5 {
                c.fill_rect(x + 14 + k * 8, y + 15, 4, 3, bg);
                c.fill_rect(x + 14 + k * 8, y + 34, 4, 3, bg);
            }
            c.triangle([(x + 28, y + 20), (x + 28, y + 32), (x + 38, y + 26)], bg);
            c.round_rect(x + 10, y + 45, 20, 7, 2, WHITE);
            c.round_rect(x + 33, y + 45, 21, 7, 2, WHITE);
            c.fill_rect(x + 40, y + 42, 2, 13, rgb(255, 214, 10));
        }
        App::Documents => {
            // A spreadsheet: a grid with a header row.
            c.round_rect(x + 12, y + 14, 40, 36, 4, WHITE);
            c.fill_rect(x + 12, y + 14, 40, 9, rgb(200, 235, 214));
            for k in 1..4 {
                c.fill_rect(x + 12 + k * 10, y + 14, 1, 36, bg);
            }
            for k in 1..4 {
                c.fill_rect(x + 12, y + 14 + k * 9, 40, 1, bg);
            }
        }
        App::Printers => {
            c.fill_rect(x + 22, y + 12, 20, 12, WHITE); // paper in
            c.round_rect(x + 12, y + 24, 40, 18, 4, WHITE); // body
            c.fill_rect(x + 20, y + 36, 24, 2, bg); // slot
            c.fill_rect(x + 22, y + 42, 20, 12, WHITE); // paper out
            c.fill_rect(x + 25, y + 45, 14, 2, bg);
            c.fill_rect(x + 25, y + 49, 10, 2, bg);
            c.circle(x + 46, y + 29, 2, bg);
        }
        App::Settings => {
            // A gear.
            let (cx, cy) = (x + 32, y + 32);
            for k in 0..8 {
                let a = core::f32::consts::PI * 2.0 * k as f32 / 8.0;
                let (tx, ty) = (cx + (libm::sinf(a) * 18.0) as i32, cy - (libm::cosf(a) * 18.0) as i32);
                c.circle(tx, ty, 6, WHITE);
            }
            c.circle(cx, cy, 18, WHITE);
            c.circle(cx, cy, 8, bg);
        }
        App::Files => {
            // A folder.
            c.round_rect(x + 12, y + 17, 18, 10, 3, WHITE);
            c.round_rect(x + 12, y + 22, 40, 26, 4, WHITE);
            c.fill_rect(x + 12, y + 28, 40, 2, bg);
        }
        App::Disks => {
            // A disk drive with its light, and a pie of used space.
            c.round_rect(x + 12, y + 34, 40, 16, 4, WHITE);
            c.circle(x + 44, y + 42, 2, bg);
            c.fill_rect(x + 17, y + 41, 16, 2, bg);
            c.circle(x + 32, y + 22, 10, WHITE);
            c.triangle([(x + 32, y + 22), (x + 32, y + 12), (x + 42, y + 22)], bg);
        }
        App::Import => {
            c.round_rect(x + 22, y + 22, 20, 32, 4, WHITE); // stick body
            c.fill_rect(x + 25, y + 10, 14, 12, WHITE); // connector
            c.fill_rect(x + 28, y + 13, 3, 4, bg);
            c.fill_rect(x + 33, y + 13, 3, 4, bg);
            c.triangle([(x + 26, y + 34), (x + 38, y + 34), (x + 32, y + 42)], bg); // arrow
            c.fill_rect(x + 30, y + 27, 4, 8, bg);
        }
        App::Recorder => {
            // A microphone on its stand.
            c.round_rect(x + 24, y + 10, 16, 28, 8, WHITE);
            for k in 0..3 {
                c.fill_rect(x + 27, y + 17 + k * 6, 10, 2, bg);
            }
            c.circle(x + 32, y + 33, 14, WHITE);
            c.circle(x + 32, y + 33, 11, bg);
            c.fill_rect(x + 17, y + 20, 30, 13, bg);
            c.round_rect(x + 24, y + 10, 16, 28, 8, WHITE);
            for k in 0..3 {
                c.fill_rect(x + 27, y + 17 + k * 6, 10, 2, bg);
            }
            c.fill_rect(x + 30, y + 46, 4, 7, WHITE);
            c.round_rect(x + 22, y + 52, 20, 4, 2, WHITE);
        }
        App::Camera => {
            // A camera: its body, the bump on top, the lens and the flash.
            c.round_rect(x + 10, y + 20, 44, 30, 6, WHITE);
            c.round_rect(x + 24, y + 14, 16, 8, 3, WHITE);
            c.circle(x + 32, y + 35, 11, bg);
            c.circle(x + 32, y + 35, 8, rgb(120, 180, 240));
            c.circle(x + 29, y + 32, 2, WHITE);
            c.fill_rect(x + 45, y + 24, 5, 3, bg);
        }
        App::Mail => {
            // An envelope: the body, and its flap as two lines meeting in the middle.
            c.round_rect(x + 10, y + 18, 44, 30, 4, WHITE);
            c.line_thick(x + 12, y + 21, x + 32, y + 36, 3, bg);
            c.line_thick(x + 52, y + 21, x + 32, y + 36, 3, bg);
        }
        App::Guide => {}
    }
}

/// Anything the menus and the dock show an icon for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    App(App),
    Games,
    Documents,
    Back,
}

pub fn draw_icon(c: &mut Canvas, icon: Icon, x: i32, y: i32) {
    match icon {
        Icon::App(a) => draw(c, a, x, y),
        Icon::Games => folder(c, x, y, &[App::Solitaire, App::Mines, App::Sudoku, App::Pinball]),
        Icon::Documents => folder(c, x, y, &[App::Writer, App::Documents, App::Pdf, App::TextEdit]),
        Icon::Back => back(c, x, y),
    }
}

/// An icon at `size` px (instead of 64), with its shadow, as an image with smooth transparent
/// edges. It's drawn once on black and once on white to recover the transparency, then shrunk.
pub fn image(icon: Icon, size: u32) -> crate::image::Image {
    const W: usize = 68;
    const H: usize = 70;
    let mut black = Canvas::new(W, H);
    let mut white = Canvas::new(W, H);
    white.px.fill(0xFF_FFFF);
    draw_icon(&mut black, icon, 0, 0);
    draw_icon(&mut white, icon, 0, 0);
    // Premultiplied ARGB at full size.
    let full: alloc::vec::Vec<[u32; 4]> = black
        .px
        .iter()
        .zip(&white.px)
        .map(|(&b, &w)| {
            let a = 255 - (((w >> 8) & 0xFF).saturating_sub((b >> 8) & 0xFF));
            [a, (b >> 16) & 0xFF, (b >> 8) & 0xFF, b & 0xFF]
        })
        .collect();
    let (dw, dh) = ((W as u32 * size).div_ceil(64) as usize, (H as u32 * size).div_ceil(64) as usize);
    let mut px = alloc::vec![0u32; dw * dh];
    for y in 0..dh {
        let (sy0, sy1) = (y * H / dh, ((y + 1) * H).div_ceil(dh).min(H));
        for x in 0..dw {
            let (sx0, sx1) = (x * W / dw, ((x + 1) * W).div_ceil(dw).min(W));
            let mut acc = [0u32; 4];
            let mut n = 0;
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let p = full[sy * W + sx];
                    for k in 0..4 {
                        acc[k] += p[k];
                    }
                    n += 1;
                }
            }
            let n = n.max(1);
            let a = acc[0] / n;
            let un = |v: u32| if a == 0 { 0 } else { (v / n * 255 / a).min(255) };
            px[y * dw + x] = a << 24 | un(acc[1]) << 16 | un(acc[2]) << 8 | un(acc[3]);
        }
    }
    crate::image::Image { w: dw, h: dh, px, opaque: false }
}

/// An empty list's message: the app's icon, a heading and a line beneath, centred on `cx`
/// from `y` down (about 150 pixels in all).
pub fn empty_state(c: &mut Canvas, app: App, cx: i32, y: i32, title: &str, line: &str, ink: u32, dim: u32) {
    draw(c, app, cx - 32, y);
    c.text_centered(cx, y + 84, title, crate::gfx::Size::Medium, true, ink);
    c.text_centered(cx, y + 118, line, crate::gfx::Size::Small, false, dim);
}
