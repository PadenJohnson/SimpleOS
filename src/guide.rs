//! "Show me how": short guides, a few big steps each, for the things people most want to do
//! (photos from a phone, music, printing, a book read aloud, bigger text, a lost window,
//! turning off). Each step has a picture; "Show me" rings the real button on the screen, and
//! "Read this to me" reads the step aloud. It never opens by itself: it's in the
//! Applications menu.

use alloc::string::String;
use alloc::vec::Vec;

use crate::desktop::App;
use crate::gfx::{rgb, text_width, Canvas, Rect, Size};

const INK: u32 = rgb(32, 36, 44);
const DIM: u32 = rgb(108, 114, 126);
const PAGE: u32 = rgb(246, 247, 249);
const CARD: u32 = rgb(255, 255, 255);
const LINE: u32 = rgb(226, 229, 234);

/// Something on the real screen a step points at.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    /// An app's icon in the Applications menu (the menu opens).
    App(App),
    /// The taskbar's Bring all windows back button.
    Gather,
    /// The power button.
    Power,
}

/// A step's picture.
#[derive(Clone, Copy)]
enum Pic {
    /// A phone on a cable to the computer; with its "Allow" question.
    Phone,
    PhoneAllow,
    /// An app's icon, big, with its name (the Applications menu).
    Icon(App),
    /// A button, as it looks in the app.
    Button(&'static str),
    Printer,
    Songs,
    Controls,
    ReadingBar,
    /// Segmented buttons, one chosen.
    Choice(&'static [&'static str], usize),
    Lens,
    Pointer,
    Gather,
    Power,
}

struct Step {
    text: &'static str,
    pic: Pic,
    show: Option<Target>,
}

struct Guide {
    title: &'static str,
    about: &'static str,
    icon: Option<App>,
    steps: &'static [Step],
}

macro_rules! step {
    ($t:expr, $p:expr) => {
        Step { text: $t, pic: $p, show: None }
    };
    ($t:expr, $p:expr, $s:expr) => {
        Step { text: $t, pic: $p, show: Some($s) }
    };
}

static GUIDES: &[Guide] = &[
    Guide {
        title: "Look at the photos on your phone",
        about: "Copy them onto this computer",
        icon: Some(App::Import),
        steps: &[
            step!("Plug your phone into the computer with its charging cable.", Pic::Phone),
            step!("If the phone asks, tap Allow or Trust. On an Android phone, choose File transfer or Photos.", Pic::PhoneAllow),
            step!("Click the blue button at the bottom of the screen, then click Import.", Pic::Icon(App::Import), Target::App(App::Import)),
            step!("Click your phone in the list, then click Import new photos & videos.", Pic::Button("Import new photos & videos")),
            step!("When it's done, open Photos: your phone's photos are there.", Pic::Icon(App::Photos), Target::App(App::Photos)),
        ],
    },
    Guide {
        title: "Play music",
        about: "Songs on this computer, a USB drive or a CD",
        icon: Some(App::Music),
        steps: &[
            step!("Click the blue button at the bottom of the screen, then click Music.", Pic::Icon(App::Music), Target::App(App::Music)),
            step!("Click a song twice, quickly, to play it and the songs after it.", Pic::Songs),
            step!("The buttons at the bottom pause and play, and go to the next or the last song.", Pic::Controls),
            step!("The music goes on while you do other things. Close the Music window to stop it.", Pic::Icon(App::Music)),
        ],
    },
    Guide {
        title: "Print a photo",
        about: "On a printer plugged into this computer",
        icon: Some(App::Printers),
        steps: &[
            step!("Plug the printer into the computer with its USB cable, and switch it on.", Pic::Printer),
            step!("Open Photos: the blue button at the bottom of the screen, then Photos.", Pic::Icon(App::Photos), Target::App(App::Photos)),
            step!("Click the photo twice, quickly, to see it big.", Pic::Icon(App::Photos)),
            step!("Click Print at the top right. Choose the paper size and how many, then click Print.", Pic::Button("Print")),
        ],
    },
    Guide {
        title: "Have a book read to you",
        about: "Books read aloud, the pages turning by themselves",
        icon: Some(App::Books),
        steps: &[
            step!("Click the blue button at the bottom of the screen, then click Books.", Pic::Icon(App::Books), Target::App(App::Books)),
            step!("Click a book's cover to open it where you left off.", Pic::Icon(App::Books)),
            step!("Click Read aloud at the top. The words being read show at the bottom of the screen.", Pic::Button("Read aloud")),
            step!("The buttons there go back a sentence, pause, skip a sentence, or stop.", Pic::ReadingBar),
        ],
    },
    Guide {
        title: "Make things bigger and easier to see",
        about: "Bigger words, a bigger pointer, a magnifier",
        icon: Some(App::Settings),
        steps: &[
            step!("Click the blue button at the bottom of the screen, then click Settings.", Pic::Icon(App::Settings), Target::App(App::Settings)),
            step!("In Appearance, choose Large or Extra large, and turn on Bold text.", Pic::Choice(&["Normal", "Large", "Extra large"], 1)),
            step!("Colours: Stronger makes words darker. The Magnifier enlarges what's around the pointer (or press the Windows key and +).", Pic::Lens),
            step!("In Mouse, choose a bigger pointer. If you lose it, shake the mouse and it grows.", Pic::Pointer),
        ],
    },
    Guide {
        title: "Find a window that disappeared",
        about: "Bring every window back into view",
        icon: None,
        steps: &[
            step!("Click the two little windows in the taskbar at the bottom of the screen. Every window comes back to the middle.", Pic::Gather, Target::Gather),
            step!("An app's icon in the taskbar brings its window to the front. Click it again to tuck the window away.", Pic::Gather),
        ],
    },
    Guide {
        title: "Turn the computer off",
        about: "Or let it sleep",
        icon: None,
        steps: &[
            step!("Click the round button at the bottom right of the screen.", Pic::Power, Target::Power),
            step!("Click Shut down, then Shut down again. Your photos and work are already saved.", Pic::Power),
        ],
    },
];

