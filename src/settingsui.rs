//! The Settings window: a sidebar of sections (Appearance, Date & time, Display, Sound, Mouse,
//! Spelling, This PC, About), each a page of cards with switches, segmented buttons and
//! drop-down lists. Display has the two-screen arrangement, Sound where sound plays, and This
//! PC the processor, motherboard, memory and sensors, live. The desktop can open it at a
//! given page (its right-click menus do).
//!
//! Each page is laid out once per draw or click as a list of items (where, and what a click
//! does), so drawing and clicking always agree.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{mix, rgb, text_width, Canvas, Rect, Size};
use crate::settings::{days_in_month, weekday, Settings, ALIGNS_SIDE, ALIGNS_STACKED, BACKGROUNDS, POINTER_SIZES, DOUBLE_CLICK, VOICES, SPEECH_SPEEDS, COLOURS, MAGNIFIER, KIDS_CHOICES, NO_PIN, BREAKS, BEDTIMES, SAVERS, SAVER_WAIT, SCREENS, SIDES, SIZES, SLIDE_TIME, VOLUMES, SLEEP_WAIT, BRIGHTNESS, TONE_STEPS, NIGHT, WARMTH};
use crate::wallpaper::{CUSTOM, FIRST_PHOTO, PHOTOS};

const INK: u32 = rgb(32, 36, 44);
const DIM: u32 = rgb(108, 114, 126);
const OFF: u32 = rgb(232, 235, 240);
const LINE: u32 = rgb(226, 229, 234);
const PAGE_BG: u32 = rgb(246, 247, 249);
const SIDE_BG: u32 = rgb(238, 241, 245);
const SIDEBAR: i32 = 220;
const ROW: i32 = 60;

pub enum SettingsAction {
    None,
    /// Open the Voice Recorder.
    Recorder,
    Redraw,
    Change(Settings),
    SetClock { y: u16, mo: u8, d: u8, h: u8, mi: u8 },
    /// Restart in this resolution (None = the firmware's choice).
    Resolution(Option<(u32, u32)>),
    /// Open the Photo Frame app (more screensaver settings).
    Screensaver,
    /// Play the test sound through this output.
    TestSound(u32),
    /// The screen's brightness was set (per cent).
    Brightness(u8),
    /// Read a sample sentence in the chosen voice.
    TrySpeech,
    /// Choose the grown-up PIN (and then turn kids mode on, if `then_on`).
    KidsPin { then_on: bool },
    /// The people who use the computer (`people.rs`).
    People(PersonAct),
}

/// What Settings > People asks the desktop for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PersonAct {
    /// Someone new.
    Add,
    /// The name and picture of the person using the computer.
    Edit,
    /// Their own PIN: choose one, or none.
    Pin,
    NoPin,
    Remove(u32),
}

/// The sections in the sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Appearance,
    DateTime,
    Display,
    Sound,
    Mouse,
    Bluetooth,
    Spelling,
    Kids,
    People,
    ThisPc,
    About,
}

impl Page {
    pub const ALL: [Page; 11] = [Page::Appearance, Page::DateTime, Page::Display, Page::Sound, Page::Mouse, Page::Bluetooth, Page::Spelling, Page::Kids, Page::People, Page::ThisPc, Page::About];
    pub fn name(self) -> &'static str {
        match self {
            Page::Appearance => "Appearance",
            Page::DateTime => "Date & time",
            Page::Display => "Display",
            Page::Sound => "Sound",
            Page::Mouse => "Mouse & keyboard",
            Page::Bluetooth => "Bluetooth",
            Page::Spelling => "Spelling",
            Page::Kids => "Kids",
            Page::People => "People",
            Page::ThisPc => "This PC",
            Page::About => "About",
        }
    }
    fn blurb(self) -> &'static str {
        match self {
            Page::Appearance => "Background, text, colours",
            Page::DateTime => "Clock, date, time",
            Page::Display => "Screens, resolution",
            Page::Sound => "Speakers, reading aloud",
            Page::Mouse => "Pointer, clicks, keyboard layout",
            Page::Bluetooth => "Keyboards, mice, sound",
            Page::Spelling => "Language, your words",
            Page::Kids => "Kids mode, grown-up PIN",
            Page::People => "Who uses this computer",
            Page::ThisPc if crate::aml::latest().is_some_and(|p| p.has_battery()) => "Battery, CPU, memory",
            Page::ThisPc => "CPU, memory, sensors",
            Page::About => "Version, screen, graphics",
        }
    }
}

/// Drop-down lists.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Drop {
    Hour,
    Minute,
    Resolution,
    Saver,
    SaverWait,
    SlideTime,
    SleepWait,
    Bedtime,
    Refresh,
    Region,
    Town,
}

/// What a click on an item does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    None,
    /// Show (or put away) the list of keyboard layouts to choose from: the second layout's?
    LayoutList(bool),
    /// A layout chosen from that list (for the second layout, 0 is "None").
    LayoutPick(u8),
    Page(Page),
    BgPicker,
    Size(usize),
    Clock24(bool),
    ShowDate,
    /// Daylight saving time on or off.
    Dst,
    /// Show the previous (-1) or next (1) month in the date picker.
    Month(i32),
    Day(u8),
    Open(Drop),
    Pm(bool),
    SetClock,
    ResetClock,
    FrameApp,
    RecorderApp,
    PointerSize(usize),
    PointerDark(bool),
    ShakeFind,
    DblSpeed(usize),
    Kids,
    KidsApp(usize),
    KidsBreak(usize),
    KidsPin,
    Colours(usize),
    BoldText,
    Magnifier(usize),
    Night(usize),
    Warmth(usize),
    Accent(usize),
    Voice(usize),
    SpeechSpeed(usize),
    ReadNotices,
    NaturalVoice,
    TrySpeech,
    OneClick,
    Steady,
    /// The mouse's or the touchpad's speed set to this (1..=20), or (Slide) where the
    /// slider was clicked.
    PointerSpeed(u8),
    PadSpeed(u8),
    Slide(bool),
    PointerAccel,
    Scroll(usize),
    Spell(usize),
    Remove(usize),
    /// Two screens: how they're used, the main one, where the second is, how they line up.
    Screens(usize),
    MainScreen(usize),
    Where(usize),
    Align(usize),
    /// Sound: where it plays, a test sound, how loud.
    SoundOut(u32),
    TestSound(u32),
    Volume(u8),
    Bass(usize),
    Treble(usize),
    Voices,
    Even,
    /// Show the outputs with nothing connected too (or not).
    AllOutputs,
    Brightness(u8),
    LidSleep(bool),
    /// Bluetooth: look for devices, pair with one, forget one.
    BtSearch,
    BtPair([u8; 6]),
    BtForget([u8; 6]),
    DeepSleep(bool),
    /// People: someone new, one's own name and picture or PIN, removing someone (asked
    /// first, then done).
    Person(PersonAct),
    AskRemove(u32),
}

/// One thing on a page.
enum It {
    Card,
    Text { s: String, size: Size, bold: bool, col: u32 },
    Button { label: String, primary: bool, act: Act },
    /// One part of a segmented button; `ends`: (first, last).
    Seg { label: String, on: bool, ok: bool, ends: (bool, bool), act: Act },
    Toggle { on: bool, act: Act },
    Drop { label: String, act: Act },
    Day { label: String, sel: bool, today: bool, act: Act },
    BgPreview,
    Side { page: Page, on: bool },
    /// A screen in the picture of how the two are arranged: its name and resolution, whether
    /// it's the main one, and what it shows (0: the desktop, 1: the same as the main one,
    /// 2: nothing).
    Monitor { name: String, res: String, main: bool, shows: u8, act: Act },
    /// One of a set of choices (a round button).
    Radio { on: bool, act: Act },
    /// A row that can be clicked anywhere (not drawn).
    Hit { act: Act },
    /// A person's picture.
    Face { person: crate::people::Person },
    /// A slider of steps 1..=max at `value` (its act says which; a click sets the step under
    /// the pointer).
    Slider { value: u8, max: u8, act: Act },
}

impl It {
    fn act(&self) -> Act {
        match self {
            It::Button { act, .. } | It::Toggle { act, .. } | It::Drop { act, .. } | It::Day { act, .. } | It::Monitor { act, .. } | It::Radio { act, .. } | It::Hit { act } | It::Slider { act, .. } => *act,
            It::Seg { act, ok: true, .. } => *act,
            It::Side { page, .. } => Act::Page(*page),
            It::BgPreview => Act::BgPicker,
            _ => Act::None,
        }
    }
}

/// Builds a page top to bottom: cards holding rows of a label (and a line of help under
/// it) on the left and controls on the right.
struct Ui {
    items: Vec<(Rect, It)>,
    x: i32,
    w: i32,
    y: i32,
    card: usize,
}

impl Ui {
    fn text(&mut self, x: i32, y: i32, s: &str, size: Size, bold: bool, col: u32) {
        self.items.push((Rect::new(x, y, text_width(s, size, bold), 20), It::Text { s: String::from(s), size, bold, col }));
    }
    fn card(&mut self, title: &str) {
        self.text(self.x + 4, self.y, title, Size::Small, true, DIM);
        self.y += 28;
        self.card = self.items.len();
        self.items.push((Rect::new(self.x, self.y, self.w, 0), It::Card));
        self.y += 6;
    }
    fn end_card(&mut self) {
        let top = self.items[self.card].0.y;
        self.items[self.card].0.h = self.y + 6 - top;
        self.y += 6 + 26;
    }
    /// A row with a label (and help under it); returns where its controls go, from the right.
    fn row(&mut self, label: &str, help: &str, h: i32) -> Rect {
        let (x, y) = (self.x + 20, self.y);
        if !label.is_empty() {
            let ly = if help.is_empty() { y + (h - 20) / 2 } else { y + h / 2 - 21 };
            self.text(x, ly, label, Size::Small, true, INK);
            if !help.is_empty() {
                self.text(x, ly + 22, help, Size::Small, false, DIM);
            }
        }
        // A thin line between rows of a card.
        if self.items.len() > self.card + 1 && self.y > self.items[self.card].0.y + 8 {
            self.items.push((Rect::new(self.x + 20, y, self.w - 40, 1), It::Text { s: String::new(), size: Size::Small, bold: false, col: LINE }));
        }
        self.y += h;
        Rect::new(self.x + 20, y, self.w - 40, h)
    }
    /// A row with a label on the left and a value on the right.
    fn info(&mut self, label: &str, value: &str) {
        let row = self.row(label, "", ROW - 8);
        let room = row.w - text_width(label, Size::Small, true) - 40;
        let v = crate::photos::ellipsize(value, room.max(80), Size::Small, false);
        self.text(row.x + row.w - text_width(&v, Size::Small, false), row.y + (row.h - 20) / 2, &v, Size::Small, false, INK);
    }
    /// A row whose value is long: label, then the value, then a line of help under it.
    fn stacked(&mut self, label: &str, value: &str, help: &str) {
        let row = self.row("", "", ROW + 30);
        self.text(row.x, row.y + 12, label, Size::Small, true, INK);
        let v = crate::photos::ellipsize(value, row.w, Size::Small, false);
        self.text(row.x, row.y + 36, &v, Size::Small, false, INK);
        let h = crate::photos::ellipsize(help, row.w, Size::Small, false);
        self.text(row.x, row.y + 60, &h, Size::Small, false, DIM);
    }

    /// A label with a long value under it: on two lines where one isn't enough (broken
    /// between words; what's left after two is cut short). `help` is under a value that fits
    /// on one.
    fn stacked_long(&mut self, label: &str, value: &str, help: &str) {
        let row = self.row("", "", ROW + 30);
        self.text(row.x, row.y + 12, label, Size::Small, true, INK);
        let mut cut = value.len();
        while text_width(&value[..cut], Size::Small, false) > row.w {
            match value[..cut].rfind(' ') {
                Some(k) => cut = k,
                None => break,
            }
        }
        self.text(row.x, row.y + 36, &value[..cut], Size::Small, false, INK);
        let rest = value[cut..].trim_start();
        let (second, colour) = if rest.is_empty() { (help, DIM) } else { (rest, INK) };
        let second = crate::photos::ellipsize(second, row.w, Size::Small, false);
        self.text(row.x, row.y + 60, &second, Size::Small, false, colour);
    }