pub enum GuideAction {
    None,
    Redraw,
    /// Ring something on the real screen.
    Show(Target),
    /// Read this aloud.
    Speak(String),
}

pub struct GuideApp {
    open: Option<usize>,
    step: usize,
}

impl GuideApp {
    pub fn new() -> GuideApp {
        GuideApp { open: None, step: 0 }
    }

    /// Opened from the menu: the list of guides.
    pub fn opened(&mut self) {
        self.open = None;
        self.step = 0;
    }

    // ---- layout ---------------------------------------------------------------------------

    fn card(r: Rect, k: usize) -> Rect {
        let cols = if r.w >= 900 { 2 } else { 1 };
        let w = ((r.w - 64 - (cols - 1) * 20) / cols).min(520);
        let x0 = r.x + (r.w - (w * cols + (cols - 1) * 20)) / 2;
        Rect::new(x0 + (k as i32 % cols) * (w + 20), r.y + 88 + (k as i32 / cols) * 104, w, 92)
    }
    fn back_btn(r: Rect) -> Rect {
        Rect::new(r.x + 20, r.y + 16, 150, 40)
    }
    fn prev_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w / 2 - 230, r.y + r.h - 76, 140, 52)
    }
    fn next_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w / 2 + 90, r.y + r.h - 76, 140, 52)
    }
    fn show_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w / 2 - 80, r.y + r.h - 76, 160, 52)
    }
    fn speak_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 20 - 190, r.y + 16, 190, 40)
    }
    fn pic_area(r: Rect) -> Rect {
        let top = r.y + 230;
        Rect::new(r.x + 40, top, r.w - 80, (r.y + r.h - 100 - top).max(80))
    }

    // ---- drawing ---------------------------------------------------------------------------

    pub fn draw(&self, c: &mut Canvas, r: Rect) {
        c.fill_rect(r.x, r.y, r.w, r.h, PAGE);
        match self.open {
            None => self.draw_list(c, r),
            Some(g) => self.draw_step(c, r, &GUIDES[g]),
        }
    }

    fn draw_list(&self, c: &mut Canvas, r: Rect) {
        c.text(r.x + 32, r.y + 22, "Show me how", Size::Large, true, INK);
        c.text(r.x + 32, r.y + 58, "Pick something to do. Each one is a few short steps.", Size::Small, false, DIM);
        for (k, g) in GUIDES.iter().enumerate() {
            let b = Self::card(r, k);
            c.shadow(b.x, b.y + 2, b.w, b.h, 14, 10, 30);
            c.round_rect(b.x, b.y, b.w, b.h, 14, CARD);
            let (ix, iy) = (b.x + 16, b.y + (b.h - 64) / 2);
            match g.icon {
                Some(a) => crate::icons::draw(c, a, ix, iy),
                None => help_icon(c, ix, iy),
            }
            let tw = b.w - 110;
            c.text(b.x + 96, b.y + 22, &crate::photos::ellipsize(g.title, tw, Size::Medium, true), Size::Medium, true, INK);
            c.text(b.x + 96, b.y + 52, &crate::photos::ellipsize(g.about, tw, Size::Small, false), Size::Small, false, DIM);
        }
    }

    fn draw_step(&self, c: &mut Canvas, r: Rect, g: &Guide) {
        let st = &g.steps[self.step.min(g.steps.len() - 1)];
        button(c, Self::back_btn(r), "< All guides", false);
        button(c, Self::speak_btn(r), "Read this to me", false);
        let title = crate::photos::ellipsize(g.title, r.w - 420, Size::Medium, true);
        c.text_centered(r.x + r.w / 2, r.y + 26, &title, Size::Medium, true, DIM);
        // Step dots.
        let n = g.steps.len() as i32;
        let dx = r.x + r.w / 2 - (n * 22) / 2;
        for k in 0..n {
            let on = k as usize == self.step;
            c.circle(dx + k * 22 + 11, r.y + 78, if on { 7 } else { 5 }, if on { crate::gfx::accent() } else { rgb(200, 206, 216) });
        }
        // The step, in big words.
        let head = alloc::format!("Step {} of {}", self.step + 1, n);
        c.text(r.x + 40, r.y + 100, &head, Size::Small, true, crate::gfx::accent());
        let mut y = r.y + 126;
        for line in wrap(st.text, r.w - 80, Size::Large) {
            c.text(r.x + 40, y, &line, Size::Large, false, INK);
            y += 40;
        }
        draw_pic(c, Self::pic_area(r), st.pic);
        if self.step > 0 {
            button(c, Self::prev_btn(r), "Back", false);
        }
        let last = self.step + 1 >= g.steps.len();
        button(c, Self::next_btn(r), if last { "Done" } else { "Next" }, true);
        if st.show.is_some() {
            button(c, Self::show_btn(r), "Show me", false);
        }
    }

    // ---- input -----------------------------------------------------------------------------

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect) -> GuideAction {
        let Some(g) = self.open else {
            for k in 0..GUIDES.len() {
                if Self::card(r, k).contains(x, y) {
                    kprintln!("guide: \"{}\"", GUIDES[k].title);
                    self.open = Some(k);
                    self.step = 0;
                    return GuideAction::Redraw;
                }
            }
            return GuideAction::None;
        };
        let guide = &GUIDES[g];
        let st = &guide.steps[self.step];
        if Self::back_btn(r).contains(x, y) {
            self.open = None;
            return GuideAction::Redraw;
        }
        if Self::speak_btn(r).contains(x, y) {
            return GuideAction::Speak(String::from(st.text));
        }
        if st.show.is_some() && Self::show_btn(r).contains(x, y) {
            return GuideAction::Show(st.show.unwrap());
        }
        if self.step > 0 && Self::prev_btn(r).contains(x, y) {
            self.step -= 1;
            return GuideAction::Redraw;
        }
        if Self::next_btn(r).contains(x, y) {
            if self.step + 1 >= guide.steps.len() {
                self.open = None;
            } else {
                self.step += 1;
            }
            return GuideAction::Redraw;
        }
        GuideAction::None
    }

    pub fn on_key(&mut self, sc: u8) -> GuideAction {
        let Some(g) = self.open else { return GuideAction::None };
        match sc {
            0x4D | 0x1C if self.step + 1 < GUIDES[g].steps.len() => self.step += 1,
            0x4B if self.step > 0 => self.step -= 1,
            0x0E => self.open = None,
            _ => return GuideAction::None,
        }
        GuideAction::Redraw
    }
}