    fn button(&mut self, r: Rect, label: &str, primary: bool, act: Act) {
        self.items.push((r, It::Button { label: String::from(label), primary, act }));
    }
    /// Segmented buttons ending at the right edge of `row`.
    fn seg(&mut self, row: Rect, options: &[(&str, bool, bool, Act)]) {
        let widths: Vec<i32> = options.iter().map(|o| text_width(o.0, Size::Small, true) + 32).collect();
        let total: i32 = widths.iter().sum();
        let mut x = row.x + row.w - total;
        for (k, (o, w)) in options.iter().zip(&widths).enumerate() {
            let ends = (k == 0, k + 1 == options.len());
            self.items.push((Rect::new(x, row.y + (row.h - 36) / 2, *w, 36), It::Seg { label: String::from(o.0), on: o.1, ok: o.2, ends, act: o.3 }));
            x += w;
        }
    }
    fn drop(&mut self, r: Rect, label: &str, act: Act) {
        self.items.push((r, It::Drop { label: String::from(label), act }));
    }
    /// A drop-down at the right edge of `row`.
    fn drop_right(&mut self, row: Rect, w: i32, label: &str, act: Act) {
        self.drop(Rect::new(row.x + row.w - w, row.y + (row.h - 38) / 2, w, 38), label, act);
    }
    /// A slider of steps 1..=20 at the right edge of `row`, with a step down and a step up
    /// either side and the step written before it.
    fn speed_slider(&mut self, row: Rect, value: u8, pad: bool) {
        let step = |v: u8| if pad { Act::PadSpeed(v) } else { Act::PointerSpeed(v) };
        let y = row.y + (row.h - 32) / 2;
        let right = row.x + row.w;
        self.button(Rect::new(right - 32, y, 32, 32), "+", false, if value < 20 { step(value + 1) } else { Act::None });
        let track = Rect::new(right - 32 - 10 - 180, y, 180, 32);
        self.items.push((track, It::Slider { value, max: 20, act: Act::Slide(pad) }));
        self.button(Rect::new(track.x - 10 - 32, y, 32, 32), "-", false, if value > 1 { step(value - 1) } else { Act::None });
        // The step (the help line says the percent; the track's bigger mark is normal).
        let label = alloc::format!("{}", value);
        let lw = text_width(&label, Size::Small, true);
        self.text(track.x - 52 - lw, row.y + row.h / 2 - 9, &label, Size::Small, true, INK);
    }
}

pub struct SettingsApp {
    page: Page,
    /// Date and time being edited: year, month, day, hour, minute.
    t: (u16, u8, u8, u8, u8),
    edited: bool,
    /// The month shown in the date picker.
    month: (u16, u8),
    /// An open drop-down list and the box it drops from.
    open: Option<(Drop, Rect)>,
    /// The background chooser is open.
    bg_picker: bool,
    /// The region whose towns Date & time lists (None: the chosen town's).
    region: Option<usize>,
    /// The keyboard layouts are listed to choose from (Mouse & keyboard): for the second
    /// layout?
    pick_layout: Option<bool>,
    /// How far the page is scrolled.
    scroll: i32,
    /// Previews of the built-in photos, and of the user's own desktop picture.
    thumbs: Vec<crate::image::Image>,
    custom_thumb: Option<crate::image::Image>,
    /// Sound: show every output, not only what's connected.
    all_outputs: bool,
    /// People: "Remove" was clicked for this person (the button now asks to be sure).
    remove_ask: Option<u32>,
}

/// The resolutions offered: the PC's modes that are big enough for Theos's desktop.
fn res_modes() -> Vec<(u32, u32)> {
    let info = crate::display::INFO.lock().clone().unwrap_or_default();
    info.modes.into_iter().filter(|&m| crate::display::usable(m)).collect()
}

fn twelve(h: u8) -> u8 {
    if h % 12 == 0 {
        12
    } else {
        h % 12
    }
}

fn clock_label(h: u8, mi: u8, h24: bool) -> String {
    if h24 {
        format!("{:02}:{:02}", h, mi)
    } else {
        format!("{}:{:02} {}", twelve(h), mi, if h < 12 { "AM" } else { "PM" })
    }
}

const LONG_MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

impl SettingsApp {
    pub fn new() -> SettingsApp {
        let thumbs = PHOTOS.iter().filter_map(|p| crate::image::decode(p.2).ok()).collect();
        let mut s = SettingsApp { page: Page::Appearance, t: (2026, 1, 1, 0, 0), edited: false, month: (2026, 1), open: None, bg_picker: false, pick_layout: None, region: None, scroll: 0, thumbs, custom_thumb: None, all_outputs: false, remove_ask: None };
        s.reload_time();
        s
    }

    /// Start editing from the current clock (when the window opens).
    pub fn reload_time(&mut self) {
        let (y, mo, d) = crate::rtc::date();
        let (h, mi, _) = crate::rtc::time();
        self.t = (y, mo, d, h, mi);
        self.month = (y, mo);
        self.edited = false;
        self.bg_picker = false;
        self.open = None;
    }

    /// Show this page (the desktop's right-click menu), with the background chooser open
    /// if asked.
    pub fn show(&mut self, page: Page, bg_picker: bool) {
        self.page = page;
        self.scroll = 0;
        self.open = None;
        self.bg_picker = bg_picker;
    }

    /// The user's own desktop picture changed (None = there isn't one).
    pub fn set_custom_thumb(&mut self, img: Option<crate::image::Image>) {
        self.custom_thumb = img;
    }

    fn content(r: Rect) -> Rect {
        Rect::new(r.x + SIDEBAR, r.y, r.w - SIDEBAR, r.h)
    }

    // ---- layout -------------------------------------------------------------------------

    fn items(&self, r: Rect, s: &Settings, screen: (usize, usize), saved: bool) -> Vec<(Rect, It)> {
        let mut items: Vec<(Rect, It)> = Vec::new();
        // Sidebar.
        for (k, p) in Page::ALL.iter().enumerate() {
            items.push((Self::side_item(r, k), It::Side { page: *p, on: *p == self.page }));
        }
        let cr = Self::content(r);
        let w = (cr.w - 64).clamp(300, 780);
        let mut ui = Ui { items, x: cr.x + 32, w, y: cr.y + 76 - self.scroll, card: 0 };
        match self.page {
            Page::Appearance => self.appearance(&mut ui, s, screen),
            Page::DateTime => self.date_time(&mut ui, s),
            Page::Display => self.display(&mut ui, s),
            Page::Sound => self.sound(&mut ui, s),
            Page::Mouse => {
                ui.card("Pointer");
                let row = ui.row("Size", "A bigger arrow is easier to see and to follow", ROW + 8);
                let opts: Vec<(&str, bool, bool, Act)> = POINTER_SIZES.iter().enumerate().map(|(i, z)| (z.0, s.pointer == i, true, Act::PointerSize(i))).collect();
                ui.seg(row, &opts);
                let row = ui.row("Colour", "Black shows up better on light pictures and pages", ROW + 8);
                ui.seg(row, &[("White", !s.pointer_dark, true, Act::PointerDark(false)), ("Black", s.pointer_dark, true, Act::PointerDark(true))]);
                let row = ui.row("Shake to find it", "Move the mouse quickly from side to side and the pointer grows", ROW + 8);
                ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.shake_find, act: Act::ShakeFind }));
                ui.end_card();
                ui.card("Clicking");
                let row = ui.row("Open with one click", "Photos, songs, files and folders open with a single click", ROW + 8);
                ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.one_click, act: Act::OneClick }));
                let row = ui.row("Double-click speed", "How much time the second click may take", ROW + 8);
                let opts: Vec<(&str, bool, bool, Act)> = DOUBLE_CLICK.iter().enumerate().map(|(i, d)| (d.0, s.dbl_speed == i, true, Act::DblSpeed(i))).collect();
                ui.seg(row, &opts);
                let row = ui.row("Steady clicks", "A small wobble while clicking doesn't move or drag anything", ROW + 8);
                ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.steady, act: Act::Steady }));
                ui.end_card();
                ui.card("Mouse");
                let help = alloc::format!("{}% of the mouse's move{}", crate::settings::pointer_percent(s.pointer_speed), if s.pointer_speed == 10 { " (normal)" } else { "" });
                let row = ui.row("Pointer speed", &help, ROW + 8);
                ui.speed_slider(row, s.pointer_speed, false);
                let row = ui.row("Quicker moves go further", "A slow move for fine work, a quick one across the screen", ROW + 8);
                ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.pointer_accel, act: Act::PointerAccel }));
                let row = ui.row("Scrolling", "How far a notch of the wheel (or two fingers on a touchpad) goes", ROW + 8);
                let opts: Vec<(&str, bool, bool, Act)> = crate::settings::SCROLL_SPEEDS.iter().enumerate().map(|(i, m)| (m.0, s.scroll == i, true, Act::Scroll(i))).collect();
                ui.seg(row, &opts);
                ui.end_card();
                ui.card("Touchpad");
                let help = alloc::format!("{}% of a finger's move on a laptop's touchpad{}", crate::settings::pointer_percent(s.pad_speed), if s.pad_speed == 10 { " (normal)" } else { "" });
                let row = ui.row("Touchpad speed", &help, ROW + 8);
                ui.speed_slider(row, s.pad_speed, true);
                ui.end_card();
                ui.card("Keyboard");
                let names: Vec<&str> = crate::keys::layout_names().collect();
                let second = if s.keyboard2 == 0 { "None" } else { names.get(s.keyboard2 as usize - 1).copied().unwrap_or("None") };
                for (label, help, now, which) in [("Layout", "The country the keyboard is from", names.get(s.keyboard as usize).copied().unwrap_or(names[0]), false), ("Second layout", "Alt+Shift switches between the two", second, true)] {
                    let row = ui.row(label, help, ROW + 8);
                    let w = text_width(now, Size::Small, true) + 36;
                    ui.button(Rect::new(row.x + row.w - w, row.y + (row.h - 36) / 2, w, 36), now, self.pick_layout == Some(which), Act::LayoutList(which));
                }
                ui.row("Accents and AltGr", "Accent key first, then the letter. AltGr: right Alt", ROW + 8);
                ui.end_card();
                // The layouts to choose from, in the page (it scrolls): as many side by side as fit.
                if let Some(which) = self.pick_layout {
                    ui.card(if which { "Choose the second layout" } else { "Choose the layout" });
                    let all: Vec<&str> = if which { core::iter::once("None").chain(names.iter().copied()).collect() } else { names.clone() };
                    let chosen = if which { s.keyboard2 as usize } else { s.keyboard as usize };
                    let mut k = 0;
                    while k < all.len() {
                        let row = ui.row("", "", ROW - 12);
                        let cols = (row.w / 180).clamp(1, 4) as usize;
                        let w = (row.w - (cols as i32 - 1) * 8) / cols as i32;
                        for c in 0..cols.min(all.len() - k) {
                            ui.button(Rect::new(row.x + c as i32 * (w + 8), row.y + (row.h - 34) / 2, w, 34), all[k + c], k + c == chosen, Act::LayoutPick((k + c) as u8));
                        }
                        k += cols;
                    }
                    ui.end_card();
                }
                ui.card("Tips");
                ui.row("Right-click the desktop", "for quick ways to the background, display and other settings", ROW + 8);
                ui.row("Right-click a word marked in red", "for spelling suggestions (or press F7)", ROW + 8);
                ui.end_card();
            }
            Page::Spelling => self.spelling(&mut ui, s),
            Page::People => self.people(&mut ui),
            Page::Kids => {
                ui.card("Kids mode");
                let row = ui.row("Kids mode", "Only the apps below; nothing can be deleted or changed", ROW + 8);
                ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.kids, act: Act::Kids }));
                let row = ui.row("Grown-up PIN", "Four numbers that turn kids mode off (the padlock in the taskbar)", ROW + 8);
                let label = if s.kids_pin == NO_PIN { "Choose a PIN" } else { "Change the PIN" };
                let w = text_width(label, Size::Small, true) + 36;
                ui.button(Rect::new(row.x + row.w - w, row.y + (row.h - 36) / 2, w, 36), label, false, Act::KidsPin);
                ui.end_card();
                ui.card("Screen time");
                let row = ui.row("A break every", "Five minutes' rest, with a countdown", ROW + 8);
                let opts: Vec<(&str, bool, bool, Act)> = BREAKS.iter().enumerate().map(|(i, &(l, _))| (l, s.kids_break == i, true, Act::KidsBreak(i))).collect();
                ui.seg(row, &opts);
                let row = ui.row("Bedtime", "Then the computer goes to sleep until 6 in the morning", ROW + 8);
                let label = String::from(BEDTIMES[s.bedtime].0);
                ui.drop_right(row, 150, &label, Act::Open(Drop::Bedtime));
                ui.end_card();
                ui.card("Apps kids can use");
                for (i, (name, _)) in KIDS_CHOICES.iter().enumerate() {
                    let row = ui.row(name, "", ROW - 6);
                    ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.kids_apps & (1 << i) != 0, act: Act::KidsApp(i) }));
                }
                ui.end_card();
                ui.card("Always kept from kids");
                ui.row("Settings, Files, Disks, Import, Backup and Printers", "Deleting, renaming, moving or saving over photos, songs and documents", ROW + 8);
                ui.row("Shutting down and restarting", "The power button's menu only offers Sleep", ROW + 8);
                ui.end_card();
            }
            Page::Bluetooth => self.bluetooth(&mut ui),
            Page::ThisPc => self.this_pc(&mut ui),
            Page::About => {
                ui.card("Theos");
                let row = ui.row("Version", "", ROW);
                let v = crate::update::Build::current().label();
                ui.text(row.x + row.w - text_width(&v, Size::Small, false), row.y + 20, &v, Size::Small, false, INK);
                let row = ui.row("Screen", "", ROW);
                let info = crate::display::INFO.lock().clone().unwrap_or_default();
                let sc = format!("{} x {}", info.current.0.max(screen.0 as u32), info.current.1.max(screen.1 as u32));
                ui.text(row.x + row.w - text_width(&sc, Size::Small, false), row.y + 20, &sc, Size::Small, false, INK);
                let row = ui.row("Graphics", "", ROW);
                let g: Vec<String> = crate::gpu::GPUS.lock().iter().map(|g| g.name.clone()).collect();
                let g = if g.is_empty() { String::from("None found") } else { g.join(", ") };
                let g = crate::photos::ellipsize(&g, row.w - 120, Size::Small, false);
                ui.text(row.x + row.w - text_width(&g, Size::Small, false), row.y + 20, &g, Size::Small, false, INK);
                let row = ui.row("Settings", "", ROW);
                let note = if saved { "Saved in Theos storage, kept after a restart" } else { "Kept until the computer is turned off (no Theos storage yet)" };
                ui.text(row.x + row.w - text_width(note, Size::Small, false), row.y + 20, note, Size::Small, false, INK);
                ui.end_card();
            }
        }
        // In a narrow window a row's words stop short of its buttons (shortened with "...").
        let mut items = ui.items;
        let controls: Vec<Rect> = items
            .iter()
            .filter(|(_, it)| matches!(it, It::Button { .. } | It::Seg { .. } | It::Drop { .. } | It::Toggle { .. } | It::Radio { .. } | It::Monitor { .. } | It::Slider { .. }))
            .map(|(b, _)| *b)
            .collect();
        for (b, it) in items.iter_mut() {
            let It::Text { s, size, bold, .. } = it else { continue };
            if s.is_empty() {
                continue;
            }
            let limit = controls.iter().filter(|c| c.x > b.x && c.y < b.y + b.h && b.y < c.y + c.h).map(|c| c.x - 12).min();
            if let Some(lim) = limit {
                if b.x + b.w > lim {
                    *s = crate::photos::ellipsize(s, (lim - b.x).max(24), *size, *bold);
                    b.w = text_width(s, *size, *bold);
                }
            }
        }
        items
    }

    /// Where the sidebar's item `k` is: roomy (a name and a line under it), or closer
    /// together and names only when the window is short.
    fn side_item(r: Rect, k: usize) -> Rect {
        let n = Page::ALL.len() as i32;
        let pitch = ((r.h - 70 - 56) / n).clamp(30, 58);
        Rect::new(r.x + 12, r.y + 70 + k as i32 * pitch, SIDEBAR - 24, pitch - 6)
    }

    /// The page shows readings that change (the desktop redraws it every second).
    pub fn live(&self) -> bool {
        matches!(self.page, Page::ThisPc | Page::Sound) && !self.bg_picker
    }

    /// Where sound plays: Automatic, each jack and monitor (with a Test button), or every jack
    /// at once; and how loud.
    fn sound(&self, ui: &mut Ui, s: &Settings) {
        use crate::hda::{ALL_JACKS, AUTO};
        let outs = crate::hda::outputs();
        ui.card("Play sound through");
        if outs.is_empty() {
            ui.row("No sound device found", "Theos plays through the computer's jacks and the monitors on an NVIDIA graphics card", ROW + 8);
            ui.end_card();
            return;
        }
        // A row: the whole of it chooses; a Test button and a round button on the right.
        let choice = |ui: &mut Ui, label: &str, help: &str, key: u32| {
            let row = ui.row(label, help, ROW + 8);
            ui.items.push((row, It::Hit { act: Act::SoundOut(key) }));
            ui.button(Rect::new(row.x + row.w - 44 - 100, row.y + (row.h - 36) / 2, 90, 36), "Test", false, Act::TestSound(key));
            ui.items.push((Rect::new(row.x + row.w - 30, row.y + (row.h - 26) / 2, 26, 26), It::Radio { on: s.sound_out == key, act: Act::SoundOut(key) }));
        };
        let auto_help = match crate::hda::using() {
            Some((name, true)) => format!("Now: {}", name),
            _ => String::from("Headphones or speakers you plug in, else a monitor's speakers"),
        };
        choice(ui, "Automatic", &auto_help, AUTO);
        // What's connected: jacks with something plugged in, monitors and USB sound devices
        // (and the one chosen, connected or not). The rest on request.
        let connected = |o: &crate::hda::OutputInfo| o.monitor || o.usb || o.plugged == Some(true);
        let jacks = outs.iter().filter(|o| !o.monitor && !o.usb).count();
        let hidden = outs.iter().filter(|o| !connected(o) && o.key != s.sound_out).count() + (jacks > 1 && s.sound_out != ALL_JACKS) as usize;
        for o in outs.iter().filter(|o| self.all_outputs || connected(o) || o.key == s.sound_out) {
            let help = match o.plugged {
                Some(true) => format!("{}, plugged in", o.place),
                Some(false) => format!("{}, nothing plugged in", o.place),
                None => o.place.clone(),
            };
            choice(ui, &o.name, &help, o.key);
        }
        if jacks > 1 && (self.all_outputs || s.sound_out == ALL_JACKS) {
            choice(ui, "Every jack at once", "Speakers, headphones and the other jacks together", ALL_JACKS);
        }
        if hidden > 0 || self.all_outputs {
            let row = ui.row("", "", 52);
            let label = if self.all_outputs { String::from("Show only what's connected") } else { format!("Show every output ({} more)", hidden) };
            let w = text_width(&label, Size::Small, true) + 36;
            ui.button(Rect::new(row.x, row.y + 8, w, 36), &label, false, Act::AllOutputs);
        }
        ui.end_card();
        ui.card("Volume");
        let row = ui.row("How loud", "For everything Theos plays", ROW + 8);
        let opts: Vec<(&str, bool, bool, Act)> = VOLUMES.iter().map(|&(l, v)| (l, s.volume == v, true, Act::Volume(v))).collect();
        ui.seg(row, &opts);
        ui.end_card();
        // How it sounds (soundfx): for everything too.
        ui.card("How it sounds");
        let row = ui.row("Bass", "Low notes: drums, bass", ROW + 8);
        let opts: Vec<(&str, bool, bool, Act)> = TONE_STEPS.iter().enumerate().map(|(i, &(l, _))| (l, s.bass == i, true, Act::Bass(i))).collect();
        ui.seg(row, &opts);
        let row = ui.row("Treble", "High notes: cymbals, words", ROW + 8);
        let opts: Vec<(&str, bool, bool, Act)> = TONE_STEPS.iter().enumerate().map(|(i, &(l, _))| (l, s.treble == i, true, Act::Treble(i))).collect();
        ui.seg(row, &opts);
        let row = ui.row("Clearer voices", "Speech stands out from music and noise, in films and the radio", ROW + 8);
        ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.voices, act: Act::Voices }));
        let row = ui.row("Even out loud and quiet", "Quiet parts louder and loud ones softer, as a TV's night mode", ROW + 8);
        ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.even, act: Act::Even }));
        ui.end_card();
        // Microphones (and line in): what the Voice Recorder records from.
        let ins = crate::hda::inputs();
        ui.card("Microphones");
        if ins.is_empty() {
            ui.row("No microphone found", "A laptop's built-in one, one plugged into the microphone jack, or a USB one", ROW + 8);
        }
        for i in &ins {
            let help = match i.plugged {
                Some(true) => format!("{}, plugged in", i.place),
                Some(false) => format!("{}, nothing plugged in", i.place),
                None => i.place.clone(),
            };
            ui.row(&i.name, &help, ROW + 8);
        }
        let row = ui.row("Record something", "The Voice Recorder records from the microphone", ROW + 8);
        ui.button(Rect::new(row.x + row.w - 220, row.y + (row.h - 38) / 2, 220, 38), "Open Voice Recorder", false, Act::RecorderApp);
        ui.end_card();
        ui.card("Reading aloud");
        // The natural voice, and what's become of it.
        let (help, usable) = match crate::speak::natural_status() {
            crate::speak::Natural::Ready(n) => (format!("{} \u{b7} ready", n), true),
            crate::speak::Natural::Loading(n, p) => (format!("{} \u{b7} getting it ready ({}%)", n, p), true),
            crate::speak::Natural::Found(n, place) => (format!("{} \u{b7} in {}", n, place), true),
            crate::speak::Natural::Failed(n, why) => (format!("{} can't be used: {}", n, why), false),
            crate::speak::Natural::Missing => (String::from("None found: put a Piper voice (.onnx and .onnx.json) in the Voices folder"), false),
            crate::speak::Natural::Unknown => (String::from("Looking for one..."), true),
        };
        let help = if crate::smp::threads() < 2 { String::from("Needs a processor with two cores or more") } else { help };
        let row = ui.row("Natural voice", &help, ROW + 8);
        ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.natural_voice && usable, act: Act::NaturalVoice }));
        let row = ui.row(if s.natural_voice && usable { "Built-in voice" } else { "Voice" }, "When there's no natural voice. Books, the Encyclopedia and documents have a Read aloud button", ROW + 8);
        let opts: Vec<(&str, bool, bool, Act)> = VOICES.iter().enumerate().map(|(i, &l)| (l, s.voice == i, true, Act::Voice(i))).collect();
        ui.seg(row, &opts);
        let row = ui.row("Speed", "How quickly it reads", ROW + 8);
        let opts: Vec<(&str, bool, bool, Act)> = SPEECH_SPEEDS.iter().enumerate().map(|(i, &(l, _))| (l, s.speech_speed == i, true, Act::SpeechSpeed(i))).collect();
        ui.seg(row, &opts);
        let row = ui.row("Read notices aloud", "Messages at the bottom of the screen are read out too", ROW + 8);
        ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.read_notices, act: Act::ReadNotices }));
        let row = ui.row("Hear it", "A sentence in this voice", ROW + 8);
        ui.button(Rect::new(row.x + row.w - 110, row.y + (row.h - 36) / 2, 110, 36), "Try it", false, Act::TrySpeech);
        ui.end_card();
    }

    fn people(&self, ui: &mut Ui) {
        let (list, me) = crate::people::STATUS.lock().clone();
        ui.card("People who use this computer");
        if list.is_empty() {
            ui.row("Just one person so far", "To give each person a desktop of their own, start with your name and picture", ROW + 8);
            let row = ui.row("", "", ROW);
            ui.button(Rect::new(row.x, row.y + (row.h - 38) / 2, 230, 38), "Your name and picture", true, Act::Person(PersonAct::Edit));
            ui.end_card();
        } else {
            for p in &list {
                let you = p.id == me;
                let help = match (you, p.has_pin()) {
                    (true, true) => "You: your PIN is asked for when you're picked",
                    (true, false) => "You",
                    (false, true) => "Has a PIN",
                    (false, false) => "",
                };
                let row = ui.row("", "", ROW + 14);
                ui.items.push((Rect::new(row.x, row.y + 8, 52, 52), It::Face { person: p.clone() }));
                let name = crate::photos::ellipsize(&p.name, row.w - 400, Size::Small, true);
                ui.text(row.x + 66, row.y + if help.is_empty() { 26 } else { 15 }, &name, Size::Small, true, INK);
                if !help.is_empty() {
                    ui.text(row.x + 66, row.y + 38, help, Size::Small, false, DIM);
                }
                let by = row.y + (row.h - 36) / 2;
                if you {
                    let (pin_label, pin_act) = if p.has_pin() { ("No PIN", PersonAct::NoPin) } else { ("Choose a PIN", PersonAct::Pin) };
                    let w1 = text_width(pin_label, Size::Small, true) + 32;
                    ui.button(Rect::new(row.x + row.w - w1, by, w1, 36), pin_label, false, Act::Person(pin_act));
                    if p.has_pin() {
                        ui.button(Rect::new(row.x + row.w - w1 - 8 - 132, by, 132, 36), "Change PIN", false, Act::Person(PersonAct::Pin));
                    }
                    let x = row.x + row.w - w1 - 8 - if p.has_pin() { 140 } else { 0 };
                    ui.button(Rect::new(x - 172, by, 164, 36), "Name and picture", false, Act::Person(PersonAct::Edit));
                } else if p.id != 1 {
                    if self.remove_ask == Some(p.id) {
                        ui.button(Rect::new(row.x + row.w - 170, by, 170, 36), "Yes, remove", true, Act::Person(PersonAct::Remove(p.id)));
                    } else {
                        ui.button(Rect::new(row.x + row.w - 110, by, 110, 36), "Remove", false, Act::AskRemove(p.id));
                    }
                }
            }
            let row = ui.row("", "", ROW);
            ui.button(Rect::new(row.x, row.y + (row.h - 38) / 2, 170, 38), "Add a person", true, Act::Person(PersonAct::Add));
            ui.end_card();
        }
        ui.card("How it works");
        ui.row("With two or more people", "Theos asks \"Who's using the computer?\" when it starts", ROW + 8);
        ui.row("Switch person", "is in the power menu (bottom right): the open windows close", ROW + 8);
        ui.row("Each person's own", "Background, text size, pointer, colours, voice, kids mode", ROW + 8);
        ui.row("and their own", "Notes, contacts, calendar, favourite photos, places in books and videos, playlists", ROW + 8);
        ui.row("A PIN", "is asked for when the computer starts and when it wakes from sleep", ROW + 8);
        ui.row("Shared by everyone", "Photos, music, videos, documents; the screens, sound and network", ROW + 8);
        ui.row("A child", "can have kids mode on their desktop: give grown-ups a PIN", ROW + 8);
        ui.end_card();
    }

    fn bluetooth(&self, ui: &mut Ui) {
        let st = crate::bt::STATUS.lock().clone();
        ui.card("Bluetooth");
        let Some(st) = st else {
            ui.row("No Bluetooth adapter found", "Most laptops have one inside; a USB Bluetooth dongle works too", ROW + 8);
            ui.end_card();
            return;
        };
        let adapter = if st.adapter.is_empty() { String::from("Bluetooth adapter") } else { format!("{} Bluetooth adapter", st.adapter) };
        match &st.problem {
            Some(p) => ui.stacked(&adapter, "Not working", p),
            None if st.ready => ui.info(&adapter, "On: your devices can connect"),
            None => ui.info(&adapter, "Starting..."),
        }
        if let Some(m) = &st.message {
            ui.row(m, "", ROW);
        }
        ui.end_card();
        if !st.known.is_empty() {
            ui.card("Your devices");
            for (addr, name, connected) in &st.known {
                let sound = st.audio.iter().any(|a| a.0 == *addr);
                let help = if sound { "Connected: sound plays through it (Settings > Sound chooses)" } else if *connected { "Connected" } else { "Not connected: switch it on, or press a key, to reconnect" };
                let row = ui.row(name, help, ROW + 8);
                ui.button(Rect::new(row.x + row.w - 120, row.y + (row.h - 38) / 2, 120, 38), "Remove", false, Act::BtForget(*addr));
            }
            ui.end_card();
        }
        ui.card("Add a keyboard, mouse, headphones or speaker");
        let row = ui.row("Put it in pairing mode, then search", "Usually by holding its Bluetooth or Connect button until a light blinks", ROW + 8);
        let label = if st.searching { "Searching..." } else { "Search" };
        ui.button(Rect::new(row.x + row.w - 150, row.y + (row.h - 38) / 2, 150, 38), label, !st.searching, if st.ready && !st.searching { Act::BtSearch } else { Act::None });
        for f in st.found.iter().filter(|f| !st.known.iter().any(|k| k.0 == f.addr)) {
            let row = ui.row(&f.name, crate::bt::kind(f.class), ROW + 8);
            let busy = st.pairing.is_some_and(|p| p.0 == f.addr);
            ui.button(Rect::new(row.x + row.w - 120, row.y + (row.h - 38) / 2, 120, 38), if busy { "Pairing..." } else { "Pair" }, !busy, if busy { Act::None } else { Act::BtPair(f.addr) });
        }
        ui.end_card();
        ui.card("Not yet");
        ui.row("Headphones' own buttons and microphones", "Sound plays through Bluetooth headphones and speakers; their play and volume buttons and their microphones don't work yet", ROW + 8);
        ui.end_card();
    }

    fn this_pc(&self, ui: &mut Ui) {
        // A laptop's battery first: what people look for here.
        if let Some(p) = crate::aml::latest().filter(|p| p.has_battery()) {
            ui.card("Battery");
            ui.info("Charge", &crate::battery::status_text(&p));
            let present: Vec<&crate::battery::Battery> = p.batteries.iter().filter(|b| b.present).collect();
            for (i, b) in present.iter().enumerate() {
                let Some(info) = &b.info else { continue };
                let label = |what: &str| if present.len() > 1 { format!("{} (battery {})", what, i + 1) } else { String::from(what) };
                // Capacities as people see them on the box: Wh, or Ah for batteries that count charge.
                let amount = |v: u32| format!("{}.{} {}", v / 1000, v % 1000 / 100, if info.mwh { "Wh" } else { "Ah" });
                if present.len() > 1 {
                    if let Some(pc) = b.percent() {
                        ui.info(&label("Charge"), &format!("{}%", pc));
                    }
                }
                match (info.full, b.health()) {
                    (Some(f), Some(h)) => ui.info(&label("Health"), &format!("Holds {} when full: {}% of the {} it held new", amount(f), h, amount(info.design.unwrap_or(f)))),
                    (Some(f), None) => ui.info(&label("Holds"), &format!("{} when full", amount(f))),
                    _ => {}
                }
                if let Some(n) = info.cycles {
                    ui.info(&label("Charge cycles"), &format!("{}", n));
                }
                let name: Vec<&str> = [info.maker.as_str(), info.model.as_str(), info.chemistry.as_str()].into_iter().filter(|t| !t.is_empty()).collect();
                if !name.is_empty() {
                    ui.info(&label("Model"), &name.join(" "));
                }
            }
            ui.end_card();
        }
        let ghz = |mhz: u32| format!("{}.{:02} GHz", mhz / 1000, (mhz % 1000 + 5) / 10 % 100);
        let cpu = crate::cpu::info();
        let now = crate::cpu::latest();
        ui.card("Processor");
        ui.info("Name", if cpu.brand.is_empty() { "Not named by the processor" } else { &cpu.brand });
        let n = |k: u32, one: &str, many: &str| format!("{} {}", k, if k == 1 { one } else { many });
        let used = crate::smp::threads() as u32;
        let use_note = if used >= cpu.threads { String::from("Theos uses them all") } else if used > 1 { format!("Theos uses {}", used) } else { String::from("Theos uses one") };
        // Hybrid processors: performance and efficiency cores.
        let cores = match crate::cpu::core_kinds() {
            Some((p, e)) => format!("{} performance + {} efficiency cores", p, e),
            None => n(cpu.cores, "core", "cores"),
        };
        ui.info("Cores", &format!("{}, {} ({})", cores, n(cpu.threads, "thread", "threads"), use_note));
        let base = cpu.base_mhz.unwrap_or(cpu.tsc_mhz);
        let boost = cpu.boost_mhz.filter(|&b| b > base).map(|b| format!(", boost up to {}", ghz(b))).unwrap_or_default();
        let speed = match now.mhz {
            Some(m) => format!("{} while busy (base {}{})", ghz(m), ghz(base), boost),
            None => format!("Base {}{}", ghz(base), boost),
        };
        ui.info("Speed", &speed);
        // How the speed is set (Theos, the processor itself, or the firmware's as it was).
        if let Some(how) = crate::cpuspeed::summary() {
            ui.info("Speed control", &how);
        }
        if let Some(t) = now.temp {
            let mut v = crate::cpu::celsius(t);
            for &(c, t) in &now.ccd {
                v.push_str(&format!(", chiplet {}: {}", c + 1, crate::cpu::celsius(t)));
            }
            if cpu.intel {
                v.push_str(" (the hottest core)");
            }
            ui.info("Temperature", &v);
        }
        if let Some(mw) = now.mw {
            ui.info("Power", &format!("{}.{} W for the whole package", mw / 1000, mw % 1000 / 100));
        }
        ui.info("Vector unit", &crate::cpu::simd_text());
        ui.end_card();
        if let Some(b) = crate::smbios::get() {
            let join = |parts: &[&str]| parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" ");
            ui.card("Motherboard");
            let model = join(&[&b.board_maker, &b.board_product]);
            let model = if model.is_empty() { join(&[&b.system_maker, &b.system_product]) } else { model };
            ui.info("Model", if model.is_empty() { "Not named by the firmware" } else { &model });
            let bios = join(&[&b.bios_vendor, &b.bios_version]);
            ui.info("BIOS", &if b.bios_date.is_empty() { bios } else { format!("{}, {}", bios, b.bios_date) });
            if !b.socket.is_empty() {
                ui.info("Processor socket", &b.socket);
            }
            ui.end_card();
            let fitted: Vec<&crate::smbios::Dimm> = b.dimms.iter().filter(|d| d.mib > 0).collect();
            if !fitted.is_empty() {
                ui.card("Memory");
                let total: u64 = fitted.iter().map(|d| d.mib).sum();
                let slots = b.dimms.len();
                ui.info("Installed", &format!("{} GB in {} of {} {}", total / 1024, fitted.len(), slots, if slots == 1 { "slot" } else { "slots" }));
                let (heap, used) = crate::memory::heap_use();
                ui.info("Theos's use", &format!("{} for photos, songs, videos and documents; {} of it in use now", crate::disk::human(heap as u64), crate::disk::human(used as u64)));
                for d in fitted {
                    let mut v = format!("{} GB", d.mib / 1024);
                    if !d.kind.is_empty() {
                        v.push_str(&format!(" {}", d.kind));
                    }
                    if d.configured > 0 || d.speed > 0 {
                        v.push_str(&format!(", {} MT/s", if d.configured > 0 { d.configured } else { d.speed }));
                    }
                    let who = join(&[&d.maker, &d.part]);
                    if !who.is_empty() {
                        v.push_str(&format!(", {}", who));
                    }
                    ui.info(if d.slot.is_empty() { "Module" } else { &d.slot }, &v);
                }
                ui.end_card();
            }
        }
        match crate::hwmon::latest() {
            Some(r) => {
                ui.card(&format!("Sensors ({})", r.chip));
                for (name, t) in &r.temps {
                    ui.info(name, &crate::cpu::celsius(*t));
                }
                for (n, rpm) in &r.fans {
                    ui.info(n, &if *rpm == 0 { String::from("Not turning (or nothing connected)") } else { format!("{} RPM", rpm) });
                }
                for &(name, mv) in &r.volts {
                    ui.info(name, &format!("{}.{:03} V", mv / 1000, mv % 1000));
                }
                ui.end_card();
            }
            None => {
                ui.card("Sensors");
                ui.row("No sensor chip Theos can read", "Fans, board temperatures and voltages show for Nuvoton NCT67xx, ITE IT86xx/IT87xx and Fintek F718xx chips", ROW + 8);
                ui.end_card();
            }
        }
    }

    fn appearance(&self, ui: &mut Ui, s: &Settings, screen: (usize, usize)) {
        ui.card("Background");
        let row = ui.row("", "", 90);
        ui.items.push((Rect::new(row.x, row.y + 15, 96, 60), It::BgPreview));
        ui.text(row.x + 116, row.y + 24, crate::wallpaper::name(s.background), Size::Small, true, INK);
        ui.text(row.x + 116, row.y + 46, "The picture or colour behind your windows", Size::Small, false, DIM);
        ui.button(Rect::new(row.x + row.w - 190, row.y + 26, 190, 38), "Change background", false, Act::BgPicker);
        let row = ui.row("Highlight colour", "Buttons, switches, what's chosen", ROW + 8);
        ui.seg(row, &[("Blue", s.accent == 0, true, Act::Accent(0)), ("From the background", s.accent == 1, true, Act::Accent(1))]);
        ui.end_card();
        ui.card("Text and icons");
        let row = ui.row("Size", "Bigger sizes need a bigger screen", ROW + 8);
        let opts: Vec<(&str, bool, bool, Act)> = SIZES.iter().enumerate().map(|(i, z)| (z.0, s.size == i, s.size_fits(i, screen.0, screen.1), Act::Size(i))).collect();
        ui.seg(row, &opts);
        let row = ui.row("Bold text", "Every word on the screen thicker and easier to read", ROW + 8);
        ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.bold_text, act: Act::BoldText }));
        ui.end_card();
        ui.card("Seeing");
        let row = ui.row("Colours", "Stronger: darker words, whiter pages. Dark: light words on dark", ROW + 8);
        let opts: Vec<(&str, bool, bool, Act)> = COLOURS.iter().enumerate().map(|(i, &l)| (l, s.colours == i, true, Act::Colours(i))).collect();
        ui.seg(row, &opts);
        let row = ui.row("Magnifier", "A lens around the pointer. Windows key and + or - also change it", ROW + 8);
        let opts: Vec<(&str, bool, bool, Act)> = MAGNIFIER.iter().enumerate().map(|(i, &(l, _))| (l, s.magnifier == i, true, Act::Magnifier(i))).collect();
        ui.seg(row, &opts);
        ui.end_card();
    }

    fn date_time(&self, ui: &mut Ui, s: &Settings) {
        ui.card("Clock");
        let row = ui.row("Time format", "", ROW);
        ui.seg(row, &[("12-hour", !s.clock24, true, Act::Clock24(false)), ("24-hour", s.clock24, true, Act::Clock24(true))]);
        let row = ui.row("Show the date", "Next to the clock at the bottom of the screen", ROW + 8);
        ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.show_date, act: Act::ShowDate }));
        let row = ui.row("Daylight saving time", "Moves the clock in March and November, as in the US", ROW + 8);
        ui.items.push((Rect::new(row.x + row.w - 52, row.y + (row.h - 28) / 2, 52, 28), It::Toggle { on: s.dst_auto, act: Act::Dst }));
        ui.end_card();

        ui.card("Where you are");
        let region = self.region.or_else(|| crate::places::chosen(s.place).map(|p| p.region as usize)).unwrap_or(0);
        let row = ui.row("Region", "For sunrise, sunset, the moon and holidays (nothing is looked up)", ROW + 8);
        ui.drop_right(row, 260, crate::places::REGIONS[region], Act::Open(Drop::Region));
        let town = crate::places::chosen(s.place).filter(|p| p.region as usize == region).map(|p| p.name).unwrap_or("Choose a town");
        let help = match crate::places::chosen(s.place) {
            Some(pl) => {
                let (y, m, d) = crate::rtc::date();
                let t = crate::places::today(pl, y, m, d);
                format!("{}; {}", crate::places::sun_line(s, &t), crate::places::moon_line(&t))
            }
            None => String::from("The nearest town in your time zone"),
        };
        let row = ui.row("Town", &help, ROW + 8);
        ui.drop_right(row, 260, town, Act::Open(Drop::Town));
        // Whose holidays the Calendar shows.
        let c = crate::places::country(s.place);
        let hol = if c == crate::holidays::Country::Other { String::from("New Year only: holidays for this country aren't known yet") } else { format!("Holidays of {}", c.name()) };
        ui.row("Holidays", &hol, ROW);
        ui.end_card();

        ui.card("Date and time");
        let (y, mo, d, h, mi) = self.t;
        let top = ui.y + 14;
        let x0 = ui.x + 20;
        // The month: header with arrows, weekday letters, then the days.
        let (my, mm) = self.month;
        let cell = (44, 36);
        let head = format!("{} {}", LONG_MONTHS[(mm as usize).clamp(1, 12) - 1], my);
        ui.text(x0 + 6, top + 8, &head, Size::Small, true, INK);
        ui.button(Rect::new(x0 + 7 * cell.0 - 80, top, 38, 34), "<", false, Act::Month(-1));
        ui.button(Rect::new(x0 + 7 * cell.0 - 38, top, 38, 34), ">", false, Act::Month(1));
        for (k, l) in ["S", "M", "T", "W", "T", "F", "S"].iter().enumerate() {
            ui.text(x0 + k as i32 * cell.0 + 17, top + 46, l, Size::Small, true, DIM);
        }
        let first = weekday(my, mm, 1) as i32;
        let today = crate::rtc::date();
        for day in 1..=days_in_month(my, mm) {
            let k = first + day as i32 - 1;
            let b = Rect::new(x0 + (k % 7) * cell.0, top + 72 + (k / 7) * cell.1, cell.0 - 4, cell.1 - 4);
            let sel = (y, mo, d) == (my, mm, day);
            ui.items.push((b, It::Day { label: format!("{}", day), sel, today: today == (my, mm, day), act: Act::Day(day) }));
        }
        // The time, right of the month (under it if the window is narrow).
        let side = ui.w >= 7 * cell.0 + 40 + 330;
        let (tx, ty) = if side { (x0 + 7 * cell.0 + 48, top) } else { (x0, top + 72 + 6 * cell.1 + 10) };
        ui.text(tx, ty + 8, "Time", Size::Small, true, INK);
        let hour = if s.clock24 { format!("{:02}", h) } else { format!("{}", twelve(h)) };
        ui.drop(Rect::new(tx, ty + 40, 92, 40), &hour, Act::Open(Drop::Hour));
        ui.text(tx + 100, ty + 49, ":", Size::Small, true, INK);
        ui.drop(Rect::new(tx + 114, ty + 40, 92, 40), &format!("{:02}", mi), Act::Open(Drop::Minute));
        if !s.clock24 {
            let row = Rect::new(tx + 220, ty + 40, 108, 40);
            ui.seg(row, &[("AM", h < 12, true, Act::Pm(false)), ("PM", h >= 12, true, Act::Pm(true))]);
        }
        let when = format!("{}, {} {}, {}", DAYS[weekday(y, mo, d)], LONG_MONTHS[mo as usize - 1], d, y);
        ui.text(tx, ty + 100, &when, Size::Small, false, DIM);
        ui.text(tx, ty + 122, &clock_label(h, mi, s.clock24), Size::Small, false, DIM);
        let by = ty + 156;
        ui.button(Rect::new(tx, by, 200, 40), "Set date and time", self.edited, if self.edited { Act::SetClock } else { Act::None });
        if self.edited {
            ui.button(Rect::new(tx + 210, by, 120, 40), "Undo", false, Act::ResetClock);
        }
        let bottom = (top + 72 + 6 * cell.1).max(by + 40);
        let bottom = if side { bottom } else { by + 40 };
        ui.y = bottom + 14;
        ui.end_card();
    }

    fn display(&self, ui: &mut Ui, s: &Settings) {
        let info = crate::display::INFO.lock().clone().unwrap_or_default();
        ui.card("Screen");
        let modes = res_modes();
        let help = if modes.len() <= 1 {
            String::from("This computer offers only one resolution")
        } else if crate::display::vbe_present() {
            String::from("Changes at once")
        } else if modes.iter().any(|&m| crate::display::change_for(m) == crate::display::Change::Restart) {
            format!("Changes at once up to {} x {}; bigger ones need a restart", info.boot.0, info.boot.1)
        } else {
            String::from("Changes at once (lower ones are scaled to fill the screen)")
        };
        let row = ui.row("Resolution", &help, ROW + 8);
        let mut label = format!("{} x {}", info.current.0, info.current.1);
        if info.native == Some(info.current) {
            label += " (best)";
        }
        ui.drop_right(row, 210, &label, if modes.len() > 1 { Act::Open(Drop::Resolution) } else { Act::None });
        // The refresh rate: for monitors Theos lights itself (the firmware chose the main
        // screen's, which is shown).
        let rates = crate::display::refresh_choices();
        let help = crate::display::refresh_help(s.refresh);
        let row = ui.row("Refresh rate", &help, ROW + 8);
        let label = if s.refresh == 0 { String::from("Automatic") } else { crate::edid::hz_text(s.refresh) };
        ui.drop_right(row, 210, &label, if rates.is_empty() { Act::None } else { Act::Open(Drop::Refresh) });
        // A laptop's screen: how bright (the brightness keys change it too).
        if crate::backlight::available() {
            let now = crate::backlight::get().unwrap_or(100);
            let row = ui.row("Brightness", "The brightness keys change it too", ROW + 8);
            let near = BRIGHTNESS.iter().min_by_key(|(_, v)| (*v as i32 - now as i32).abs()).map(|(_, v)| *v).unwrap_or(100);
            let opts: Vec<(&str, bool, bool, Act)> = BRIGHTNESS.iter().map(|&(l, v)| (l, v == near, true, Act::Brightness(v))).collect();
            ui.seg(row, &opts);
        }
        // Graphics and monitors: the value has a line of its own (it can be long).
        let mut graphics = crate::gpu::main_name().unwrap_or_else(|| String::from("Unknown"));
        if let Some(r) = crate::nvidia::REPORT.lock().as_ref() {
            graphics = format!("{}: {}", graphics, r.summary);
        }
        if let Some(sum) = crate::intel::summary() {
            graphics = sum;
        }
        ui.stacked("Graphics", &graphics, crate::gpu::support());
        // What the chip's own engines do for Theos right now (Intel Sandy and Ivy Bridge):
        // what `intelgt::Can` holds.
        if let Some(does) = crate::intelgt::summary() {
            ui.stacked_long("The graphics chip", &does, "Each only after passing its test when Theos starts");
        }
        let n = crate::display::screens();
        let monitors: Option<String> = crate::nvidia::REPORT.lock().as_ref().filter(|r| !r.connectors.is_empty()).map(|r| {
            let on: Vec<String> = r
                .connectors
                .iter()
                .filter(|c| c.plugged == Some(true) || c.monitor.is_some())
                .map(|c| match (&c.monitor, c.mode) {
                    (Some(m), Some((w, h, hz))) => format!("{} on {} ({}x{}, {} Hz)", m, c.label, w, h, (hz + 50) / 100),
                    (Some(m), None) => format!("{} on {}", m, c.label),
                    _ => format!("A monitor on {}", c.label),
                })
                .collect();
            if on.is_empty() {
                format!("None found on the card's {} connectors", r.connectors.len())
            } else {
                on.join(", ")
            }
        });
        let monitors = monitors.or_else(crate::intel::monitors_line);
        let help = if crate::display::second().is_some() {
            String::from("Theos shows the desktop on two of them (Screens, below)")
        } else if crate::display::waiting_monitor().is_some() && s.screens == 2 {
            String::from("Theos leaves the second one off: Screens, below, says to use the main screen only")
        } else if crate::display::waiting_monitor().is_some() {
            String::from("Theos couldn't light the second one (F12 shows why)")
        } else if n > 1 {
            String::from("Theos uses the first; using more is being worked on")
        } else if crate::intel::drives_second() {
            String::from("Plug a monitor into the HDMI or VGA socket (or a docking station's): Theos lights it")
        } else if monitors.is_some() {
            String::from("Plug a second monitor into a DisplayPort and restart: Theos lights it at start")
        } else {
            String::from("A second monitor needs a driver for this graphics card")
        };
        ui.stacked("Monitors", &monitors.unwrap_or_else(|| format!("{} switched on by the PC", n)), &help);
        let row = ui.row("Monitor", "", ROW);
        let mut m = info.monitor.clone().unwrap_or_else(|| String::from("Unknown"));
        if let Some(hz) = info.refresh {
            m += &format!(", {} Hz", (hz + 50) / 100);
        }
        if let Some((w, h)) = info.native {
            if (w, h) != info.current {
                m += &format!(", best at {} x {}", w, h);
            }
        }
        ui.text(row.x + row.w - text_width(&m, Size::Small, false), row.y + 20, &m, Size::Small, false, INK);
        ui.end_card();

        ui.card("Night light");
        let sun = crate::places::chosen(s.place).map(|pl| {
            let (y, m, d) = crate::rtc::date();
            crate::places::today(pl, y, m, d)
        });
        let help = match (s.night, &sun) {
            (1, _) => String::from("Warmer from 9 pm to 7 am"),
            (2, _) => String::from("Warmer all the time"),
            (3, Some(t)) => match (t.sun.set, t.sun.rise) {
                (Some(e), Some(r)) => format!("Warmer from sunset ({}) to sunrise ({})", crate::places::clock(s, e), crate::places::clock(s, r)),
                _ => String::from("Warmer while the sun is down"),
            },
            (3, None) => String::from("Choose your town in Date & time; until then, 9 pm to 7 am"),
            _ => String::from("Warmer colours late in the day"),
        };
        let row = ui.row("Night light", &help, ROW + 8);
        let opts: Vec<(&str, bool, bool, Act)> = [0usize, 1, 3, 2].iter().map(|&i| (if i == 3 { "At sunset" } else { NIGHT[i] }, s.night == i, true, Act::Night(i))).collect();
        ui.seg(row, &opts);
        let row = ui.row("How warm", "Like a lamp, or a candle", ROW + 8);
        let opts: Vec<(&str, bool, bool, Act)> = WARMTH.iter().enumerate().map(|(i, &(l, _))| (l, s.warmth == i, s.night != 0, Act::Warmth(i))).collect();
        ui.seg(row, &opts);
        ui.end_card();

        self.screens(ui, s, &info);

        ui.card("When the computer isn't used");
        let row = ui.row("Show", "The screensaver", ROW + 8);
        ui.drop_right(row, 210, SAVERS[s.saver.min(SAVERS.len() - 1)], Act::Open(Drop::Saver));
        let row = ui.row("Start after", "", ROW);
        ui.drop_right(row, 210, SAVER_WAIT[s.saver_wait.min(SAVER_WAIT.len() - 1)].0, Act::Open(Drop::SaverWait));
        let row = ui.row("Sleep after", "A key, a click, the power button or opening the lid wakes it", ROW + 8);
        ui.drop_right(row, 210, SLEEP_WAIT[s.sleep_wait.min(SLEEP_WAIT.len() - 1)].0, Act::Open(Drop::SleepWait));
        if crate::sleep::available() {
            // On Intel graphics deep sleep is new: chosen here first.
            let new_here = crate::intel::can_restore() && !crate::display::vbe_present();
            let deep = s.deep_sleep && (!new_here || s.deep_chosen);
            let help = if deep {
                "Deep: everything off but the memory; it uses almost no battery"
            } else if new_here {
                "Light. Deep sleep is new on this computer's graphics: try it (if the screen doesn't come back, Theos restarts and saves a log to the stick)"
            } else {
                "Light: screen and disks off, the computer stays on"
            };
            let row = ui.row("Sleep", help, ROW + 8);
            ui.seg(row, &[("Deep", deep, true, Act::DeepSleep(true)), ("Light", !deep, true, Act::DeepSleep(false))]);
        }
        if crate::aml::lid_open().is_some() {
            let row = ui.row("Closing the lid", "", ROW + 8);
            ui.seg(row, &[("Sleeps", s.lid_sleep, true, Act::LidSleep(true)), ("Does nothing", !s.lid_sleep, true, Act::LidSleep(false))]);
        }
        let row = ui.row("Each photo for", "In the photo screensaver and Photo Frame", ROW + 8);
        ui.drop_right(row, 210, SLIDE_TIME[s.slide_time.min(SLIDE_TIME.len() - 1)].0, Act::Open(Drop::SlideTime));
        let row = ui.row("More", "Which photos, in what order", ROW + 8);
        ui.button(Rect::new(row.x + row.w - 210, row.y + (row.h - 38) / 2, 210, 38), "Open Photo Frame", false, Act::FrameApp);
        ui.end_card();
    }

    /// Two screens: a picture of how they're arranged (click one to make it the main one), how
    /// they're used, which is the main one, where the second one is, and how they line up.
    fn screens(&self, ui: &mut Ui, s: &Settings, info: &crate::display::DisplayInfo) {
        ui.card("Screens");
        let first = info.monitor.clone().unwrap_or_else(|| String::from("Screen 1"));
        let Some((second, res2)) = crate::display::second().or_else(crate::display::waiting_monitor) else {
            let how = if crate::intel::drives_second() {
                "Plug a monitor into the HDMI or VGA socket and the desktop spreads onto it"
            } else if crate::nvidia::present() {
                "Plug a second monitor into the graphics card and the desktop spreads onto it"
            } else {
                "A second monitor needs Intel graphics (2011 on) or an NVIDIA RTX 30 card; not this one yet"
            };
            ui.row("One screen", how, ROW + 8);
            ui.end_card();
            return;
        };
        let res1 = if info.framebuffer.0 > 0 { info.framebuffer } else { info.current };
        let res2 = if res2.0 > 0 && res2.1 > 0 { res2 } else { (1920, 1080) };
        let ((cw, ch), parts) = s.arrange((res1.0 as usize, res1.1 as usize), (res2.0 as usize, res2.1 as usize));
        let row = ui.row("", "", 220);
        let (aw, ah) = ((row.w - 40) as usize, 188usize);
        let f = (aw * 1000 / cw.max(1)).min(ah * 1000 / ch.max(1)) as i64;
        let map = |v: usize| (v as i64 * f / 1000) as i32;
        let (ox, oy) = (row.x + (row.w - map(cw)) / 2, row.y + 16 + (ah as i32 - map(ch)) / 2);
        let main = s.main_screen.min(1);
        for (k, (name, res)) in [(&first, res1), (&second, res2)].into_iter().enumerate() {
            let p = parts[k];
            let r = Rect::new(ox + map(p.0) + 3, oy + map(p.1) + 3, map(p.2) - 6, map(p.3) - 6);
            let shows = match s.screens {
                0 => 0,
                _ if k == main => 0,
                1 => 1,
                _ => 2,
            };
            ui.items.push((r, It::Monitor { name: name.clone(), res: format!("{} x {}", res.0, res.1), main: k == main, shows, act: Act::MainScreen(k) }));
        }
        let help = match s.screens {
            0 => "One desktop across both",
            1 => "The same picture on both",
            _ => "The other screen stays dark",
        };
        let row = ui.row("Use the screens", help, ROW + 8);
        let opts: Vec<(&str, bool, bool, Act)> = SCREENS.iter().enumerate().map(|(i, l)| (*l, s.screens == i, true, Act::Screens(i))).collect();
        ui.seg(row, &opts);
        let row = ui.row("Main screen", "Has the dock, the clock, messages and new windows", ROW + 8);
        ui.seg(row, &[(first.as_str(), main == 0, true, Act::MainScreen(0)), (second.as_str(), main == 1, true, Act::MainScreen(1))]);
        if s.screens == 0 {
            let row = ui.row(&format!("Where {} is", second), &format!("Next to {}, as they stand on your desk", first), ROW + 8);
            let opts: Vec<(&str, bool, bool, Act)> = SIDES.iter().enumerate().map(|(i, l)| (*l, s.side == i, true, Act::Where(i))).collect();
            ui.seg(row, &opts);
            let labels = if s.side >= 2 { ALIGNS_STACKED } else { ALIGNS_SIDE };
            let row = ui.row("Line up", "Where they meet, when one screen is bigger", ROW + 8);
            let opts: Vec<(&str, bool, bool, Act)> = labels.iter().enumerate().map(|(i, l)| (*l, s.align == i, true, Act::Align(i))).collect();
            ui.seg(row, &opts);
        }
        ui.end_card();
    }

    fn spelling(&self, ui: &mut Ui, s: &Settings) {
        ui.card("Spelling");
        let row = ui.row("Check spelling in", "Writer, Text Editor, spreadsheets, calendar...", ROW + 8);
        let opts: Vec<(&str, bool, bool, Act)> = crate::spell::CHOICES.iter().enumerate().map(|(i, c)| (*c, s.spelling == i, true, Act::Spell(i))).collect();
        ui.seg(row, &opts);
        ui.end_card();
        ui.card("Words you added");
        let words = crate::spell::user_words();
        if words.is_empty() {
            ui.row("None yet", "Right-click a word marked in red and choose Add to dictionary", ROW + 8);
        }
        for (i, w) in words.iter().enumerate() {
            let row = ui.row(w, "", 50);
            ui.button(Rect::new(row.x + row.w - 100, row.y + 7, 100, 36), "Remove", false, Act::Remove(i));
        }
        ui.end_card();
    }

    // ---- drop-down lists ----------------------------------------------------------------

    /// A list's choices, how many columns to show them in, and which is chosen.
    fn options(&self, d: Drop, s: &Settings) -> (Vec<String>, usize, Option<usize>) {
        let (_, _, _, h, mi) = self.t;
        match d {
            Drop::Hour if s.clock24 => ((0..24).map(|h| format!("{:02}", h)).collect(), 6, Some(h as usize)),
            Drop::Hour => ((0..12).map(|k| format!("{}", if k == 0 { 12 } else { k })).collect(), 4, Some(h as usize % 12)),
            Drop::Minute => ((0..60).map(|m| format!("{:02}", m)).collect(), 6, Some(mi as usize)),
            Drop::Resolution => {
                let info = crate::display::INFO.lock().clone().unwrap_or_default();
                let modes = res_modes();
                let v = modes
                    .iter()
                    .map(|&(w, h)| {
                        let mut l = format!("{} x {}", w, h);
                        if info.native == Some((w, h)) {
                            l += " (best)";
                        }
                        if crate::display::change_for((w, h)) == crate::display::Change::Restart {
                            l += " (restart)";
                        }
                        l
                    })
                    .collect();
                (v, 1, modes.iter().position(|&m| m == info.current))
            }
            Drop::Saver => (SAVERS.iter().map(|x| String::from(*x)).collect(), 1, Some(s.saver)),
            Drop::SaverWait => (SAVER_WAIT.iter().map(|x| String::from(x.0)).collect(), 1, Some(s.saver_wait)),
            Drop::SleepWait => (SLEEP_WAIT.iter().map(|x| String::from(x.0)).collect(), 1, Some(s.sleep_wait)),
            Drop::Bedtime => (BEDTIMES.iter().map(|x| String::from(x.0)).collect(), 1, Some(s.bedtime)),
            Drop::SlideTime => (SLIDE_TIME.iter().map(|x| String::from(x.0)).collect(), 1, Some(s.slide_time)),
            Drop::Region => (crate::places::REGIONS.iter().map(|r| String::from(*r)).collect(), 1, self.region.or_else(|| crate::places::chosen(s.place).map(|p| p.region as usize))),
            Drop::Town => {
                let region = self.region.or_else(|| crate::places::chosen(s.place).map(|p| p.region as usize)).unwrap_or(0);
                let towns: Vec<(usize, &crate::places::Place)> = crate::places::PLACES.iter().enumerate().filter(|(_, p)| p.region as usize == region).collect();
                let cols = if towns.len() > 22 { 3 } else if towns.len() > 10 { 2 } else { 1 };
                (towns.iter().map(|(_, p)| String::from(p.name)).collect(), cols, towns.iter().position(|(i, _)| *i + 1 == s.place as usize))
            }
            Drop::Refresh => {
                let rates = crate::display::refresh_choices();
                let mut v = alloc::vec![String::from("Automatic")];
                v.extend(rates.iter().map(|&r| crate::edid::hz_text(r)));
                (v, 1, Some(rates.iter().position(|&r| r == s.refresh).map_or(0, |k| k + 1)))
            }
        }
    }

    /// Where the open list's choices are, below its box (above it if there's no room).
    fn option_rects(&self, r: Rect, s: &Settings) -> Vec<Rect> {
        let Some((d, anchor)) = self.open else { return Vec::new() };
        let (opts, mut cols, _) = self.options(d, s);
        let ch = 34;
        // A long list (resolutions) flows into more columns so it fits in the window.
        let fit = ((r.h - 40) / ch).max(4) as usize;
        let mut cw = 54;
        let down = cols == 1; // a list fills each column top to bottom
        if cols == 1 {
            cols = opts.len().div_ceil(fit).max(1);
            let widest = opts.iter().map(|o| text_width(o, Size::Small, false) + 40).max().unwrap_or(0);
            cw = if cols == 1 { anchor.w.max(widest) } else { widest };
        }
        let rows = opts.len().div_ceil(cols) as i32;
        let (w, h) = (cols as i32 * cw + 12, rows * ch + 12);
        let x = anchor.x.min(r.x + r.w - w - 8).max(r.x + 8);
        let y = if anchor.y + anchor.h + 4 + h <= r.y + r.h { anchor.y + anchor.h + 4 } else { (anchor.y - 4 - h).max(r.y + 8) };
        let rows = rows as usize;
        (0..opts.len())
            .map(|i| {
                let (col, row) = if down { (i / rows, i % rows) } else { (i % cols, i / cols) };
                Rect::new(x + 6 + col as i32 * cw, y + 6 + row as i32 * ch, cw, ch)
            })
            .collect()
    }

    fn choose(&mut self, d: Drop, i: usize, s: &Settings) -> SettingsAction {
        let (y, mo, dd, h, mi) = self.t;
        let mut n = *s;
        match d {
            Drop::Hour => {
                let h = if s.clock24 { i as u8 } else { i as u8 + if h >= 12 { 12 } else { 0 } };
                self.t = (y, mo, dd, h, mi);
                self.edited = true;
            }
            Drop::Minute => {
                self.t = (y, mo, dd, h, i as u8);
                self.edited = true;
            }
            Drop::Resolution => {
                let info = crate::display::INFO.lock().clone().unwrap_or_default();
                if let Some(&m) = res_modes().get(i) {
                    if m != info.current {
                        return SettingsAction::Resolution(Some(m));
                    }
                }
            }
            Drop::Saver => n.saver = i,
            Drop::SaverWait => n.saver_wait = i,
            Drop::SleepWait => n.sleep_wait = i,
            Drop::SlideTime => n.slide_time = i,
            Drop::Bedtime => n.bedtime = i,
            Drop::Refresh => n.refresh = if i == 0 { 0 } else { crate::display::refresh_choices().get(i - 1).copied().unwrap_or(0) },
            Drop::Region => self.region = Some(i),
            Drop::Town => {
                let region = self.region.or_else(|| crate::places::chosen(s.place).map(|p| p.region as usize)).unwrap_or(0);
                if let Some((k, _)) = crate::places::PLACES.iter().enumerate().filter(|(_, p)| p.region as usize == region).nth(i) {
                    n.place = k as u16 + 1;
                }
            }
        }
        n.mouse = if n.pointer_speed <= 7 { 0 } else if n.pointer_speed <= 11 { 1 } else { 2 };
        if n != *s {
            SettingsAction::Change(n)
        } else {
            SettingsAction::Redraw
        }
    }

    // ---- drawing ------------------------------------------------------------------------

    /// `screen` = physical screen size (decides which text sizes fit); `saved` says
    /// whether settings are kept across restarts.
    pub fn draw(&self, c: &mut Canvas, r: Rect, s: &Settings, screen: (usize, usize), saved: bool) {
        c.fill_rect(r.x, r.y, r.w, r.h, PAGE_BG);
        c.fill_rect(r.x, r.y, SIDEBAR, r.h, SIDE_BG);
        c.fill_rect(r.x + SIDEBAR - 1, r.y, 1, r.h, LINE);
        c.text(r.x + 24, r.y + 20, "Settings", Size::Medium, true, INK);
        let cr = Self::content(r);
        if self.bg_picker {
            self.draw_sidebar_only(c, r, s);
            self.draw_bg_picker(c, cr, s);
            return;
        }
        let items = self.items(r, s, screen, saved);
        // Sidebar items aren't scrolled; the page is, under its title.
        for (b, it) in items.iter().filter(|(_, it)| matches!(it, It::Side { .. })) {
            Self::draw_item(self, c, *b, it, s);
        }
        // (Where there's room under the sidebar.)
        let last = Self::side_item(r, Page::ALL.len() - 1);
        if r.y + r.h - 34 > last.y + last.h + 8 {
            c.text(r.x + 24, r.y + r.h - 34, if saved { "Changes are saved" } else { "Changes last until turned off" }, Size::Small, false, DIM);
        }
        let body = Rect::new(cr.x, cr.y + 64, cr.w, cr.h - 64);
        c.set_clip(body);
        for (b, it) in items.iter().filter(|(_, it)| !matches!(it, It::Side { .. })) {
            Self::draw_item(self, c, *b, it, s);
        }
        c.reset_clip();
        c.set_clip(r);
        c.fill_rect(cr.x, cr.y, cr.w, 64, PAGE_BG);
        c.text(cr.x + 32, cr.y + 22, self.page.name(), Size::Medium, true, INK);
        // An open list goes over everything.
        if let Some((d, _)) = self.open {
            let rects = self.option_rects(cr, s);
            let (opts, _, sel) = self.options(d, s);
            if let (Some(f), Some(l)) = (rects.first(), rects.last()) {
                let (x0, y0) = (rects.iter().map(|b| b.x).min().unwrap_or(f.x) - 6, f.y - 6);
                let (x1, y1) = (rects.iter().map(|b| b.x + b.w).max().unwrap_or(l.x + l.w) + 6, l.y + l.h + 6);
                c.shadow(x0, y0, x1 - x0, y1 - y0, 10, 14, 70);
                c.round_rect(x0, y0, x1 - x0, y1 - y0, 10, rgb(255, 255, 255));
                c.outline_rect(x0, y0, x1 - x0, y1 - y0, LINE);
            }
            for (i, b) in rects.iter().enumerate() {
                let on = sel == Some(i);
                if on {
                    c.round_rect(b.x + 2, b.y + 2, b.w - 4, b.h - 4, 6, crate::gfx::accent());
                }
                let col = if on { rgb(255, 255, 255) } else { INK };
                if b.w <= 60 {
                    c.text_centered(b.x + b.w / 2, b.y + 8, &opts[i], Size::Small, on, col);
                } else {
                    c.text(b.x + 14, b.y + 8, &opts[i], Size::Small, on, col);
                }
            }
        }
    }

    fn draw_sidebar_only(&self, c: &mut Canvas, r: Rect, s: &Settings) {
        for (k, p) in Page::ALL.iter().enumerate() {
            let b = Self::side_item(r, k);
            self.draw_item(c, b, &It::Side { page: *p, on: *p == self.page }, s);
        }
    }

    fn draw_item(&self, c: &mut Canvas, b: Rect, it: &It, s: &Settings) {
        match it {
            It::Card => {
                c.round_rect(b.x, b.y, b.w, b.h, 12, rgb(255, 255, 255));
                c.outline_rect(b.x + 6, b.y, b.w - 12, 1, LINE);
                c.outline_rect(b.x + 6, b.y + b.h - 1, b.w - 12, 1, LINE);
            }
            It::Text { s: t, size, bold, col } => {
                if t.is_empty() {
                    c.fill_rect(b.x, b.y, b.w, b.h, *col);
                } else {
                    c.text(b.x, b.y, t, *size, *bold, *col);
                }
            }
            It::Button { label, primary, act } => {
                let enabled = *act != Act::None;
                let (bg, fg) = match (primary, enabled) {
                    (true, true) => (crate::gfx::accent(), rgb(255, 255, 255)),
                    (_, false) => (rgb(240, 242, 245), rgb(176, 182, 190)),
                    _ => (OFF, INK),
                };
                c.round_rect(b.x, b.y, b.w, b.h, 8, bg);
                c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, label, Size::Small, true, fg);
            }
            It::Seg { label, on, ok, ends, .. } => {
                let bg = if *on { crate::gfx::accent() } else { OFF };
                let fg = if *on { rgb(255, 255, 255) } else if *ok { INK } else { rgb(180, 186, 194) };
                // Rounded only at the outer ends.
                c.round_rect(b.x, b.y, b.w, b.h, 8, bg);
                if !ends.0 {
                    c.fill_rect(b.x, b.y, 10, b.h, bg);
                }
                if !ends.1 {
                    c.fill_rect(b.x + b.w - 10, b.y, 10, b.h, bg);
                    c.fill_rect(b.x + b.w - 1, b.y + 8, 1, b.h - 16, if *on { bg } else { rgb(210, 214, 220) });
                }
                c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, label, Size::Small, true, fg);
            }
            It::Face { person } => crate::people::draw_person(c, b.x + b.w / 2, b.y + b.h / 2, b.w / 2, person),
            It::Slider { value, max, .. } => {
                // The track with a mark at each step (a bigger one at normal), filled up to
                // the knob.
                let (max, v) = (*max as i32, *value as i32);
                let cy = b.y + b.h / 2;
                let x_of = |k: i32| b.x + 8 + (b.w - 16) * (k - 1) / (max - 1).max(1);
                c.round_rect(b.x, cy - 3, b.w, 6, 3, rgb(214, 218, 224));
                c.round_rect(b.x, cy - 3, x_of(v) - b.x, 6, 3, crate::gfx::accent());
                for k in 1..=max {
                    let h = if k == 10 { 7 } else { 3 };
                    c.fill_rect(x_of(k), cy + 6, 1, h, if k == 10 { INK } else { DIM });
                }
                c.circle(x_of(v), cy, 10, crate::gfx::accent());
                c.circle(x_of(v), cy, 7, rgb(255, 255, 255));
            }
            It::Toggle { on, .. } => {
                c.round_rect(b.x, b.y, b.w, b.h, b.h / 2, if *on { crate::gfx::accent() } else { rgb(204, 208, 214) });
                let k = b.h - 6;
                let kx = if *on { b.x + b.w - 3 - k } else { b.x + 3 };
                c.circle(kx + k / 2, b.y + b.h / 2, k / 2, rgb(255, 255, 255));
            }
            It::Drop { label, act } => {
                let enabled = *act != Act::None;
                let open = matches!((self.open, act), (Some((d, _)), Act::Open(e)) if d == *e);
                c.round_rect(b.x, b.y, b.w, b.h, 8, if open { crate::gfx::accent() } else { rgb(214, 218, 224) });
                c.round_rect(b.x + 1, b.y + 1, b.w - 2, b.h - 2, 7, rgb(255, 255, 255));
                c.text(b.x + 14, b.y + b.h / 2 - 9, label, Size::Small, false, if enabled { INK } else { DIM });
                if enabled {
                    let (ax, ay) = (b.x + b.w - 22, b.y + b.h / 2 - 2);
                    c.triangle([(ax - 5, ay - 2), (ax + 5, ay - 2), (ax, ay + 4)], DIM);
                }
            }
            It::Day { label, sel, today, .. } => {
                if *sel {
                    c.round_rect(b.x, b.y, b.w, b.h, 8, crate::gfx::accent());
                } else if *today {
                    c.round_rect(b.x, b.y, b.w, b.h, 8, rgb(222, 234, 252));
                }
                c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, label, Size::Small, *sel || *today, if *sel { rgb(255, 255, 255) } else { INK });
            }
            It::BgPreview => self.draw_bg_tile(c, b, s.background, false),
            It::Radio { on, .. } => {
                let (cx, cy, r) = (b.x + b.w / 2, b.y + b.h / 2, b.w / 2);
                c.circle(cx, cy, r, if *on { crate::gfx::accent() } else { rgb(190, 196, 204) });
                c.circle(cx, cy, r - 2, rgb(255, 255, 255));
                if *on {
                    c.circle(cx, cy, r - 6, crate::gfx::accent());
                }
            }
            It::Hit { .. } => {}
            It::Monitor { name, res, main, shows, .. } => {
                c.round_rect(b.x, b.y, b.w, b.h, 8, if *main { crate::gfx::accent() } else { rgb(70, 76, 88) });
                let glass = match (shows, main) {
                    (2, _) => rgb(28, 30, 36),
                    (_, true) => rgb(92, 158, 230),
                    _ => rgb(126, 176, 228),
                };
                let inner = Rect::new(b.x + 4, b.y + 4, b.w - 8, b.h - 8);
                c.round_rect(inner.x, inner.y, inner.w, inner.h, 5, glass);
                if *main {
                    // The dock.
                    let dw = (inner.w / 3).max(12);
                    c.round_rect(inner.x + (inner.w - dw) / 2, inner.y + inner.h - 9, dw, 5, 2, rgb(240, 244, 250));
                }
                let white = rgb(255, 255, 255);
                let line2 = match shows {
                    1 => String::from("Same picture"),
                    2 => String::from("Not used"),
                    _ => res.clone(),
                };
                let n = crate::photos::ellipsize(name, inner.w - 8, Size::Small, true);
                let l2 = crate::photos::ellipsize(&line2, inner.w - 8, Size::Small, false);
                let cy = inner.y + inner.h / 2;
                let col = if *shows == 2 { rgb(150, 156, 166) } else { white };
                if inner.h >= 52 {
                    c.text_centered(inner.x + inner.w / 2, cy - 21, &n, Size::Small, true, col);
                    c.text_centered(inner.x + inner.w / 2, cy + 1, &l2, Size::Small, false, col);
                } else {
                    c.text_centered(inner.x + inner.w / 2, cy - 10, &n, Size::Small, true, col);
                }
            }
            It::Side { page, on } => {
                if *on {
                    c.round_rect(b.x, b.y, b.w, b.h, 10, rgb(255, 255, 255));
                    c.round_rect(b.x + 4, b.y + b.h / 4, 4, b.h / 2, 2, crate::gfx::accent());
                }
                if b.h >= 46 {
                    c.text(b.x + 18, b.y + 6, page.name(), Size::Small, true, if *on { crate::gfx::accent() } else { INK });
                    c.text(b.x + 18, b.y + 27, page.blurb(), Size::Small, false, DIM);
                } else {
                    // A short window: the names only.
                    c.text(b.x + 18, b.y + (b.h - 18) / 2, page.name(), Size::Small, true, if *on { crate::gfx::accent() } else { INK });
                }
            }
        }
    }

    // ---- input --------------------------------------------------------------------------

    fn step_month(&mut self, delta: i32) {
        let (y, m) = self.month;
        let k = y as i32 * 12 + m as i32 - 1 + delta;
        self.month = ((k / 12).clamp(2000, 2099) as u16, (k % 12 + 1) as u8);
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, s: &Settings, screen: (usize, usize)) -> SettingsAction {
        let cr = Self::content(r);
        if self.bg_picker {
            for (k, p) in Page::ALL.iter().enumerate() {
                if Self::side_item(r, k).contains(x, y) {
                    self.show(*p, false);
                    return SettingsAction::Redraw;
                }
            }
            return self.bg_picker_press(x, y, cr, s);
        }
        if let Some((d, _)) = self.open {
            let picked = self.option_rects(cr, s).iter().position(|b| b.contains(x, y));
            self.open = None;
            return match picked {
                Some(i) => self.choose(d, i, s),
                None => SettingsAction::Redraw,
            };
        }
        let items = self.items(r, s, screen, true);
        let body = Rect::new(cr.x, cr.y + 64, cr.w, cr.h - 64);
        let hit = items.iter().rev().find(|(b, it)| b.contains(x, y) && it.act() != Act::None && (matches!(it, It::Side { .. }) || body.contains(x, y)));
        let Some((b, it)) = hit else { return SettingsAction::None };
        let (b, act) = (*b, it.act());
        let (yy, mo, d, h, mi) = self.t;
        let mut n = *s;
        match act {
            Act::None => return SettingsAction::None,
            Act::Page(p) => {
                if p != self.page {
                    self.show(p, false);
                }
                return SettingsAction::Redraw;
            }
            Act::BgPicker => {
                self.bg_picker = true;
                return SettingsAction::Redraw;
            }
            Act::Size(i) => n.size = i,
            Act::Clock24(v) => n.clock24 = v,
            Act::ShowDate => n.show_date = !n.show_date,
            Act::Dst => {
                n.dst_auto = !n.dst_auto;
                // Turned on: take the clock as right now, and work out which time it shows.
                n.dst_on = None;
            }
            Act::Month(k) => {
                self.step_month(k);
                return SettingsAction::Redraw;
            }
            Act::Day(day) => {
                self.t = (self.month.0, self.month.1, day, h, mi);
                self.edited = true;
                return SettingsAction::Redraw;
            }
            Act::Open(dr) => {
                self.open = Some((dr, b));
                return SettingsAction::Redraw;
            }
            Act::Pm(pm) => {
                let h = h % 12 + if pm { 12 } else { 0 };
                self.t = (yy, mo, d, h, mi);
                self.edited = true;
                return SettingsAction::Redraw;
            }
            Act::SetClock => {
                self.edited = false;
                return SettingsAction::SetClock { y: yy, mo, d, h, mi };
            }
            Act::ResetClock => {
                self.reload_time();
                return SettingsAction::Redraw;
            }
            Act::FrameApp => return SettingsAction::Screensaver,
            Act::RecorderApp => return SettingsAction::Recorder,
            Act::PointerSpeed(v) => n.pointer_speed = v.clamp(1, 20),
            Act::PadSpeed(v) => n.pad_speed = v.clamp(1, 20),
            Act::Slide(pad) => {
                // The step under the pointer.
                let v = (1 + (x - b.x).max(0) * 20 / b.w.max(1)).clamp(1, 20) as u8;
                if pad {
                    n.pad_speed = v;
                } else {
                    n.pointer_speed = v;
                }
            }
            Act::PointerAccel => n.pointer_accel = !n.pointer_accel,
            Act::LayoutList(second) => {
                self.pick_layout = if self.pick_layout == Some(second) { None } else { Some(second) };
                return SettingsAction::Redraw;
            }
            Act::LayoutPick(i) => {
                match self.pick_layout.take() {
                    Some(true) => n.keyboard2 = i,
                    _ => n.keyboard = i,
                }
            }
            Act::Scroll(i) => n.scroll = i,
            Act::PointerSize(i) => n.pointer = i,
            Act::PointerDark(v) => n.pointer_dark = v,
            Act::ShakeFind => n.shake_find = !n.shake_find,
            Act::DblSpeed(i) => n.dbl_speed = i,
            Act::Kids if !n.kids && n.kids_pin == NO_PIN => return SettingsAction::KidsPin { then_on: true },
            Act::Kids => n.kids = !n.kids,
            Act::KidsApp(i) => n.kids_apps ^= 1 << i,
            Act::KidsBreak(i) => n.kids_break = i,
            Act::KidsPin => return SettingsAction::KidsPin { then_on: false },
            Act::Person(a) => {
                self.remove_ask = None;
                return SettingsAction::People(a);
            }
            Act::AskRemove(id) => {
                self.remove_ask = Some(id);
                return SettingsAction::Redraw;
            }
            Act::Colours(i) => n.colours = i,
            Act::BoldText => n.bold_text = !n.bold_text,
            Act::Magnifier(i) => n.magnifier = i,
            Act::Night(i) => n.night = i,
            Act::Warmth(i) => n.warmth = i,
            Act::Accent(i) => n.accent = i,
            Act::Voice(i) => n.voice = i,
            Act::SpeechSpeed(i) => n.speech_speed = i,
            Act::ReadNotices => n.read_notices = !n.read_notices,
            Act::NaturalVoice => n.natural_voice = !n.natural_voice,
            Act::TrySpeech => return SettingsAction::TrySpeech,
            Act::OneClick => n.one_click = !n.one_click,
            Act::Steady => n.steady = !n.steady,
            Act::Spell(i) => n.spelling = i,
            Act::Remove(i) => {
                if let Some(w) = crate::spell::user_words().get(i) {
                    crate::spell::remove(w);
                }
                return SettingsAction::Redraw;
            }
            Act::SoundOut(k) => n.sound_out = k,
            Act::AllOutputs => {
                self.all_outputs = !self.all_outputs;
                return SettingsAction::Redraw;
            }
            Act::TestSound(k) => return SettingsAction::TestSound(k),
            Act::Volume(v) => n.volume = v,
            Act::Bass(i) => n.bass = i,
            Act::Treble(i) => n.treble = i,
            Act::Voices => n.voices = !n.voices,
            Act::Even => n.even = !n.even,
            Act::LidSleep(v) => n.lid_sleep = v,
            Act::DeepSleep(v) => {
                n.deep_sleep = v;
                n.deep_chosen = v;
            }
            Act::BtSearch => {
                crate::bt::request(crate::bt::Request::Search);
                return SettingsAction::Redraw;
            }
            Act::BtPair(a) => {
                crate::bt::request(crate::bt::Request::Pair(a));
                return SettingsAction::Redraw;
            }
            Act::BtForget(a) => {
                crate::bt::request(crate::bt::Request::Forget(a));
                return SettingsAction::Redraw;
            }
            Act::Brightness(p) => {
                crate::backlight::set(p);
                return SettingsAction::Brightness(p);
            }
            Act::Screens(i) => n.screens = i,
            Act::MainScreen(i) => n.main_screen = i,
            Act::Where(i) => n.side = i,
            Act::Align(i) => n.align = i,
        }
        n.mouse = if n.pointer_speed <= 7 { 0 } else if n.pointer_speed <= 11 { 1 } else { 2 };
        if n != *s {
            SettingsAction::Change(n)
        } else {
            SettingsAction::Redraw
        }
    }

    /// How far the page can scroll (0 when it fits).
    fn max_scroll(&self, r: Rect, s: &Settings, screen: (usize, usize)) -> i32 {
        let unscrolled = SettingsApp { scroll: 0, thumbs: Vec::new(), custom_thumb: None, ..*self };
        let bottom = unscrolled.items(r, s, screen, true).iter().filter(|(_, it)| !matches!(it, It::Side { .. })).map(|(b, _)| b.y + b.h).max().unwrap_or(0);
        (bottom + 20 - (r.y + r.h)).max(0)
    }

    /// Scroll a long page.
    pub fn on_wheel(&mut self, delta: i8, r: Rect, s: &Settings, screen: (usize, usize)) -> bool {
        if self.bg_picker || self.open.is_some() {
            return false;
        }
        let old = self.scroll;
        self.scroll = (old + delta as i32 * 60).clamp(0, self.max_scroll(r, s, screen));
        self.scroll != old
    }

    /// For the desktop's scroll bar: (area, how far, where), when the page doesn't fit.
    pub fn scroll_info(&self, r: Rect, s: &Settings, screen: (usize, usize)) -> Option<(Rect, i32, i32)> {
        if self.bg_picker {
            return None;
        }
        let max = self.max_scroll(r, s, screen);
        let cr = Self::content(r);
        (max > 0).then_some((Rect::new(cr.x, cr.y + 64, cr.w, cr.h - 64), max, self.scroll))
    }

    pub fn set_scroll(&mut self, v: i32) {
        self.scroll = v.max(0);
    }

    /// Esc closes an open list or the background chooser.
    pub fn on_key(&mut self, sc: u8) -> bool {
        if sc == 0x01 && (self.open.is_some() || self.bg_picker) {
            self.open = None;
            self.bg_picker = false;
            return true;
        }
        false
    }
}