fn wrap(text: &str, w: i32, size: Size) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let t = if cur.is_empty() { String::from(word) } else { alloc::format!("{} {}", cur, word) };
        if text_width(&t, size, false) <= w || cur.is_empty() {
            cur = t;
        } else {
            lines.push(core::mem::replace(&mut cur, String::from(word)));
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

fn button(c: &mut Canvas, b: Rect, label: &str, primary: bool) {
    c.round_rect(b.x, b.y, b.w, b.h, 10, if primary { crate::gfx::accent() } else { rgb(230, 233, 238) });
    let size = if b.h >= 50 { Size::Medium } else { Size::Small };
    c.text_centered(b.x + b.w / 2, b.y + (b.h - if b.h >= 50 { 20 } else { 16 }) / 2, label, size, true, if primary { rgb(255, 255, 255) } else { INK });
}

/// The guides' own icon: a question mark in a ring.
fn help_icon(c: &mut Canvas, x: i32, y: i32) {
    let bg = crate::icons::tile_color(crate::desktop::App::Guide);
    crate::icons::tile(c, x, y, crate::icons::tile_colors(crate::desktop::App::Guide));
    c.circle(x + 32, y + 32, 22, rgb(255, 255, 255));
    c.circle(x + 32, y + 32, 17, bg);
    c.text_centered(x + 32, y + 16, "?", Size::Large, true, rgb(255, 255, 255));
}

/// The icon the Applications menu and the taskbar show for "Show me how".
pub fn draw_icon(c: &mut Canvas, x: i32, y: i32) {
    help_icon(c, x, y);
}

/// The taskbar, small, with the blue Applications button (pointed at when `point_apps`).
fn mini_dock(c: &mut Canvas, cx: i32, y: i32, extra: Option<&dyn Fn(&mut Canvas, i32, i32)>, point_apps: bool) {
    let w = 220;
    let x = cx - w / 2;
    c.shadow(x, y + 3, w, 56, 18, 10, 50);
    c.round_rect(x, y, w, 56, 18, rgb(249, 250, 253));
    c.round_rect(x + 12, y + 8, 40, 40, 10, rgb(46, 124, 232));
    for row in 0..3 {
        for k in 0..3 {
            c.round_rect(x + 20 + k * 9, y + 16 + row * 9, 6, 6, 2, rgb(255, 255, 255));
        }
    }
    if let Some(f) = extra {
        f(c, x + 66, y + 8);
    }
    c.text(x + w - 92, y + 12, "10:30 AM", Size::Small, true, INK);
    c.text(x + w - 92, y + 30, "Tue, Dec 1", Size::Small, false, DIM);
    if point_apps {
        arrow_down(c, x + 32, y - 14);
    }
}

fn arrow_down(c: &mut Canvas, x: i32, tip_y: i32) {
    let col = rgb(240, 120, 30);
    c.fill_rect(x - 4, tip_y - 46, 8, 30, col);
    c.triangle([(x - 14, tip_y - 18), (x + 14, tip_y - 18), (x, tip_y)], col);
}

fn draw_pic(c: &mut Canvas, a: Rect, pic: Pic) {
    let (cx, cy) = (a.x + a.w / 2, a.y + a.h / 2);
    match pic {
        Pic::Phone | Pic::PhoneAllow => {
            // A computer on the left, a phone on the right, a cable between.
            let (mx, my) = (cx - 230, cy - 70);
            c.round_rect(mx, my, 220, 140, 10, rgb(60, 66, 78));
            c.round_rect(mx + 8, my + 8, 204, 124, 6, rgb(190, 214, 240));
            c.fill_rect(mx + 96, my + 140, 28, 20, rgb(60, 66, 78));
            c.round_rect(mx + 60, my + 158, 100, 10, 4, rgb(60, 66, 78));
            let (px, py) = (cx + 120, cy - 90);
            c.round_rect(px, py, 96, 180, 16, rgb(40, 44, 52));
            c.round_rect(px + 6, py + 14, 84, 150, 8, rgb(230, 236, 244));
            // The cable.
            let col = rgb(110, 116, 128);
            c.line_thick(mx + 220, my + 110, cx + 30, my + 150, 5, col);
            c.line_thick(cx + 30, my + 150, px + 48, py + 196, 5, col);
            c.fill_rect(px + 40, py + 178, 16, 18, col);
            if matches!(pic, Pic::PhoneAllow) {
                c.round_rect(px + 10, py + 50, 76, 72, 8, rgb(255, 255, 255));
                c.text_centered(px + 48, py + 58, "Trust?", Size::Small, true, INK);
                c.round_rect(px + 16, py + 86, 64, 26, 6, crate::gfx::accent());
                c.text_centered(px + 48, py + 91, "Allow", Size::Small, true, rgb(255, 255, 255));
            }
        }
        Pic::Icon(app) => {
            // The app's icon in a corner of the Applications menu, above the taskbar.
            let (bx, by) = (cx - 150, a.y);
            c.shadow(bx, by + 3, 300, 130, 14, 12, 40);
            c.round_rect(bx, by, 300, 130, 14, rgb(250, 251, 253));
            crate::icons::draw(c, app, cx - 32, by + 18);
            c.text_centered(cx, by + 92, app.name(), Size::Small, true, INK);
            c.round_rect_alpha(cx - 60, by + 10, 120, 108, 12, crate::gfx::accent(), 40);
            mini_dock(c, cx, (a.y + a.h - 60).max(by + 150), None, true);
        }
        Pic::Button(label) => {
            let w = text_width(label, Size::Medium, true) + 56;
            let b = Rect::new(cx - w / 2, cy - 30, w, 60);
            c.shadow(b.x, b.y + 3, b.w, b.h, 12, 12, 40);
            button(c, b, label, false);
            // The pointer, about to click it.
            pointer(c, cx + w / 2 - 24, cy + 6, 3);
        }
        Pic::Printer => {
            let (x, y) = (cx - 120, cy - 60);
            c.round_rect(x + 40, y - 30, 160, 50, 6, rgb(250, 250, 250));
            c.round_rect(x, y, 240, 110, 14, rgb(90, 96, 110));
            c.round_rect(x + 30, y + 80, 180, 50, 4, rgb(255, 255, 255));
            c.circle(x + 210, y + 26, 6, rgb(80, 220, 120));
            c.fill_rect(x + 50, y + 92, 140, 4, rgb(200, 204, 212));
            c.fill_rect(x + 50, y + 104, 100, 4, rgb(200, 204, 212));
        }
        Pic::Songs => {
            let (x, y, w) = (cx - 260, a.y, 520);
            c.round_rect(x, y, w, 4 * 44 + 16, 12, CARD);
            for k in 0..4 {
                let ry = y + 8 + k * 44;
                if k == 1 {
                    c.round_rect(x + 6, ry, w - 12, 40, 8, rgb(222, 236, 252));
                }
                let names = ["Morning Mood", "Clair de Lune", "The Entertainer", "Canon in D"];
                c.text(x + 24, ry + 12, names[k as usize], Size::Small, k == 1, INK);
                c.text(x + w - 70, ry + 12, ["2:51", "5:02", "3:14", "4:40"][k as usize], Size::Small, false, DIM);
                c.fill_rect(x + 16, ry + 42, w - 32, 1, LINE);
            }
            pointer(c, x + 190, y + 66, 3);
        }
        Pic::Controls => {
            let (x, y, w) = (cx - 200, cy - 40, 400);
            c.round_rect(x, y, w, 80, 16, CARD);
            let ink = INK;
            // Back, play/pause, next.
            c.triangle([(x + 120, y + 26), (x + 120, y + 54), (x + 100, y + 40)], ink);
            c.fill_rect(x + 96, y + 26, 4, 28, ink);
            c.circle(x + 200, y + 40, 28, crate::gfx::accent());
            c.fill_rect(x + 189, y + 27, 8, 26, rgb(255, 255, 255));
            c.fill_rect(x + 203, y + 27, 8, 26, rgb(255, 255, 255));
            c.triangle([(x + 280, y + 26), (x + 280, y + 54), (x + 300, y + 40)], ink);
            c.fill_rect(x + 300, y + 26, 4, 28, ink);
        }
        Pic::ReadingBar => {
            let (x, y, w) = (cx - 300, cy - 50, 600);
            c.shadow(x, y + 3, w, 100, 16, 14, 60);
            c.round_rect(x, y, w, 100, 16, CARD);
            for k in 0..4 {
                let (bx, by) = (x + 40 + k * 56, y + 50);
                c.circle(bx, by, 22, if k == 1 { crate::gfx::accent() } else { rgb(236, 239, 244) });
                let col = if k == 1 { rgb(255, 255, 255) } else { INK };
                match k {
                    0 => {
                        c.fill_rect(bx - 9, by - 8, 3, 16, col);
                        c.triangle([(bx + 8, by - 9), (bx + 8, by + 9), (bx - 5, by)], col);
                    }
                    1 => {
                        c.fill_rect(bx - 7, by - 9, 5, 18, col);
                        c.fill_rect(bx + 2, by - 9, 5, 18, col);
                    }
                    2 => {
                        c.triangle([(bx - 8, by - 9), (bx - 8, by + 9), (bx + 5, by)], col);
                        c.fill_rect(bx + 6, by - 8, 3, 16, col);
                    }
                    _ => c.round_rect(bx - 7, by - 7, 14, 14, 2, col),
                }
            }
            c.text(x + 270, y + 20, "Reading aloud", Size::Small, true, DIM);
            c.text(x + 270, y + 46, "It was a bright cold day in April...", Size::Medium, false, INK);
        }
        Pic::Choice(opts, sel) => {
            let widths: Vec<i32> = opts.iter().map(|o| text_width(o, Size::Medium, true) + 44).collect();
            let total: i32 = widths.iter().sum();
            let mut x = cx - total / 2;
            for (k, (o, w)) in opts.iter().zip(&widths).enumerate() {
                let on = k == sel;
                c.round_rect(x, cy - 26, *w, 52, 10, if on { crate::gfx::accent() } else { rgb(232, 235, 240) });
                c.text_centered(x + w / 2, cy - 10, o, Size::Medium, true, if on { rgb(255, 255, 255) } else { INK });
                x += w + 4;
            }
        }
        Pic::Lens => {
            // Small words, and a lens showing them big.
            c.text(cx - 260, cy - 8, "the small print", Size::Small, false, DIM);
            c.round_rect(cx - 40, cy - 70, 300, 140, 8, rgb(32, 40, 48));
            c.round_rect(cx - 36, cy - 66, 292, 132, 6, CARD);
            c.text(cx - 20, cy - 16, "small print", Size::Large, false, INK);
        }
        Pic::Pointer => {
            pointer(c, cx - 140, cy - 40, 2);
            pointer(c, cx - 30, cy - 50, 4);
            pointer(c, cx + 110, cy - 60, 6);
        }
        Pic::Gather => {
            let gather = |c: &mut Canvas, x: i32, y: i32| {
                c.round_rect(x, y, 40, 40, 10, rgb(234, 237, 242));
                c.round_rect(x + 7, y + 6, 18, 14, 3, rgb(150, 156, 168));
                c.round_rect(x + 14, y + 13, 18, 14, 3, INK);
                c.round_rect(x + 15, y + 17, 16, 9, 2, rgb(255, 255, 255));
            };
            mini_dock(c, cx, cy - 10, Some(&gather), false);
            arrow_down(c, cx - 110 + 86, cy - 24);
        }
        Pic::Power => {
            let (x, y) = (cx + 40, cy - 80);
            c.shadow(x - 160, y, 200, 140, 12, 12, 50);
            c.round_rect(x - 160, y, 200, 140, 12, CARD);
            for (k, l) in ["Sleep", "Restart", "Shut down"].iter().enumerate() {
                let iy = y + 8 + k as i32 * 44;
                if k == 2 {
                    c.round_rect(x - 154, iy, 188, 40, 8, crate::gfx::accent());
                }
                c.text(x - 136, iy + 12, l, Size::Small, true, if k == 2 { rgb(255, 255, 255) } else { INK });
            }
            c.round_rect(x, y + 156, 48, 48, 12, rgb(234, 237, 242));
            let (px, py) = (x + 24, y + 181);
            c.circle(px, py, 11, INK);
            c.circle(px, py, 8, rgb(234, 237, 242));
            c.fill_rect(px - 3, py - 13, 6, 8, rgb(234, 237, 242));
            c.round_rect(px - 1, py - 14, 3, 12, 1, INK);
        }
    }
}

/// The arrow pointer, `z` times its size, with its tip at (x, y).
fn pointer(c: &mut Canvas, x: i32, y: i32, z: i32) {
    let pts = [(0, 0), (0, 15), (4, 12), (6, 17), (9, 16), (7, 11), (11, 11)];
    let p = |k: usize| (x + pts[k].0 * z, y + pts[k].1 * z);
    // Black edge (drawn a little larger), white inside, as triangles from the tip.
    for k in 1..pts.len() - 1 {
        c.triangle([p(0), p(k), p(k + 1)], rgb(255, 255, 255));
    }
    for k in 0..pts.len() {
        let (a, b) = (p(k), p((k + 1) % pts.len()));
        c.line_thick(a.0, a.1, b.0, b.1, z.max(2) / 2 + 1, rgb(0, 0, 0));
    }
}