// ---- background chooser (drawn over the page) -------------------------------------------

impl SettingsApp {
    fn tile_w(r: Rect) -> i32 {
        ((r.w - 64 - 4 * 16) / 5).min(170)
    }
    fn photo_tile(r: Rect, i: usize) -> Rect {
        let tw = Self::tile_w(r);
        Rect::new(r.x + 32 + i as i32 * (tw + 16), r.y + 112, tw, tw * 5 / 8)
    }
    fn colour_tile(r: Rect, i: usize) -> Rect {
        let tw = Self::tile_w(r);
        Rect::new(r.x + 32 + i as i32 * (tw + 16), Self::photo_tile(r, 0).y + tw * 5 / 8 + 72, tw, 56)
    }
    fn custom_tile(r: Rect) -> Rect {
        let tw = Self::tile_w(r);
        Rect::new(r.x + 32, Self::colour_tile(r, 0).y + 56 + 50, tw, tw * 5 / 8)
    }
    fn bg_done(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 148, r.y + 16, 116, 38)
    }

    /// A small picture of background `bg` in `b`.
    fn draw_bg_tile(&self, c: &mut Canvas, b: Rect, bg: usize, selected: bool) {
        if selected {
            c.round_rect(b.x - 4, b.y - 4, b.w + 8, b.h + 8, 10, crate::gfx::accent());
        }
        if bg < FIRST_PHOTO {
            let (_, top, bottom) = BACKGROUNDS[bg];
            for k in 0..b.h {
                c.fill_rect(b.x, b.y + k, b.w, 1, mix(top, bottom, (k * 255 / b.h.max(1)) as u32));
            }
            return;
        }
        let img = if bg < CUSTOM { self.thumbs.get(bg - FIRST_PHOTO) } else { self.custom_thumb.as_ref() };
        match img {
            Some(img) => {
                let px = crate::frame::cover(img, b.w as usize, b.h as usize);
                c.draw_image(&crate::image::Image { w: b.w as usize, h: b.h as usize, px, opaque: true }, b.x, b.y);
            }
            None => {
                c.fill_rect(b.x, b.y, b.w, b.h, rgb(236, 238, 242));
                c.outline_rect(b.x, b.y, b.w, b.h, rgb(210, 214, 220));
                c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, "None yet", Size::Small, false, DIM);
            }
        }
    }

    fn draw_bg_picker(&self, c: &mut Canvas, r: Rect, s: &Settings) {
        c.text(r.x + 32, r.y + 22, "Choose a background", Size::Medium, true, INK);
        let b = Self::bg_done(r);
        c.round_rect(b.x, b.y, b.w, b.h, 8, crate::gfx::accent());
        c.text_centered(b.x + b.w / 2, b.y + b.h / 2 - 9, "Done", Size::Small, true, rgb(255, 255, 255));
        c.text(r.x + 32, Self::photo_tile(r, 0).y - 32, "Nature photos", Size::Small, true, DIM);
        for (i, p) in PHOTOS.iter().enumerate() {
            let b = Self::photo_tile(r, i);
            self.draw_bg_tile(c, b, FIRST_PHOTO + i, s.background == FIRST_PHOTO + i);
            c.text_centered(b.x + b.w / 2, b.y + b.h + 8, p.0, Size::Small, false, INK);
        }
        c.text(r.x + 32, Self::colour_tile(r, 0).y - 32, "Colours", Size::Small, true, DIM);
        for (i, (name, _, _)) in BACKGROUNDS.iter().enumerate() {
            let b = Self::colour_tile(r, i);
            self.draw_bg_tile(c, b, i, s.background == i);
            c.text_centered(b.x + b.w / 2, b.y + 17, name, Size::Small, true, crate::wallpaper::ink(i));
        }
        let b = Self::custom_tile(r);
        c.text(r.x + 32, b.y - 32, "Your photo", Size::Small, true, DIM);
        self.draw_bg_tile(c, b, CUSTOM, s.background == CUSTOM && self.custom_thumb.is_some());
        let x = b.x + b.w + 24;
        c.text(x, b.y + 10, "To use one of your own photos, open it in Photos", Size::Small, false, INK);
        c.text(x, b.y + 34, "and press \"Desktop picture\" at the top.", Size::Small, false, INK);
        if self.custom_thumb.is_some() && s.background != CUSTOM {
            c.text(x, b.y + 66, "Or click the picture on the left to use it again.", Size::Small, false, DIM);
        }
    }

    fn bg_picker_press(&mut self, x: i32, y: i32, r: Rect, s: &Settings) -> SettingsAction {
        if Self::bg_done(r).contains(x, y) {
            self.bg_picker = false;
            return SettingsAction::Redraw;
        }
        let mut n = *s;
        for i in 0..PHOTOS.len() {
            if Self::photo_tile(r, i).contains(x, y) {
                n.background = FIRST_PHOTO + i;
            }
        }
        for i in 0..BACKGROUNDS.len() {
            if Self::colour_tile(r, i).contains(x, y) {
                n.background = i;
            }
        }
        if self.custom_thumb.is_some() && Self::custom_tile(r).contains(x, y) {
            n.background = CUSTOM;
        }
        if n != *s {
            SettingsAction::Change(n)
        } else {
            SettingsAction::None
        }
    }
}
