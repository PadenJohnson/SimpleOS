//! The Solon desktop: app windows (several at once), and a taskbar with the Applications menu.
//! There are deliberately no login, account or download features.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::icons;
use crate::fs::{DirEntry, FsError};
use crate::import::{Action, Import, StorageView};
use crate::library::{unique_name, SaveResult, Storage};
use crate::interrupts::HZ;
use crate::edit::Edits;
use crate::print::{self, Layout, PrinterId, PrinterInfo};
use crate::editor::SaveChoice;
use crate::photos::{Bytes, PhotoAction, Photos, Source};
use crate::settings::{self, Settings};
use crate::settingsui::{Page, SettingsAction, SettingsApp};
use crate::files::{CopyJob, Files, FilesAction};
use crate::diskmgr::{DiskAction, DiskMgr};
use crate::documents::{DocSrc, DocsAction, DocsApp};
use crate::movieui::{MovieAction, MovieApp};
use crate::videos::{VideosAction, VideosApp};
use crate::music::{MusicAction, MusicApp};
use crate::books::{BooksAction, BooksApp};
use crate::mailui::{MailAction, MailApp};
use crate::wiki::{WikiAction, WikiApp};
use crate::soundedit::{EditAction, SoundEditor};
use crate::usb::Usb;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum App {
    Photos,
    PhotoFrame,
    Videos,
    Music,
    SoundEditor,
    Movie,
    Documents,
    Printers,
    Backup,
    Import,
    Files,
    Disks,
    Settings,
    Mines,
    Solitaire,
    FreeCell,
    Sudoku,
    Pinball,
    Shooter,
    Writer,
    Pdf,
    TextEdit,
    Calculator,
    Calendar,
    Paint,
    Books,
    Encyclopedia,
    Guide,
    Clock,
    Notes,
    Contacts,
    Mail,
    Recorder,
    Camera,
    Studio,
    Viewer3d,
    Editor3d,
    Lab,
}

/// The app with this name (as the Applications menu shows it), any case.
pub fn app_named(name: &str) -> Option<App> {
    let mut all = Vec::new();
    for e in APPS {
        match e {
            MenuEntry::App(a) => all.push(a),
            MenuEntry::Folder(f) => all.extend_from_slice(f.apps()),
            MenuEntry::Back => {}
        }
    }
    all.into_iter().find(|a| a.name().eq_ignore_ascii_case(name))
}

impl App {
    pub fn name(self) -> &'static str {
        match self {
            App::Photos => "Photos",
            App::PhotoFrame => "Photo Frame",
            App::Videos => "Videos",
            App::Music => "Music",
            App::SoundEditor => "Sound Editor",
            App::Movie => "Video Editor",
            App::Documents => "Spreadsheets",
            App::Writer => "Writer",
            App::Pdf => "PDF",
            App::TextEdit => "Text Editor",
            App::Calculator => "Calculator",
            App::Viewer3d => "3D Viewer",
            App::Lab => "Experiments",
            App::Editor3d => "3D Editor",
            App::Calendar => "Calendar",
            App::Paint => "Paint",
            App::Books => "Books",
            App::Encyclopedia => "Encyclopedia",
            App::Printers => "Printers",
            App::Backup => "Backup",
            App::Import => "Import",
            App::Files => "Files",
            App::Disks => "Disks",
            App::Settings => "Settings",
            App::Mines => "Mines",
            App::Solitaire => "Solitaire",
            App::FreeCell => "FreeCell",
            App::Sudoku => "Sudoku",
            App::Pinball => "Neon Grill",
            App::Shooter => "Starbase Breach",
            App::Guide => "Show me how",
            App::Clock => "Clock",
            App::Notes => "Notes",
            App::Contacts => "Contacts",
            App::Mail => "Mail",
            App::Recorder => "Voice Recorder",
            App::Camera => "Camera",
            App::Studio => "Recording Studio",
        }
    }


    /// What the app is for, in a few words (the Applications menu shows it for the app the
    /// pointer is on), and more words it can be found by when typing in the menu.
    pub fn about(self) -> (&'static str, &'static str) {
        match self {
            App::Photos => ("Look at your photos, sort them into albums and touch them up", "pictures camera album"),
            App::PhotoFrame => ("Your photos one after another, full screen", "slideshow slide show"),
            App::Videos => ("Watch your videos and films", "movies watch player"),
            App::Music => ("Play your songs and music CDs", "songs cd player audio"),
            App::SoundEditor => ("Cut and tidy up recordings and songs", "audio recording wave"),
            App::Movie => ("Make a film from your photos and videos", "movie film edit"),
            App::Documents => ("Tables of figures: budgets, lists and sums (opens Excel files)", "excel sheet table budget"),
            App::Writer => ("Letters and documents (opens Word files)", "word letter document type"),
            App::Pdf => ("Read and print PDF files", "acrobat document"),
            App::TextEdit => ("Plain text files", "notepad txt"),
            App::Calculator => ("Add up sums, and work out percentages", "sums maths math add"),
            App::Viewer3d => ("Turn 3D models round and look at them (STL and OBJ files)", "3d model stl obj print printer solid shape"),
            App::Lab => ("Stir ink into water, and make ripples on a pond", "ink water pond ripples waves rain smoke fluid science play lab"),
            App::Editor3d => ("Make and change 3D models, the way Blender does", "3d model blender make edit modelling modeling sculpt stl obj print cube"),
            App::Calendar => ("Birthdays, appointments and holidays", "dates diary appointment"),
            App::Paint => ("Draw and paint pictures", "draw drawing colour color"),
            App::Books => ("Read e-books", "ebook epub reading"),
            App::Encyclopedia => ("Look things up in Wikipedia, without the internet", "wikipedia look up"),
            App::Printers => ("Print, scan, and see how much ink is left", "print scan scanner ink"),
            App::Backup => ("Keep a copy of everything on a USB drive", "copy save safe"),
            App::Import => ("Bring in photos and videos from a camera, phone or USB drive", "camera phone usb sd card"),
            App::Files => ("Everything on this computer and on your USB drives", "folders explorer finder documents"),
            App::Disks => ("Your drives: how full they are, and setting them up", "drive storage space"),
            App::Settings => ("The screen, sound, text size, mouse and everything else", "control panel preferences options"),
            App::Mines => ("Find the hidden mines", "minesweeper game"),
            App::Solitaire => ("The classic card game", "cards patience klondike game"),
            App::FreeCell => ("A card game where every deal can be won", "cards patience game"),
            App::Sudoku => ("Fill the grid with the numbers 1 to 9", "numbers puzzle game"),
            App::Pinball => ("Pinball in a 1950s diner", "pinball game"),
            App::Shooter => ("Fight your way through a space station", "shooter space game"),
            App::Guide => ("Step-by-step help with anything on this computer", "help how guide"),
            App::Clock => ("Alarms, timers and a stopwatch", "alarm timer stopwatch time"),
            App::Notes => ("Quick notes and lists", "note list reminder"),
            App::Contacts => ("Names, phone numbers, addresses and birthdays", "address book phone people"),
            App::Mail => ("Read email you bring on a USB stick, with its attachments", "email e-mail message inbox letter eml mbox"),
            App::Recorder => ("Record your voice, a message or a song, from the microphone", "voice record microphone mic memo"),
            App::Camera => ("Take photos with a webcam or the laptop's camera", "webcam photo selfie picture"),
            App::Studio => ("Record your screen, camera and voice into a video, kept on this computer", "obs screen record recorder capture video tutorial webcam"),
        }
    }

    /// The game this app is, if it's one.
    /// A game: its place among the games (what the games' program is started for, and its
    /// place in `Desktop::games`).
    pub fn game(self) -> Option<usize> {
        GAMES.iter().position(|&g| g == self)
    }
    /// The smallest its window can be made (what's in it still fits and makes sense).
    fn min_size(self) -> (i32, i32) {
        match self {
            App::Calculator => (360, 480),
            App::Editor3d => (1000, 600),
            App::Viewer3d => (1010, 520),
            App::Lab => (1010, 640),
            App::Settings => (760, 460),
            App::Mines | App::Sudoku | App::Solitaire | App::FreeCell => (520, 440),
            App::Pinball | App::Shooter => (480, 400),
            // Long toolbars.
            App::Writer | App::Pdf | App::TextEdit | App::Documents => (820, 520),
            App::Movie => (960, 600),
            App::SoundEditor => (920, 560),
            App::Photos | App::Paint => (760, 500),
            App::Videos => (560, 380),
            App::Calendar => (640, 540),
            App::Books => (640, 480),
            App::Encyclopedia => (720, 480),
            App::Guide => (720, 560),
            App::Printers => (860, 600),
            App::Clock => (640, 520),
            App::Notes => (640, 440),
            App::Contacts => (680, 520),
            App::Mail => (680, 480),
            App::Recorder => (600, 440),
            App::Camera => (640, 520),
            App::Studio => (1100, 680),
            App::PhotoFrame | App::Backup | App::Import | App::Disks | App::Files => (640, 440),
            _ => (600, 400),
        }
    }

    fn placeholder(self) -> [&'static str; 2] {
        match self {
            App::Photos => ["No photos yet.", "Plug in a USB drive or SD card, then open Import."],
            App::Videos => ["No videos yet.", "Plug in a USB drive or SD card, then open Import."],
            App::Documents => ["No documents yet.", "Plug in a USB drive or SD card, then open Import."],
            App::Printers => ["No printers found.", "Connect a USB printer to this computer."],
            App::Import => ["No USB drives or cameras detected.", "USB support arrives in an upcoming milestone."],
            App::Settings => ["", ""],
            _ => ["", ""],
        }
    }
}

/// Room kept along the bottom for the dock (windows stay above it).
/// The games, in the order the games' program numbers them (`apps/games`).
const GAMES: [App; 6] = [App::Mines, App::Solitaire, App::FreeCell, App::Sudoku, App::Pinball, App::Shooter];

const BAR_H: i32 = 66;
/// The dock: a floating rounded bar centred at the bottom.
const DOCK_H: i32 = 56;
const DOCK_ICON: i32 = 42;
const DOCK_GAP: i32 = 8;
const TITLE_H: i32 = 38;
/// A window's edges, as bits (dragging them changes its size).
const EDGE_L: u8 = 1;
const EDGE_R: u8 = 2;
const EDGE_T: u8 = 4;
const EDGE_B: u8 = 8;
/// How far outside and inside an edge it can be grabbed, and how far along an edge a corner
/// reaches.
const GRAB_OUT: i32 = 8;
const GRAB_IN: i32 = 4;
const GRAB_CORNER: i32 = 22;

const INK: u32 = rgb(28, 32, 40);
const INK_DIM: u32 = rgb(96, 104, 116);
const WIN_BG: u32 = rgb(251, 251, 253);
/// The frosted glass of the dock and the menus, and of the dark notices (`Canvas::glass`).
const GLASS: u32 = rgb(250, 251, 254);
const DARK_GLASS: u32 = rgb(26, 30, 40);
/// How long something that appears takes to fade in.
const FADE: u64 = HZ * 14 / 100;

/// What can fade in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fade {
    Window(App),
    AppsMenu,
    DeskMenu,
    DockMenu,
    Power,
}

/// What was on the screen under something about to be drawn, to fade it in over.
struct Saved {
    r: Rect,
    px: Vec<u32>,
}

impl Saved {
    fn take(c: &Canvas, r: Rect) -> Saved {
        let (x0, y0) = (r.x.max(0), r.y.max(0));
        let (x1, y1) = ((r.x + r.w).min(c.w as i32), (r.y + r.h).min(c.h as i32));
        let r = Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0));
        let mut px = Vec::with_capacity((r.w * r.h) as usize);
        for y in r.y..r.y + r.h {
            px.extend_from_slice(&c.px[y as usize * c.w + r.x as usize..][..r.w as usize]);
        }
        Saved { r, px }
    }

    /// What's been drawn since, `alpha` of it (0 to 255) over what was there.
    fn fade_in(&self, c: &mut Canvas, alpha: u32) {
        let r = self.r;
        for y in 0..r.h as usize {
            let row = &mut c.px[(r.y as usize + y) * c.w + r.x as usize..][..r.w as usize];
            for (d, &s) in row.iter_mut().zip(&self.px[y * r.w as usize..]) {
                if *d != s {
                    let keep = if alpha >= 128 { *d } else { s } & crate::gfx::KEEP;
                    *d = crate::gfx::mix(s, *d, alpha) | keep;
                }
            }
        }
    }
}

/// The Applications menu, in order (folders open in place).
// The Applications menu starts with the few apps used most, then folders that gather the
// rest by what they're for — so only about a dozen tiles show at once. Typing in the menu
// still finds any app by name, wherever it lives.
const APPS: [MenuEntry; 12] = [
    MenuEntry::App(App::Photos),
    MenuEntry::App(App::Mail),
    MenuEntry::App(App::Files),
    MenuEntry::App(App::Calendar),
    MenuEntry::Folder(Folder::PhotosVideo),
    MenuEntry::Folder(Folder::MusicSound),
    MenuEntry::Folder(Folder::Documents),
    MenuEntry::Folder(Folder::Reading),
    MenuEntry::Folder(Folder::Drawing3d),
    MenuEntry::Folder(Folder::Games),
    MenuEntry::Folder(Folder::Everyday),
    MenuEntry::Folder(Folder::Computer),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Folder {
    PhotosVideo,
    MusicSound,
    Documents,
    Reading,
    Drawing3d,
    Games,
    Everyday,
    Computer,
}

impl Folder {
    fn about(self) -> &'static str {
        match self {
            Folder::PhotosVideo => "Photo Frame, Camera, Videos and the Video Editor",
            Folder::MusicSound => "Music, the Sound Editor and Voice Recorder",
            Folder::Documents => "Writer, Spreadsheets, PDF and Text Editor",
            Folder::Reading => "Books and the Encyclopedia",
            Folder::Drawing3d => "Paint, the 3D Viewer and Editor, and Experiments",
            Folder::Games => "Solitaire, Mines, Sudoku, pinball and more",
            Folder::Everyday => "Clock, Contacts, Notes and Calculator",
            Folder::Computer => "Settings, Disks, Backup, Printers, Import and Show me how",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Folder::PhotosVideo => "Photos & Video",
            Folder::MusicSound => "Music & Sound",
            Folder::Documents => "Documents",
            Folder::Reading => "Reading",
            Folder::Drawing3d => "Drawing & 3D",
            Folder::Games => "Games",
            Folder::Everyday => "Everyday",
            Folder::Computer => "This computer",
        }
    }
    fn apps(self) -> &'static [App] {
        match self {
            Folder::PhotosVideo => &[App::PhotoFrame, App::Camera, App::Videos, App::Movie, App::Studio],
            Folder::MusicSound => &[App::Music, App::SoundEditor, App::Recorder],
            Folder::Documents => &[App::Writer, App::Documents, App::Pdf, App::TextEdit],
            Folder::Reading => &[App::Books, App::Encyclopedia],
            Folder::Drawing3d => &[App::Paint, App::Viewer3d, App::Editor3d, App::Lab],
            Folder::Games => &[App::Solitaire, App::Mines, App::FreeCell, App::Sudoku, App::Pinball, App::Shooter],
            Folder::Everyday => &[App::Clock, App::Contacts, App::Notes, App::Calculator],
            Folder::Computer => &[App::Settings, App::Disks, App::Backup, App::Printers, App::Import, App::Guide],
        }
    }
    fn icon(self) -> icons::Icon {
        icons::Icon::Folder(self.apps())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MenuEntry {
    App(App),
    Folder(Folder),
    Back,
}

impl MenuEntry {
    fn icon(self) -> icons::Icon {
        match self {
            MenuEntry::App(a) => icons::Icon::App(a),
            MenuEntry::Folder(f) => f.icon(),
            MenuEntry::Back => icons::Icon::Back,
        }
    }
    fn name(self) -> &'static str {
        match self {
            MenuEntry::App(a) => a.name(),
            MenuEntry::Folder(f) => f.name(),
            MenuEntry::Back => "Back",
        }
    }
    fn about(self) -> &'static str {
        match self {
            MenuEntry::App(a) => a.about().0,
            MenuEntry::Folder(f) => f.about(),
            MenuEntry::Back => "Back to all the apps",
        }
    }
}

/// The Applications menu's layout: the heading's height, each item's size and spacing, and the
/// line along the bottom saying what the chosen app is for.
const MENU_HEAD: i32 = 64;
const MENU_COL: i32 = 124;
const MENU_ROW: i32 = 110;
const MENU_FOOT: i32 = 44;
/// What the notice's Undo button brings back: something sent to the Recycle bin (its name
/// there), or a note, person, event or alarm that was just deleted.
enum Undo {
    Bin(String),
    /// Several things back from the Recycle bin (Photos' Duplicates).
    Bins(Vec<String>),
    Note(crate::notes::Note),
    Contact(crate::contacts::Contact),
    Event(crate::calendar::Event),
    Alarm(crate::clock::Alarm),
}

/// Something opened lately: its app, its file (name and size), and what to call it.
#[derive(Clone, PartialEq)]
struct Recent {
    app: App,
    name: String,
    size: u64,
    title: String,
}

/// A row of the menu's search results (your files, people, notes).
const FIND_ROW: i32 = 46;

/// How well an app is what's typed in the Applications menu (lower is better; None: not at
/// all): its name begins with it, a word of its name does, or a word of what it's for or is
/// known as does (any case).
fn app_rank(a: App, find: &str) -> Option<u8> {
    let f = find.trim().to_ascii_lowercase();
    if f.is_empty() {
        return Some(0);
    }
    let name = a.name().to_ascii_lowercase();
    if name.starts_with(&f) {
        Some(0)
    } else if name.split(' ').any(|w| w.starts_with(&f)) {
        Some(1)
    } else if app_matches(a, find) {
        Some(2)
    } else {
        // A slip or two: "calender", "exel", "wrighter" (`math::fuzzy`), its name or a word
        // it's known by.
        let (about, more) = a.about();
        let hay = alloc::format!("{} {} {}", name, about.to_ascii_lowercase(), more);
        let words: Vec<&str> = f.split_whitespace().collect();
        crate::math::fuzzy::near_all(&hay, &words).map(|_| 3)
    }
}

/// Whether an app is what's typed in the Applications menu: its name, or a word of what it's
/// for or is known as, begins with it (any case).
fn app_matches(a: App, find: &str) -> bool {
    let f = find.trim().to_ascii_lowercase();
    if f.is_empty() {
        return true;
    }
    let (about, more) = a.about();
    let name = a.name().to_ascii_lowercase();
    name.starts_with(&f) || name.split(' ').any(|w| w.starts_with(&f)) || about.to_ascii_lowercase().split([' ', ',', '(', ')', ':']).chain(more.split(' ')).any(|w| w.len() > 2 && w.starts_with(&f) && f.len() >= 2)
}

/// What the taskbar's right-click menu does: switches, and ways into Settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DockOpt {
    Every,
    Date,
    Clock24,
    Sound,
    Screens,
    Gather,
}

/// What's in the dock.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DockItem {
    Apps,
    Entry(MenuEntry),
    /// Bring every window back into view (shown while any is open).
    Gather,
    /// Kids mode: the padlock a grown-up clicks (with the PIN) to turn it off.
    Lock,
    /// The on-screen keyboard (shown once a touch screen has been used).
    Keyboard,
    /// A laptop's battery: its charge, beside the clock.
    Battery,
    Power,
}

/// What the grown-up PIN's keypad is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PinFor {
    /// Choosing a new PIN (then kids mode goes on, if `then_on`), and typing it again.
    Choose { then_on: bool },
    Again { pin: u32, then_on: bool },
    /// Turning kids mode off.
    Unlock,
    /// Skipping a break, or keeping the computer on past bedtime tonight.
    SkipBreak,
    Bedtime,
    /// The PIN of the person picked in "Who's using the computer?".
    Person(u32),
    /// Choosing a PIN of one's own, and typing it again.
    OwnChoose,
    OwnAgain(u32),
}

struct PinPad {
    purpose: PinFor,
    digits: String,
    /// The last try was wrong (or the two didn't match).
    wrong: bool,
}

impl PinPad {
    fn new(purpose: PinFor) -> PinPad {
        PinPad { purpose, digits: String::new(), wrong: false }
    }
    /// The title and the line under it.
    fn words(&self) -> (&'static str, &'static str) {
        match (self.purpose, self.wrong) {
            (PinFor::Choose { .. }, false) => ("Choose a grown-up PIN", "Four numbers kids don't know"),
            (PinFor::Choose { .. }, true) => ("Choose a grown-up PIN", "The two didn't match. Try again"),
            (PinFor::Again { .. }, _) => ("Type it again", "To be sure it's right"),
            (PinFor::Unlock, false) => ("Grown-ups only", "Type the PIN to turn kids mode off"),
            (PinFor::Unlock, true) | (PinFor::SkipBreak, true) | (PinFor::Bedtime, true) => ("Grown-ups only", "That's not it. Try again"),
            (PinFor::SkipBreak, false) => ("Grown-ups only", "Type the PIN to skip this break"),
            (PinFor::Bedtime, false) => ("Grown-ups only", "Type the PIN to keep it on tonight"),
            (PinFor::Person(_), false) => ("Type your PIN", "Your four numbers"),
            (PinFor::Person(_), true) => ("Type your PIN", "That's not it. Try again"),
            (PinFor::OwnChoose, false) => ("Choose your PIN", "Four numbers, so only you open your desktop"),
            (PinFor::OwnChoose, true) => ("Choose your PIN", "The two didn't match. Try again"),
            (PinFor::OwnAgain(_), _) => ("Type it again", "To be sure it's right"),
        }
    }
}

/// A window being made bigger or smaller by dragging one of its edges or corners: which,
/// the window as it was, and where the drag started.
#[derive(Clone, Copy)]
struct Resize {
    app: App,
    edges: u8,
    start: Rect,
    from: (i32, i32),
}

struct Window {
    app: App,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    minimized: bool,
    /// Where it was before being maximized.
    restore: Option<Rect>,
}

impl Window {
    fn rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.w, self.h)
    }
    fn title_bar(&self) -> Rect {
        Rect::new(self.x, self.y, self.w, TITLE_H)
    }
    fn close_box(&self) -> Rect {
        Rect::new(self.x + self.w - TITLE_H, self.y, TITLE_H, TITLE_H)
    }
    fn max_box(&self) -> Rect {
        Rect::new(self.x + self.w - 2 * TITLE_H, self.y, TITLE_H, TITLE_H)
    }
    fn min_box(&self) -> Rect {
        Rect::new(self.x + self.w - 3 * TITLE_H, self.y, TITLE_H, TITLE_H)
    }
    /// The area the app draws into.
    fn body(&self) -> Rect {
        Rect::new(self.x, self.y + TITLE_H + 1, self.w, self.h - TITLE_H - 1)
    }
    /// Which of its edges (EDGE_* bits) the point grabs for resizing: within a few pixels of
    /// one, inside or out; near a corner, both of its edges. Maximized windows have none, and
    /// inside the title bar only the very top does (its buttons are at the right end).
    fn edges_at(&self, x: i32, y: i32) -> u8 {
        if self.minimized || self.restore.is_some() {
            return 0;
        }
        let r = self.rect();
        if x < r.x - GRAB_OUT || x >= r.x + r.w + GRAB_OUT || y < r.y - GRAB_OUT || y >= r.y + r.h + GRAB_OUT {
            return 0;
        }
        let in_title = y >= r.y && y < r.y + TITLE_H;
        let side_in = if in_title { 0 } else { GRAB_IN };
        let buttons = Rect::new(r.x + r.w - 3 * TITLE_H, r.y, 3 * TITLE_H, TITLE_H);
        let near_l = x < r.x + side_in;
        let near_r = x >= r.x + r.w - side_in;
        let near_t = y < r.y || (y < r.y + 3 && !buttons.contains(x, y));
        let near_b = y >= r.y + r.h - GRAB_IN;
        let (cl, cr) = (x < r.x + GRAB_CORNER, x >= r.x + r.w - GRAB_CORNER);
        let (ct, cb) = (y < r.y + GRAB_CORNER, y >= r.y + r.h - GRAB_CORNER);
        let mut e = 0;
        if near_l || near_r {
            e |= if near_l { EDGE_L } else { EDGE_R };
            e |= if ct { EDGE_T } else if cb { EDGE_B } else { 0 };
        }
        if near_t || near_b {
            e |= if near_t { EDGE_T } else { EDGE_B };
            e |= if cl { EDGE_L } else if cr { EDGE_R } else { 0 };
        }
        e
    }
}

/// A phone's newest document, offered to continue on this computer.
struct Handoff {
    phone: u32,
    phone_name: String,
    vol: usize,
    entry: DirEntry,
}

/// Kinds of files offered to continue working on (the documents Solon's apps edit).
const HANDOFF_KINDS: [&str; 6] = ["docx", "xlsx", "csv", "pdf", "txt", "md"];

pub struct Desktop {
    w: i32,
    h: i32,
    /// Open windows, bottom to top (the last one not minimized has the focus).
    windows: Vec<Window>,
    /// Apps in the order they were opened (the taskbar buttons).
    order: Vec<App>,
    /// Moving a window: (app, offset of the pointer from its corner).
    drag: Option<(App, i32, i32)>,
    /// Changing a window's size (dragging an edge or corner).
    resize: Option<Resize>,
    clock: (u8, u8),
    /// Last click on a title bar (double-click maximizes).
    last_title: Option<(App, u64)>,
    /// Where the left button went down, while it's held and the pointer hasn't yet moved
    /// further than a wobble (Settings > Mouse > Steady clicks): until then it's a click.
    press_at: Option<(i32, i32)>,
    /// The last notice read aloud (Settings > Sound > Read notices aloud).
    notice_read: Option<String>,
    /// The Windows key is down (with + or - it changes the magnifier).
    win_down: bool,
    /// The grown-up PIN's keypad, while it's showing.
    pin_pad: Option<PinPad>,
    /// The people who use the computer (`people.rs`), who's using it now, "Who's using the
    /// computer?" while it's showing, and a person's name and picture being added or changed.
    people: crate::people::People,
    person: u32,
    who: Option<crate::people::WhoScreen>,
    person_form: Option<crate::people::PersonForm>,
    /// Kids mode's screen time: when this stretch of use began, a break under way (until
    /// then), bedtime showing (since then), and the night a grown-up kept it on.
    use_from: u64,
    rest: Option<u64>,
    bed_since: Option<u64>,
    bedtime_waived: Option<(u16, u8, u8)>,
    /// Boot option "screentimetest": screen time's minutes are seconds.
    pub fast_minutes: bool,
    /// Something just went to the Recycle bin: its name there, and until when the notice
    /// offers Undo.
    undo: Option<(Undo, String, u64)>,
    /// The Applications menu is open (and which item the keyboard is on).
    apps_menu: Option<usize>,
    /// What's typed in the Applications menu to find an app.
    menu_find: String,
    /// What was last watched, read, played and worked on, newest first (Recent.txt): the
    /// desktop's "carry on" cards.
    recent: Vec<Recent>,
    recent_loaded: bool,
    recent_check: u64,
    /// The Applications menu's search: your files listed once per search (search.rs), and
    /// the things found for what's typed now (shown under the apps found).
    find_index: Option<crate::search::Index>,
    find_hits: Vec<crate::search::Hit>,
    /// Alt is held (Alt+Print Screen takes the window in front).
    alt_held: bool,
    shift_held: bool,
    /// Ctrl held (the window in front alone can't be drawn again after a shortcut).
    ctrl_held: bool,
    /// Counts changes to the settings (for `frame_key`).
    settings_rev: u64,
    /// The last tick's only redraw was the window in front's list gliding.
    glide_only: bool,
    /// Boot option "testtouch": when to make its swipe.
    touch_test_at: Option<u64>,
    /// When the internal disks are next asked about their health, and whether a warning
    /// has been shown since start.
    next_health: u64,
    health_told: bool,
    /// A screenshot asked for (the part of the desktop to take), taken at the end of the next
    /// drawing; then the picture, saved on the next tick.
    shot_req: Option<Rect>,
    shot_img: Option<crate::image::Image>,
    /// The right-click menu on the desktop: where it opened, and the item under the pointer.
    desk_menu: Option<(i32, i32, Option<usize>)>,
    /// "Continue working on your last document?" for a phone's newest document, and the
    /// phones already looked at (until they're unplugged).
    handoff: Option<Handoff>,
    handoff_seen: Vec<u32>,
    /// The Applications menu is showing a folder.
    folder: Option<Folder>,
    /// Icons drawn small, for the dock (42 px) and title bars (22 px).
    dock_icons: Vec<(icons::Icon, crate::image::Image)>,
    title_icons: Vec<(icons::Icon, crate::image::Image)>,
    /// The wallpaper, drawn once per size and choice: for the whole desktop, and for each
    /// screen (kept, so arranging the screens differently doesn't draw them again).
    wallpaper: Option<Wall>,
    screen_walls: Vec<Wall>,
    /// The highlight colour was last worked out for this background and choice.
    accent_for: Option<(usize, usize)>,
    /// Scrolling by the wheel gliding to its place: the app, where it's going, the spring
    /// carrying it, and when it was last moved.
    glide: Option<(App, i32, crate::math::motion::Spring, u64)>,
    /// Night light: how far on it is (0 to 1, easing towards where the hour and the setting
    /// say), when last stepped, and whether the screens need everything sent again.
    night: crate::math::motion::Spring,
    night_at: u64,
    /// "At sunset": today's sunrise and sunset for the town (the date and town worked out for).
    night_sun: ((u16, u8, u8, u16), Option<f64>, Option<f64>, bool),
    screen_refresh: bool,
    /// Where the firmware's picture is (physical), to tell whose display engine shows it.
    pub main_fb_phys: u64,
    /// The user's own desktop picture (file bytes), once looked for in Solon storage.
    custom_wallpaper: Option<Vec<u8>>,
    custom_checked: bool,
    /// The games: each a program of its own while its window is open (`user.rs`,
    /// `apps/games`), in `GAMES`' order.
    games: [crate::user::Hosted; GAMES.len()],
    photos: Photos,
    import: Import,
    usb: Usb,
    /// Short notice in the top bar, with the tick it disappears at.
    toast: Option<(String, u64)>,
    /// A laptop's batteries and charger (`aml.rs` reads them), and the lowest charge warned
    /// about since it was last plugged in.
    power: Option<crate::battery::Power>,
    /// When that reading came (ticks).
    power_at: u64,
    power_warned: u8,
    /// The volume before the mute key, to go back to.
    volume_before_mute: u8,
    /// The taskbar item under the pointer.
    dock_hover: Option<DockItem>,
    /// Calendar reminders showing (the first on screen), the ones already shown (so each
    /// goes off once), and ones put off ("In 10 minutes") until a moment (abs_minutes).
    reminders: Vec<crate::calendar::Due>,
    reminded: Vec<String>,
    snoozed: Vec<(i64, crate::calendar::Due)>,
    /// The pretend scanner (boot option "testscanner"), and the scan under way or the last
    /// one (its pages, preview and where it went).
    test_scanner: Option<crate::scan::TestScanner>,
    scan: Option<ScanSession>,
    drive_ids: Vec<u32>,
    storage: Storage,
    /// Cached storage status for the Import window (disk scans are slow-ish).
    storage_view: StorageView,
    job: Option<ImportJob>,
    /// The mouse was pressed inside the Photos window; send it moves until release.
    capture: bool,
    /// F12 diagnostics overlay.
    show_log: bool,
    /// Diagnostics: how many lines up from the newest.
    log_scroll: usize,
    test_printer: Option<PrinterInfo>,
    pending_print: Option<(Vec<Source>, Layout, PrinterInfo)>,
    settings: Settings,
    settings_app: SettingsApp,
    /// When Settings > This PC next redraws its live readings.
    next_live: u64,
    /// Physical screen size (the desktop itself may be drawn smaller and enlarged).
    screen: (usize, usize),
    /// The screens, in desktop pixels (the canvas covers them all), and which monitor each is
    /// (0: the one the PC started on, 1: the second). The main one has the dock, the clock,
    /// messages and new windows. With one screen: (0, 0, w, h).
    screens: Vec<Rect>,
    screen_ids: Vec<usize>,
    main: usize,
    /// The screen of the last click: new windows open there, and its taskbar (if it has one)
    /// shows the Applications and power menus.
    here: usize,
    /// The taskbar's right-click menu: where it was opened, and the item under the pointer.
    dock_menu: Option<(i32, i32, Option<usize>)>,
    /// What has just appeared and is fading in (since when), and what showed last time it
    /// was drawn (to tell what's new).
    appear: Vec<(Fade, u64)>,
    seen_windows: Vec<App>,
    menus_shown: [bool; 4],
    date: (u16, u8, u8),
    power_menu: bool,
    /// One-time notice: Solon runs from its USB stick and could be installed.
    install_notice: bool,
    /// A new screen resolution being tried: the one to go back to, and when.
    display_trial: Option<(Option<(u32, u32)>, u64)>,
    display_checked: bool,
    /// The internal disk Solon started from (it's installed there), for update notices.
    installed_disk: Option<usize>,
    confirm: Option<PowerRequest>,
    screen_off: bool,
    /// Asleep: the screen dark, the backlight off, disks stopped (a key, a click, the lid or
    /// the power button wakes it). Why it went to sleep, for the log.
    asleep: bool,
    /// The lid as last seen (None: no lid).
    lid_seen: Option<bool>,
    /// The battery nearly empty: turn off at this time unless the charger comes.
    low_off_at: Option<u64>,
    /// The Bluetooth state Settings last showed.
    bt_shown: Option<crate::bt::Status>,
    /// Deep sleep works on this computer (the firmware can, and Solon can light the screen
    /// again afterwards).
    deep_ok: bool,
    deep_choose: bool,
    /// This computer can hibernate (main.rs says).
    hibernate_ok: bool,
    /// Apps whose turn failed since the last tick (`guarded`).
    failed_apps: Vec<App>,
    /// Boot option "failtest": the app to fail, and how.
    fail_test: Option<(App, u8)>,
    /// More ways for that app to fail, one after another (it's opened again after each).
    fail_more: Vec<u8>,
    files: Files,
    disks: DiskMgr,
    copy: Option<CopyJob>,
    docs: DocsApp,
    /// Writer, PDF and the Text Editor.
    doc_apps: Vec<(App, alloc::boxed::Box<dyn crate::docshell::DocApp>)>,
    movie: MovieApp,
    /// The Calculator runs separately: a program of its own (`user.rs`, `apps/calculator`).
    calculator: crate::user::Hosted,
    viewer3d: crate::viewer3d::Viewer3d,
    lab: crate::lab::Lab,
    editor3d: crate::editor3d::Editor3d,
    printers_app: crate::printers::PrintersApp,
    /// The local network: printers and scanners in the house, never the internet.
    net: crate::lan::Net,
    backup: crate::backup::BackupApp,
    frame_app: crate::frame::FrameApp,
    /// The photo frame / screensaver, while it's showing.
    slideshow: Option<crate::frame::Slideshow>,
    /// A scroll bar being dragged: the app, and where on the bar it was grabbed.
    sb_drag: Option<(App, i32)>,
    /// When the mouse or keyboard was last used, and where the pointer was.
    last_input: u64,
    pointer: (i32, i32),
    calendar: crate::calendar::CalendarApp,
    clock_app: crate::clock::ClockApp,
    recorder: crate::recorder::Recorder,
    camera: crate::camera::Camera,
    studio: crate::studio::Studio,
    osk: crate::osk::Osk,
    notes: crate::notes::NotesApp,
    contacts: crate::contacts::ContactsApp,
    /// An alarm or a timer is ringing: chime again every few seconds until this tick (or until
    /// it's dismissed); when it last chimed.
    ring_until: u64,
    last_ring: u64,
    videos: VideosApp,
    music: MusicApp,
    books: BooksApp,
    mail: MailApp,
    wiki: WikiApp,
    guide: crate::guide::GuideApp,
    /// "Show me" in a guide: a ring around the real button, until then (ticks).
    hint: Option<(crate::guide::Target, u64)>,
    sound_edit: SoundEditor,
    /// Spreadsheet pages waiting to be printed (on the next tick, after the notice shows).
    pending_sheet_print: Option<(Vec<Canvas>, Layout, PrinterInfo)>,
    /// A phone import to start on the next tick (after the "looking" notice shows).
    pending_phone_import: Option<(String, u32, usize)>,
    /// An edited photo to save on the next tick (after the "saving" notice shows).
    pending_save: Option<(usize, SaveChoice, Edits, Vec<crate::edit::Spot>)>,
    request: Option<PowerRequest>,
}

/// Things only the main loop can do (it owns the screen).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PowerRequest {
    /// Text size changed: redo the display scaling.
    Rescale,
    Restart,
    ShutDown,
    /// Deep sleep (S3): main.rs stops the devices, sleeps, and sets them up again.
    DeepSleep,
    /// Everything in memory saved to Solon storage and the computer switched off; the next
    /// start carries on from here (main.rs and hibernate.rs).
    Hibernate,
}

/// The file Hibernate saves into (hibernate.rs, on PCs).
#[cfg(target_arch = "x86_64")]
const HIBERNATE_FILE: &str = crate::hibernate::FILE;
#[cfg(not(target_arch = "x86_64"))]
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
const HIBERNATE_FILE: &str = "Hibernate.sys";

/// Copying photos from a USB drive into the library, one file per tick.
struct ImportJob {
    drive: u32,
    vol: usize,
    dest: DirEntry,
    files: Vec<DirEntry>,
    /// What the destination folder already holds: (name, size).
    existing: Vec<(String, u64)>,
    done: usize,
    saved: usize,
    skipped: usize,
    failed: usize,
    /// From a phone: its serial (to remember what was imported) and the big file in progress.
    serial: Option<String>,
    stream: Option<(crate::fs::Pending, DirEntry, u64)>,
    keys: Vec<String>,
    /// Phone items left out because they were imported before.
    seen_before: usize,
}

const PHONE_INDEX: &str = "PhoneImports.txt";

/// The user's own desktop picture in Solon storage (JPEG or PNG).
const CUSTOM_NAMES: [&str; 2] = ["Desktop picture.jpg", "Desktop picture.png"];

/// The desktop wallpaper at one size, with the colours for text drawn on it.
struct Wall {
    bg: usize,
    w: i32,
    h: i32,
    /// Made for a screen with the big clock (shaded behind it if the clock is white).
    clock: bool,
    px: Vec<u32>,
    /// Clock and date colour, and whether they need a shadow; the hint along the bottom.
    ink: (u32, bool),
    hint: (u32, bool),
}

/// How an imported phone file is remembered.
fn phone_key(serial: &Option<String>, f: &DirEntry) -> String {
    format!("{}	{}	{}", serial.as_deref().unwrap_or(""), f.name, f.size)
}

impl Desktop {
    /// Library photos as Photos-app items.
    fn library_items(storage: &mut Storage, usb: &mut Usb) -> Vec<(String, Source)> {
        storage.all_photos(usb).into_iter().map(|(dir, e)| (e.name.clone(), Source::Library { dir, entry: e })).collect()
    }

    fn refresh_storage_view(&mut self) {
        let library = self.storage.library.as_ref().map(|l| (l.disk_name.clone(), 0, 0));
        let library = library.map(|(n, _, _)| (n, self.storage.free_bytes(), self.storage.size()));
        let options = if library.is_none() {
            self.storage.setup_options().into_iter().map(|o| (o.disk, o.disk_name, o.bytes, o.blank)).collect()
        } else {
            Vec::new()
        };
        self.storage_view = StorageView { library, options, job: self.job.as_ref().map(|j| (j.done, j.files.len())) };
    }

    /// Show the library in Photos (used at boot and after imports).
    pub fn show_library(&mut self) -> bool {
        let items = Self::library_items(&mut self.storage, &mut self.usb);
        if items.is_empty() {
            return false;
        }
        self.photos.set(String::from("Solon library"), items, None);
        self.load_collections();
        let dates = self.storage.read_root_file(&mut self.usb, "PhotoDates.txt");
        let dates = dates.as_deref().and_then(|b| core::str::from_utf8(b).ok()).map(String::from);
        self.photos.set_dates(dates.as_deref());
        true
    }

    /// Photos' favourites (the person's own) and albums (everyone's), from Solon storage.
    fn load_collections(&mut self) {
        let fav = self.read_own("Favorites.txt");
        let alb = self.storage.read_root_file(&mut self.usb, "Albums.txt");
        let text = |b: &Option<Vec<u8>>| b.as_deref().and_then(|b| core::str::from_utf8(b).ok()).map(String::from);
        let (fav, alb) = (text(&fav), text(&alb));
        self.photos.set_collections(fav.as_deref(), alb.as_deref());
    }

    /// The name of one of the library's files for the person using the computer: their own
    /// copy of notes, contacts, the calendar... (`people::own_file`), anything else as it is.
    fn own(&self, name: &str) -> String {
        crate::people::own_file(name, self.person)
    }

    fn read_own(&mut self, name: &str) -> Option<Vec<u8>> {
        let f = self.own(name);
        self.storage.read_root_file(&mut self.usb, &f)
    }

    fn write_own(&mut self, name: &str, data: &[u8]) -> Result<(), FsError> {
        let f = self.own(name);
        self.storage.write_root_file(&mut self.usb, &f, data)
    }

    /// `w`, `h`: the (possibly scaled-down) desktop size; `screen`: the physical screen size.
    pub fn new(w: usize, h: usize, photos: Photos, usb: Usb, storage: Storage, settings: Settings, screen: (usize, usize)) -> Self {
        let mut d = Self {
            w: w as i32,
            h: h as i32,
            windows: Vec::new(),
            order: Vec::new(),
            drag: None,
            resize: None,
            clock: (0, 0),
            last_title: None,
            press_at: None,
            notice_read: None,
            win_down: false,
            pin_pad: None,
            people: crate::people::People::default(),
            person: 1,
            who: None,
            person_form: None,
            undo: None,
            use_from: 0,
            rest: None,
            bed_since: None,
            bedtime_waived: None,
            fast_minutes: false,
            apps_menu: None,
            menu_find: String::new(),
            recent: Vec::new(),
            recent_loaded: false,
            recent_check: 0,
            find_index: None,
            find_hits: Vec::new(),
            alt_held: false,
            shift_held: false,
            ctrl_held: false,
            settings_rev: 0,
            glide_only: false,
            touch_test_at: None,
            next_health: Self::now() + 20 * HZ,
            health_told: false,
            shot_req: None,
            shot_img: None,
            desk_menu: None,
            handoff: None,
            handoff_seen: Vec::new(),
            folder: None,
            dock_icons: Vec::new(),
            title_icons: Vec::new(),
            wallpaper: None,
            screen_walls: Vec::new(),
            accent_for: None,
            glide: None,
            night: crate::math::motion::Spring::new(0.0, 2.0),
            night_at: 0,
            night_sun: ((0, 0, 0, 0), None, None, false),
            screen_refresh: false,
            main_fb_phys: 0,
            custom_wallpaper: None,
            custom_checked: false,
            games: GAMES.map(|g| crate::user::Hosted::new(g.name(), &crate::user::programs::GAMES, g.game().unwrap() as u64)),
            photos,
            import: Import::new(),
            drive_ids: usb.drives.iter().map(|d| d.id).chain(usb.phones.iter().map(|p| p.id)).collect(),
            usb,
            toast: None,
            power: None,
            power_at: 0,
            power_warned: 100,
            volume_before_mute: 50,
            dock_hover: None,
            reminders: Vec::new(),
            reminded: Vec::new(),
            snoozed: Vec::new(),
            test_scanner: None,
            scan: None,
            storage,
            storage_view: StorageView { library: None, options: Vec::new(), job: None },
            job: None,
            capture: false,
            show_log: false,
            log_scroll: 0,
            test_printer: None,
            pending_print: None,
            settings,
            settings_app: SettingsApp::new(),
            next_live: 0,
            screen,
            screens: Vec::from([Rect::new(0, 0, w as i32, h as i32)]),
            screen_ids: Vec::from([0]),
            main: 0,
            here: 0,
            dock_menu: None,
            appear: Vec::new(),
            seen_windows: Vec::new(),
            menus_shown: [false; 4],
            date: crate::rtc::date(),
            power_menu: false,
            install_notice: false,
            display_trial: None,
            display_checked: false,
            installed_disk: None,
            confirm: None,
            screen_off: false,
            asleep: false,
            lid_seen: None,
            low_off_at: None,
            bt_shown: None,
            deep_ok: false,
            deep_choose: false,
            hibernate_ok: false,
            failed_apps: Vec::new(),
            fail_test: None,
            fail_more: Vec::new(),
            files: Files::new(),
            disks: DiskMgr::new(),
            copy: None,
            docs: DocsApp::new(),
            doc_apps: crate::docapps::all(),
            movie: MovieApp::new(),
            calculator: crate::user::Hosted::new("Calculator", &crate::user::programs::CALCULATOR, 0),
            viewer3d: crate::viewer3d::Viewer3d::new(),
            lab: crate::lab::Lab::new(),
            editor3d: crate::editor3d::Editor3d::new(),
            printers_app: crate::printers::PrintersApp::new(),
            net: crate::lan::Net::new(),
            backup: crate::backup::BackupApp::new(),
            frame_app: crate::frame::FrameApp::new(),
            slideshow: None,
            sb_drag: None,
            last_input: 0,
            pointer: (-1, -1),
            calendar: crate::calendar::CalendarApp::new(),
            clock_app: crate::clock::ClockApp::new(),
            recorder: crate::recorder::Recorder::new(),
            camera: crate::camera::Camera::new(),
            studio: crate::studio::Studio::new(),
            osk: crate::osk::Osk::new(),
            notes: crate::notes::NotesApp::new(),
            contacts: crate::contacts::ContactsApp::new(),
            ring_until: 0,
            last_ring: 0,
            videos: VideosApp::new(),
            music: MusicApp::new(),
            books: BooksApp::new(),
            mail: MailApp::new(),
            wiki: WikiApp::new(),
            guide: crate::guide::GuideApp::new(),
            hint: None,
            sound_edit: SoundEditor::new(),
            pending_sheet_print: None,
            pending_phone_import: None,
            pending_save: None,
            request: None,
        };
        d.refresh_storage_view();
        if let Some(t) = d.storage.read_root_file(&mut d.usb, "WiFi.txt") {
            d.net.load_saved(core::str::from_utf8(&t).unwrap_or(""));
        }
        // More than one person: who's using it? (Until someone's picked, it's the first
        // person's settings, as Settings.txt has them.)
        if let Some(t) = d.storage.read_root_file(&mut d.usb, "People.txt") {
            d.people = crate::people::People::from_text(core::str::from_utf8(&t).unwrap_or(""));
            kprintln!("people: {} on this computer", d.people.list.len());
            d.load_pictures();
            // (Just one person, with a PIN: it's asked for too.)
            if d.people.several() || d.people.get(1).is_some_and(|p| p.has_pin()) {
                let first = d.people.list.iter().position(|p| p.id == 1).unwrap_or(0);
                d.who = Some(crate::people::WhoScreen::new(true, first));
            }
        }
        d.people_status();
        d.installed_disk = d.usb.boot_disk_id().and_then(|id| d.storage.boot_internal(id));
        d.install_notice = !d.settings.install_notice && !d.settings.kids && (0..d.storage.disk_count()).any(|i| crate::install::blocker(&d.storage, &d.usb, i).is_none());
        crate::library::set_kids_lock(d.settings.kids);
        if d.install_notice {
            kprintln!("solon: showing the install notice");
        }
        d
    }

    // ---- settings and power ------------------------------------------------------------

    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// Something only the main loop can do (rescale the display, restart, shut down).
    pub fn take_request(&mut self) -> Option<PowerRequest> {
        let r = self.request.take();
        if matches!(r, Some(PowerRequest::DeepSleep | PowerRequest::Hibernate | PowerRequest::ShutDown | PowerRequest::Restart)) {
            // A drive whose real size is being checked gets back what was in its empty space first.
            self.disks.wind_up(&mut self.usb);
        }
        r
    }

    /// The desktop is now drawn at a new (scaled) size.
    /// The resolution the desktop is now shown at.
    pub fn set_screen(&mut self, res: (usize, usize)) {
        self.screen = res;
    }

    /// The screens' places in the desktop (several for an extended desktop): which monitor
    /// each is and where, the canvas `w` x `h` covering them all; `main` (an index into
    /// `screens`) is the one with the dock. Windows stay on the monitor they were on, if it's
    /// still in use, and otherwise move to the main screen.
    pub fn set_layout(&mut self, w: usize, h: usize, screens: Vec<(usize, Rect)>, main: usize) {
        let old: Vec<(usize, Rect)> = self.screen_ids.iter().copied().zip(self.screens.iter().copied()).collect();
        let old_main = self.main_screen();
        let screens = if screens.is_empty() { Vec::from([(0, Rect::new(0, 0, w as i32, h as i32))]) } else { screens };
        self.w = w as i32;
        self.h = h as i32;
        self.screen_ids = screens.iter().map(|s| s.0).collect();
        self.screens = screens.iter().map(|s| s.1).collect();
        self.main = main.min(self.screens.len() - 1);
        let new_main = self.main_screen();
        for i in 0..self.windows.len() {
            let r = self.windows[i].rect();
            let (cx, cy) = (r.x + r.w / 2, r.y + TITLE_H / 2);
            // The monitor it was on (or nearest), and where that monitor is now.
            let from = old.iter().copied().min_by_key(|(_, s)| {
                let dx = (cx - cx.clamp(s.x, s.x + s.w - 1)) as i64;
                let dy = (cy - cy.clamp(s.y, s.y + s.h - 1)) as i64;
                dx * dx + dy * dy
            });
            let (from, to) = match from {
                Some((id, f)) => (f, screens.iter().find(|s| s.0 == id).map_or(new_main, |s| s.1)),
                None => (old_main, new_main),
            };
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            let win = &mut self.windows[i];
            win.x += dx;
            win.y += dy;
            if let Some(rr) = &mut win.restore {
                rr.x += dx;
                rr.y += dy;
            }
        }
        self.desk_menu = None;
        self.dock_menu = None;
        self.here = self.main;
        self.wallpaper = None;
        self.fit_windows();
    }

    /// The main screen (the dock, the clock, messages, new windows).
    fn main_screen(&self) -> Rect {
        self.screens.get(self.main).copied().unwrap_or(Rect::new(0, 0, self.w, self.h))
    }

    /// The screen a point is on, or else the nearest.
    fn screen_at(&self, x: i32, y: i32) -> Rect {
        let dist = |r: &Rect| {
            let dx = if x < r.x { r.x - x } else if x >= r.x + r.w { x - r.x - r.w + 1 } else { 0 };
            let dy = if y < r.y { r.y - y } else if y >= r.y + r.h { y - r.y - r.h + 1 } else { 0 };
            dx as i64 * dx as i64 + dy as i64 * dy as i64
        };
        self.screens.iter().copied().min_by_key(dist).unwrap_or(self.main_screen())
    }

    /// Screen `k` has a taskbar: the main one, and every screen when Settings say so.
    fn has_dock(&self, k: usize) -> bool {
        k == self.main || (self.settings.dock_all && k < self.screens.len())
    }

    /// The taskbar in use: the one on the screen of the last click, else the main screen's.
    fn dock_screen(&self) -> Rect {
        if self.here < self.screens.len() && self.has_dock(self.here) {
            self.screens[self.here]
        } else {
            self.main_screen()
        }
    }

    /// The screen whose taskbar strip (along its bottom) is at (x, y).
    fn dock_strip_at(&self, x: i32, y: i32) -> Option<usize> {
        (0..self.screens.len()).find(|&k| self.has_dock(k) && self.screens[k].contains(x, y) && y >= self.screens[k].y + self.screens[k].h - BAR_H)
    }

    /// Where windows go on a screen: all of it, less its taskbar if it has one.
    fn work_on(&self, s: Rect) -> Rect {
        let docked = s == self.main_screen() || self.screens.iter().position(|&r| r == s).is_some_and(|k| self.has_dock(k));
        if docked {
            Rect::new(s.x, s.y, s.w, s.h - BAR_H)
        } else {
            s
        }
    }

    /// Run `f` on the main screen's part of the canvas as if it were the whole canvas (for
    /// things drawn at full size: the slideshow, the diagnostics).
    fn on_main(&self, c: &mut Canvas, f: impl FnOnce(&mut Canvas)) {
        let m = self.main_screen();
        if m == Rect::new(0, 0, c.w as i32, c.h as i32) {
            f(c);
            return;
        }
        let (mx, my, mw, mh) = (m.x.max(0) as usize, m.y.max(0) as usize, m.w as usize, m.h as usize);
        let mut sub = Canvas::new(mw, mh);
        for y in 0..mh.min(c.h - my) {
            let n = mw.min(c.w - mx);
            sub.px[y * mw..y * mw + n].copy_from_slice(&c.px[(my + y) * c.w + mx..(my + y) * c.w + mx + n]);
        }
        f(&mut sub);
        for y in 0..mh.min(c.h - my) {
            let n = mw.min(c.w - mx);
            c.px[(my + y) * c.w + mx..(my + y) * c.w + mx + n].copy_from_slice(&sub.px[y * mw..y * mw + n]);
        }
    }

    fn apply_settings(&mut self, n: Settings) {
        let old = self.settings;
        self.settings = n;
        // The Calendar's holidays: the chosen town's country's.
        crate::holidays::set_country(crate::places::country(n.place));
        if n != old {
            self.settings_rev += 1;
        }
        crate::keys::set_layouts(n.keyboard as usize, n.keyboard2.checked_sub(1).map(usize::from));
        crate::ps2::set_pointer(settings::pointer_percent(n.pointer_speed), settings::pointer_percent(n.pad_speed), n.pointer_accel, settings::SCROLL_SPEEDS[n.scroll.min(settings::SCROLL_SPEEDS.len() - 1)].1);
        // The refresh rate wanted: a monitor Solon lit itself changes to it at once where its
        // driver can (Intel), else when it's next lit.
        if n.refresh != old.refresh {
            if let Some(what) = crate::display::set_refresh(n.refresh) {
                kprintln!("display: {}", what);
            }
        }
        crate::clicks::set(settings::DOUBLE_CLICK[n.dbl_speed].1, n.one_click, n.steady);
        crate::speak::set_voice(n.speech_voice());
        crate::speak::set_natural(n.natural_voice);
        crate::gfx::set_bold_all(n.bold_text);
        settings::set_clock24(n.clock24);
        crate::library::set_kids_lock(n.kids);
        self.net.set_on(n.local_network);
        if n.kids && !old.kids {
            // Kids mode: the grown-ups' apps and menus close.
            kprintln!("kids: kids mode on");
            let shut: Vec<App> = self.windows.iter().map(|w| w.app).filter(|&a| !n.kids_allow(a)).collect();
            for a in shut {
                self.close_app(a);
            }
            self.desk_menu = None;
            self.dock_menu = None;
            self.install_notice = false;
            self.toast = Some((String::from("Kids mode is on. Grown-ups: the padlock at the bottom turns it off"), Self::now() + 8 * HZ));
        } else if !n.kids && old.kids {
            kprintln!("kids: kids mode off");
            self.toast = Some((String::from("Kids mode is off"), Self::now() + 4 * HZ));
        }
        crate::spell::set_mode(n.spelling);
        if n.sound_out != old.sound_out {
            crate::hda::choose(n.sound_out);
        }
        if n.dock_all != old.dock_all {
            self.fit_windows();
        }
        if n.volume != old.volume {
            crate::hda::set_volume(n.volume);
        }
        crate::soundfx::set(n.tone());
        let screens_changed = (n.screens, n.main_screen, n.side, n.align) != (old.screens, old.main_screen, old.side, old.align);
        if n.size != old.size || n.resolution != old.resolution || screens_changed {
            self.request = Some(PowerRequest::Rescale);
        }
        kprintln!("settings: {:?}", n);
        if self.storage.library.is_some() {
            let file = crate::people::settings_file(self.person);
            if let Err(e) = self.storage.write_root_file(&mut self.usb, &file, n.to_text().as_bytes()) {
                kprintln!("settings: couldn't save: {:?}", e);
            }
            // The computer's own settings changed while someone else is using it: into
            // Settings.txt too, which the next start reads them from.
            if self.person > 1 && !n.same_computer(&old) {
                if let Some(t) = self.storage.read_root_file(&mut self.usb, "Settings.txt") {
                    let first = Settings::from_text(core::str::from_utf8(&t).unwrap_or(""), self.screen.0, self.screen.1).with_computer(&n);
                    if let Err(e) = self.storage.write_root_file(&mut self.usb, "Settings.txt", first.to_text().as_bytes()) {
                        kprintln!("settings: couldn't save the computer's settings: {:?}", e);
                    }
                }
            }
        }
    }

    fn confirm_box(&self) -> Rect {
        let m = self.main_screen();
        Rect::new(m.x + m.w / 2 - 230, m.y + m.h / 2 - 100, 460, 200)
    }
    fn confirm_ok(&self) -> Rect {
        let b = self.confirm_box();
        Rect::new(b.x + b.w - 24 - 150, b.y + b.h - 60, 150, 40)
    }
    fn confirm_cancel(&self) -> Rect {
        let b = self.confirm_box();
        Rect::new(b.x + b.w - 24 - 150 - 12 - 110, b.y + b.h - 60, 110, 40)
    }

    // ---- screen time (kids mode) ---------------------------------------------------------

    /// The night it is: the date it began (before six in the morning, yesterday).
    fn night(&self) -> (u16, u8, u8) {
        let (y, m, d) = self.date;
        if self.clock.0 >= 6 {
            return (y, m, d);
        }
        if d > 1 {
            (y, m, d - 1)
        } else if m > 1 {
            (y, m - 1, settings::days_in_month(y, m - 1))
        } else {
            (y - 1, 12, 31)
        }
    }

    /// It's bedtime now (kids mode, a bedtime set, between it and six in the morning, and not
    /// a night a grown-up kept it on).
    fn bedtime_now(&self) -> bool {
        let bed = settings::BEDTIMES[self.settings.bedtime].1;
        if !self.settings.kids || bed == 0 || self.bedtime_waived == Some(self.night()) {
            return false;
        }
        let t = self.clock.0 as u32 * 60 + self.clock.1 as u32;
        t >= bed || t < 6 * 60
    }

    fn tick_screen_time(&mut self, now: u64) -> bool {
        if !self.settings.kids || self.asleep {
            self.use_from = now;
            self.rest = None;
            self.bed_since = None;
            return false;
        }
        let mut redraw = false;
        let minute = if self.fast_minutes { HZ } else { 60 * HZ };
        // Breaks: ten minutes away from the computer count as one.
        let mins = settings::BREAKS[self.settings.kids_break].1;
        if mins == 0 || now.saturating_sub(self.last_input) > 10 * minute || self.use_from == 0 {
            self.use_from = now;
        }
        match self.rest {
            None if mins > 0 && now.saturating_sub(self.use_from) >= mins * minute => {
                kprintln!("kids: time for a break");
                // Five minutes (half a minute when testing).
                self.rest = Some(now + if self.fast_minutes { 30 * HZ } else { 5 * minute });
                self.pause_everything();
                redraw = true;
            }
            Some(until) if now >= until => {
                kprintln!("kids: the break is over");
                self.rest = None;
                self.use_from = now;
                self.toast = Some((String::from("Welcome back!"), now + 4 * HZ));
                redraw = true;
            }
            Some(_) => redraw |= now % HZ == 0,
            None => {}
        }
        // Bedtime: a minute's warning, then sleep (and again if woken in the night).
        if self.bedtime_now() {
            match self.bed_since {
                None => {
                    kprintln!("kids: bedtime");
                    self.bed_since = Some(now);
                    self.pause_everything();
                    redraw = true;
                }
                Some(t) if now >= t + 60 * HZ => {
                    self.bed_since = None;
                    self.sleep("bedtime");
                    redraw = true;
                }
                Some(_) => redraw |= now % HZ == 0,
            }
        } else if self.bed_since.take().is_some() {
            redraw = true;
        }
        redraw
    }

    fn pause_everything(&mut self) {
        self.music.pause();
        if self.videos.playing() {
            self.videos.play_pause();
        }
        crate::speak::stop();
        self.apps_menu = None;
        self.power_menu = false;
    }

    /// A break or bedtime is showing (it covers everything).
    fn screen_time_shown(&self) -> bool {
        self.rest.is_some() || self.bed_since.is_some()
    }

    fn screen_time_card(&self) -> Rect {
        let m = self.main_screen();
        Rect::new(m.x + (m.w - 620) / 2, m.y + (m.h - 400) / 2, 620, 400)
    }

    fn screen_time_button(&self) -> Rect {
        let b = self.screen_time_card();
        Rect::new(b.x + (b.w - 300) / 2, b.y + b.h - 70, 300, 46)
    }

    fn draw_screen_time(&self, c: &mut Canvas) {
        if !self.screen_time_shown() {
            return;
        }
        let now = Self::now();
        let bed = self.bed_since.is_some();
        c.glass(0, 0, self.w, self.h, 0, if bed { rgb(10, 16, 40) } else { rgb(20, 60, 90) }, 200);
        let b = self.screen_time_card();
        c.elevation(b.x, b.y, b.w, b.h, 24, 4);
        c.round_rect(b.x, b.y, b.w, b.h, 24, WIN_BG);
        let (cx, iy) = (b.x + b.w / 2, b.y + 72);
        if bed {
            // A moon and two stars.
            c.circle(cx, iy, 34, rgb(250, 210, 90));
            c.circle(cx + 16, iy - 10, 30, WIN_BG);
            c.circle(cx + 52, iy - 26, 4, rgb(250, 210, 90));
            c.circle(cx - 50, iy + 8, 3, rgb(250, 210, 90));
        } else {
            // A cup of something warm.
            c.round_rect(cx - 30, iy - 22, 60, 50, 12, crate::gfx::accent());
            c.circle(cx + 34, iy, 14, crate::gfx::accent());
            c.circle(cx + 34, iy, 8, WIN_BG);
            for k in 0..3 {
                c.round_rect(cx - 16 + k * 14, iy - 46, 4, 16, 2, rgb(170, 178, 190));
            }
        }
        let (title, line1, line2) = if bed {
            ("It's bedtime", "Time to rest. See you in the morning!", "The computer goes to sleep in a minute.")
        } else {
            ("Time for a break", "Stretch, look out of the window, have a drink of water.", "Back in a few minutes.")
        };
        c.text_centered(cx, b.y + 136, title, Size::Large, true, rgb(32, 36, 44));
        c.text_centered(cx, b.y + 186, line1, Size::Medium, false, rgb(60, 66, 78));
        c.text_centered(cx, b.y + 216, line2, Size::Small, false, rgb(108, 114, 126));
        // How long is left.
        let left = match (self.rest, self.bed_since) {
            (_, Some(t)) => (t + 60 * HZ).saturating_sub(now),
            (Some(until), _) => until.saturating_sub(now),
            _ => 0,
        } / HZ;
        let clock = format!("{}:{:02}", left / 60, left % 60);
        c.text_centered(cx, b.y + 250, &clock, Size::Large, true, crate::gfx::accent());
        let bt = self.screen_time_button();
        c.round_rect(bt.x, bt.y, bt.w, bt.h, 12, rgb(236, 239, 244));
        c.text_centered(bt.x + bt.w / 2, bt.y + 15, if bed { "Grown-ups: not tonight" } else { "Grown-ups: skip the break" }, Size::Small, true, rgb(32, 36, 44));
    }

    // ---- notices --------------------------------------------------------------------------

    /// Where the notice is, and its Undo button (after something went to the Recycle bin).
    fn toast_rects(&self) -> Option<(Rect, Option<Rect>)> {
        let (msg, _) = self.toast.as_ref()?;
        let m = self.main_screen();
        let lift = if crate::speak::active() { Self::reading_bar(m).h + 12 } else { 0 };
        let cx = m.x + m.w / 2;
        let undoable = self.undo.as_ref().is_some_and(|(_, um, until)| um == msg && Self::now() < *until);
        if undoable {
            let tw = text_width(msg, Size::Small, true) + 44 + 130;
            let y = m.y + m.h - BAR_H - 62 - lift;
            let t = Rect::new(cx - tw / 2, y, tw, 50);
            Some((t, Some(Rect::new(t.x + t.w - 8 - 112, t.y + 7, 112, 36))))
        } else {
            let tw = text_width(msg, Size::Small, true) + 40;
            Some((Rect::new(cx - tw / 2, m.y + m.h - BAR_H - 46 - lift, tw, 34), None))
        }
    }

    /// Undo: what just went to the Recycle bin goes back; a note, person, event or alarm
    /// just deleted is there again.
    fn undo_recycle(&mut self) {
        let Some((what, _, _)) = self.undo.take() else { return };
        let now = Self::now();
        let msg = match what {
            Undo::Bin(bin_name) => {
                let msg = match self.storage.unrecycle(&mut self.usb, &bin_name) {
                    Ok(_) => format!("\"{}\" is back", bin_name),
                    Err(e) => format!("Couldn't put it back: {}", e.message()),
                };
                self.files.refresh(&mut self.storage, &mut self.usb);
                self.library_changed();
                msg
            }
            Undo::Bins(names) => {
                let back = names.iter().filter(|n| self.storage.unrecycle(&mut self.usb, n).is_ok()).count();
                self.files.refresh(&mut self.storage, &mut self.usb);
                self.library_changed();
                if back == names.len() {
                    format!("{} back", if back == 1 { String::from("1 photo is") } else { format!("{} photos are", back) })
                } else {
                    format!("Only {} of {} could be put back", back, names.len())
                }
            }
            Undo::Note(n) => {
                self.notes.restore(n, now);
                if let Some(t) = self.notes.tick(None) {
                    self.save_everyday("Notes.txt", &t, "notes");
                }
                String::from("The note is back")
            }
            Undo::Contact(p) => {
                let name = p.name.clone();
                let t = self.contacts.restore(p);
                self.save_everyday("Contacts.vcf", &t, "contacts");
                self.calendar.birthdays = self.contacts.birthdays();
                format!("{} is back in Contacts", name)
            }
            Undo::Event(e) => {
                let title = e.title.clone();
                let t = self.calendar.restore(e);
                self.cal_action(crate::calendar::CalAction::Save(t));
                format!("\"{}\" is back in the calendar", title)
            }
            Undo::Alarm(a) => {
                let t = self.clock_app.restore(a);
                self.save_everyday("Clock.txt", &t, "alarms");
                String::from("The alarm is back")
            }
        };
        kprintln!("undo: {}", msg);
        self.toast = Some((msg, now + 4 * HZ));
    }

    /// Something was just deleted in Notes, Contacts, the Calendar or the Clock: the notice
    /// says so, with Undo beside it for ten seconds.
    fn offer_undo(&mut self, now: u64) -> bool {
        let (what, msg) = if let Some(n) = self.notes.take_deleted() {
            (Undo::Note(n), String::from("Note deleted"))
        } else if let Some(p) = self.contacts.take_deleted() {
            let msg = format!("{} deleted from Contacts", p.name);
            (Undo::Contact(p), msg)
        } else if let Some(e) = self.calendar.take_deleted() {
            let msg = format!("\"{}\" deleted from the calendar", e.title);
            (Undo::Event(e), msg)
        } else if let Some(a) = self.clock_app.take_deleted() {
            (Undo::Alarm(a), String::from("Alarm deleted"))
        } else {
            return false;
        };
        self.toast = Some((msg.clone(), now + 10 * HZ));
        self.undo = Some((what, msg, now + 10 * HZ));
        true
    }

    // ---- the grown-up PIN -------------------------------------------------------------------

    fn pin_box(&self) -> Rect {
        let m = self.main_screen();
        Rect::new(m.x + (m.w - 380) / 2, m.y + (m.h - 496) / 2, 380, 496)
    }

    /// Key `k` of the pad: 0-9, then '<' (rub out), 'x' (cancel), 'k' (OK).
    fn pin_key_rect(&self, k: usize) -> Rect {
        let b = self.pin_box();
        Rect::new(b.x + 30 + (k % 3) as i32 * 110, b.y + 170 + (k / 3) as i32 * 76, 100, 66)
    }
    const PIN_KEYS: [char; 12] = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '<', '0', 'x'];

    fn draw_pin_pad(&self, c: &mut Canvas) {
        let Some(p) = &self.pin_pad else { return };
        c.glass(0, 0, self.w, self.h, 0, 0, 120);
        let b = self.pin_box();
        c.elevation(b.x, b.y, b.w, b.h, 18, 4);
        c.round_rect(b.x, b.y, b.w, b.h, 18, WIN_BG);
        let (title, line) = p.words();
        c.text_centered(b.x + b.w / 2, b.y + 26, title, Size::Medium, true, rgb(32, 36, 44));
        c.text_centered(b.x + b.w / 2, b.y + 60, line, Size::Small, false, if p.wrong { rgb(200, 50, 40) } else { rgb(108, 114, 126) });
        for k in 0..4 {
            let (cx, cy) = (b.x + b.w / 2 - 75 + k * 50, b.y + 118);
            if (k as usize) < p.digits.len() {
                c.circle(cx, cy, 12, crate::gfx::accent());
            } else {
                c.circle(cx, cy, 12, rgb(200, 206, 216));
                c.circle(cx, cy, 9, WIN_BG);
            }
        }
        for (k, &ch) in Self::PIN_KEYS.iter().enumerate() {
            let r = self.pin_key_rect(k);
            c.round_rect(r.x, r.y, r.w, r.h, 12, if ch == 'x' { rgb(250, 228, 226) } else { rgb(236, 239, 244) });
            let label = match ch {
                '<' => String::from("Rub out"),
                'x' => String::from("Cancel"),
                d => String::from(d),
            };
            let size = if ch.is_ascii_digit() { Size::Large } else { Size::Small };
            c.text_centered(r.x + r.w / 2, r.y + if ch.is_ascii_digit() { 17 } else { 25 }, &label, size, true, rgb(32, 36, 44));
        }
    }

    fn pin_click(&mut self, x: i32, y: i32) {
        if let Some(k) = (0..Self::PIN_KEYS.len()).find(|&k| self.pin_key_rect(k).contains(x, y)) {
            self.pin_key(Self::PIN_KEYS[k]);
        }
    }

    fn pin_key(&mut self, k: char) {
        let Some(p) = &mut self.pin_pad else { return };
        match k {
            'x' => {
                self.pin_pad = None;
                return;
            }
            '<' => {
                p.digits.pop();
                return;
            }
            d if d.is_ascii_digit() && p.digits.len() < 4 => {
                p.digits.push(d);
                p.wrong = false;
            }
            _ => return,
        }
        if p.digits.len() < 4 {
            return;
        }
        let pin: u32 = p.digits.parse().unwrap_or(0);
        let mut s = self.settings;
        match p.purpose {
            PinFor::Person(id) => {
                if self.people.get(id).is_some_and(|q| q.pin == pin) {
                    self.pin_pad = None;
                    self.switch_person(id);
                } else {
                    p.digits.clear();
                    p.wrong = true;
                }
            }
            PinFor::OwnChoose => {
                p.purpose = PinFor::OwnAgain(pin);
                p.digits.clear();
            }
            PinFor::OwnAgain(first) => {
                if pin == first {
                    self.pin_pad = None;
                    let me = self.person;
                    if let Some(q) = self.people.get_mut(me) {
                        q.pin = pin;
                    }
                    self.save_people();
                    kprintln!("people: person {} chose a PIN", me);
                    self.toast = Some((String::from("Your PIN is saved: it's asked for when you're picked"), Self::now() + 5 * HZ));
                } else {
                    *p = PinPad { purpose: PinFor::OwnChoose, digits: String::new(), wrong: true };
                }
            }
            PinFor::Choose { then_on } => {
                p.purpose = PinFor::Again { pin, then_on };
                p.digits.clear();
            }
            PinFor::Again { pin: first, then_on } => {
                if pin == first {
                    s.kids_pin = pin;
                    s.kids |= then_on;
                    self.pin_pad = None;
                    kprintln!("kids: a grown-up PIN was chosen");
                    if !then_on {
                        self.toast = Some((String::from("Grown-up PIN saved"), Self::now() + 4 * HZ));
                    }
                    self.apply_settings(s);
                } else {
                    *p = PinPad { purpose: PinFor::Choose { then_on }, digits: String::new(), wrong: true };
                }
            }
            PinFor::Unlock | PinFor::SkipBreak | PinFor::Bedtime => {
                if pin == self.settings.kids_pin {
                    let purpose = p.purpose;
                    self.pin_pad = None;
                    match purpose {
                        PinFor::SkipBreak => {
                            kprintln!("kids: a grown-up skipped the break");
                            self.rest = None;
                            self.use_from = Self::now();
                        }
                        PinFor::Bedtime => {
                            kprintln!("kids: a grown-up kept the computer on tonight");
                            self.bed_since = None;
                            self.bedtime_waived = Some(self.night());
                        }
                        _ => {
                            s.kids = false;
                            self.apply_settings(s);
                        }
                    }
                } else {
                    kprintln!("kids: a wrong PIN");
                    p.digits.clear();
                    p.wrong = true;
                }
            }
        }
    }

    // ---- "Show me how" -----------------------------------------------------------------

    fn guide_action(&mut self, a: crate::guide::GuideAction) -> bool {
        use crate::guide::{GuideAction, Target};
        match a {
            GuideAction::None => false,
            GuideAction::Redraw => true,
            GuideAction::Speak(t) => {
                crate::speak::say(crate::speak::SAMPLE, &t);
                true
            }
            GuideAction::Show(t) => {
                kprintln!("guide: showing {:?}", t);
                if let Target::App(_) = t {
                    // The app is in the Applications menu: open it, and ring the icon.
                    self.folder = None;
                    self.apps_menu = Some(0);
                }
                self.hint = Some((t, Self::now() + 6 * HZ));
                true
            }
        }
    }

    /// Where "Show me" points: the real button on the screen.
    fn hint_rect(&self) -> Option<Rect> {
        use crate::guide::Target;
        let (t, _) = self.hint?;
        match t {
            Target::Power => Some(self.power_button()),
            Target::Gather => self.dock_layout().1.into_iter().find(|(i, _)| *i == DockItem::Gather).map(|(_, r)| r),
            Target::App(a) => {
                if self.apps_menu.is_none() {
                    return Some(self.apps_button());
                }
                let entries = self.menu_entries();
                entries.iter().position(|e| *e == MenuEntry::App(a)).map(|i| self.menu_item(i))
            }
        }
    }

    /// The ring, pulsing in and out.
    fn draw_hint(&self, c: &mut Canvas) {
        let Some(r) = self.hint_rect() else { return };
        let t = (Self::now() % 60) as i32;
        let grow = 6 + if t < 30 { t / 3 } else { (60 - t) / 3 };
        let (x, y, w, h) = (r.x - grow, r.y - grow, r.w + 2 * grow, r.h + 2 * grow);
        let col = rgb(240, 120, 30);
        let th = 5;
        c.fill_rect(x, y, w, th, col);
        c.fill_rect(x, y + h - th, w, th, col);
        c.fill_rect(x, y, th, h, col);
        c.fill_rect(x + w - th, y, th, h, col);
    }

    // ---- reading aloud ------------------------------------------------------------------

    /// The bar above the taskbar while something is read aloud.
    fn reading_bar(m: Rect) -> Rect {
        let w = (m.w - 60).min(980);
        Rect::new(m.x + (m.w - w) / 2, m.y + m.h - BAR_H - 22 - 104, w, 104)
    }

    /// Its buttons: back a sentence, pause or go on, on a sentence, stop.
    fn reading_buttons(m: Rect) -> [Rect; 4] {
        let b = Self::reading_bar(m);
        core::array::from_fn(|k| Rect::new(b.x + 18 + k as i32 * 56, b.y + 30, 46, 46))
    }

    fn draw_reading(&self, c: &mut Canvas) {
        let Some(st) = crate::speak::state() else { return };
        let m = self.main_screen();
        let b = Self::reading_bar(m);
        c.elevation(b.x, b.y, b.w, b.h, 16, 2);
        c.glass(b.x, b.y, b.w, b.h, 16, GLASS, 170);
        let ink = rgb(32, 36, 44);
        let accent = crate::gfx::accent();
        let btns = Self::reading_buttons(m);
        for (k, r) in btns.iter().enumerate() {
            let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
            c.circle(cx, cy, r.w / 2, if k == 1 { accent } else { rgb(236, 239, 244) });
            let col = if k == 1 { rgb(255, 255, 255) } else { ink };
            match k {
                0 => {
                    // Back: a bar and a triangle pointing left.
                    c.fill_rect(cx - 9, cy - 8, 3, 16, col);
                    c.triangle([(cx + 8, cy - 9), (cx + 8, cy + 9), (cx - 5, cy)], col);
                }
                1 if st.paused => c.triangle([(cx - 6, cy - 10), (cx - 6, cy + 10), (cx + 10, cy)], col),
                1 => {
                    c.fill_rect(cx - 7, cy - 9, 5, 18, col);
                    c.fill_rect(cx + 2, cy - 9, 5, 18, col);
                }
                2 => {
                    c.triangle([(cx - 8, cy - 9), (cx - 8, cy + 9), (cx + 5, cy)], col);
                    c.fill_rect(cx + 6, cy - 8, 3, 16, col);
                }
                _ => c.round_rect(cx - 7, cy - 7, 14, 14, 2, col),
            }
        }
        let tx = btns[3].x + btns[3].w + 24;
        let tw = b.x + b.w - 20 - tx;
        let head = format!("{}  \u{b7}  {} of {}", if st.paused { "Paused" } else { "Reading aloud" }, st.index + 1, st.count);
        c.text(tx, b.y + 12, &head, Size::Small, true, rgb(108, 114, 126));
        // The sentence, big enough to follow along (two lines, shortened if longer).
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for word in st.sentence.split_whitespace() {
            let t = if cur.is_empty() { String::from(word) } else { format!("{} {}", cur, word) };
            if text_width(&t, Size::Medium, false) <= tw || cur.is_empty() {
                cur = t;
            } else {
                lines.push(core::mem::replace(&mut cur, String::from(word)));
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        if lines.len() > 2 {
            lines.truncate(2);
            let last = format!("{}...", lines[1]);
            lines[1] = crate::photos::ellipsize(&last, tw, Size::Medium, false);
        }
        for (k, l) in lines.iter().enumerate() {
            c.text(tx, b.y + 38 + k as i32 * 28, l, Size::Medium, false, ink);
        }
    }

    /// A click on the reading bar (true if it was there).
    fn reading_click(&mut self, x: i32, y: i32) -> bool {
        if !crate::speak::active() {
            return false;
        }
        let m = self.main_screen();
        if !Self::reading_bar(m).contains(x, y) {
            return false;
        }
        match Self::reading_buttons(m).iter().position(|r| r.contains(x, y)) {
            Some(0) => crate::speak::step(-1),
            Some(1) => crate::speak::toggle_pause(),
            Some(2) => crate::speak::step(1),
            Some(_) => crate::speak::stop(),
            None => {}
        }
        true
    }

    fn draw_power(&self, c: &mut Canvas) {
        // (The button itself is drawn with the dock.)
        if self.power_menu {
            let top = self.power_item(0);
            let labels = self.power_labels();
            let (x, y, w, h) = (top.x - 6, top.y - 6, top.w + 12, labels.len() as i32 * 46 + 8);
            c.elevation(x, y, w, h, 14, 2);
            c.glass(x, y, w, h, 14, GLASS, 170);
            for (i, label) in labels.iter().enumerate() {
                let r = self.power_item(i as i32);
                c.round_rect(r.x, r.y, r.w, r.h, 10, rgb(238, 241, 246));
                c.text(r.x + 16, r.y + 12, label, Size::Small, true, INK);
            }
        }
        if let Some(req) = self.confirm {
            c.glass(0, 0, self.w, self.h, 0, 0, 110);
            let b = self.confirm_box();
            c.elevation(b.x, b.y, b.w, b.h, 16, 4);
            c.round_rect(b.x, b.y, b.w, b.h, 16, WIN_BG);
            let (title, line, ok) = match req {
                PowerRequest::Restart => ("Restart the computer?", "Your photos are saved. Solon will start again.", "Restart"),
                _ => ("Shut down the computer?", "Your photos are saved. The computer will turn off.", "Shut down"),
            };
            c.text(b.x + 24, b.y + 24, title, Size::Medium, true, rgb(40, 44, 52));
            c.text(b.x + 24, b.y + 66, line, Size::Small, false, rgb(100, 106, 116));
            let cb = self.confirm_cancel();
            c.round_rect(cb.x, cb.y, cb.w, cb.h, 8, rgb(226, 230, 236));
            c.text_centered(cb.x + cb.w / 2, cb.y + 11, "Cancel", Size::Small, true, rgb(40, 44, 52));
            let ob = self.confirm_ok();
            c.round_rect(ob.x, ob.y, ob.w, ob.h, 8, rgb(210, 70, 60));
            c.text_centered(ob.x + ob.w / 2, ob.y + 11, ok, Size::Small, true, rgb(255, 255, 255));
        }
    }

    /// Clicks on the power button, its menu or the confirmation. None = not for us.
    fn power_click(&mut self, x: i32, y: i32) -> Option<bool> {
        if let Some(req) = self.confirm {
            if self.confirm_ok().contains(x, y) {
                self.confirm = None;
                kprintln!("power: {:?} confirmed", req);
                self.request = Some(req);
            } else if self.confirm_cancel().contains(x, y) || !self.confirm_box().contains(x, y) {
                self.confirm = None;
            }
            return Some(true);
        }
        if self.power_menu {
            self.power_menu = false;
            let labels = self.power_labels();
            match (0..labels.len() as i32).find(|&i| self.power_item(i).contains(x, y)).map(|i| labels[i as usize]) {
                Some("Switch person") => self.ask_who(),
                Some("Sleep") => self.sleep("the power menu"),
                Some("Hibernate") => self.request = Some(PowerRequest::Hibernate),
                Some("Restart") => self.confirm = Some(PowerRequest::Restart),
                Some("Shut down") => self.confirm = Some(PowerRequest::ShutDown),
                _ => {}
            }
            return Some(true);
        }
        if self.power_button().contains(x, y) {
            self.power_menu = true;
            return Some(true);
        }
        None
    }

    /// This computer can hibernate (a PC).
    pub fn set_hibernate(&mut self, ok: bool) {
        self.hibernate_ok = ok;
    }

    /// The file hibernation saves into, with at least `room` bytes (made now if need be,
    /// before anything is put aside), or why there can't be one.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
    pub fn hibernate_file(&mut self, room: u64) -> Result<crate::fs::DirEntry, String> {
        if self.storage.cluster_bytes() == 0 {
            return Err(String::from("There's no Solon storage to save into"));
        }
        let have = self.storage.root_entry(&mut self.usb, HIBERNATE_FILE).map_or(0, |e| e.size);
        if have < room && self.storage.free_bytes() + have < room + (64 << 20) {
            return Err(format!("Solon storage needs {} free to hibernate", crate::disk::human(room + (64 << 20))));
        }
        self.storage.reserve_root_file(&mut self.usb, HIBERNATE_FILE, room).map_err(|e| String::from(e.message()))
    }

    /// Back from hibernation: its file isn't needed any more.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
    pub fn forget_hibernate(&mut self) {
        let _ = self.storage.remove_root_file(&mut self.usb, HIBERNATE_FILE);
    }

    /// Back from hibernation (the devices are set up again): what waking from sleep does
    /// for a desktop that wasn't asleep. The clock for "nothing touched" starts again, the
    /// person's PIN is asked for if they have one, and the network card, whose power was
    /// cut, starts afresh.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
    pub fn back_from_hibernation(&mut self) {
        kprintln!("power: back from hibernation");
        self.last_input = Self::now();
        self.screen_off = false;
        self.lock_after_sleep();
        self.net.restart();
        self.toast = Some((String::from("Back where you left off"), Self::now() + 8 * HZ));
    }

    /// Solon storage as it is now (hibernation checks it's the same when it comes back).
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
    pub fn storage_mark(&mut self) -> [u64; 2] {
        self.storage.mark(&mut self.usb)
    }

    /// The saved memory into its file, where the file already lies on the disk.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (hibernation: PCs only so far)
    pub fn write_hibernate(&mut self, file: &crate::fs::DirEntry, image: &[u8], progress: &mut dyn FnMut(usize)) -> bool {
        let step = (4usize << 20).next_multiple_of(self.storage.cluster_bytes().max(1) as usize);
        // (The first piece last: the mark that says "come back to this" is in it.)
        let pieces = image.len().div_ceil(step);
        for k in (0..pieces).rev() {
            let part = &image[k * step..((k + 1) * step).min(image.len())];
            // (Whole clusters: the last piece is filled up.)
            let mut whole;
            let part = if part.len() % self.storage.cluster_bytes() as usize != 0 {
                whole = part.to_vec();
                whole.resize(part.len().next_multiple_of(self.storage.cluster_bytes() as usize), 0);
                &whole[..]
            } else {
                part
            };
            if self.storage.overwrite_part(&mut self.usb, file, (k * step) as u64, part).is_err() {
                return false;
            }
            progress((pieces - k) * 100 / pieces);
        }
        true
    }

    /// Say something for a few seconds (main.rs: why hibernation didn't happen, or that
    /// it's back).
    pub fn say(&mut self, msg: &str) {
        self.toast = Some((String::from(msg), Self::now() + 8 * HZ));
    }

    /// Stop USB controllers before the computer is switched off.
    pub fn prepare_power_off(&mut self) {
        self.usb.shutdown();
    }

    /// The window whose edge or corner is at (x, y), if any (the topmost one there; a window
    /// in front covers the edges of those behind it), and which edges.
    fn resize_target(&self, x: i32, y: i32) -> Option<(App, u8)> {
        if self.dock_strip_at(x, y).is_some() {
            return None;
        }
        for w in self.windows.iter().rev() {
            if w.minimized {
                continue;
            }
            let e = w.edges_at(x, y);
            if e != 0 {
                return Some((w.app, e));
            }
            if w.rect().contains(x, y) {
                return None;
            }
        }
        None
    }

    /// The pointer's picture at (x, y): a double arrow over a window's edge or corner (and
    /// while dragging one), else the arrow.
    pub fn pointer_shape(&self, x: i32, y: i32) -> crate::cursor::Shape {
        use crate::cursor::Shape;
        let edges = match &self.resize {
            Some(r) => r.edges,
            None => {
                let busy = self.apps_menu.is_some() || self.dock_menu.is_some() || self.desk_menu.is_some() || self.power_menu || self.install_notice || self.display_trial.is_some();
                if busy || self.drag.is_some() || self.capture || self.sb_drag.is_some() || self.videos.fullscreen() {
                    return Shape::Arrow;
                }
                self.resize_target(x, y).map(|t| t.1).unwrap_or(0)
            }
        };
        let (h, v) = (edges & (EDGE_L | EDGE_R) != 0, edges & (EDGE_T | EDGE_B) != 0);
        match (h, v) {
            (true, false) => Shape::ResizeH,
            (false, true) => Shape::ResizeV,
            (true, true) if (edges & EDGE_L != 0) == (edges & EDGE_T != 0) => Shape::ResizeNwse,
            (true, true) => Shape::ResizeNesw,
            _ => Shape::Arrow,
        }
    }

    /// Follow the pointer while resizing: the dragged edges move with it, the window no smaller
    /// than its app needs, within the desktop across and above the taskbar.
    fn apply_resize(&mut self, rz: Resize, x: i32, y: i32) {
        let Some(i) = self.index_of(rz.app) else { return };
        let s = rz.start;
        let (min_w, min_h) = rz.app.min_size();
        // (A window opened smaller than that, on a small screen, can't be made smaller still.)
        let (mw, mh) = (min_w.min(s.w), min_h.min(s.h));
        let work = self.work_on(self.screen_at(s.x + s.w / 2, s.y + TITLE_H / 2));
        let (left, right) = (0.min(s.x), self.w.max(s.x + s.w));
        let (top, bottom) = (work.y.min(s.y), (work.y + work.h).max(s.y + s.h));
        let (dx, dy) = (x - rz.from.0, y - rz.from.1);
        let (mut x0, mut y0, mut x1, mut y1) = (s.x, s.y, s.x + s.w, s.y + s.h);
        if rz.edges & EDGE_L != 0 {
            x0 = (s.x + dx).clamp(left, x1 - mw);
        }
        if rz.edges & EDGE_R != 0 {
            x1 = (s.x + s.w + dx).clamp(x0 + mw, right);
        }
        if rz.edges & EDGE_T != 0 {
            y0 = (s.y + dy).clamp(top, y1 - mh);
        }
        if rz.edges & EDGE_B != 0 {
            y1 = (s.y + s.h + dy).clamp(y0 + mh, bottom);
        }
        let w = &mut self.windows[i];
        (w.x, w.y, w.w, w.h) = (x0, y0, x1 - x0, y1 - y0);
    }

    /// No mouse pointer: the screen is off or the photo frame is showing.
    pub fn hide_pointer(&self) -> bool {
        self.screen_off || self.slideshow.is_some()
    }

    fn start_slideshow(&mut self, manual: bool) {
        self.apps_menu = None;
        self.folder = None;
        self.capture = false;
        self.slideshow = Some(crate::frame::Slideshow::new(&mut self.storage, &mut self.usb, &self.settings, manual));
        self.last_input = Self::now();
    }

    fn end_slideshow(&mut self) {
        self.slideshow = None;
        self.last_input = Self::now();
        kprintln!("frame: stopped");
    }

    pub fn set_date(&mut self, d: (u16, u8, u8)) -> bool {
        let changed = self.date != d;
        self.date = d;
        changed
    }

    /// True while there's background work (photos to decode, an import), so the main loop shouldn't sleep.
    /// The video player's turn (separate from `tick`, so that when only the video changed the
    /// main loop can draw just its window: `fast_area`). True = something to redraw.
    pub fn tick_videos(&mut self, now: u64) -> bool {
        let Some(win) = self.windows.iter().find(|w| w.app == App::Videos) else {
            // (No player: nothing on the display engine's overlay plane.)
            crate::intel::overlay_off();
            return false;
        };
        let visible = !win.minimized || self.videos.fullscreen();
        if !visible {
            crate::intel::overlay_off();
        }
        // Where a video was stopped: saved for next time.
        if let Some(t) = self.videos.take_resume() {
            if self.storage.library.is_some() {
                if let Err(e) = self.write_own("Videos.txt", t.as_bytes()) {
                    kprintln!("videos: couldn't save Videos.txt: {:?}", e);
                }
            }
        }
        self.guarded(App::Videos, |d| matches!(d.videos.tick(now, &mut d.storage, &mut d.usb, visible), VideosAction::Redraw)).unwrap_or(true)
    }

    /// For a video-only redraw: the part of the Videos window that changed (to send to the
    /// screen), within `fast_area`.
    pub fn video_dirty(&mut self) -> Option<Rect> {
        let area = self.fast_area()?;
        let d = self.videos.take_dirty().unwrap_or(area);
        let (x0, y0) = (d.x.max(area.x), d.y.max(area.y));
        let (x1, y1) = ((d.x + d.w).min(area.x + area.w), (d.y + d.h).min(area.y + area.h));
        Some(if x1 > x0 && y1 > y0 { Rect::new(x0, y0, x1 - x0, y1 - y0) } else { area })
    }

    /// An app's inside: what the app draws, and the scroll bar the desktop puts over it (the
    /// clip already set to `body`).
    /// An app's turn (drawing itself, a click, a key, its tick's worth) with a line drawn
    /// round it (`guard`): if it fails or never ends, only that app is lost. It's closed
    /// and given a fresh state at the next tick (`close_failed`); until then it isn't
    /// called again.
    fn guarded<R>(&mut self, app: App, f: impl FnOnce(&mut Desktop) -> R) -> Option<R> {
        if self.failed_apps.contains(&app) {
            return None;
        }
        let r = crate::guard::run_watched(app.name(), || f(self));
        if r.is_none() {
            self.failed_apps.push(app);
        }
        r
    }

    /// Apps that failed since the last tick: their windows go, their state is made anew
    /// (the old one is left where it is: it may be half changed), and a notice says so.
    fn close_failed(&mut self, now: u64) -> bool {
        if self.failed_apps.is_empty() {
            return false;
        }
        for app in core::mem::take(&mut self.failed_apps) {
            kprintln!("desktop: {} was closed after failing ({})", app.name(), crate::guard::last());
            self.close_after_failing(app, now);
        }
        true
    }

    /// `app` failed: its window goes, it starts fresh the next time, and a notice says so.
    fn close_after_failing(&mut self, app: App, now: u64) {
        self.windows.retain(|w| w.app != app);
        self.order.retain(|a| *a != app);
        self.fresh_state(app);
        self.toast = Some((format!("{} stopped working and was closed. Everything else is as it was.", app.name()), now + 12 * HZ));
        // (Boot option "failtest" with more ways to fail: open again for the next.)
        if let Some(next) = self.fail_more.pop() {
            self.fail_test = Some((app, next));
            self.open(app);
        }
    }

    /// Apps that run separately (`user.rs`: programs of their own, each in its own memory)
    /// get their turn, and what came of it is seen to: a new picture drawn, a key the app
    /// had no use for acted on, the window closed if the program ended. One that went wrong
    /// was stopped by Solon before this hears of it; nothing of the desktop's was in its reach.
    fn tick_hosted(&mut self, now: u64) -> bool {
        let front = self.focused_app();
        let showing = !self.asleep && !self.screen_off;
        let mut redraw = false;
        for app in core::iter::once(App::Calculator).chain(GAMES) {
            if !self.hosted(app).is_some_and(|h| h.running()) {
                continue;
            }
            let visible = showing && self.windows.iter().any(|w| w.app == app && !w.minimized);
            let Some(turn) = self.guarded(app, |d| {
                let h = d.hosted(app).unwrap();
                h.focus(front == Some(app));
                h.tick(now, visible)
            }) else {
                redraw = true;
                continue;
            };
            // A file it asked for (in Solon storage's top folder, where its program may).
            let (storage, usb) = (&mut self.storage, &mut self.usb);
            let h = if app == App::Calculator { &mut self.calculator } else { &mut self.games[app.game().unwrap()] };
            h.serve(|job| match job {
                crate::user::FileJob::Read(name) => Ok(if storage.library.is_some() { storage.read_root_file(usb, name) } else { None }),
                crate::user::FileJob::Write(name, data) => {
                    if storage.library.is_none() {
                        return Err(());
                    }
                    storage.write_root_file(usb, name, data).map(|_| None).map_err(|e| kprintln!("user: couldn't save {}: {:?}", name, e))
                }
            });
            redraw |= turn.redraw && self.is_open(app);
            if turn.passed.contains(&0x01) && self.is_open(app) {
                // (Esc it had no use for: the window closes, as it always has.)
                self.close_app(app);
                redraw = true;
            }
            match turn.ended {
                Some(why) if why.is_empty() => {
                    self.close_app(app);
                    redraw = true;
                }
                Some(_) => {
                    self.close_after_failing(app, now);
                    redraw = true;
                }
                None => {}
            }
        }
        redraw
    }

    /// An app that runs separately, if `app` is one.
    fn hosted(&mut self, app: App) -> Option<&mut crate::user::Hosted> {
        match app {
            App::Calculator => Some(&mut self.calculator),
            app => app.game().map(|g| &mut self.games[g]),
        }
    }

    /// The apps that run separately: how many ticks until one next wants looking at.
    fn hosted_soon(&self, now: u64) -> Option<u64> {
        core::iter::once(&self.calculator).chain(self.games.iter()).filter_map(|h| h.soon(now)).min()
    }

    /// A new state for `app`. The old one is left where it is, never dropped: it may be half
    /// changed, and what it holds half owned. (Apps that share one state with others, or
    /// need more than a plain start, keep theirs: their window is closed all the same.)
    fn fresh_state(&mut self, app: App) {
        fn swap<T>(slot: &mut T, new: T) {
            core::mem::forget(core::mem::replace(slot, new));
        }
        match app {
            App::Files => swap(&mut self.files, Files::new()),
            App::Movie => swap(&mut self.movie, MovieApp::new()),
            // (Programs of their own: ending one gives all its memory back.)
            App::Calculator => self.calculator.closed(),
            app if app.game().is_some() => self.games[app.game().unwrap()].closed(),
            App::Viewer3d => swap(&mut self.viewer3d, crate::viewer3d::Viewer3d::new()),
            App::Lab => swap(&mut self.lab, crate::lab::Lab::new()),
            App::Editor3d => swap(&mut self.editor3d, crate::editor3d::Editor3d::new()),
            App::Printers => swap(&mut self.printers_app, crate::printers::PrintersApp::new()),
            App::Backup => swap(&mut self.backup, crate::backup::BackupApp::new()),
            App::PhotoFrame => swap(&mut self.frame_app, crate::frame::FrameApp::new()),
            App::Calendar => swap(&mut self.calendar, crate::calendar::CalendarApp::new()),
            App::Clock => swap(&mut self.clock_app, crate::clock::ClockApp::new()),
            App::Recorder => swap(&mut self.recorder, crate::recorder::Recorder::new()),
            App::Camera => swap(&mut self.camera, crate::camera::Camera::new()),
            App::Studio => swap(&mut self.studio, crate::studio::Studio::new()),
            App::Notes => swap(&mut self.notes, crate::notes::NotesApp::new()),
            App::Contacts => swap(&mut self.contacts, crate::contacts::ContactsApp::new()),
            App::Videos => swap(&mut self.videos, VideosApp::new()),
            App::Music => swap(&mut self.music, MusicApp::new()),
            App::Books => swap(&mut self.books, BooksApp::new()),
            App::Mail => swap(&mut self.mail, MailApp::new()),
            App::Encyclopedia => swap(&mut self.wiki, WikiApp::new()),
            App::Guide => swap(&mut self.guide, crate::guide::GuideApp::new()),
            App::SoundEditor => swap(&mut self.sound_edit, SoundEditor::new()),
            App::Settings => swap(&mut self.settings_app, SettingsApp::new()),
            App::Import => swap(&mut self.import, Import::new()),
            App::Disks => swap(&mut self.disks, DiskMgr::new()),
            _ => {}
        }
    }

    fn draw_body(&mut self, c: &mut Canvas, app: App, body: Rect) {
        if self.guarded(app, |d| d.draw_body_in(c, app, body)).is_none() {
            // (Its window, for this one picture: plain.)
            c.fill_rect(body.x, body.y, body.w, body.h, rgb(244, 245, 247));
        }
    }

    /// Boot option "failtest=<how>:<app>" (for trying `guard`): the app fails that way the
    /// next time it draws itself. `how`: "panic", "fault" (reads where there's no memory)
    /// or "hang" (never returns).
    pub fn set_fail_test(&mut self, how: &str, app: App) {
        // (Several ways, with commas between: one after another, the app opened again after each.)
        let mut ways: Vec<u8> = how
            .split(',')
            .map(|h| match h {
                "fault" => 1,
                "hang" => 2,
                "kernel" => 3,
                "greedy" => 4,
                "forbidden" => 5,
                "stack" => 6,
                "nonsense" => 7,
                "parthang" => 8,
                "partfault" => 9,
                _ => 0,
            })
            .rev()
            .collect();
        self.fail_test = ways.pop().map(|w| (app, w));
        self.fail_more = ways;
    }

    fn draw_body_in(&mut self, c: &mut Canvas, app: App, body: Rect) {
        if let Some((_, how)) = self.fail_test.filter(|t| t.0 == app) {
            self.fail_test = None;
            if let Some(h) = self.hosted(app) {
                // A program of its own: it goes wrong itself, in its own memory (and has more
                // ways to: `appabi::event::TEST`).
                h.test(how as i32);
            } else {
                kprintln!("desktop: fail test: {} fails now (kind {})", app.name(), how);
                match how {
                    1 => {
                        let nowhere = core::hint::black_box(8usize) as *const u64;
                        let v = unsafe { core::ptr::read_volatile(nowhere) };
                        kprintln!("desktop: fail test: read {:#x} where nothing should be", v);
                    }
                    2 => loop {
                        core::hint::spin_loop();
                    },
                    _ => panic!("fail test asked for on the boot command line"),
                }
            }
        }
        match app {
            App::Photos => self.photos.draw(c, body),
            App::Import => self.import.draw(c, body, &self.usb, &self.storage_view),
            App::Settings => self.settings_app.draw(c, body, &self.settings, self.screen, self.storage.library.is_some()),
            App::Files => self.files.draw(c, body, &self.storage, &self.usb),
            App::Disks => self.disks.draw(c, body, &self.storage),
            App::Documents => self.docs.draw(c, body),
            app if self.doc_index(app).is_some() => {
                let k = self.doc_index(app).unwrap();
                self.doc_apps[k].1.draw(c, body)
            }
            App::Movie => self.movie.draw(c, body),
            App::Videos => self.videos.draw(c, body),
            App::Music => self.music.draw(c, body),
            App::Books => self.books.draw(c, body),
            App::Mail => self.mail.draw(c, body),
            App::Encyclopedia => self.wiki.draw(c, body, &mut self.storage, &mut self.usb),
            App::Guide => self.guide.draw(c, body),
            App::SoundEditor => self.sound_edit.draw(c, body),
            App::Calculator => self.calculator.draw(c, body),
            App::Viewer3d => self.viewer3d.draw(c, body),
            App::Lab => self.lab.draw(c, body),
            App::Editor3d => self.editor3d.draw(c, body),
            App::Printers => {
                let v = self.printer_views();
                let s = self.scan_view();
                let n = self.net_view();
                self.printers_app.draw(c, body, &v, s.as_ref(), &n)
            }
            App::Calendar => {
                self.calendar.set_today(self.date);
                self.calendar.draw(c, body, &self.settings)
            }
            App::Clock => self.clock_app.draw(c, body, &self.settings, Self::now()),
            App::Notes => self.notes.draw(c, body, &self.settings),
            App::Contacts => self.contacts.draw(c, body),
            App::Recorder => self.recorder.draw(c, body),
            App::Camera => self.camera.draw(c, body),
            App::Studio => self.studio.draw(c, body),
            App::Backup => self.backup.draw(c, body, &self.settings, self.date),
            App::PhotoFrame => self.frame_app.draw(c, body, &self.settings),
            app if app.game().is_some() => self.games[app.game().unwrap()].draw(c, body),
            app => draw_placeholder(c, app, body),
        }
        if let Some((area, max, scroll)) = self.scroll_info(app, body) {
            crate::scrollbar::draw(c, area, max, scroll);
        }
    }

    /// A fingerprint of everything on the screens but the inside of the window in front:
    /// the windows (where, which way round, their titles), menus, messages and what's
    /// fading, the settings, the clock. While it stays the same and only that window was
    /// typed into or pointed at, only its inside needs drawing again.
    pub fn frame_key(&self) -> u64 {
        let mut h = 0xCBF2_9CE4_8422_2325u64;
        let mut eat = |v: u64| h = (h ^ v).wrapping_mul(0x0000_0100_0000_01B3).rotate_left(23);
        for w in &self.windows {
            eat(w.app as u64);
            eat((w.x as u64) << 32 | w.y as u32 as u64);
            eat((w.w as u64) << 32 | w.h as u32 as u64);
            eat(w.minimized as u64 | (w.restore.is_some() as u64) << 1);
        }
        if let Some(i) = self.focused() {
            let app = self.windows[i].app;
            let title = match app {
                App::Documents => self.docs.title(),
                App::Music => self.music.title(),
                App::SoundEditor => self.sound_edit.title(),
                app => self.doc_index(app).and_then(|k| self.doc_apps[k].1.title()),
            };
            for b in title.unwrap_or_default().bytes() {
                eat(b as u64);
            }
        }
        eat(self.settings_rev);
        eat(self.clock.0 as u64 | (self.clock.1 as u64) << 8 | (self.date.2 as u64) << 16);
        eat(self.apps_menu.map_or(u64::MAX, |m| m as u64));
        eat(self.appear.len() as u64 | (self.toast.is_some() as u64) << 16 | (self.reminders.len() as u64) << 32);
        if let Some((msg, until)) = &self.toast {
            eat(*until);
            for b in msg.bytes() {
                eat(b as u64);
            }
        }
        h
    }

    /// The inside of the window in front, when it alone can be drawn again: nothing over it
    /// (no menu, message, keyboard on the screen, reading bar, guide's ring or anything fading
    /// in), and not reaching under a taskbar (frosted glass needs what's behind it drawn).
    fn top_body(&self) -> Option<(App, Rect)> {
        if self.overlays_but_toast() || !self.appear.is_empty() || self.osk.open || self.who.is_some() || self.person_form.is_some() || self.pin_pad.is_some() || self.hint.is_some() || crate::speak::state().is_some() || self.asleep || self.screen_time_shown() || !self.reminders.is_empty() || self.shot_req.is_some() {
            return None;
        }
        let top = self.windows.iter().rposition(|w| !w.minimized)?;
        let w = &self.windows[top];
        let body = w.body();
        let meets = |r: Rect, m: i32| r.x - m < body.x + body.w && body.x < r.x + r.w + m && r.y - m < body.y + body.h && body.y < r.y + r.h + m;
        // A message showing: only if it's clear of the window (with room for its shadow).
        if self.toast.is_some() && self.toast_rects().is_none_or(|(t, _)| meets(t, 40)) {
            return None;
        }
        for k in 0..self.screens.len() {
            if self.has_dock(k) {
                let (d, _) = self.dock_layout_on(self.screens[k]);
                let (dx0, dy0, dx1, dy1) = (d.x - 30, d.y - 30, d.x + d.w + 30, d.y + d.h + 30);
                if dx0 < body.x + body.w && body.x < dx1 && dy0 < body.y + body.h && body.y < dy1 {
                    return None;
                }
            }
        }
        Some((w.app, body))
    }

    /// Whether a key, pressed or let go, is plain typing or moving about (no Ctrl, Alt or
    /// Windows key with it: those can change more than the window in front).
    pub fn plain_key(&self, sc: u8) -> bool {
        !self.ctrl_held && !self.alt_held && !self.win_down && !matches!(sc, 0x1D | 0x9D | 0x38 | 0xB8 | 0x5B | 0x5C | 0xDB | 0xDC | 0x54 | 0xE0)
    }

    /// Whether the pointer is over the inside of the window in front.
    pub fn over_top_body(&self, x: i32, y: i32) -> bool {
        self.top_body().is_some_and(|(_, b)| b.contains(x, y))
    }

    /// Draw only the inside of the window in front (see `top_body`); where, to send to the
    /// screen, or None if everything must be drawn.
    pub fn draw_top_body(&mut self, c: &mut Canvas) -> Option<Rect> {
        let (app, body) = self.top_body()?;
        c.set_clip(body);
        self.draw_body(c, app, body);
        c.reset_clip();
        Some(body)
    }

    /// Whether the last tick's redraw was only the window in front's list gliding.
    pub fn tick_was_glide(&self) -> bool {
        self.glide_only
    }

    /// Where the Videos window is when it alone can be drawn again: the top window (or full
    /// screen), with no menu, message or other window over it. None: draw everything.
    pub fn fast_area(&self) -> Option<Rect> {
        if self.fast_area_blocked() {
            return None;
        }
        if self.videos.fullscreen() {
            return Some(self.main_screen());
        }
        let top = self.windows.iter().rposition(|w| !w.minimized)?;
        let w = &self.windows[top];
        (w.app == App::Videos).then(|| w.body())
    }

    /// Something over the windows (a menu, a message, a notice) that drawing just one
    /// window's inside would leave out.
    fn fast_area_blocked(&self) -> bool {
        self.toast.is_some() || self.overlays_but_toast()
    }

    /// The same, but for a message along the bottom, which may be clear of a window.
    fn overlays_but_toast(&self) -> bool {
        self.screen_off
            || self.slideshow.is_some()
            || self.apps_menu.is_some()
            || self.power_menu
            || self.confirm.is_some()
            || self.desk_menu.is_some()
            || self.dock_menu.is_some()
            || self.install_notice
            || self.display_trial.is_some()
            || self.show_log
            || self.handoff.is_some()
    }

    /// Draw just what's inside the Videos window (see `fast_area`; its frame doesn't change
    /// while a video plays).
    pub fn draw_fast(&mut self, c: &mut Canvas) {
        let Some(area) = self.fast_area() else { return };
        c.set_clip(area);
        self.videos.draw(c, area);
        c.reset_clip();
    }

    /// A video is playing (for the main loop's timing log).
    pub fn video_playing(&self) -> bool {
        self.videos.playing()
    }

    /// The Applications menu is open (and not fading in any more).
    /// After each turn of the main loop: the Recording Studio takes what changed of the
    /// screen (`main`: the main screen's part of the canvas; `changes`: the turn's change
    /// map), when it wants a picture.
    pub fn after_frame(&mut self, canvas: &Canvas, main: Rect, pointer: (i32, i32), changes: &crate::math::diff::TileMap, now_us: u64) {
        let open = self.is_open(App::Studio);
        if !open && !self.studio.busy() {
            return;
        }
        let visible = self.windows.iter().any(|w| w.app == App::Studio && !w.minimized);
        let windows: Vec<(App, Rect)> = self.windows.iter().filter(|w| !w.minimized).map(|w| (w.app, w.rect())).collect();
        let pointer = (!self.hide_pointer()).then_some(pointer);
        self.studio.capture(canvas, main, pointer, changes, &windows, visible, now_us);
    }

    pub fn menu_open(&self) -> bool {
        self.apps_menu.is_some() && self.appear.is_empty()
    }

    pub fn busy(&self) -> bool {
        // (Something fading in is drawn again each tick until it's all there.)
        !self.appear.is_empty() || self.photos.needs_loading() || self.job.is_some() || self.copy.is_some() || self.disks.busy() || self.movie.exporting() || self.backup.busy() || self.import.busy() || self.slideshow.as_ref().map_or(false, |s| s.busy())
    }

    /// How many ticks the main loop may sleep when nothing has just happened (the timer is set
    /// that far ahead: `interrupts::idle_for`). One while anything is going on that wants
    /// looking after every tick without showing it (sound, speech, the network, work in the
    /// background, a recording). Three (a thirtieth of a second) with keyboards, mice or
    /// touchpads that have to be asked for their news: nothing interrupts Solon for those, and
    /// the first key or movement after a pause mustn't be felt to wait; the same with the
    /// local network on and settled. Else ten: a PS/2
    /// keyboard or touchpad wakes Solon at once anyway, and everything else here keeps time in
    /// seconds. Asleep (the screen off, waiting for a key): twenty-five, five with a keyboard
    /// that's asked.
    pub fn quiet_ticks(&self) -> u64 {
        // (The local network, joined and with nothing under way, is like a device that has to
        // be asked: what arrives waits in the card's ring.)
        let asked = self.usb.polled_input() || crate::i2chid::any() || (self.net.on && self.net.settled());
        if self.asleep {
            return if asked { 5 } else { 25 };
        }
        // (An app that runs separately with something under way, or a frame due soon.)
        let hosted = self.hosted_soon(crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed));
        if hosted.is_some_and(|t| t <= 1) {
            return 1;
        }
        let cap = hosted.unwrap_or(u64::MAX);
        if self.busy() || (self.net.on && !self.net.settled()) || crate::hda::sounding() || crate::speak::active() || self.studio.busy() || self.videos.playing() || self.movie.playing() || self.hint.is_some() {
            return 1;
        }
        (if asked { 3 } else { 10 }).min(cap)
    }

    /// The desktop's picture is being recorded or enlarged from (the Recording Studio, the
    /// magnifier): a video then has to be in it, not on the overlay plane.
    pub fn picture_is_read(&self) -> bool {
        self.studio.busy() || self.is_open(App::Studio) || self.settings.magnifier != 0
    }

    fn step_import(&mut self, now: u64) -> bool {
        let Some(job) = &mut self.job else { return false };
        // A big file from a phone being copied a piece at a time.
        if let Some((pending, src, off)) = job.stream.take() {
            let r = self.usb.read_part(job.drive, &src, off, crate::phone::PIECE).and_then(|part| {
                if part.is_empty() {
                    return Err(FsError::Io);
                }
                self.storage.write_part(&mut self.usb, &pending, off, &part)?;
                Ok(off + part.len() as u64)
            });
            match r {
                Ok(next) if next < pending.len => job.stream = Some((pending, src, next)),
                Ok(_) => match self.storage.finish_file(&mut self.usb, pending) {
                    Ok(e) => {
                        kprintln!("solon: import \"{}\" done ({} bytes, in pieces)", e.name, e.size);
                        job.existing.push((e.name, e.size));
                        job.saved += 1;
                        job.keys.push(phone_key(&job.serial, &src));
                        job.done += 1;
                    }
                    Err(e) => {
                        kprintln!("solon: import {} failed: {:?}", src.name, e);
                        job.failed += 1;
                        job.done += 1;
                    }
                },
                Err(e) => {
                    kprintln!("solon: import {} failed: {:?}", src.name, e);
                    let _ = self.storage.abort_file(&mut self.usb, pending);
                    job.failed += 1;
                    job.done += 1;
                }
            }
        } else if job.done < job.files.len() {
            let f = job.files[job.done].clone();
            let name = unique_name(&job.existing, &f.name, f.size);
            let big = job.serial.is_some() && f.size > crate::phone::PIECE as u64;
            let r = match name {
                None => Ok(SaveResult::AlreadyThere),
                Some(name) if big => match self.storage.begin_file(&mut self.usb, &job.dest, &name, f.size) {
                    Ok(p) => {
                        kprintln!("solon: import \"{}\" ({} bytes) in pieces", name, f.size);
                        job.stream = Some((p, f.clone(), 0));
                        return true; // the pieces come on the next ticks
                    }
                    Err(e) => Err(e),
                },
                Some(name) => self.usb.read_file(job.drive, job.vol, &f).and_then(|data| {
                    let e = self.storage.create_in(&mut self.usb, &job.dest, &name, &data)?;
                    job.existing.push((name, data.len() as u64));
                    Ok(SaveResult::Saved(e))
                }),
            };
            match r {
                Ok(SaveResult::Saved(_)) => {
                    job.saved += 1;
                    job.keys.push(phone_key(&job.serial, &f));
                }
                Ok(SaveResult::AlreadyThere) => job.skipped += 1,
                Err(e) => {
                    kprintln!("solon: import {} failed: {:?}", f.name, e);
                    job.failed += 1;
                    if matches!(e, FsError::Full) {
                        job.failed += job.files.len() - job.done - 1;
                        job.done = job.files.len() - 1;
                    }
                }
            }
            job.done += 1;
        }
        if job.done >= job.files.len() && job.stream.is_none() {
            let (saved, skipped, failed) = (job.saved, job.skipped + job.seen_before, job.failed);
            let phone = job.serial.is_some();
            let keys = core::mem::take(&mut job.keys);
            kprintln!("solon: import finished: {} saved, {} already there, {} failed", saved, skipped, failed);
            let what = if phone { "photos and videos" } else { "photos" };
            let mut msg = if phone && saved == 1 { String::from("Imported 1 item") } else if saved == 1 { String::from("Imported 1 photo") } else { format!("Imported {} {}", saved, what) };
            if skipped > 0 {
                msg += &format!(", {} already in Solon", skipped);
            }
            if failed > 0 {
                msg += &format!(", {} failed", failed);
            }
            self.toast = Some((msg.clone(), now + 6 * HZ));
            self.import.set_message(msg);
            self.job = None;
            if phone && !keys.is_empty() {
                self.remember_phone_imports(&keys);
            }
            if self.photos.origin() == "Solon library" || self.photos.origin().is_empty() || self.photos.origin() == "Boot drive" {
                self.show_library();
            }
        }
        self.refresh_storage_view();
        true
    }

    /// One-click phone import: everything on the phone that wasn't imported before.
    fn start_phone_import(&mut self, source: &str, drive: u32, vol: usize, now: u64) {
        let serial = self.usb.phones.iter().find(|p| p.id == drive).map(|p| if p.serial.is_empty() { p.name.clone() } else { p.serial.clone() });
        let all = self.phone_media(drive, vol);
        let known = self.phone_imports();
        let total = all.len();
        let files: Vec<DirEntry> = all.into_iter().filter(|f| !known.contains(&phone_key(&serial, f))).collect();
        let seen_before = total - files.len();
        kprintln!("solon: phone has {} photo(s)/video(s), {} new", total, files.len());
        if files.is_empty() {
            let msg = if total == 0 { String::from("No photos or videos found on the phone") } else { format!("Nothing new: all {} photos and videos are already in Solon", total) };
            self.toast = Some((msg.clone(), now + 6 * HZ));
            self.import.set_message(msg);
            return;
        }
        match self.storage.import_folder(&mut self.usb, if source.is_empty() { "Phone" } else { source }) {
            Ok(dest) => {
                let existing = self.storage.list(&mut self.usb, &dest).unwrap_or_default().into_iter().map(|e| (e.name, e.size)).collect();
                self.toast = Some((format!("Importing {} new photos and videos...", files.len()), now + 4 * HZ));
                self.job = Some(ImportJob { drive, vol, dest, files, existing, done: 0, saved: 0, skipped: 0, failed: 0, serial, stream: None, keys: Vec::new(), seen_before });
                self.refresh_storage_view();
            }
            Err(e) => {
                self.toast = None;
                self.import.set_message(String::from(e.message()));
            }
        }
    }

    /// Lines of "phone serial<TAB>file name<TAB>size" already imported from phones.
    fn phone_imports(&mut self) -> Vec<String> {
        let text = self.storage.read_root_file(&mut self.usb, PHONE_INDEX).unwrap_or_default();
        core::str::from_utf8(&text).unwrap_or("").lines().map(String::from).collect()
    }

    fn remember_phone_imports(&mut self, keys: &[String]) {
        let mut all = self.phone_imports();
        all.extend(keys.iter().cloned());
        let text: String = all.iter().map(|l| format!("{}\n", l)).collect();
        if let Err(e) = self.storage.write_root_file(&mut self.usb, PHONE_INDEX, text.as_bytes()) {
            kprintln!("solon: couldn't save the phone import list: {:?}", e);
        }
    }

    /// Every photo and video on a phone storage (skipping app data and thumbnails).
    fn phone_media(&mut self, drive: u32, vol: usize) -> Vec<DirEntry> {
        let Some(root) = self.usb.source_root(drive, vol) else { return Vec::new() };
        let mut out = Vec::new();
        let mut stack = Vec::from([(root, 0u32)]);
        let mut seen = 0;
        while let Some((dir, depth)) = stack.pop() {
            let Ok(list) = self.usb.list(drive, vol, &dir) else { continue };
            for e in list {
                seen += 1;
                if seen > 50_000 {
                    return out;
                }
                let lower = e.name.to_ascii_lowercase();
                if e.is_dir {
                    let skip = lower.starts_with('.') || (depth == 0 && (lower == "android" || lower == "notifications" || lower == "ringtones" || lower == "alarms"));
                    if !skip && depth < 8 {
                        stack.push((e, depth + 1));
                    }
                } else if crate::import::is_photo(&e.name) || crate::phone::is_video(&e.name) || crate::phone::is_other_photo(&e.name) {
                    out.push(e);
                }
            }
        }
        out
    }

    /// Periodic work: USB plug/unplug and input, loading the next photo. Returns true to redraw.
    pub fn tick(&mut self, now: u64) -> bool {
        let mut redraw = self.close_failed(now);
        redraw |= self.tick_hosted(now);
        redraw |= self.tick_power(now);
        redraw |= self.tick_night(now);
        // Something fading in: drawn again until it's all there.
        redraw |= !self.appear.is_empty();
        // The local network, if it's on: what has arrived, what's due; printers that
        // appear or go show in Printers.
        if self.net.on && !self.asleep {
            // The Wi-Fi's firmware, from the stick (linux-firmware's folders, or the file
            // on its own).
            if let Some(name) = self.net.wants_firmware() {
                let file = name.rsplit('/').next().unwrap_or(name);
                let data = self.usb.firmware_file(name).or_else(|| self.usb.firmware_file(file));
                self.net.firmware(data);
                redraw = true;
            }
            self.net.watch(self.is_open(App::Printers));
            redraw |= self.net.tick() && self.is_open(App::Printers);
            if self.net.saved_changed && self.storage.library.is_some() {
                self.net.saved_changed = false;
                let text = self.net.saved_text();
                if let Err(e) = self.storage.write_root_file(&mut self.usb, "WiFi.txt", text.as_bytes()) {
                    kprintln!("net: the Wi-Fi networks couldn't be saved: {:?}", e);
                }
            }
        }
        if let Some(img) = self.shot_img.take() {
            self.save_screenshot(img);
            redraw = true;
        }
        if self.touch_test_at.is_some_and(|t| now >= t) {
            self.touch_test_at = None;
            self.test_touch_swipe();
        }
        // The internal disks' own health reports, a little after start and every hour. A
        // disk that says it's failing is worth one clear notice (Disks goes on showing it).
        if now >= self.next_health && !self.asleep {
            self.next_health = now + 3600 * HZ;
            let worries = self.storage.worrying_disks();
            if let (Some((name, what)), false) = (worries.first(), self.health_told) {
                self.health_told = true;
                kprintln!("disk: warning shown: {} {}", name, what);
                self.toast = Some((format!("The disk inside this computer ({}) {}. Open Backup to keep a copy of your files.", name, what), now + 60 * HZ));
                redraw = true;
            }
        }
        // A laptop's second graphics chip was looked at (or started): that goes on the stick
        // with the log by itself, once things have settled.
        if !self.asleep && now > 30 * HZ && crate::nvidia::optimus::take_new() {
            self.save_last_log();
        }
        if self.asleep {
            // Asleep: only USB (a keyboard may wake it) and the power events.
            if self.usb.poll() {
                self.drive_ids = self.usb.drives.iter().map(|d| d.id).chain(self.usb.phones.iter().map(|p| p.id)).collect();
            }
            return redraw;
        }
        redraw |= self.tick_scan(now);
        redraw |= self.offer_undo(now);
        // The menu's search: songs' titles and artists are read a few at a time, and what's
        // found is looked for again as they come in.
        if self.apps_menu.is_some() && self.find_index.as_mut().is_some_and(|i| i.step(&mut self.storage, &mut self.usb)) {
            let sel = self.apps_menu;
            self.update_find();
            self.apps_menu = sel;
            redraw = true;
        }
        crate::hda::poll(now);
        // A RAID volume that was written: marked clean again a few seconds after.
        crate::library::Storage::settle_raid(now, false);
        self.usb.files_test_tick(now);
        // Reading aloud: keep the voice going; notices read out when asked for (not over a
        // book being read).
        crate::speak::say_test_tick(now);
        redraw |= crate::speak::tick();
        // The natural voice: found, then read a piece at a time (Settings shows how far).
        if crate::speak::load_step(&mut self.storage, &mut self.usb, now) && self.is_open(App::Settings) {
            redraw = true;
        }
        if self.settings.read_notices {
            let msg = self.toast.as_ref().map(|(m, _)| m.clone());
            if msg.is_some() && msg != self.notice_read && (!crate::speak::active() || crate::speak::reading_for(crate::speak::NOTICE)) {
                crate::speak::say(crate::speak::NOTICE, msg.as_deref().unwrap_or(""));
            }
            self.notice_read = msg;
        }
        if self.usb.poll() {
            let ids: Vec<u32> = self.usb.drives.iter().map(|d| d.id).chain(self.usb.phones.iter().map(|p| p.id)).collect();
            if let Some(p) = self.usb.phones.iter().find(|p| !self.drive_ids.contains(&p.id)) {
                let msg = match p.problem {
                    Some(hint) => format!("{} connected. {}", p.name, hint),
                    None => format!("{} connected - open Import to copy its photos", p.name),
                };
                self.toast = Some((msg, now + 10 * HZ));
            } else if let Some(d) = self.usb.drives.iter().find(|d| !self.drive_ids.contains(&d.id) && d.is_disc()) {
                // A disc went in: say what it can be used for.
                let name = d.name.clone();
                let audio = d.volumes.iter().any(|v| v.kind == crate::fs::FsKind::AudioCd);
                let id = d.id;
                let msg = if audio {
                    String::from("An audio CD - open Music to play it or copy it to your music")
                } else if self.usb.disc_protected(id) {
                    String::from("This DVD is copy-protected (as most films sold on DVD are), so Solon can't play it")
                } else if self.usb.source_root(id, 0).and_then(|r| self.usb.list(id, 0, &r).ok()).is_some_and(|l| l.iter().any(|e| e.name.ends_with(".vob") && e.name.starts_with("Title "))) {
                    format!("{} - open Videos to watch it", name)
                } else {
                    format!("{} is in the CD/DVD drive - open Files to see it", name)
                };
                self.toast = Some((msg, now + 8 * HZ));
            } else if let Some(d) = self.usb.drives.iter().find(|d| !self.drive_ids.contains(&d.id)) {
                let name = d.volumes.first().map(|v| v.label.clone()).filter(|l| !l.is_empty()).unwrap_or(d.name.clone());
                self.toast = Some((format!("{} connected - open Import to see it", name), now + 6 * HZ));
                if self.installed_disk.is_some() {
                    let cur = crate::update::Build::current();
                    if crate::update::find(&mut self.usb).iter().any(|(c, _)| c.build.id.trim_end_matches('+') != cur.id.trim_end_matches('+') && c.build.time >= cur.time) {
                        self.toast = Some((String::from("A newer Solon is on this USB drive - open Disks and press Update from USB"), now + 12 * HZ));
                    }
                }
            } else if ids.len() < self.drive_ids.len() {
                self.toast = Some((String::from("Drive, disc or phone removed"), now + 4 * HZ));
            }
            self.drive_ids = ids;
            self.import.drives_changed(&self.usb);
            self.files.drives_changed(&mut self.storage, &mut self.usb);
            // A disc or drive with songs or videos: Music and Videos look again if open.
            if self.is_open(App::Music) {
                self.music.drives_changed(&mut self.storage, &mut self.usb);
            }
            if self.is_open(App::Videos) {
                self.videos.opened(&mut self.storage, &mut self.usb);
            }
            if self.is_open(App::Disks) {
                self.disks.refresh(&mut self.storage, &mut self.usb);
            }
            if self.is_open(App::Videos) && !self.videos.playing() {
                self.videos.opened(&mut self.storage, &mut self.usb);
            }
            if !self.backup.busy() {
                let before: Vec<(u32, usize)> = self.backup.drives.iter().map(|d| (d.drive, d.vol)).collect();
                self.backup.refresh(&mut self.storage, &mut self.usb);
                // A backup drive was plugged in and the last backup is a week old: suggest one.
                let due = self.backup.last.as_ref().map_or(true, |l| l.age(self.date) >= 7);
                if let Some(d) = self.backup.drives.iter().find(|d| !d.backups.is_empty() && !before.contains(&(d.drive, d.vol))) {
                    if due && self.storage.library.is_some() && !self.is_open(App::Backup) {
                        self.toast = Some((format!("{} has your backups - open Backup to back up again", d.name), now + 10 * HZ));
                    }
                }
            }
            if self.is_open(App::Documents) && !self.docs.editing() {
                self.docs.refresh(&mut self.storage, &mut self.usb);
            }
            let usb = &self.usb;
            self.photos.drive_removed(&|id| !usb.has_drive(id));
            redraw = true;
        }
        if self.slideshow.is_none() && !self.screen_off && self.display_trial.is_none() && !self.videos.playing() && !self.movie.playing() && !self.tracing() {
            if let Some(wait) = crate::frame::wait_ticks(&self.settings) {
                if now >= self.last_input + wait {
                    self.start_slideshow(false);
                    redraw = true;
                }
            }
        }
        if let Some(ss) = &mut self.slideshow {
            redraw |= ss.tick(now, &mut self.storage, &mut self.usb);
        }
        if matches!(&self.toast, Some((_, end)) if now >= *end) {
            self.toast = None;
            redraw = true;
        }
        // Settings > This PC shows live readings: once a second while it's on screen.
        if now >= self.next_live && self.is_open(App::Settings) && !self.minimized(App::Settings) && self.settings_app.live() {
            self.next_live = now + HZ;
            redraw = true;
        }
        // Video editor: playback, previews, thumbnails, saving, exporting.
        if let Some(win) = self.windows.iter().find(|w| w.app == App::Movie) {
            let visible = !win.minimized;
            let Some(a) = self.guarded(App::Movie, |d| d.movie.tick(now, &mut d.storage, &mut d.usb, visible)) else { return true };
            redraw |= self.movie_action(a, now);
        }
        // Music plays on with its window minimized or behind others.
        if let Some(win) = self.windows.iter().find(|w| w.app == App::Music) {
            let visible = !win.minimized;
            let Some(a) = self.guarded(App::Music, |d| d.music.tick(now, &mut d.storage, &mut d.usb, visible)) else { return true };
            redraw |= self.music_action(a, now) && visible;
        }
        // Books: read the shelf's titles and covers, one book at a time.
        if self.is_open(App::Books) && self.books.busy() {
            redraw |= self.guarded(App::Books, |d| d.books.tick(&mut d.storage, &mut d.usb)).unwrap_or(true);
        }
        redraw |= self.tick_screen_time(now);
        // "Show me": the ring pulses until it times out.
        if let Some((_, until)) = self.hint {
            if now >= until {
                self.hint = None;
                redraw = true;
            } else if now % 5 == 0 {
                redraw = true;
            }
        }
        // Reading a book or an article aloud: the pages turn (or scroll) along.
        if self.is_open(App::Books) {
            redraw |= self.books.follow();
        }
        if self.is_open(App::Encyclopedia) {
            redraw |= self.wiki.follow_reading();
        }
        if let Some(win) = self.windows.iter().find(|w| w.app == App::SoundEditor) {
            let visible = !win.minimized;
            let Some(a) = self.guarded(App::SoundEditor, |d| d.sound_edit.tick(now, &mut d.storage, &mut d.usb, visible)) else { return true };
            redraw |= self.edit_action(a);
        }
        if let Some(shown) = self.windows.iter().find(|w| w.app == App::Lab).map(|w| !w.minimized) {
            redraw |= self.guarded(App::Lab, |d| d.lab.tick(now, shown)).unwrap_or(true);
        }
        if let Some(shown) = self.windows.iter().find(|w| w.app == App::Viewer3d).map(|w| !w.minimized) {
            redraw |= self.guarded(App::Viewer3d, |d| d.viewer3d.tick(now, shown)).unwrap_or(true);
        }
        if self.is_open(App::Editor3d) {
            redraw |= self.guarded(App::Editor3d, |d| d.editor3d.tick(now)).unwrap_or(true);
        }
        // (Videos ticks on its own: `tick_videos`.)
        // Started in a resolution being tried? Ask whether to keep it; go back if nobody answers.
        // Load the calendar once Solon storage is there (for today's events on the desktop).
        if !self.calendar.loaded() && self.storage.library.is_some() {
            let t = self.read_own("Calendar.txt");
            self.calendar.load(t.as_deref().and_then(|b| core::str::from_utf8(b).ok()));
            redraw = true;
        }
        // What was open lately (the desktop's "carry on" cards), likewise; and once a second,
        // what's being watched, read or played now is noted.
        if !self.recent_loaded && self.storage.library.is_some() {
            self.recent_loaded = true;
            let t = self.read_own("Recent.txt");
            self.recent = t
                .as_deref()
                .and_then(|b| core::str::from_utf8(b).ok())
                .unwrap_or("")
                .lines()
                .filter_map(|l| {
                    let mut p = l.splitn(4, '\t');
                    let app = app_named(p.next()?)?;
                    let size = p.next()?.parse().ok()?;
                    let name = String::from(p.next()?);
                    let title = String::from(p.next()?);
                    Some(Recent { app, name, size, title })
                })
                .collect();
            redraw = true;
        }
        if now >= self.recent_check {
            self.recent_check = now + HZ;
            if let Some((name, size)) = self.videos.now_playing() {
                let title = String::from(name.rfind('.').map_or(name.as_str(), |k| &name[..k]));
                redraw |= self.note_recent(App::Videos, name, size, title);
            }
            if let Some((name, size, title)) = self.books.now_reading() {
                redraw |= self.note_recent(App::Books, name, size, title);
            }
            if let Some((name, size, title)) = self.music.now_playing() {
                redraw |= self.note_recent(App::Music, name, size, title);
            }
        }
        // The alarms (they ring with the Clock closed) and the birthdays (for the Calendar and
        // the desktop), likewise.
        if !self.clock_app.loaded() && self.storage.library.is_some() {
            let t = self.storage.read_root_file(&mut self.usb, "Clock.txt");
            self.clock_app.load(t.as_deref().and_then(|b| core::str::from_utf8(b).ok()));
        }
        if !self.contacts.loaded() && self.storage.library.is_some() {
            let t = self.read_own("Contacts.vcf");
            self.contacts.load(t.as_deref().and_then(|b| core::str::from_utf8(b).ok()));
            self.calendar.birthdays = self.contacts.birthdays();
            redraw = true;
        }
        // The timer, the stopwatch's display, notes that want saving, an alarm still ringing.
        redraw |= self.tick_everyday(now);
        // Bluetooth: the paired devices' keys, read once and saved when they change.
        if self.usb.bt_saved.is_none() && self.storage.library.is_some() {
            let t = self.storage.read_root_file(&mut self.usb, "Bluetooth.txt").and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
            self.usb.bt_load(&t);
        }
        if let Some(t) = self.usb.bt_save.take() {
            if self.storage.library.is_some() {
                if let Err(e) = self.storage.write_root_file(&mut self.usb, "Bluetooth.txt", t.as_bytes()) {
                    kprintln!("bt: couldn't save the paired devices: {:?}", e);
                }
            }
            redraw = true;
        }
        let bt_now = crate::bt::STATUS.lock().clone();
        if bt_now != self.bt_shown {
            self.bt_shown = bt_now;
            redraw |= self.is_open(App::Settings);
        }
        // A phone that's ready: offer to continue its newest document here.
        let phone_ids: Vec<u32> = self.usb.phones.iter().map(|p| p.id).collect();
        self.handoff_seen.retain(|id| phone_ids.contains(id));
        if self.handoff.as_ref().is_some_and(|h| !phone_ids.contains(&h.phone)) {
            self.handoff = None;
            redraw = true;
        }
        let ready = self.usb.phones.iter().find(|p| p.problem.is_none() && !p.storages.is_empty() && !self.handoff_seen.contains(&p.id)).map(|p| (p.id, p.name.clone()));
        if let Some((id, name)) = ready {
            self.handoff_seen.push(id);
            let wanted = |n: &str| crate::docshell::has_ext(n, &HANDOFF_KINDS);
            if let Some((vol, entry)) = self.usb.phone_latest_document(id, &wanted) {
                kprintln!("handoff: \"{}\" on {} is the newest document", entry.name, name);
                self.handoff = Some(Handoff { phone: id, phone_name: name, vol, entry });
                redraw = true;
            }
        }
        // Words added to the spelling dictionary are kept in Dictionary.txt.
        if self.storage.library.is_some() && crate::spell::take_dirty() {
            if let Err(e) = self.storage.write_root_file(&mut self.usb, "Dictionary.txt", crate::spell::user_text().as_bytes()) {
                kprintln!("spell: couldn't save the dictionary: {:?}", e);
            }
        }
        // The user's own desktop picture, for its preview in Settings.
        if !self.custom_checked && self.storage.library.is_some() {
            let _ = self.custom_image();
        }
        if !self.backup.last_loaded && self.storage.library.is_some() {
            self.backup.load_last(&mut self.storage, &mut self.usb);
            redraw = true;
        }
        if self.import.busy() {
            redraw |= self.import.step(&mut self.usb, now);
        }
        if self.backup.busy() {
            let a = self.backup.step(&mut self.storage, &mut self.usb, now);
            redraw |= self.backup_action(a, now);
        }
        if !self.display_checked {
            self.display_checked = true;
            if let Ok(text) = crate::display::read_config(&mut self.storage, &mut self.usb) {
                if let Some(prev) = crate::display::trial(&text) {
                    kprintln!("display: trying a new resolution (previous {:?})", prev);
                    self.display_trial = Some((prev, now + 15 * HZ));
                    redraw = true;
                }
            }
        }
        if let Some((_, end)) = self.display_trial {
            if now >= end {
                self.end_display_trial(false);
            }
            if now % HZ == 0 {
                redraw = true;
            }
        }
        if let Some((i, choice, edits, spots)) = self.pending_save.take() {
            match self.save_edit(i, choice, edits, &spots) {
                Ok(()) => {
                    if matches!(&self.toast, Some((m, _)) if m.starts_with("Saving")) {
                        self.toast = Some((String::from("Photo saved"), now + 3 * HZ));
                    }
                }
                Err(e) => {
                    kprintln!("editor: save failed: {}", e);
                    self.toast = Some((format!("Couldn't save: {}", e), now + 6 * HZ));
                }
            }
            return true;
        }
        if let Some((source, drive, vol)) = self.pending_phone_import.take() {
            self.start_phone_import(&source, drive, vol, now);
            return true;
        }
        if let Some((pages, layout, printer)) = self.pending_sheet_print.take() {
            match self.run_print_canvases(pages, layout, printer) {
                Ok(msg) => self.toast = Some((msg, now + 6 * HZ)),
                Err(e) => {
                    kprintln!("print: failed: {}", e);
                    self.toast = Some((format!("Printing failed: {}", e), now + 8 * HZ));
                }
            }
            return true;
        }
        if let Some((sources, layout, printer)) = self.pending_print.take() {
            let r = self.run_print(sources, layout, printer);
            match r {
                Ok(msg) => self.toast = Some((msg, now + 6 * HZ)),
                Err(e) => {
                    kprintln!("print: failed: {}", e);
                    self.toast = Some((format!("Printing failed: {}", e), now + 8 * HZ));
                }
            }
            return true;
        }
        if let Some(a) = self.disks.step(&mut self.storage, &mut self.usb) {
            self.disk_action(a, now);
            return true;
        }
        if self.copy.is_some() {
            redraw |= self.step_copy(now);
        } else         if self.job.is_some() {
            redraw |= self.step_import(now);
        } else if self.photos.needs_loading() {
            let usb = &mut self.usb;
            let storage = &mut self.storage;
            redraw |= self.photos.load_next(&mut |src: &Source| match src {
                Source::Memory(b) => Ok(Bytes::Static(b)),
                Source::Usb { drive, vol, entry } => {
                    usb.read_file(*drive, *vol, entry).map(Bytes::Owned).map_err(|e| e.message())
                }
                Source::Library { entry, .. } => storage.read_file(usb, entry).map(Bytes::Owned).map_err(|e| e.message()),
                Source::Boot { entry } => crate::display::boot_read_part(storage, usb, entry, 0, entry.size as usize).map(Bytes::Owned).ok_or("can't read the boot drive"),
            });
        }
        // A list gliding to where the wheel sent it: a frame's step of the spring. (If nothing
        // else wants drawing and it's the window in front, only its inside is drawn.)
        let before_glide = redraw;
        let mut glided_top = false;
        if let Some((app, to, mut s, at)) = self.glide.take() {
            if let Some(i) = self.index_of(app) {
                let body = self.windows[i].body();
                s.step(to as f32, (now.saturating_sub(at)) as f32 / HZ as f32);
                let done = s.settled(to as f32, 0.5);
                self.set_scroll(app, body, if done { to } else { libm::roundf(s.value) as i32 });
                redraw = true;
                glided_top = self.top_body().is_some_and(|(a, _)| a == app);
                if !done {
                    self.glide = Some((app, to, s, now));
                }
            }
        }
        self.glide_only = glided_top && !before_glide;
        redraw
    }

    /// F12 diagnostics: the kernel log, for reporting problems on real PCs.
    /// F12, then S: the log (and what the NVIDIA driver read: VBIOS, registers) to the Solon
    /// stick's boot partition, to read on another computer.
    pub fn save_diagnostics(&mut self) {
        // A laptop's second graphics chip the firmware left unstarted: started now, so the
        // log says how that went.
        crate::nvidia::optimus::start("the diagnostics were asked for");
        self.save_log_files("SOLONLOG.TXT", false);
    }

    /// The log as it stands, without being asked: when Solon is turned off or restarted from
    /// its menu, and once when a second graphics chip has been looked at. Under its own name,
    /// so a log saved by hand (F12, then S) stays as it was.
    pub fn save_last_log(&mut self) {
        self.save_log_files("LASTLOG.TXT", true);
    }

    /// The log (and the NVIDIA driver's findings) to the Solon stick, under `name`.
    pub fn save_log_as(&mut self, name: &'static str) {
        self.save_log_files(name, false);
    }

    fn save_log_files(&mut self, name: &'static str, quiet: bool) {
        // What's plugged into the monitor sockets right now belongs in it.
        crate::intel::log_sockets();
        let mut text = String::new();
        for line in crate::serial::LOG.lock().lines() {
            text.push_str(&String::from_utf8_lossy(&line));
            text.push_str("\r\n");
        }
        let fw_edid = crate::display::INFO.lock().as_ref().map(|i| i.edid.clone()).unwrap_or_default();
        let report = crate::nvidia::REPORT.lock();
        let edid_names: Vec<String> = (0..16).map(|k| format!("NVEDID{:X}.BIN", k)).collect();
        let mut files: Vec<(&str, &[u8])> = Vec::from([(name, text.as_bytes())]);
        if !fw_edid.is_empty() {
            files.push(("FWEDID.BIN", &fw_edid));
        }
        if let Some(r) = report.as_ref() {
            if !r.vbios.is_empty() {
                files.push(("NVVBIOS.ROM", &r.vbios));
            }
            files.push(("NVREGS.BIN", &r.regs));
            for (k, c) in r.connectors.iter().enumerate().take(16) {
                if !c.edid.is_empty() {
                    files.push((&edid_names[k], &c.edid));
                }
            }
            for (name, _, data) in &r.vram {
                files.push((name, data));
            }
        }
        let names: Vec<&str> = files.iter().map(|f| f.0).collect();
        // USB sticks sometimes fail one transfer; a second try usually works.
        let saved = crate::display::write_boot_files(&mut self.storage, &mut self.usb, &files).or_else(|e| {
            kprintln!("diagnostics: {} (trying again)", e);
            crate::display::write_boot_files(&mut self.storage, &mut self.usb, &files)
        });
        let msg = match saved {
            Ok(()) => format!("Saved {} on the Solon stick", names.join(", ")),
            Err(e) => format!("Couldn't save to the Solon stick: {}", e),
        };
        drop(report);
        kprintln!("diagnostics: {}", msg);
        if !quiet {
            self.toast = Some((msg, Self::now() + 8 * HZ));
        }
    }

    fn draw_log(&self, c: &mut Canvas) {
        let (w, h) = (c.w as i32, c.h as i32);
        c.fill_rect_alpha(0, 0, w, h, rgb(10, 12, 16), 235);
        c.text(24, 16, "Solon diagnostics", Size::Medium, true, rgb(255, 255, 255));
        let lines = crate::serial::LOG.lock().lines();
        let max = ((h - 90) / 18).max(1) as usize;
        let end = lines.len() - self.log_scroll.min(lines.len().saturating_sub(max.min(lines.len())));
        let start = end.saturating_sub(max);
        let info = format!(
            "Screen {}x{}   |   Build {}   |   Lines {}-{} of {}   |   Up/Down, Page Up/Down, Home/End to scroll   |   S: save to the stick{}   |   F12 or Esc to close",
            w, h, crate::stamp::build(), start + 1, end, lines.len(),
            if crate::nvidia::present() { "   |   T: test the NVIDIA driver   |   L: light the second monitor" } else { "" }
        );
        c.text(24, 44, &info, Size::Small, false, rgb(160, 170, 180));
        let mut y = 76;
        for line in &lines[start..end] {
            let s = core::str::from_utf8(line).unwrap_or("?");
            // The saved log keeps whole lines; the screen shows what fits.
            let cut = s.char_indices().nth(220).map(|(i, _)| i).unwrap_or(s.len());
            let s = &s[..cut];
            let color = if s.contains("fail") || s.contains("error") || s.contains("FAIL") || s.contains("PANIC") {
                rgb(255, 140, 120)
            } else {
                rgb(210, 220, 230)
            };
            c.text(24, y, s, Size::Small, false, color);
            y += 18;
        }
    }

    fn fetch(&mut self, src: &Source) -> Result<Bytes, &'static str> {
        match src {
            Source::Memory(b) => Ok(Bytes::Static(b)),
            Source::Usb { drive, vol, entry } => self.usb.read_file(*drive, *vol, entry).map(Bytes::Owned).map_err(|e| e.message()),
            Source::Library { entry, .. } => self.storage.read_file(&mut self.usb, entry).map(Bytes::Owned).map_err(|e| e.message()),
            Source::Boot { entry } => crate::display::boot_read_part(&mut self.storage, &mut self.usb, entry, 0, entry.size as usize).map(Bytes::Owned).ok_or("can't read the boot drive"),
        }
    }

    fn now() -> u64 {
        crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed)
    }

    /// Carry out what the Photos app asked for (editing needs storage, which we own).
    fn photo_action(&mut self) -> bool {
        let Some(a) = self.photos.take_action() else { return false };
        match a {
            PhotoAction::Edit(i) => {
                let can_save = self.storage.library.is_some();
                let (can_replace, has_original) = match self.photos.source(i).cloned() {
                    Some(Source::Library { dir, entry }) => (true, self.storage.backup_of(&mut self.usb, &dir, &entry).is_some()),
                    _ => (false, false),
                };
                self.photos.start_edit(i, can_save, can_save && can_replace, has_original);
            }
            PhotoAction::Save(i, choice, edits, spots) => {
                // Show the notice first; the (slow, full-size) save runs on the next tick.
                self.toast = Some((String::from("Saving your photo..."), Self::now() + 120 * HZ));
                self.pending_save = Some((i, choice, edits, spots));
            }
            PhotoAction::Wallpaper(i) => self.use_as_wallpaper(i),
            PhotoAction::Picture(i) => self.use_as_picture(i),
            PhotoAction::Dates(text) => {
                if let Err(e) = self.storage.write_root_file(&mut self.usb, "PhotoDates.txt", text.as_bytes()) {
                    kprintln!("photos: couldn't save PhotoDates.txt: {:?}", e);
                }
            }
            PhotoAction::Collections(fav, alb) => {
                // (Favourites are each person's own; the albums are everyone's.)
                for (name, text) in [(self.own("Favorites.txt"), fav), (String::from("Albums.txt"), alb)] {
                    if let Err(e) = self.storage.write_root_file(&mut self.usb, &name, text.as_bytes()) {
                        kprintln!("photos: couldn't save {}: {:?}", name, e);
                    }
                }
                kprintln!("photos: favorites and albums saved");
            }
            PhotoAction::Print(i) => {
                let printers = self.printers();
                kprintln!("print: dialog opened, {} printer(s)", printers.len());
                self.photos.start_print(i, printers);
            }
            PhotoAction::DoPrint { indices, layout, printer } => {
                let sources: Vec<Source> = indices.iter().filter_map(|&i| self.photos.source(i).cloned()).collect();
                // Show the notice first; the job runs on the next tick.
                self.toast = Some((format!("Preparing {} page(s) for {}...", (sources.len() + layout.per_page as usize - 1) / layout.per_page as usize, printer.name), Self::now() + 60 * HZ));
                self.pending_print = Some((sources, layout, printer));
            }
            PhotoAction::Revert(i) => {
                let r = match self.photos.source(i).cloned() {
                    Some(Source::Library { dir, entry }) => self.storage.revert(&mut self.usb, &dir, &entry).map(|e| (dir, e)),
                    _ => Err(FsError::ReadOnly),
                };
                match r {
                    Ok((dir, e)) => {
                        kprintln!("editor: reverted to \"{}\"", e.name);
                        self.photos.end_edit();
                        self.photos.replace_item(i, e.name.clone(), Source::Library { dir, entry: e });
                        self.toast = Some((String::from("Original restored"), Self::now() + 5 * HZ));
                    }
                    Err(e) => self.toast = Some((format!("Couldn't revert: {}", e.message()), Self::now() + 6 * HZ)),
                }
                self.refresh_storage_view();
            }
            PhotoAction::Recycle(list) => {
                // Copies from Duplicates go to the Recycle bin, from wherever they are.
                let mut bin_names = Vec::new();
                let mut gone = Vec::new();
                let mut failed = None;
                for i in list {
                    let Some(Source::Library { dir, entry }) = self.photos.source(i).cloned() else { continue };
                    let from = self.storage.folder_path(&mut self.usb, &dir).unwrap_or_default();
                    match self.storage.recycle(&mut self.usb, &entry, &from) {
                        Ok(name) => {
                            kprintln!("photos: \"{}/{}\" moved to the Recycle bin", from, entry.name);
                            bin_names.push(name);
                            gone.push(i);
                        }
                        Err(e) => failed = Some(e.message()),
                    }
                }
                self.photos.remove_items(&gone);
                let now = Self::now();
                let msg = match (gone.len(), failed) {
                    (_, Some(e)) => format!("Couldn't move every copy to the Recycle bin: {}", e),
                    (1, None) => String::from("1 photo moved to the Recycle bin"),
                    (n, None) => format!("{} photos moved to the Recycle bin", n),
                };
                self.toast = Some((msg.clone(), now + 10 * HZ));
                if !bin_names.is_empty() {
                    self.undo = Some((Undo::Bins(bin_names), msg, now + 10 * HZ));
                }
                self.files.refresh(&mut self.storage, &mut self.usb);
                self.refresh_storage_view();
            }
        }
        true
    }

    /// Printers the user can print to right now.
    fn printers(&self) -> Vec<PrinterInfo> {
        let mut v: Vec<PrinterInfo> = self
            .usb
            .printers
            .iter()
            .filter(|p| p.usable())
            .map(|p| PrinterInfo { id: PrinterId::Usb(p.id), name: p.name.clone(), ipp: p.ipp, lang: p.lang.unwrap_or(print::Lang::Pcl), color: p.color(), papers: p.papers(), dpi: p.dpi() })
            .collect();
        v.extend(self.net.printers.iter().filter(|p| p.usable()).map(|p| PrinterInfo { id: PrinterId::Net(p.id), name: p.name.clone(), ipp: p.by_ipp(), lang: p.lang.unwrap_or(print::Lang::Pcl), color: p.color(), papers: p.papers(), dpi: p.dpi() }));
        if let Some(t) = &self.test_printer {
            v.push(t.clone());
        }
        v
    }

    /// The local network, for the Printers app.
    fn net_view(&self) -> crate::printers::NetView {
        let (status, working) = self.net.status();
        crate::printers::NetView { on: self.net.on, status, working, wifi: self.net.hardware.iter().filter(|h| h.wireless && !h.usable).map(|h| h.name.clone()).collect(), wifi_view: self.net.wifi_view() }
    }

    /// What the Printers app asked for. True to redraw.
    fn printers_action(&mut self, a: crate::printers::PrintersAction, now: u64) -> bool {
        use crate::printers::PrintersAction as A;
        match a {
            A::None => false,
            A::Redraw => true,
            A::Network(on) => {
                self.set_network(on);
                self.net.watch(true);
                if on && !self.net.possible() {
                    self.toast = Some((String::from("No network card Solon can use was found in this computer"), now + 6 * HZ));
                }
                true
            }
            A::LookAgain => {
                self.net.look_now();
                true
            }
            A::WifiOpen => {
                self.net.choose_wifi(true);
                if !self.net.on {
                    self.set_network(true);
                }
                self.net.watch(true);
                self.net.wifi_look();
                true
            }
            A::WifiLook => {
                self.net.wifi_look();
                true
            }
            A::WifiJoin(ssid, password) => {
                if let Err(e) = self.net.wifi_join(&ssid, password.as_deref()) {
                    self.printers_app.wifi_msg = Some(String::from(e));
                }
                true
            }
            A::WifiForget(ssid) => {
                self.net.wifi_forget(&ssid);
                true
            }
            A::UseCable => {
                self.net.choose_wifi(false);
                true
            }
            A::TestPage(id) => self.print_test_page(id, now),
            a => self.scan_action(a, now),
        }
    }

    // ---- people -----------------------------------------------------------------------------

    /// What Settings > People shows.
    fn people_status(&self) {
        *crate::people::STATUS.lock() = (self.people.list.clone(), self.person);
    }

    fn save_people(&mut self) {
        self.people_status();
        if self.storage.library.is_none() {
            return;
        }
        let text = self.people.to_text();
        if let Err(e) = self.storage.write_root_file(&mut self.usb, "People.txt", text.as_bytes()) {
            kprintln!("people: couldn't save: {:?}", e);
        }
    }

    /// The people's pictures that are photos, from Solon storage.
    fn load_pictures(&mut self) {
        let ids: Vec<u32> = self.people.list.iter().map(|p| p.id).collect();
        for id in ids {
            let img = self.storage.read_root_file(&mut self.usb, &crate::people::picture_file(id)).and_then(|b| crate::image::decode(&b).ok());
            let img = img.map(|i| if i.w == crate::people::PICTURE && i.h == crate::people::PICTURE { i } else { crate::people::picture_from(&i) });
            crate::people::set_picture(id, img);
        }
    }

    /// Photos: "My picture" on photo `i`: a square of it is the person's picture from now on.
    fn use_as_picture(&mut self, i: usize) {
        let bytes = match self.photos.source(i).cloned() {
            Some(Source::Memory(b)) => Ok(b.to_vec()),
            Some(Source::Usb { drive, vol, entry }) => self.usb.read_file(drive, vol, &entry),
            Some(Source::Library { entry, .. }) => self.storage.read_file(&mut self.usb, &entry),
            Some(Source::Boot { entry }) => crate::display::boot_read_part(&mut self.storage, &mut self.usb, &entry, 0, entry.size as usize).ok_or(crate::fs::FsError::Corrupt),
            None => return,
        };
        let Some(img) = bytes.ok().and_then(|b| crate::image::decode(&b).ok()) else {
            self.toast = Some((String::from("Couldn't read that photo"), Self::now() + 5 * HZ));
            return;
        };
        let pic = crate::people::picture_from(&img);
        let id = self.person;
        if self.storage.library.is_some() {
            if let Err(e) = self.storage.write_root_file(&mut self.usb, &crate::people::picture_file(id), &crate::image::encode_png(&pic)) {
                kprintln!("people: couldn't save the picture: {:?}", e);
                self.toast = Some((String::from("Couldn't save your picture"), Self::now() + 5 * HZ));
                return;
            }
        }
        crate::people::set_picture(id, Some(pic));
        kprintln!("people: person {} has a photo for a picture", id);
        self.people_status();
        self.toast = Some((String::from("This photo is your picture now (Settings > People)"), Self::now() + 5 * HZ));
    }

    /// Back from sleep: someone with a PIN is asked for it before their desktop shows again
    /// (or someone else can be picked).
    fn lock_after_sleep(&mut self) {
        if self.people.get(self.person).is_some_and(|p| p.has_pin()) && self.who.is_none() {
            let at = self.people.list.iter().position(|p| p.id == self.person).unwrap_or(0);
            self.who = Some(crate::people::WhoScreen::new(true, at));
            self.pin_pad = None;
            self.apps_menu = None;
            self.dock_menu = None;
            self.desk_menu = None;
            kprintln!("people: asking for person {}'s PIN after sleep", self.person);
        }
    }

    /// "Who's using the computer?" (Switch person).
    fn ask_who(&mut self) {
        let at = self.people.list.iter().position(|p| p.id == self.person).unwrap_or(0);
        self.who = Some(crate::people::WhoScreen::new(false, at));
        self.apps_menu = None;
        self.dock_menu = None;
        self.desk_menu = None;
    }

    fn people_click(&mut self, x: i32, y: i32) {
        use crate::people::{FormAction, WhoAction};
        let m = self.main_screen();
        if let Some(f) = &mut self.person_form {
            match f.on_press(x, y, m) {
                FormAction::Cancel => self.person_form = None,
                FormAction::Save { name, colour, child, no_photo } => self.form_saved(name, colour, child, no_photo),
                FormAction::None | FormAction::Redraw => {}
            }
            return;
        }
        let Some(w) = &mut self.who else { return };
        match w.on_press(x, y, m, &self.people) {
            WhoAction::Pick(id) => self.picked_person(id),
            WhoAction::Cancel => self.who = None,
            WhoAction::None | WhoAction::Redraw => {}
        }
    }

    fn people_key(&mut self, sc: u8) -> bool {
        use crate::people::{FormAction, WhoAction};
        if let Some(f) = &mut self.person_form {
            match f.on_key(sc) {
                FormAction::Cancel => self.person_form = None,
                FormAction::Save { name, colour, child, no_photo } => self.form_saved(name, colour, child, no_photo),
                FormAction::None => return false,
                FormAction::Redraw => {}
            }
            return true;
        }
        let Some(w) = &mut self.who else { return false };
        match w.on_key(sc, &self.people) {
            WhoAction::Pick(id) => self.picked_person(id),
            WhoAction::Cancel => self.who = None,
            WhoAction::Redraw => {}
            WhoAction::None => return false,
        }
        true
    }

    /// Someone picked themselves: their PIN, if they have one (not when it's who's already
    /// using the computer, coming back), then their desktop.
    fn picked_person(&mut self, id: u32) {
        let at_start = self.who.as_ref().is_some_and(|w| w.at_start);
        match self.people.get(id) {
            Some(p) if p.has_pin() && (id != self.person || at_start) => self.pin_pad = Some(PinPad::new(PinFor::Person(id))),
            Some(_) => self.switch_person(id),
            None => {}
        }
    }

    /// Someone else is using the computer now: the windows close, and their settings are
    /// used (and saved) from here on.
    fn switch_person(&mut self, id: u32) {
        self.who = None;
        if id == self.person {
            return;
        }
        let open: Vec<App> = self.windows.iter().map(|w| w.app).collect();
        for a in open {
            self.close_app(a);
        }
        // What was the last person's own is saved (closing the windows saved the rest) and
        // put away; the new person's is read when it's wanted, the desktop's cards and
        // today's events straight away.
        self.music.for_person(&mut self.storage, &mut self.usb, crate::people::own_file("Playlists.txt", id));
        self.notes = crate::notes::NotesApp::new();
        self.contacts = crate::contacts::ContactsApp::new();
        self.calendar = crate::calendar::CalendarApp::new();
        self.recent.clear();
        self.recent_loaded = false;
        self.books.forget_places();
        self.videos.forget_resume();
        self.find_index = None;
        self.custom_wallpaper = None;
        self.custom_checked = false;
        self.settings_app.set_custom_thumb(None);
        self.wallpaper = None;
        self.screen_walls.clear();
        let file = crate::people::settings_file(id);
        let (sw, sh) = self.screen;
        let n = match self.storage.read_root_file(&mut self.usb, &file) {
            Some(t) => Settings::from_text(core::str::from_utf8(&t).unwrap_or(""), sw, sh),
            None => Settings::for_new_person(&self.settings, sw, sh),
        }
        .with_computer(&self.settings);
        kprintln!("people: person {} is using the computer ({} window(s) left open)", id, self.windows.len());
        self.person = id;
        if self.photos.has_collections() {
            self.load_collections();
        }
        self.people_status();
        self.apply_settings(n);
        if let Some(p) = self.people.get(id) {
            self.toast = Some((format!("Hello, {}", p.name), Self::now() + 3 * HZ));
        }
    }

    fn people_action(&mut self, a: crate::settingsui::PersonAct) {
        use crate::settingsui::PersonAct;
        match a {
            PersonAct::Add => {
                let colour = (self.people.list.len() as u8 + 1) % crate::people::COLOURS.len() as u8;
                self.person_form = Some(crate::people::PersonForm::new(None, "", colour, self.settings.kids_pin != settings::NO_PIN));
            }
            PersonAct::Edit => {
                let (name, colour) = self.people.get(self.person).map_or((String::new(), 0), |p| (p.name.clone(), p.colour));
                self.person_form = Some(crate::people::PersonForm::new(Some(self.person), &name, colour, false));
            }
            PersonAct::Pin => self.pin_pad = Some(PinPad::new(PinFor::OwnChoose)),
            PersonAct::NoPin => {
                let me = self.person;
                if let Some(p) = self.people.get_mut(me) {
                    p.pin = settings::NO_PIN;
                }
                self.save_people();
                self.toast = Some((String::from("No PIN: your picture opens your desktop"), Self::now() + 4 * HZ));
            }
            PersonAct::Remove(id) if id != self.person && id != 1 => {
                self.people.list.retain(|p| p.id != id);
                let _ = self.storage.remove_root_file(&mut self.usb, &crate::people::picture_file(id));
                crate::people::set_picture(id, None);
                kprintln!("people: person {} removed ({} left)", id, self.people.list.len());
                self.save_people();
            }
            PersonAct::Remove(_) => {}
        }
    }

    /// A name and picture: the person using the computer's own (the first time, that makes
    /// them the first person), or someone new (with settings of their own from the start).
    fn form_saved(&mut self, name: String, colour: u8, child: bool, no_photo: bool) {
        let Some(f) = self.person_form.take() else { return };
        match f.id {
            Some(id) => {
                if no_photo {
                    let _ = self.storage.remove_root_file(&mut self.usb, &crate::people::picture_file(id));
                    crate::people::set_picture(id, None);
                    kprintln!("people: person {}'s picture is their colour again", id);
                }
                match self.people.get_mut(id) {
                    Some(p) => {
                        p.name = name;
                        p.colour = colour;
                    }
                    None => self.people.list.insert(0, crate::people::Person { id, name, colour, pin: settings::NO_PIN }),
                }
            }
            None => {
                // (The person setting it up becomes the first, if nobody has yet.)
                if self.people.list.is_empty() {
                    self.people.list.push(crate::people::Person { id: 1, name: String::from("Me"), colour: 0, pin: settings::NO_PIN });
                    self.person = 1;
                }
                let id = self.people.next_id(0);
                let (sw, sh) = self.screen;
                let mut s = Settings::for_new_person(&self.settings, sw, sh);
                if child {
                    s.kids = true;
                    s.kids_pin = self.settings.kids_pin;
                }
                if self.storage.library.is_some() {
                    let _ = self.storage.write_root_file(&mut self.usb, &crate::people::settings_file(id), s.to_text().as_bytes());
                }
                self.people.list.push(crate::people::Person { id, name, colour, pin: settings::NO_PIN });
                kprintln!("people: person {} added{} ({} now)", id, if child { ", a child" } else { "" }, self.people.list.len());
                self.toast = Some((String::from("Added. \"Switch person\" in the power menu changes who's using the computer"), Self::now() + 6 * HZ));
            }
        }
        self.save_people();
    }

    /// Switch the local network on or off (and remember it).
    pub fn set_network(&mut self, on: bool) {
        let mut s = self.settings;
        s.local_network = on;
        self.apply_settings(s);
    }

    pub fn set_test_printer(&mut self, p: Option<PrinterInfo>) {
        if let Some(p) = &p {
            kprintln!("print: test printer \"{}\" (jobs go to COM2)", p.name);
            crate::serial::com2_init();
        }
        self.test_printer = p;
    }

    /// Lay out the pages, encode them for the printer, and send the job.
    fn run_print(&mut self, sources: Vec<Source>, layout: Layout, printer: PrinterInfo) -> Result<String, &'static str> {
        let dpi = printer.dpi;
        let (pw, ph) = print::page_pixels(layout.paper, dpi);
        let per = layout.per_page.max(1) as usize;
        let pages = (sources.len() + per - 1) / per;
        let (storage, usb) = (&mut self.storage, &mut self.usb);
        let job = build_job(pages, &layout, &printer, &mut |n| {
            let mut page = print::Page::new(pw, ph);
            let cells = page.cells(layout.per_page, dpi);
            for (src, cell) in sources[n * per..((n + 1) * per).min(sources.len())].iter().zip(cells.iter()) {
                let bytes: Result<Bytes, &'static str> = match src {
                    Source::Memory(b) => Ok(Bytes::Static(b)),
                    Source::Usb { drive, vol, entry } => usb.read_file(*drive, *vol, entry).map(Bytes::Owned).map_err(|e| e.message()),
                    Source::Library { entry, .. } => storage.read_file(usb, entry).map(Bytes::Owned).map_err(|e| e.message()),
                    Source::Boot { entry } => crate::display::boot_read_part(storage, usb, entry, 0, entry.size as usize).map(Bytes::Owned).ok_or("can't read the boot drive"),
                };
                // A photo that can't be read leaves its spot blank instead of failing the job.
                let img = match bytes.and_then(|bytes| crate::image::decode(&bytes)) {
                    Ok(img) => img,
                    Err(e) => {
                        kprintln!("print: skipping a photo: {}", e);
                        continue;
                    }
                };
                // No need to keep more pixels than the cell can show (either orientation).
                let side = cell.2.max(cell.3);
                let img = if img.w > side || img.h > side { img.shrink_to_fit(side, side) } else { img };
                page.place(&img, *cell, layout.fill);
            }
            page
        })?;
        self.send_job(job, pages, &layout, &printer)
    }

    /// Print pages drawn at 100 pixels per inch (spreadsheets), enlarged to the printer's resolution.
    fn run_print_canvases(&mut self, canvases: Vec<Canvas>, layout: Layout, printer: PrinterInfo) -> Result<String, &'static str> {
        let (pw, ph) = print::page_pixels(layout.paper, printer.dpi);
        let job = build_job(canvases.len(), &layout, &printer, &mut |n| {
            let src = &canvases[n];
            let mut page = print::Page::new(pw, ph);
            for y in 0..ph {
                let sy = (y * src.h / ph).min(src.h - 1);
                let row = &src.px[sy * src.w..(sy + 1) * src.w];
                let out = &mut page.px[y * pw..(y + 1) * pw];
                for (x, p) in out.iter_mut().enumerate() {
                    *p = row[(x * src.w / pw).min(src.w - 1)] & 0x00FF_FFFF;
                }
            }
            page
        })?;
        self.send_job(job, canvases.len(), &layout, &printer)
    }

    /// Send a finished job (PCL, or an IPP request) to the printer.
    fn send_job(&mut self, bytes: Vec<u8>, pages: usize, layout: &Layout, printer: &PrinterInfo) -> Result<String, &'static str> {
        let t0 = Self::now();
        kprintln!("print: {:?} job {} bytes, {} page(s), {} cop{}", printer.lang, bytes.len(), pages, layout.copies, if layout.copies == 1 { "y" } else { "ies" });
        match printer.id {
            PrinterId::Test => {
                // What would go over USB: raw PCL, or the HTTP request for IPP.
                let wire = if printer.ipp { print::http_post(&bytes) } else { bytes };
                crate::serial::com2_write(&wire);
            }
            PrinterId::Usb(id) if printer.ipp => {
                let resp = self.usb.printer_ipp(id, &bytes)?;
                let info = print::ipp_parse(&resp).ok_or("The printer sent a reply Solon can't read")?;
                kprintln!("print: printer replied status {:#06x} {:?}", info.status, info.state_reasons);
                if info.status >= 0x0100 {
                    return Err("The printer refused the job");
                }
            }
            PrinterId::Usb(id) => self.usb.printer_send(id, &bytes)?,
            PrinterId::Net(id) if printer.ipp => {
                let resp = self.net.ipp(id, &bytes)?;
                let info = print::ipp_parse(&resp).ok_or("The printer sent a reply Solon can't read")?;
                kprintln!("print: printer replied status {:#06x} {:?}", info.status, info.state_reasons);
                if info.status >= 0x0100 {
                    return Err("The printer refused the job");
                }
            }
            PrinterId::Net(id) => self.net.send_raw(id, &bytes)?,
            PrinterId::TestScanner => return Err("That's a scanner, not a printer"),
        }
        kprintln!("print: sent in {} ms", (Self::now() - t0) * 1000 / HZ);
        Ok(format!("Sent {} page{} to {}", pages, if pages == 1 { "" } else { "s" }, printer.name))
    }

    /// Re-decode the original at full resolution, apply the edits, save as JPEG (PNG if it has transparency).
    fn save_edit(&mut self, i: usize, choice: SaveChoice, edits: Edits, spots: &[crate::edit::Spot]) -> Result<(), &'static str> {
        let src = self.photos.source(i).cloned().ok_or("Photo not found")?;
        let name = String::from(self.photos.name(i).unwrap_or("photo"));
        let t0 = Self::now();
        kprintln!("editor: edits {:?}, {} spots", edits, spots.len());
        let full = {
            let bytes = self.fetch(&src)?;
            crate::image::decode(&bytes)?
        };
        let mut out = crate::edit::apply(full, &edits, spots);
        // Photos with transparent parts (PNG, GIF, WebP...) stay PNG; the rest become JPEG.
        let (jpeg, ext) = if out.opaque { (crate::edit::encode_jpeg(&mut out, 92)?, "jpg") } else { (crate::image::encode_png(&out), "png") };
        let (w, h) = (out.w, out.h);
        drop(out);
        let saved = match (choice, &src) {
            (SaveChoice::Replace, Source::Library { dir, entry }) => {
                let e = self.storage.replace(&mut self.usb, dir, entry, &jpeg, ext).map_err(|e| e.message())?;
                kprintln!("editor: replaced \"{}\" with \"{}\" {}x{} {} bytes", entry.name, e.name, w, h, jpeg.len());
                self.photos.end_edit();
                self.photos.replace_item(i, e.name.clone(), Source::Library { dir: dir.clone(), entry: e.clone() });
                e.name
            }
            _ => {
                let folder = match &src {
                    Source::Library { dir, .. } => Some(dir),
                    _ => None,
                };
                let (dir, e) = self.storage.save_copy(&mut self.usb, folder, &name, &jpeg, ext).map_err(|e| e.message())?;
                kprintln!("editor: saved copy \"{}\" in \"{}\" {}x{} {} bytes", e.name, dir.name, w, h, jpeg.len());
                self.photos.end_edit();
                self.photos.insert_after(i, e.name.clone(), Source::Library { dir, entry: e.clone() });
                e.name
            }
        };
        kprintln!("editor: save took {} ms", (Self::now() - t0) * 1000 / HZ);
        self.toast = Some((format!("Saved {}", saved), Self::now() + 5 * HZ));
        self.refresh_storage_view();
        Ok(())
    }

    /// Solon storage changed (Files, Disks): refresh what shows it.
    /// A ray traced picture is being refined in the 3D Viewer or Editor: someone is waiting
    /// for it, so the screensaver and sleep hold off.
    fn tracing(&self) -> bool {
        (self.is_open(App::Viewer3d) && self.viewer3d.refining()) || (self.is_open(App::Editor3d) && self.editor3d.refining())
    }

    fn library_changed(&mut self) {
        self.refresh_storage_view();
        let o = self.photos.origin();
        if o == "Solon library" || o.is_empty() || o == "Boot drive" {
            if !self.show_library() {
                self.photos.set(String::from("Solon library"), Vec::new(), None);
            }
        }
    }

    /// Test hook (boot option "selftest=originals"): replace a library photo, then rename,
    /// move, recycle and restore it, checking its original stays linked; then revert.
    /// Boot option "testtouch" (QEMU has no touch screen): pretend touches tap the
    /// Applications button, tap Settings, then swipe up in the middle of the screen (Settings
    /// scrolls down).
    pub fn test_touch(&mut self) {
        let t0 = (Self::now() * 1000 / HZ) as u32 + 2000;
        let b = self.apps_button();
        let a = (b.x + b.w / 2, b.y + b.h / 2);
        let i = self.top_entries().iter().position(|e| *e == MenuEntry::App(App::Settings)).unwrap_or(0);
        let r = self.menu_item(i);
        let s = (r.x + r.w / 2, r.y + 30);
        let z = (0, 0);
        crate::ps2::queue_touch(1, [a, z], t0);
        crate::ps2::queue_touch(0, [z, z], t0 + 80);
        crate::ps2::queue_touch(1, [s, z], t0 + 600);
        crate::ps2::queue_touch(0, [z, z], t0 + 680);
        self.touch_test_at = Some(Self::now() + 4 * HZ);
        kprintln!("testtouch: taps on the Applications button ({},{}) and Settings ({},{})", a.0, a.1, s.0, s.1);
    }

    /// The test's swipe, once Settings has been drawn (so the desktop has said it scrolls).
    fn test_touch_swipe(&mut self) {
        let t0 = (Self::now() * 1000 / HZ) as u32;
        let m = self.main_screen();
        let (cx, cy) = (m.x + m.w / 2, m.y + m.h / 2 + 120);
        let z = (0, 0);
        for k in 0..12 {
            crate::ps2::queue_touch(1, [(cx, cy - k * 25), z], t0 + k as u32 * 20);
        }
        crate::ps2::queue_touch(0, [z, z], t0 + 300);
        kprintln!("testtouch: a swipe up at {},{}", cx, cy);
    }

    /// The USB side (drives, SD cards), for the boot options' self tests.
    pub fn usb_mut(&mut self) -> &mut Usb {
        &mut self.usb
    }

    /// Boot option "selftest=people": two people, each with notes of their own, a photo for a
    /// picture, and a PIN asked for after sleep (needs Solon storage; leaves the two people
    /// there, so "Who's using the computer?" shows them).
    pub fn self_test_people(&mut self) {
        let r = self.people_checks();
        kprintln!("selftest: people {}", if r.is_ok() { "PASSED" } else { "FAILED" });
        if let Err(e) = r {
            kprintln!("selftest: {}", e);
        }
    }

    fn people_checks(&mut self) -> Result<(), String> {
        use crate::people::{base_name, own_file, Person};
        let check = |ok: bool, what: &str| if ok { Ok(()) } else { Err(String::from(what)) };
        check(own_file("Notes.txt", 2) == "Notes-2.txt" && own_file("Notes.txt", 1) == "Notes.txt" && own_file("Albums.txt", 3) == "Albums.txt", "own_file")?;
        check(base_name("Calendar-3.txt") == "Calendar.txt" && base_name("Settings-12.txt") == "Settings.txt" && base_name("Trip-2.txt") == "Trip-2.txt", "base_name")?;
        let hidden = crate::library::is_solon_file;
        check(hidden("Notes-2.txt") && hidden("People.txt") && hidden("People-2.png") && hidden("WiFi.txt") && hidden("Settings-4.txt"), "files hidden")?;
        check(!hidden("Notes-x.txt") && !hidden("Desktop picture-2.jpg") && !hidden("Holiday-2.txt"), "files shown")?;
        if self.storage.library.is_none() {
            return Err(String::from("needs Solon storage"));
        }
        self.people.list = alloc::vec![
            Person { id: 1, name: String::from("Ann"), colour: 0, pin: settings::NO_PIN },
            Person { id: 2, name: String::from("Ben"), colour: 3, pin: settings::NO_PIN },
        ];
        self.person = 1;
        self.save_people();
        // Each person's notes in a file of their own.
        self.save_everyday("Notes.txt", "~~~ note 0 2026-12-06 10:00\nAnn's shopping\n", "notes");
        self.switch_person(2);
        check(self.person == 2 && !self.notes.loaded(), "notes put away on switching")?;
        self.open(App::Notes);
        check(self.notes.loaded() && self.notes.notes.is_empty(), "Ben starts with no notes")?;
        self.save_everyday("Notes.txt", "~~~ note 1 2026-12-06 10:05\nBen's homework\n", "notes");
        let read = |d: &mut Self, f: &str| d.storage.read_root_file(&mut d.usb, f).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        check(read(self, "Notes.txt").contains("Ann's shopping") && !read(self, "Notes.txt").contains("Ben's"), "Notes.txt is Ann's")?;
        check(read(self, "Notes-2.txt").contains("Ben's homework"), "Notes-2.txt is Ben's")?;
        self.close_app(App::Notes);
        self.switch_person(1);
        self.open(App::Notes);
        check(self.notes.notes.len() == 1 && self.notes.notes[0].text.contains("Ann's shopping"), "Ann's notes back")?;
        self.close_app(App::Notes);
        // A photo for Ben's picture: kept as a 256-pixel square, read back at start.
        let photo = crate::image::Image { w: 400, h: 300, px: (0..400 * 300).map(|i| 0xFF00_0000 | ((i % 400) * 255 / 400) << 16 | ((i / 400) * 255 / 300) << 8 | 0x60).collect(), opaque: true };
        let pic = crate::people::picture_from(&photo);
        check(pic.w == 256 && pic.h == 256, "picture size")?;
        // (Its middle: the photo's middle, x 200 of 400, y 150 of 300: red ~127, green ~127.)
        let mid = pic.px[128 * 256 + 128];
        check(((mid >> 16) & 255).abs_diff(127) <= 3 && ((mid >> 8) & 255).abs_diff(127) <= 3, "picture is the middle square")?;
        self.storage.write_root_file(&mut self.usb, &crate::people::picture_file(2), &crate::image::encode_png(&pic)).map_err(|e| format!("saving the picture: {:?}", e))?;
        crate::people::set_picture(2, None);
        self.load_pictures();
        check(crate::people::picture(2).is_some_and(|p| p.w == 256 && p.px == pic.px) && crate::people::picture(1).is_none(), "picture read back")?;
        // A PIN is asked for after sleep (and not without one).
        self.asleep = true;
        self.wake("selftest");
        check(self.who.is_none(), "no PIN, no question after sleep")?;
        self.switch_person(2);
        if let Some(p) = self.people.get_mut(2) {
            p.pin = 1234;
        }
        self.save_people();
        self.asleep = true;
        self.wake("selftest");
        check(self.who.as_ref().is_some_and(|w| w.at_start), "PIN asked for after sleep")?;
        self.picked_person(2);
        check(matches!(self.pin_pad.as_ref().map(|p| p.purpose), Some(PinFor::Person(2))), "PIN pad for Ben")?;
        self.pin_pad = None;
        self.who = None;
        // Ben's PIN off again, and Ann using the computer (as at start).
        if let Some(p) = self.people.get_mut(2) {
            p.pin = settings::NO_PIN;
        }
        self.save_people();
        self.switch_person(1);
        Ok(())
    }

    pub fn self_test_kids(&mut self) {
        let r = self.storage.self_test_kids(&mut self.usb);
        kprintln!("selftest: kids {}", if r.is_ok() { "PASSED" } else { "FAILED" });
        if let Err(e) = r {
            kprintln!("selftest: {}", e);
        }
    }

    /// Boot option "selftest=raid" (`write`: "selftest=raidwrite"): read every file on the
    /// internal disks' other partitions; and set up Solon storage on a RAID volume Solon may
    /// write to, then write a file there and read it back.
    pub fn self_test_raid(&mut self, write: bool) {
        self.usb.self_test_raid();
        if !write {
            return;
        }
        let raid = self.storage.setup_options().into_iter().find(|o| self.storage.disk_is_raid(o.disk));
        let r: Result<(), String> = (|| {
            if self.storage.library.is_none() {
                let o = raid.ok_or("no RAID volume with room for Solon storage")?;
                self.storage.create_library(o.disk).map_err(|e| format!("setting up: {:?}", e))?;
                kprintln!("selftest: Solon storage set up on {}", o.disk_name);
            }
            let root = self.storage.root(&mut self.usb).map_err(|e| format!("{:?}", e))?;
            let data: Vec<u8> = (0..3_000_000u32).map(|k| (k.wrapping_mul(2654435761) >> 13) as u8).collect();
            let e = self.storage.save_file(&mut self.usb, &root, None, "RAID test.bin", &data).map_err(|e| format!("write: {:?}", e))?;
            let back = self.storage.read_file(&mut self.usb, &e).map_err(|e| format!("read: {:?}", e))?;
            if back != data {
                return Err(String::from("what was read back differs"));
            }
            kprintln!("selftest: wrote RAID test.bin ({} bytes, CRC-32 {:08x})", data.len(), crate::math::check::crc32(&data));
            Ok(())
        })();
        kprintln!("selftest: raidwrite {}", if r.is_ok() { "PASSED" } else { "FAILED" });
        if let Err(e) = r {
            kprintln!("selftest: {}", e);
        }
    }

    pub fn self_test_originals(&mut self) {
        let r = self.storage.self_test_originals(&mut self.usb);
        kprintln!("selftest: originals {}", if r.is_ok() { "PASSED" } else { "FAILED" });
        if let Err(e) = r {
            kprintln!("selftest: {}", e);
        }
        self.library_changed();
    }

    fn files_action(&mut self, a: FilesAction, now: u64) -> bool {
        match a {
            FilesAction::None => false,
            FilesAction::Redraw => true,
            FilesAction::ShowPhotos { origin, items, open_at } => {
                self.photos.set(origin, items, open_at);
                self.open(App::Photos);
                true
            }
            FilesAction::OpenDocument(src) => self.open_document(src, now),
            FilesAction::Copy(spec) => {
                kprintln!("files: copy \"{}\" from {:?} to {:?} \"{}\"", spec.item.name, spec.from, spec.to, spec.dest.name);
                let job = CopyJob::new(spec);
                self.toast = Some((format!("Copying \"{}\"...", job.top_name), now + 600 * HZ));
                self.copy = Some(job);
                true
            }
            FilesAction::Job(job, msg) => {
                self.toast = Some((msg, now + 600 * HZ));
                self.copy = Some(job);
                true
            }
            FilesAction::Changed(msg) => {
                self.toast = Some((msg, now + 5 * HZ));
                self.library_changed();
                true
            }
            FilesAction::Recycled { msg, bin_name } => {
                // The notice stays a while, with a big Undo.
                self.toast = Some((msg.clone(), now + 10 * HZ));
                self.undo = Some((Undo::Bin(bin_name), msg, now + 10 * HZ));
                self.library_changed();
                true
            }
        }
    }

    /// The wallpaper for every screen in one canvas-sized picture (black where no screen is);
    /// the clock's colours are the main screen's.
    fn make_layout_wallpaper(&mut self, bg: usize, w: i32, h: i32) -> Wall {
        let mut px = alloc::vec![0u32; (w.max(0) * h.max(0)) as usize];
        let (mut ink, mut hint) = ((INK, false), (INK, false));
        let screens = self.screens.clone();
        let mut old = core::mem::take(&mut self.screen_walls);
        for (k, s) in screens.iter().enumerate() {
            let clock = k == self.main;
            // (A wall made for the other role does if nothing was shaded behind a clock.)
            let wall = match old.iter().position(|o| (o.bg, o.w, o.h) == (bg, s.w, s.h) && (o.clock == clock || !o.ink.1)) {
                Some(i) => old.swap_remove(i),
                None => self.make_wallpaper(bg, s.w, s.h, clock),
            };
            if clock {
                (ink, hint) = (wall.ink, wall.hint);
            }
            let n = (s.w.min(w - s.x).max(0)) as usize;
            for y in 0..s.h.min(h - s.y).max(0) {
                let (src, dst) = ((y * s.w) as usize, ((s.y + y) * w + s.x) as usize);
                px[dst..dst + n].copy_from_slice(&wall.px[src..src + n]);
                // (The background is a picture: it keeps its colours in Dark and Stronger.)
                px[dst..dst + n].iter_mut().for_each(|p| *p = (*p & 0xFF_FFFF) | crate::gfx::KEEP);
            }
            self.screen_walls.push(wall);
        }
        // Keep a couple more (a screen just switched to mirroring or off) in case it comes back.
        self.screen_walls.extend(old.into_iter().filter(|o| o.bg == bg).take(2));
        Wall { bg, w, h, clock: true, px, ink, hint }
    }

    /// The wallpaper for background `bg` at w x h, and the text colours that suit it.
    fn make_wallpaper(&mut self, bg: usize, w: i32, h: i32, clock: bool) -> Wall {
        use crate::wallpaper::{CUSTOM, FIRST_PHOTO, PHOTOS};
        let (wu, hu) = (w as usize, h as usize);
        if bg < FIRST_PHOTO {
            let ink = crate::wallpaper::ink(bg);
            return Wall { bg, w, h, clock, px: crate::wallpaper::make(bg, wu, hu), ink: (ink, false), hint: (ink, false) };
        }
        let img = if bg == CUSTOM { self.custom_image() } else { None };
        let img = img.or_else(|| crate::image::decode(PHOTOS[if bg < CUSTOM { bg - FIRST_PHOTO } else { 0 }].1).ok());
        let px = match &img {
            Some(img) => crate::wallpaper::photo(img, wu, hu),
            None => crate::wallpaper::make(0, wu, hu),
        };
        let big = (h / 9).clamp(56, 120);
        let top = h / 5 + big;
        let mut px = px;
        let ink = crate::wallpaper::ink_for(&px, wu, hu, (w / 4, top - big, w / 2, big + big / 2 + 40));
        if ink.1 && clock {
            // White clock: darken softly behind it so it reads on any photo.
            crate::wallpaper::soft_shade(&mut px, wu, hu, w / 2, top - big / 4, w / 3, big * 3 / 2, 90);
        }
        let hint = crate::wallpaper::ink_for(&px, wu, hu, (w / 4, h - BAR_H - 52, w / 2, 28));
        kprintln!("solon: wallpaper {} at {}x{}", crate::wallpaper::name(bg), w, h);
        Wall { bg, w, h, clock, px, ink, hint }
    }

    /// The user's own desktop picture, decoded (read from Solon storage the first time).
    fn custom_image(&mut self) -> Option<crate::image::Image> {
        if self.custom_wallpaper.is_none() && !self.custom_checked && self.storage.library.is_some() {
            self.custom_checked = true;
            let names: Vec<String> = CUSTOM_NAMES.iter().map(|n| self.own(n)).collect();
            self.custom_wallpaper = names.iter().find_map(|n| self.storage.read_root_file(&mut self.usb, n));
        }
        let img = crate::image::decode(self.custom_wallpaper.as_ref()?).ok()?;
        self.settings_app.set_custom_thumb(Some(crate::image::Image { w: 192, h: 120, px: crate::frame::cover(&img, 192, 120), opaque: true }));
        Some(img)
    }

    /// Photos: "Desktop picture" on photo `i`.
    fn use_as_wallpaper(&mut self, i: usize) {
        let bytes = match self.photos.source(i).cloned() {
            Some(Source::Memory(b)) => Ok(b.to_vec()),
            Some(Source::Usb { drive, vol, entry }) => self.usb.read_file(drive, vol, &entry),
            Some(Source::Library { entry, .. }) => self.storage.read_file(&mut self.usb, &entry),
            Some(Source::Boot { entry }) => crate::display::boot_read_part(&mut self.storage, &mut self.usb, &entry, 0, entry.size as usize).ok_or(crate::fs::FsError::Corrupt),
            None => return,
        };
        let Ok(bytes) = bytes else {
            self.toast = Some((String::from("Couldn't read that photo"), Self::now() + 5 * HZ));
            return;
        };
        if crate::image::decode(&bytes).is_err() {
            self.toast = Some((String::from("That photo can't be used as a desktop picture"), Self::now() + 5 * HZ));
            return;
        }
        // Kept in Solon storage so it's there after a restart (only one at a time).
        if self.storage.library.is_some() {
            // (Each person's own: "Desktop picture-2.jpg" for the second person.)
            let name = self.own(if crate::image::sniff(&bytes) == Some(crate::image::Format::Png) { CUSTOM_NAMES[1] } else { CUSTOM_NAMES[0] });
            for other in CUSTOM_NAMES.iter().map(|n| self.own(n)).filter(|n| *n != name).collect::<Vec<_>>() {
                let _ = self.storage.remove_root_file(&mut self.usb, &other);
            }
            if let Err(e) = self.storage.write_root_file(&mut self.usb, &name, &bytes) {
                kprintln!("solon: couldn't save the desktop picture: {:?}", e);
            }
        }
        self.custom_wallpaper = Some(bytes);
        self.custom_checked = true;
        self.wallpaper = None;
        self.screen_walls.clear();
        let mut s = self.settings;
        s.background = crate::wallpaper::CUSTOM;
        self.apply_settings(s);
        self.toast = Some((String::from("Desktop picture changed - you'll see it when you close Photos"), Self::now() + 6 * HZ));
    }

    fn backup_action(&mut self, a: crate::backup::BackupAction, now: u64) -> bool {
        use crate::backup::BackupAction;
        match a {
            BackupAction::None => false,
            BackupAction::Redraw => true,
            BackupAction::Finished { storage_changed, calendar_changed, message } => {
                self.toast = Some((message, now + 8 * HZ));
                if storage_changed {
                    self.library_changed();
                    self.files.refresh(&mut self.storage, &mut self.usb);
                    // A restore merges the backed-up spelling words in.
                    if let Some(t) = self.storage.read_root_file(&mut self.usb, "Dictionary.txt") {
                        crate::spell::load_user(core::str::from_utf8(&t).unwrap_or(""));
                    }
                }
                if calendar_changed {
                    let t = self.read_own("Calendar.txt");
                    self.calendar.load(t.as_deref().and_then(|b| core::str::from_utf8(b).ok()));
                }
                true
            }
        }
    }

    /// The backup reminder on the desktop, under the clock: (text, where).
    fn backup_nudge(&self) -> Option<(String, Rect)> {
        if self.storage.library.is_none() || !self.backup.last_loaded || self.backup.busy() {
            return None;
        }
        // Don't nag about an empty Solon.
        if !self.backup.has_data {
            return None;
        }
        let msg = crate::backup::reminder(self.backup.last.as_ref(), self.date)?;
        let main = self.main_screen();
        let (w, h) = (main.w, main.h);
        let big = (h / 9).clamp(56, 120);
        let top = h / 5 + big;
        let dpx = (big / 4).max(18);
        let (y, m, d) = self.date;
        let n = self.today_lines(y, m, d).len().min(4) as i32;
        let lw = text_width(&msg, Size::Small, true) + 54;
        Some((msg, Rect::new(main.x + w / 2 - lw / 2, main.y + top + dpx * 2 + 24 + n * 40 + 8, lw, 34)))
    }

    fn step_copy(&mut self, now: u64) -> bool {
        let Some(job) = &mut self.copy else { return false };
        job.step(&mut self.storage, &mut self.usb);
        if !job.finished() {
            return false;
        }
        let msg = job.summary();
        let to = job.to;
        kprintln!("files: {}", msg);
        self.copy = None;
        self.toast = Some((msg, now + 6 * HZ));
        self.files.refresh(&mut self.storage, &mut self.usb);
        if to == crate::files::Place::Library {
            self.library_changed();
        }
        true
    }

    fn docs_action(&mut self, a: DocsAction, now: u64) -> bool {
        match a {
            DocsAction::None => false,
            DocsAction::Redraw => true,
            DocsAction::Toast(msg) => {
                self.toast = Some((msg, now + 5 * HZ));
                if !self.docs.editing() {
                    self.docs.refresh(&mut self.storage, &mut self.usb);
                }
                self.refresh_storage_view();
                true
            }
            DocsAction::WantPrinters => {
                let printers = self.printers();
                kprintln!("print: sheet dialog opened, {} printer(s)", printers.len());
                self.docs.start_print(printers);
                true
            }
            DocsAction::Print { pages, layout, printer } => {
                self.toast = Some((format!("Preparing {} page(s) for {}...", pages.len(), printer.name), now + 60 * HZ));
                self.pending_sheet_print = Some((pages, layout, printer));
                true
            }
        }
    }

    /// The Calendar's events changed: keep them in Solon storage.
    fn cal_action(&mut self, a: crate::calendar::CalAction) -> bool {
        use crate::calendar::CalAction;
        match a {
            CalAction::None => false,
            CalAction::Redraw => true,
            CalAction::Save(text) => {
                if self.storage.library.is_some() {
                    if let Err(e) = self.write_own("Calendar.txt", text.as_bytes()) {
                        kprintln!("calendar: couldn't save: {:?}", e);
                        self.toast = Some((String::from("Couldn't save the calendar"), Self::now() + 5 * HZ));
                    }
                } else {
                    self.toast = Some((String::from("Events are kept until the computer is turned off (no Solon storage)"), Self::now() + 6 * HZ));
                }
                true
            }
        }
    }

    /// What the desktop shows under the clock for today: holidays, events and birthdays.
    fn today_lines(&self, y: u16, m: u8, d: u8) -> Vec<String> {
        let mut v = crate::calendar::today_lines(&self.calendar.events, y, m, d, &self.settings);
        for name in crate::calendar::birthdays_on(&self.calendar.birthdays, y, m, d) {
            v.push(format!("{}'s birthday", name));
        }
        v
    }

    /// Save one of the everyday apps' files (Clock.txt, Notes.txt, Contacts.vcf) in Solon storage.
    // ---- carry on: what was open lately -----------------------------------------------------

    /// Note something as the latest thing opened in its app (and save the list). True if
    /// that changed the list.
    fn note_recent(&mut self, app: App, name: String, size: u64, title: String) -> bool {
        let r = Recent { app, name, size, title };
        if self.recent.first() == Some(&r) || self.recent.iter().find(|o| o.app == app) == Some(&r) {
            return false;
        }
        // The newest of each app first; a few older ones are kept behind them.
        self.recent.retain(|o| !(o.app == r.app && o.name == r.name));
        self.recent.insert(0, r);
        self.recent.truncate(12);
        if self.storage.library.is_some() {
            let text: String = self.recent.iter().map(|r| format!("{}\t{}\t{}\t{}\n", r.app.name(), r.size, r.name, r.title.replace(['\t', '\n'], " "))).collect();
            if let Err(e) = self.write_own("Recent.txt", text.as_bytes()) {
                kprintln!("solon: couldn't save Recent.txt: {:?}", e);
            }
        }
        true
    }

    /// The desktop's "carry on" cards: the latest thing of each app (a video, a book, a
    /// document, a song), newest first, as many as fit, with where each card is.
    fn carry_on(&self) -> Vec<(Recent, Rect)> {
        let mut list: Vec<Recent> = Vec::new();
        for r in &self.recent {
            if self.settings.kids_allow(r.app) && !list.iter().any(|o| o.app == r.app) {
                list.push(r.clone());
            }
        }
        let main = self.main_screen();
        let (cw, ch, gap) = (268, 62, 14);
        let fit = ((main.w - 40 + gap) / (cw + gap)).clamp(0, 4) as usize;
        list.truncate(fit);
        let n = list.len() as i32;
        let x0 = main.x + (main.w - (n * cw + (n - 1).max(0) * gap)) / 2;
        let y = main.y + main.h - BAR_H - 48 - 28 - ch;
        list.into_iter().enumerate().map(|(k, r)| (r, Rect::new(x0 + k as i32 * (cw + gap), y, cw, ch))).collect()
    }

    /// Open something from a "carry on" card again.
    fn open_recent(&mut self, r: Recent) -> bool {
        let now = Self::now();
        kprintln!("solon: carry on with \"{}\" ({})", r.title, r.app.name());
        let gone = |me: &mut Desktop| {
            me.toast = Some((format!("\"{}\" isn't there any more", r.title), now + 5 * HZ));
            me.recent.retain(|o| !(o.app == r.app && o.name == r.name));
        };
        match r.app {
            App::Videos => {
                self.open(App::Videos);
                if !self.videos.play_file(&r.name, r.size, &mut self.storage, &mut self.usb) {
                    gone(self);
                }
            }
            App::Music => {
                self.open(App::Music);
                if !self.music.play_file(&r.name, r.size, &mut self.storage, &mut self.usb) {
                    gone(self);
                }
            }
            App::Books => {
                self.open(App::Books);
                let a = self.books.open_file(&r.name, &mut self.storage, &mut self.usb);
                self.books_action(a);
                if self.books.now_reading().is_none() {
                    gone(self);
                }
            }
            _ => {
                // A document: where it is now (it may have been moved; its size changes
                // with every save).
                let found = self.storage.all_files(&mut self.usb, &|n| n == r.name);
                match found.into_iter().next() {
                    Some((dir, entry)) => return self.open_document(DocSrc::Library { dir, entry }, now),
                    None => gone(self),
                }
            }
        }
        true
    }

    fn save_everyday(&mut self, file: &str, text: &str, what: &str) {
        if self.storage.library.is_some() {
            if let Err(e) = self.write_own(file, text.as_bytes()) {
                kprintln!("{}: couldn't save: {:?}", what, e);
                self.toast = Some((format!("Couldn't save your {}", what), Self::now() + 5 * HZ));
            } else {
                kprintln!("{}: saved ({} bytes)", what, text.len());
            }
        } else {
            self.toast = Some((format!("Your {} are kept until the computer is turned off (no Solon storage)", what), Self::now() + 6 * HZ));
        }
    }

    fn clock_action(&mut self, a: crate::clock::ClockAction) -> bool {
        match a {
            crate::clock::ClockAction::None => false,
            crate::clock::ClockAction::Redraw => true,
            crate::clock::ClockAction::Save(t) => {
                self.save_everyday("Clock.txt", &t, "alarms");
                true
            }
        }
    }

    /// A file into a folder of Photos (made if it isn't there): its name, or why not.
    fn save_in_photos(&mut self, folder: &str, name: &str, data: &[u8]) -> Result<String, String> {
        if self.storage.library.is_none() {
            return Err(String::from("there's no Solon storage (set it up in Disks)"));
        }
        let usb = &mut self.usb;
        let r = (|| {
            let photos = self.storage.photos_dir(usb)?;
            let dir = match self.storage.list(usb, &photos)?.into_iter().find(|e| e.is_dir && e.name == folder) {
                Some(e) => e,
                None => self.storage.mkdir_in(usb, &photos, folder)?,
            };
            let names = self.storage.names_in(usb, &dir)?;
            let stem = crate::library::stem(name);
            let ext = &name[stem.len()..];
            let name = crate::library::unique_name(&names, name, data.len() as u64).unwrap_or_else(|| format!("{} (2){}", stem, ext));
            self.storage.create_in(usb, &dir, &name, data)
        })();
        match r {
            Ok(e) => {
                self.library_changed();
                Ok(e.name)
            }
            Err(e) => Err(String::from(e.message())),
        }
    }

    /// What the Camera asks: keep a photo in Photos > Camera.
    fn camera_action(&mut self, a: crate::camera::CameraAction) -> bool {
        use crate::camera::CameraAction;
        match a {
            CameraAction::None => false,
            CameraAction::Redraw => true,
            CameraAction::Save(name, jpeg) => {
                let r = self.save_in_photos("Camera", &name, &jpeg);
                if let Ok(n) = &r {
                    kprintln!("camera: photo saved as Photos/Camera/{} ({} KB)", n, jpeg.len() / 1024);
                }
                self.camera.saved(r, Self::now());
                true
            }
        }
    }

    /// What the Voice Recorder asks: keep a recording in Music > Recordings.
    fn recorder_action(&mut self, a: crate::recorder::RecorderAction) -> bool {
        use crate::recorder::RecorderAction;
        match a {
            RecorderAction::None => false,
            RecorderAction::Redraw => true,
            RecorderAction::Save(name, data) => {
                let now = Self::now();
                if self.storage.library.is_none() {
                    self.recorder.saved(Err(String::from("there's no Solon storage (set it up in Disks)")), now);
                    return true;
                }
                let usb = &mut self.usb;
                let r = (|| {
                    let root = self.storage.root(usb)?;
                    let music = match self.storage.list(usb, &root)?.into_iter().find(|e| e.is_dir && e.name.eq_ignore_ascii_case("Music")) {
                        Some(e) => e,
                        None => self.storage.mkdir_in(usb, &root, "Music")?,
                    };
                    let dir = match self.storage.list(usb, &music)?.into_iter().find(|e| e.is_dir && e.name == "Recordings") {
                        Some(e) => e,
                        None => self.storage.mkdir_in(usb, &music, "Recordings")?,
                    };
                    let names = self.storage.names_in(usb, &dir)?;
                    let name = crate::library::unique_name(&names, &name, data.len() as u64).unwrap_or_else(|| name.replace(".flac", " (2).flac"));
                    self.storage.save_file(usb, &dir, None, &name, &data)?;
                    Ok::<String, crate::fs::FsError>(name)
                })();
                if let Ok(n) = &r {
                    kprintln!("recorder: kept Music/Recordings/{} ({} KB)", n, data.len() / 1024);
                }
                self.recorder.saved(r.map_err(|e| String::from(e.message())), now);
                self.refresh_storage_view();
                true
            }
        }
    }

    fn contacts_action(&mut self, a: crate::contacts::ContactsAction) -> bool {
        match a {
            crate::contacts::ContactsAction::None => false,
            crate::contacts::ContactsAction::Redraw => true,
            crate::contacts::ContactsAction::Save(t) => {
                self.save_everyday("Contacts.vcf", &t, "contacts");
                self.calendar.birthdays = self.contacts.birthdays();
                true
            }
        }
    }

    /// Ring: the reminder notice (OK, "In 10 minutes") with a chime, again every few seconds
    /// for up to five minutes or until it's dismissed.
    fn ring(&mut self, title: String) {
        kprintln!("clock: ringing \"{}\"", title);
        let (h, m) = self.clock;
        let key = format!("ring {} {}", Self::now(), title);
        self.reminders.push(crate::calendar::Due { key, title, date: self.date, time: Some((h, m)) });
        crate::hda::test(self.settings.sound_out);
        self.last_ring = Self::now();
        self.ring_until = Self::now() + 300 * HZ;
    }

    /// The Clock's timer and display, notes waiting to be saved, and the ringing.
    fn tick_everyday(&mut self, now: u64) -> bool {
        let showing = self.windows.iter().any(|w| w.app == App::Clock && !w.minimized);
        let (mut redraw, done) = self.clock_app.tick(now, showing);
        redraw |= self.recorder.tick(now) && self.is_open(App::Recorder);
        if self.is_open(App::Camera) {
            if let Some(a) = self.camera.tick(now) {
                redraw |= self.camera_action(a);
            }
        }
        // The recording studio: its sound and preview while open, a recording (and saving
        // it) with its window closed too.
        if self.is_open(App::Studio) || self.studio.busy() {
            let was = self.studio.recording();
            let shown = self.windows.iter().any(|w| w.app == App::Studio && !w.minimized);
            redraw |= self.studio.tick(now, &mut self.storage, &mut self.usb) && shown;
            // (The dock's red dot comes and goes with recording.)
            redraw |= was != self.studio.recording();
        }
        if let Some(t) = done {
            self.ring(t);
            redraw = true;
        }
        if let Some(t) = self.notes.tick(Some(now)) {
            self.save_everyday("Notes.txt", &t, "notes");
        }
        if self.reminders.is_empty() {
            self.ring_until = 0;
        } else if now < self.ring_until && now > self.last_ring + 5 * HZ {
            crate::hda::test(self.settings.sound_out);
            self.last_ring = now;
        }
        redraw
    }

    /// Every printer for the Printers app, usable or not.
    fn printer_views(&self) -> Vec<crate::printers::PrinterView> {
        let mut v: Vec<crate::printers::PrinterView> = self
            .usb
            .printers
            .iter()
            .map(|p| crate::printers::PrinterView {
                id: PrinterId::Usb(p.id),
                name: p.name.clone(),
                make: p.make.clone(),
                lang: p.lang,
                problem: p.problem,
                color: p.color(),
                papers: p.papers(),
                status: p.info.as_ref().filter(|_| p.ipp).map(|i| crate::printers::status_text(i.state, &i.state_reasons)),
                scanner: p.scanner.clone(),
                markers: p.info.as_ref().filter(|_| p.ipp).map(|i| i.markers()).unwrap_or_default(),
                address: None,
            })
            .collect();
        // The ones found on the local network.
        v.extend(self.net.printers.iter().map(|p| crate::printers::PrinterView {
            id: PrinterId::Net(p.id),
            name: p.name.clone(),
            make: p.make.clone(),
            lang: p.lang,
            problem: p.problem,
            color: p.color(),
            papers: p.papers(),
            status: p.info.as_ref().filter(|_| p.by_ipp()).map(|i| crate::printers::status_text(i.state, &i.state_reasons)),
            scanner: p.scanner.clone(),
            markers: p.info.as_ref().filter(|_| p.by_ipp()).map(|i| i.markers()).unwrap_or_default(),
            address: Some(crate::lan::ip_text(p.ip)),
        }));
        if let Some(t) = &self.test_printer {
            // The pretend printer pretends to have ink too (driverless kinds), to show it.
            let markers = if matches!(t.lang, print::Lang::Pwg | print::Lang::Urf) {
                Vec::from([(String::from("Black"), Some(70), 0x000000), (String::from("Cyan"), Some(45), 0x00B4E6), (String::from("Magenta"), Some(30), 0xE0008C), (String::from("Yellow"), Some(8), 0xF5DC00)])
            } else {
                Vec::new()
            };
            // With "testscanner" too, it's one printer-scanner (the Print and Scan tabs).
            let scanner = self.test_scanner.as_ref().and_then(|_| crate::scan::parse_caps(crate::scan::TEST_CAPS));
            v.push(crate::printers::PrinterView { id: t.id, name: t.name.clone(), make: String::new(), lang: Some(t.lang), problem: None, color: t.color, papers: t.papers.clone(), status: None, scanner, markers, address: None });
        }
        if self.test_scanner.is_some() && self.test_printer.is_none() {
            let caps = crate::scan::parse_caps(crate::scan::TEST_CAPS);
            v.push(crate::printers::PrinterView { id: PrinterId::TestScanner, name: String::from("Test scanner"), make: String::new(), lang: None, problem: None, color: true, papers: Vec::new(), status: None, scanner: caps, markers: Vec::new(), address: None });
        }
        v
    }

    /// The scan under way (or the last one), for the Printers app.
    fn scan_view(&self) -> Option<crate::printers::ScanView<'_>> {
        scan_view_of(&self.scan)
    }
}

fn scan_view_of(scan: &Option<ScanSession>) -> Option<crate::printers::ScanView<'_>> {
    {
        scan.as_ref().map(|s| crate::printers::ScanView {
            id: s.id,
            busy: s.job.is_some(),
            pages: if s.job.is_none() { s.pages.len() } else { 0 },
            scanned: s.job.as_ref().map_or(0, |j| j.pages()),
            preview: s.preview.as_ref(),
            saved: s.saved.as_deref(),
        })
    }
}

impl Desktop {

    /// Boot option "testscanner": a pretend scanner in Printers.
    pub fn set_test_scanner(&mut self) {
        self.test_scanner = Some(crate::scan::TestScanner::new(test_scan_picture));
    }

    /// Run `f` on a scanner's connection.
    fn with_scanner<R>(&mut self, id: PrinterId, f: impl FnOnce(&mut dyn crate::scan::Http) -> R) -> Option<R> {
        match id {
            PrinterId::TestScanner | PrinterId::Test => self.test_scanner.as_mut().map(|t| f(t)),
            PrinterId::Usb(n) => self.usb.with_scanner(n, f),
            PrinterId::Net(n) => self.net.with_scanner(n, f),
        }
    }

    fn scanner_caps(&self, id: PrinterId) -> Option<crate::scan::Caps> {
        match id {
            PrinterId::TestScanner => crate::scan::parse_caps(crate::scan::TEST_CAPS),
            PrinterId::Usb(n) => self.usb.printers.iter().find(|p| p.id == n).and_then(|p| p.scanner.clone()),
            PrinterId::Net(n) => self.net.printers.iter().find(|p| p.id == n).and_then(|p| p.scanner.clone()),
            PrinterId::Test => self.test_scanner.as_ref().and_then(|_| crate::scan::parse_caps(crate::scan::TEST_CAPS)),
        }
    }

    /// The Scan tab's buttons.
    fn scan_action(&mut self, a: crate::printers::PrintersAction, now: u64) -> bool {
        use crate::printers::PrintersAction as A;
        match a {
            A::Scan(id, settings, to_pdf) => {
                let Some(name) = self.printer_views().into_iter().find(|p| p.id == id).map(|p| p.name) else { return false };
                let (w, h) = self.scanner_caps(id).map_or((2550, 3300), |c| crate::scan::region(&c, &settings));
                let page = (w as f32 * 72.0 / 300.0, h as f32 * 72.0 / 300.0);
                self.scan = Some(ScanSession { id, name, job: None, settings, to_pdf, page, pages: Vec::new(), preview: None, saved: None });
                self.start_scan(now)
            }
            A::ScanMore => self.start_scan(now),
            A::SaveDocument => {
                self.save_scanned_document(now);
                true
            }
            A::Discard => {
                if let Some(s) = self.scan.as_mut() {
                    kprintln!("scan: {} page(s) discarded", s.pages.len());
                    s.pages.clear();
                    s.preview = None;
                    s.saved = None;
                }
                true
            }
            A::Cancel => {
                let Some(mut s) = self.scan.take() else { return false };
                if let Some(job) = s.job.take() {
                    self.with_scanner(s.id, |h| job.cancel(h));
                    kprintln!("scan: cancelled");
                    self.toast = Some((String::from("Scan cancelled"), now + 4 * HZ));
                }
                // Pages already scanned for a document from the feeder can still be saved.
                self.scan = Some(s);
                true
            }
            _ => false,
        }
    }

    /// Start (or continue, for the next page on the glass) the scan in `self.scan`.
    fn start_scan(&mut self, now: u64) -> bool {
        let Some(mut s) = self.scan.take() else { return false };
        let Some(caps) = self.scanner_caps(s.id) else {
            self.toast = Some((String::from("The scanner was disconnected."), now + 6 * HZ));
            return true;
        };
        let ms = now * 1000 / HZ;
        let settings = s.settings;
        match self.with_scanner(s.id, |h| crate::scan::Job::start(h, &caps, &settings, ms)) {
            Some(Ok(job)) => {
                kprintln!("scan: started on {}: {:?}, {}", s.name, settings, if s.to_pdf { "into a PDF in Documents" } else { "into Photos" });
                s.job = Some(job);
                s.saved = None;
            }
            Some(Err(e)) => {
                kprintln!("scan: couldn't start: {}", e);
                self.toast = Some((String::from(e), now + 6 * HZ));
            }
            None => self.toast = Some((String::from("The scanner was disconnected."), now + 6 * HZ)),
        }
        self.scan = Some(s);
        true
    }

    /// Move a scan along; keep each page as it comes.
    fn tick_scan(&mut self, now: u64) -> bool {
        let Some(mut s) = self.scan.take() else { return false };
        let Some(mut job) = s.job.take() else {
            self.scan = Some(s);
            return false;
        };
        let ms = now * 1000 / HZ;
        let step = self.with_scanner(s.id, |h| job.step(h, ms)).unwrap_or(crate::scan::Step::Failed("The scanner was disconnected."));
        let redraw = match step {
            crate::scan::Step::Working => {
                s.job = Some(job);
                false
            }
            crate::scan::Step::Page(data) => {
                kprintln!("scan: page {} from {}, {} bytes", job.pages(), s.name, data.len());
                if !s.settings.pdf {
                    s.preview = crate::image::decode(&data).ok().map(|img| img.shrink_to_fit(360, 480));
                }
                if s.to_pdf && !s.settings.pdf {
                    s.pages.push(data);
                } else {
                    // A picture for Photos, or a PDF the scanner made itself: kept straight away.
                    let ext = if s.settings.pdf { "pdf" } else { "jpg" };
                    s.saved = self.save_scan(&data, ext, s.settings.pdf, now);
                }
                s.job = Some(job);
                true
            }
            crate::scan::Step::Done => {
                let pages = job.pages();
                kprintln!("scan: finished, {} page(s)", pages);
                if s.to_pdf && !s.settings.pdf && s.settings.source != crate::scan::Source::Glass {
                    // The whole stack from the feeder: one document.
                    self.scan = Some(s);
                    self.save_scanned_document(now);
                    return true;
                }
                if s.to_pdf && !s.settings.pdf {
                    let n = s.pages.len();
                    self.toast = Some((format!("Page {} scanned. Scan the next page, or save the document.", n), now + 6 * HZ));
                } else if pages > 1 {
                    self.toast = Some((format!("{} pages scanned", pages), now + 6 * HZ));
                }
                true
            }
            crate::scan::Step::Failed(e) => {
                kprintln!("scan: failed: {}", e);
                self.toast = Some((String::from(e), now + 8 * HZ));
                true
            }
        };
        self.scan = Some(s);
        redraw
    }

    /// Keep one scanned file: a picture in Photos ("<date> Scans"), or a PDF in Documents.
    /// Returns where it went, for the Printers app.
    fn save_scan(&mut self, data: &[u8], ext: &str, document: bool, now: u64) -> Option<String> {
        let (y, mo, d) = crate::rtc::date();
        let (hh, mm, ss) = crate::rtc::time();
        let name = if document { format!("Scan {:04}-{:02}-{:02} {:02}.{:02}.{}", y, mo, d, hh, mm, ext) } else { format!("Scan {:02}.{:02}.{:02}.{}", hh, mm, ss, ext) };
        let dir = if document { self.storage.documents_dir(&mut self.usb) } else { self.storage.import_folder(&mut self.usb, "Scans") };
        let saved = dir.and_then(|dir| {
            let folder = dir.name.clone();
            self.storage.save_file(&mut self.usb, &dir, None, &name, data).map(|f| (folder, f.name))
        });
        match saved {
            Ok((folder, file)) => {
                kprintln!("scan: {} bytes saved as \"{}/{}\"", data.len(), folder, file);
                let place = if document { format!("Saved in Documents as \u{201c}{}\u{201d}", file) } else { format!("Saved in Photos, in \u{201c}{}\u{201d}", folder) };
                self.toast = Some((place.clone(), now + 8 * HZ));
                if document {
                    self.refresh_storage_view();
                } else {
                    self.show_library();
                }
                Some(place)
            }
            Err(e) => {
                kprintln!("scan: couldn't save: {:?}", e);
                let why = if self.storage.library.is_none() { "Set up Solon storage (in Disks) to keep scans." } else { "Couldn't save the scan." };
                self.toast = Some((String::from(why), now + 8 * HZ));
                None
            }
        }
    }

    /// The pages scanned for a document, as one PDF in Documents (each page its scanned size).
    fn save_scanned_document(&mut self, now: u64) {
        let Some(mut s) = self.scan.take() else { return };
        if s.pages.is_empty() {
            self.scan = Some(s);
            return;
        }
        let (w, h) = s.page;
        let mut pdf = crate::pdf::write::DocPdf::new((w + 0.5) as i32, (h + 0.5) as i32);
        for page in &s.pages {
            pdf.begin_page();
            pdf.picture(page, 0.0, 0.0, w, h);
            pdf.end_page();
        }
        let data = pdf.finish();
        kprintln!("scan: document of {} page(s), {} bytes", s.pages.len(), data.len());
        s.saved = self.save_scan(&data, "pdf", true, now);
        if s.saved.is_some() {
            s.pages.clear();
        }
        self.scan = Some(s);
    }

    fn print_test_page(&mut self, id: PrinterId, now: u64) -> bool {
        let Some(info) = self.printers().into_iter().find(|p| p.id == id) else { return false };
        let paper = if info.papers.contains(&print::Paper::Letter) { print::Paper::Letter } else { info.papers.first().copied().unwrap_or(print::Paper::A4) };
        let (w, h) = print::page_pixels(paper, 100);
        let date = settings::long_date_text(self.date.0, self.date.1, self.date.2);
        let page = crate::printers::test_page(w, h, &info.name, info.lang, &date);
        let layout = Layout { paper, per_page: 1, fill: false, color: info.color, copies: 1 };
        self.toast = Some((format!("Printing a test page on {}...", info.name), now + 60 * HZ));
        self.pending_sheet_print = Some((alloc::vec![page], layout, info));
        true
    }

    fn doc_index(&self, app: App) -> Option<usize> {        self.doc_apps.iter().position(|(a, _)| *a == app)
    }

    /// What Writer, PDF or the Text Editor asked for.
    fn doc_app_action(&mut self, k: usize, a: DocsAction, now: u64) -> bool {
        match a {
            DocsAction::None => false,
            DocsAction::Redraw => true,
            DocsAction::Toast(msg) => {
                self.toast = Some((msg, now + 5 * HZ));
                if !self.doc_apps[k].1.editing() {
                    self.doc_apps[k].1.refresh(&mut self.storage, &mut self.usb);
                }
                self.refresh_storage_view();
                true
            }
            DocsAction::WantPrinters => {
                let printers = self.printers();
                kprintln!("print: {} dialog opened, {} printer(s)", self.doc_apps[k].0.name(), printers.len());
                self.doc_apps[k].1.start_print(printers);
                true
            }
            DocsAction::Print { pages, layout, printer } => {
                self.toast = Some((format!("Preparing {} page(s) for {}...", pages.len(), printer.name), now + 60 * HZ));
                self.pending_sheet_print = Some((pages, layout, printer));
                true
            }
        }
    }

    /// Open a document from the Files app, in whichever app handles it.
    fn open_document(&mut self, src: DocSrc, now: u64) -> bool {
        let name = match &src {
            DocSrc::Library { entry, .. } | DocSrc::Usb { entry, .. } => entry.name.clone(),
        };
        // (A document in Solon storage is something to carry on with later.)
        if let DocSrc::Library { entry, .. } = &src {
            let app = self.doc_apps.iter().find(|(_, d)| d.opens(&name)).map_or(App::Documents, |(a, _)| *a);
            if app != App::Paint {
                let title = String::from(name.rfind('.').map_or(name.as_str(), |k| &name[..k]));
                self.note_recent(app, name.clone(), entry.size, title);
            }
        }
        if let Some(k) = self.doc_apps.iter().position(|(_, d)| d.opens(&name)) {
            let app = self.doc_apps[k].0;
            self.open(app);
            let a = self.doc_apps[k].1.open_src(src, &mut self.storage, &mut self.usb);
            return self.doc_app_action(k, a, now);
        }
        self.open(App::Documents);
        let a = self.docs.open_src(src, &mut self.storage, &mut self.usb);
        self.docs_action(a, now)
    }

    fn disk_action(&mut self, a: DiskAction, now: u64) -> bool {
        match a {
            DiskAction::None => false,
            DiskAction::Redraw => true,
            DiskAction::Restart => {
                kprintln!("power: restart after installing");
                self.request = Some(PowerRequest::Restart);
                true
            }
            DiskAction::Changed(msg) => {
                self.toast = Some((msg, now + 5 * HZ));
                self.import.drives_changed(&self.usb);
                self.files.refresh(&mut self.storage, &mut self.usb);
                self.library_changed();
                true
            }
        }
    }

    fn apply(&mut self, a: Action) -> bool {
        match a {
            Action::None => false,
            Action::Redraw => true,
            Action::ShowPhotos { origin, items, open_at } => {
                self.photos.set(origin, items, open_at);
                self.open(App::Photos);
                true
            }
            Action::ImportPhotos { source, drive, vol, files } => {
                match self.storage.import_folder(&mut self.usb, if source.is_empty() { "USB drive" } else { &source }) {
                    Ok(dest) => {
                        kprintln!("solon: importing {} photo(s) into \"{}\"", files.len(), dest.name);
                        let existing = self.storage.list(&mut self.usb, &dest).unwrap_or_default().into_iter().map(|e| (e.name, e.size)).collect();
                        self.job = Some(ImportJob { drive, vol, dest, files, existing, done: 0, saved: 0, skipped: 0, failed: 0, serial: None, stream: None, keys: Vec::new(), seen_before: 0 });
                        self.refresh_storage_view();
                    }
                    Err(e) => self.import.set_message(String::from(e.message())),
                }
                true
            }
            Action::ImportPhone { source, drive, vol } => {
                self.toast = Some((String::from("Looking for new photos and videos on the phone..."), Self::now() + 120 * HZ));
                self.pending_phone_import = Some((source, drive, vol));
                true
            }
            Action::SetupStorage(disk) => {
                match self.storage.create_library(disk) {
                    Ok(()) => {
                        self.toast = Some((String::from("Solon storage is ready"), crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed) + 5 * HZ));
                    }
                    Err(e) => {
                        kprintln!("solon: storage setup failed: {:?}", e);
                        self.import.set_message(format!("Storage setup failed: {}", e.message()));
                    }
                }
                self.refresh_storage_view();
                true
            }
        }
    }

    // ---- "install on this computer" notice ------------------------------------------------

    fn notice_box(&self) -> Rect {
        let m = self.main_screen();
        let w = 600.min(m.w - 40);
        Rect::new(m.x + (m.w - w) / 2, m.y + (m.h - 230) / 2, w, 230)
    }
    fn notice_open(&self) -> Rect {
        let b = self.notice_box();
        Rect::new(b.x + b.w - 24 - 150, b.y + b.h - 58, 150, 38)
    }
    fn notice_later(&self) -> Rect {
        let o = self.notice_open();
        Rect::new(o.x - 12 - 110, o.y, 110, 38)
    }

    // ---- screen resolution ---------------------------------------------------------------

    /// Write a new resolution into the boot settings as a trial (restart follows).
    fn try_resolution(&mut self, m: Option<(u32, u32)>) -> Result<(), String> {
        let text = crate::display::read_config(&mut self.storage, &mut self.usb)?;
        let previous = crate::display::configured(&text);
        let new = crate::display::with_resolution(&text, m, Some(previous));
        crate::display::write_config(&mut self.storage, &mut self.usb, &new)?;
        kprintln!("display: trying {:?} (was {:?}), restarting", m, previous);
        Ok(())
    }

    /// Keep the resolution being tried, or go back to the old one (and restart).
    fn end_display_trial(&mut self, keep: bool) {
        let Some((previous, _)) = self.display_trial.take() else { return };
        let r = crate::display::read_config(&mut self.storage, &mut self.usb).and_then(|text| {
            let res = if keep { crate::display::configured(&text) } else { previous };
            crate::display::write_config(&mut self.storage, &mut self.usb, &crate::display::with_resolution(&text, res, None))
        });
        match r {
            Ok(()) if keep => self.toast = Some((String::from("Resolution kept"), Self::now() + 3 * HZ)),
            Ok(()) => {
                kprintln!("display: going back to {:?}", previous);
                self.request = Some(PowerRequest::Restart);
            }
            Err(e) => self.toast = Some((format!("Couldn't save the resolution: {}", e), Self::now() + 8 * HZ)),
        }
    }

    fn trial_buttons(&self) -> (Rect, Rect) {
        let (w, h) = (460, 190);
        let m = self.main_screen();
        let (x, y) = (m.x + (m.w - w) / 2, m.y + (m.h - BAR_H - h) / 2);
        (Rect::new(x + w - 300, y + h - 58, 140, 40), Rect::new(x + w - 150, y + h - 58, 130, 40))
    }

    fn draw_display_trial(&self, c: &mut Canvas) {
        let Some((_, end)) = self.display_trial else { return };
        let (w, h) = (460, 190);
        let m = self.main_screen();
        let (x, y) = (m.x + (m.w - w) / 2, m.y + (m.h - BAR_H - h) / 2);
        c.fill_rect_alpha(0, 0, self.w, self.h, 0, 120);
        c.round_rect(x, y, w, h, 14, rgb(250, 250, 252));
        c.text(x + 24, y + 22, "Keep this resolution?", Size::Medium, true, rgb(40, 44, 52));
        let left = end.saturating_sub(Self::now()).div_ceil(HZ);
        c.text(x + 24, y + 62, &format!("{} x {}. Going back in {} seconds.", self.screen.0, self.screen.1, left), Size::Small, false, rgb(90, 96, 106));
        let (keep, back) = self.trial_buttons();
        c.round_rect(keep.x, keep.y, keep.w, keep.h, 8, crate::gfx::accent());
        c.text_centered(keep.x + keep.w / 2, keep.y + 12, "Keep it", Size::Small, true, rgb(255, 255, 255));
        c.round_rect(back.x, back.y, back.w, back.h, 8, rgb(226, 230, 236));
        c.text_centered(back.x + back.w / 2, back.y + 12, "Go back", Size::Small, true, rgb(40, 44, 52));
    }

    fn draw_install_notice(&self, c: &mut Canvas) {
        c.fill_rect_alpha(0, 0, self.w, self.h, 0, 110);
        let b = self.notice_box();
        c.round_rect_alpha(b.x + 3, b.y + 6, b.w, b.h, 12, 0, 90);
        c.round_rect(b.x, b.y, b.w, b.h, 12, rgb(255, 255, 255));
        c.text(b.x + 24, b.y + 20, "Solon is running from the USB stick", Size::Medium, true, rgb(40, 44, 52));
        let lines = [
            "You can install Solon on this computer's disk, so it starts",
            "without the stick. Installing erases that disk, and copies your",
            "photos and files from the stick. It's in the Disks app.",
        ];
        for (i, l) in lines.iter().enumerate() {
            c.text(b.x + 24, b.y + 62 + i as i32 * 24, l, Size::Small, false, rgb(110, 116, 126));
        }
        let o = self.notice_open();
        c.round_rect(o.x, o.y, o.w, o.h, 8, crate::gfx::accent());
        c.text_centered(o.x + o.w / 2, o.y + 10, "Open Disks", Size::Small, true, rgb(255, 255, 255));
        let l = self.notice_later();
        c.round_rect(l.x, l.y, l.w, l.h, 8, rgb(230, 233, 238));
        c.text_centered(l.x + l.w / 2, l.y + 10, "Not now", Size::Small, true, rgb(40, 44, 52));
    }

    /// Either way the notice isn't shown again (the Disks app keeps the button).
    fn dismiss_install_notice(&mut self, open_disks: bool) {
        self.install_notice = false;
        let mut s = self.settings;
        s.install_notice = true;
        self.apply_settings(s);
        if open_disks {
            self.open(App::Disks);
        }
    }

    // ---- windows ----------------------------------------------------------------------

    /// The area above the taskbar.
    fn work(&self) -> Rect {
        self.work_on(self.main_screen())
    }

    // ---- the desktop's right-click menu ------------------------------------------------

    /// Its items: label, and the Settings page it opens (with the background chooser).
    const DESK_MENU: [(&'static str, Page, bool); 8] = [
        ("Change background", Page::Appearance, true),
        ("Screens and resolution", Page::Display, false),
        ("Sound", Page::Sound, false),
        ("Screensaver", Page::Display, false),
        ("Date and time", Page::DateTime, false),
        ("Text and icon size", Page::Appearance, false),
        ("Spelling", Page::Spelling, false),
        ("All settings", Page::Appearance, false),
    ];

    fn desk_menu_box(&self) -> Option<Rect> {
        let (x, y, _) = self.desk_menu?;
        let (w, h) = (250, Self::DESK_MENU.len() as i32 * 38 + 12 + 9);
        let work = self.work_on(self.screen_at(x, y));
        Some(Rect::new(x.min(work.x + work.w - w - 4).max(work.x + 4), y.min(work.y + work.h - h - 4).max(work.y + 4), w, h))
    }

    fn desk_menu_item(&self, i: usize) -> Rect {
        let b = self.desk_menu_box().unwrap_or(Rect::new(0, 0, 0, 0));
        // A gap before "All settings".
        let gap = if i + 1 == Self::DESK_MENU.len() { 9 } else { 0 };
        Rect::new(b.x + 6, b.y + 6 + i as i32 * 38 + gap, b.w - 12, 38)
    }

    fn draw_desk_menu(&self, c: &mut Canvas) {
        let Some(b) = self.desk_menu_box() else { return };
        let hover = self.desk_menu.and_then(|m| m.2);
        c.elevation(b.x, b.y, b.w, b.h, 12, 2);
        c.glass(b.x, b.y, b.w, b.h, 12, GLASS, 170);
        c.outline_rect(b.x + 8, b.y, b.w - 16, 1, rgb(226, 229, 234));
        for (i, (label, _, _)) in Self::DESK_MENU.iter().enumerate() {
            let r = self.desk_menu_item(i);
            if i + 1 == Self::DESK_MENU.len() {
                c.fill_rect(b.x + 12, r.y - 5, b.w - 24, 1, rgb(226, 229, 234));
            }
            if hover == Some(i) {
                c.round_rect(r.x, r.y, r.w, r.h, 8, crate::gfx::accent());
            }
            let col = if hover == Some(i) { rgb(255, 255, 255) } else { rgb(32, 36, 44) };
            c.text(r.x + 14, r.y + 10, label, Size::Small, i + 1 == Self::DESK_MENU.len(), col);
        }
    }

    // ---- the taskbar's right-click menu ----------------------------------------------------

    /// Its items: switches first (the taskbar on every screen, the date, the 24-hour clock),
    /// then ways into Settings.
    fn dock_menu_items(&self) -> Vec<(&'static str, DockOpt)> {
        let mut v = Vec::new();
        if self.screens.len() > 1 {
            v.push(("Taskbar on every screen", DockOpt::Every));
        }
        v.push(("Show the date", DockOpt::Date));
        v.push(("24-hour clock", DockOpt::Clock24));
        if !self.windows.is_empty() {
            v.push(("Bring all windows back", DockOpt::Gather));
        }
        v.push(("Sound settings", DockOpt::Sound));
        v.push(("Screen settings", DockOpt::Screens));
        v
    }

    /// Whether a switch in the menu is on (None: not a switch).
    fn dock_opt_on(&self, o: DockOpt) -> Option<bool> {
        match o {
            DockOpt::Every => Some(self.settings.dock_all),
            DockOpt::Date => Some(self.settings.show_date),
            DockOpt::Clock24 => Some(self.settings.clock24),
            _ => None,
        }
    }

    /// Above the taskbar it was opened on.
    fn dock_menu_box(&self) -> Option<Rect> {
        let (x, _, _) = self.dock_menu?;
        let n = self.dock_menu_items().len() as i32;
        let (w, h) = (280, n * 38 + 12 + 9);
        let s = self.dock_screen();
        let (dock, _) = self.dock_layout_on(s);
        Some(Rect::new(x.min(s.x + s.w - w - 4).max(s.x + 4), dock.y - 10 - h, w, h))
    }

    fn dock_menu_item(&self, i: usize) -> Rect {
        let b = self.dock_menu_box().unwrap_or(Rect::new(0, 0, 0, 0));
        let switches = self.dock_menu_items().iter().filter(|it| self.dock_opt_on(it.1).is_some()).count();
        // A gap between the switches and the ways into Settings.
        let gap = if i >= switches { 9 } else { 0 };
        Rect::new(b.x + 6, b.y + 6 + i as i32 * 38 + gap, b.w - 12, 38)
    }

    fn draw_dock_menu(&self, c: &mut Canvas) {
        let Some(b) = self.dock_menu_box() else { return };
        let hover = self.dock_menu.and_then(|m| m.2);
        c.elevation(b.x, b.y, b.w, b.h, 12, 2);
        c.glass(b.x, b.y, b.w, b.h, 12, GLASS, 170);
        c.outline_rect(b.x + 8, b.y, b.w - 16, 1, rgb(226, 229, 234));
        let items = self.dock_menu_items();
        let mut first_link = true;
        for (i, &(label, opt)) in items.iter().enumerate() {
            let r = self.dock_menu_item(i);
            let on = self.dock_opt_on(opt);
            if on.is_none() && first_link {
                first_link = false;
                c.fill_rect(b.x + 12, r.y - 5, b.w - 24, 1, rgb(226, 229, 234));
            }
            let lit = hover == Some(i);
            if lit {
                c.round_rect(r.x, r.y, r.w, r.h, 8, crate::gfx::accent());
            }
            let col = if lit { rgb(255, 255, 255) } else { rgb(32, 36, 44) };
            c.text(r.x + 14, r.y + 10, label, Size::Small, false, col);
            // A small switch, as in Settings.
            if let Some(on) = on {
                let (sw, sh) = (36, 20);
                let (sx, sy) = (r.x + r.w - 12 - sw, r.y + (r.h - sh) / 2);
                let track = match (on, lit) {
                    (true, false) => crate::gfx::accent(),
                    (true, true) => rgb(255, 255, 255),
                    (false, _) => rgb(204, 208, 214),
                };
                c.round_rect(sx, sy, sw, sh, sh / 2, track);
                let k = sh - 6;
                let kx = if on { sx + sw - 3 - k } else { sx + 3 };
                c.circle(kx + k / 2, sy + sh / 2, k / 2, if on && lit { crate::gfx::accent() } else { rgb(255, 255, 255) });
            }
        }
    }

    // ---- "Continue working on your last document?" (a phone's newest document) ----------

    fn handoff_box(&self) -> Rect {
        let (w, h) = (440, 172);
        let work = self.work();
        Rect::new(work.x + work.w - w - 20, work.y + work.h - h - 16, w, h)
    }
    /// The "Not now" and "Open" buttons.
    fn handoff_buttons(&self) -> (Rect, Rect) {
        let b = self.handoff_box();
        (Rect::new(b.x + b.w - 300, b.y + b.h - 54, 120, 38), Rect::new(b.x + b.w - 170, b.y + b.h - 54, 150, 38))
    }

    fn draw_handoff(&self, c: &mut Canvas) {
        let Some(h) = &self.handoff else { return };
        let b = self.handoff_box();
        c.elevation(b.x, b.y, b.w, b.h, 14, 3);
        c.glass(b.x, b.y, b.w, b.h, 14, GLASS, 170);
        // A page with a phone corner.
        let (ix, iy) = (b.x + 20, b.y + 20);
        c.round_rect(ix, iy, 34, 42, 5, crate::gfx::accent());
        for k in 0..3 {
            c.fill_rect(ix + 7, iy + 12 + k * 8, if k == 2 { 12 } else { 20 }, 3, rgb(255, 255, 255));
        }
        c.text(b.x + 70, b.y + 16, "Continue working on your last document?", Size::Small, true, rgb(32, 36, 44));
        let name = crate::photos::ellipsize(&h.entry.name, b.w - 90, Size::Small, false);
        c.text(b.x + 70, b.y + 40, &name, Size::Small, false, rgb(32, 36, 44));
        let m = h.entry.mtime;
        let (y, mo, d, hh, mi) = (((m >> 25) + 1980) as u16, ((m >> 21) & 15) as u8, ((m >> 16) & 31) as u8, ((m >> 11) & 31) as u8, ((m >> 5) & 63) as u8);
        let from = crate::photos::ellipsize(&format!("From {}", h.phone_name), b.w - 90, Size::Small, false);
        c.text(b.x + 70, b.y + 62, &from, Size::Small, false, rgb(106, 112, 124));
        let when = format!("Changed {} at {}", settings::short_date_text(y, mo, d), self.settings.clock_text(hh, mi));
        c.text(b.x + 70, b.y + 84, &when, Size::Small, false, rgb(106, 112, 124));
        let (later, open) = self.handoff_buttons();
        c.round_rect(later.x, later.y, later.w, later.h, 8, rgb(232, 235, 240));
        c.text_centered(later.x + later.w / 2, later.y + 10, "Not now", Size::Small, true, rgb(32, 36, 44));
        c.round_rect(open.x, open.y, open.w, open.h, 8, crate::gfx::accent());
        c.text_centered(open.x + open.w / 2, open.y + 10, "Open", Size::Small, true, rgb(255, 255, 255));
    }

    /// A click on the card: Some(redraw) if it was on it.
    fn handoff_click(&mut self, x: i32, y: i32, now: u64) -> Option<bool> {
        self.handoff.as_ref()?;
        if !self.handoff_box().contains(x, y) {
            return None;
        }
        let (later, open) = self.handoff_buttons();
        if later.contains(x, y) {
            self.handoff = None;
            return Some(true);
        }
        if open.contains(x, y) {
            let h = self.handoff.take()?;
            kprintln!("handoff: opening \"{}\" from {}", h.entry.name, h.phone_name);
            let src = DocSrc::Usb { drive: h.phone, vol: h.vol, entry: h.entry };
            return Some(self.open_document(src, now) | true);
        }
        Some(false)
    }

    /// Open Settings at a page (from the desktop's menu).
    fn open_settings(&mut self, page: Page, bg_picker: bool) {
        self.open(App::Settings);
        if self.minimized(App::Settings) {
            self.raise(App::Settings);
        }
        self.settings_app.show(page, bg_picker);
    }

    fn minimized(&self, app: App) -> bool {
        self.windows.iter().any(|w| w.app == app && w.minimized)
    }

    fn is_open(&self, app: App) -> bool {
        self.windows.iter().any(|w| w.app == app)
    }

    fn index_of(&self, app: App) -> Option<usize> {
        self.windows.iter().position(|w| w.app == app)
    }

    /// The window with the keyboard focus: the top one that isn't minimized.
    fn focused(&self) -> Option<usize> {
        self.windows.iter().rposition(|w| !w.minimized)
    }

    fn focused_app(&self) -> Option<App> {
        self.focused().map(|i| self.windows[i].app)
    }

    /// Bring a window to the top (showing it again if it was minimized).
    fn raise(&mut self, app: App) {
        if let Some(i) = self.index_of(app) {
            let mut w = self.windows.remove(i);
            w.minimized = false;
            self.windows.push(w);
        }
    }

    fn set_maximized(&mut self, app: App, max: bool) {
        let Some(i) = self.index_of(app) else { return };
        let r = self.windows[i].rect();
        let work = self.work_on(self.screen_at(r.x + r.w / 2, r.y + TITLE_H / 2));
        let w = &mut self.windows[i];
        match (max, w.restore) {
            (true, None) => {
                w.restore = Some(w.rect());
                (w.x, w.y, w.w, w.h) = (work.x, work.y, work.w, work.h);
            }
            (false, Some(r)) => {
                w.restore = None;
                (w.x, w.y, w.w, w.h) = (r.x, r.y, r.w, r.h);
            }
            _ => {}
        }
    }

    /// Bring every window back into view: menus closed, minimized windows shown, and the
    /// others stacked in the middle of the main screen, each title bar showing; maximized
    /// ones fill the main screen. For "where did my window go?".
    fn gather(&mut self) {
        self.apps_menu = None;
        self.folder = None;
        self.power_menu = false;
        self.desk_menu = None;
        self.dock_menu = None;
        let n = self.windows.len();
        kprintln!("solon: bringing {} window(s) back", n);
        if n == 0 {
            self.toast = Some((String::from("No windows are open"), Self::now() + 3 * HZ));
            return;
        }
        let work = self.work();
        let stacked = self.windows.iter().filter(|w| w.restore.is_none()).count() as i32;
        let mut k = 0;
        for w in self.windows.iter_mut() {
            w.minimized = false;
            if w.restore.is_some() {
                (w.x, w.y, w.w, w.h) = (work.x, work.y, work.w, work.h);
                continue;
            }
            w.w = w.w.min(work.w - 40).max(200);
            w.h = w.h.min(work.h - 40).max(120);
            // A cascade around the middle: each one down and to the right of the one before.
            let shift = (k - (stacked - 1) / 2) * 34;
            w.x = (work.x + (work.w - w.w) / 2 + shift).clamp(work.x, work.x + (work.w - w.w).max(0));
            w.y = (work.y + (work.h - w.h) / 2 + shift).clamp(work.y, work.y + (work.h - w.h).max(0));
            k += 1;
        }
        let msg = if n == 1 { String::from("Your window is back") } else { format!("All {} windows are back", n) };
        self.toast = Some((msg, Self::now() + 4 * HZ));
    }

    /// Keep windows on screen after the desktop size changes.
    fn fit_windows(&mut self) {
        for i in 0..self.windows.len() {
            let r = self.windows[i].rect();
            let work = self.work_on(self.screen_at(r.x + r.w / 2, r.y + TITLE_H / 2));
            let w = &mut self.windows[i];
            if w.restore.is_some() {
                (w.x, w.y, w.w, w.h) = (work.x, work.y, work.w, work.h);
                continue;
            }
            w.w = w.w.min(work.w);
            w.h = w.h.min(work.h);
            w.x = w.x.clamp(work.x, work.x + (work.w - w.w).max(0));
            w.y = w.y.clamp(work.y, work.y + (work.h - w.h).max(0));
        }
    }

    /// Open an app's window, or bring it forward if it's already open.
    fn open(&mut self, app: App) {
        self.apps_menu = None;
        if !self.settings.kids_allow(app) {
            self.toast = Some((String::from("That's for grown-ups (kids mode is on)"), Self::now() + 4 * HZ));
            return;
        }
        if self.is_open(app) {
            self.raise(app);
            kprintln!("solon: switch to {}", app.name());
            return;
        }
        // On the screen of the last click.
        let work = self.work_on(self.screens.get(self.here).copied().unwrap_or(self.main_screen()));
        let n = self.windows.len() as i32;
        let (w, h) = if app == App::Calculator {
            (720.min(work.w), 600.min(work.h))
        } else {
            ((work.w * 82 / 100).clamp(560.min(work.w), work.w), (work.h * 86 / 100).clamp(360.min(work.h), work.h))
        };
        // Centred; each further window a step down and to the right, so none hides another.
        let step = (n % 6) * 28;
        let x = work.x + ((work.w - w) / 2 + step).clamp(0, (work.w - w).max(0));
        let y = work.y + ((work.h - h) / 2 + step).clamp(0, (work.h - h).max(0));
        self.windows.push(Window { app, x, y, w, h, minimized: false, restore: None });
        self.order.push(app);
        if app == App::Recorder {
            self.recorder.opened();
        }
        if app == App::Lab {
            self.lab.opened(Self::now());
        }
        if app == App::Viewer3d {
            self.viewer3d.opened(&mut self.storage, &mut self.usb);
        }
        if app == App::Camera {
            self.camera.opened();
        }
        if app == App::Studio {
            self.studio.opened();
        }
        // The editors want all the room they can get.
        if matches!(app, App::Lab | App::Editor3d | App::Photos | App::Documents | App::Movie | App::Studio | App::Videos | App::Music | App::SoundEditor | App::Pinball | App::Shooter | App::Writer | App::Pdf | App::TextEdit | App::Calendar | App::Paint | App::Books | App::Encyclopedia) {
            self.set_maximized(app, true);
        }
        kprintln!("solon: open {}", app.name());
        if app == App::Calendar {
            if !self.calendar.loaded() {
                let t = self.read_own("Calendar.txt");
                self.calendar.load(t.as_deref().and_then(|b| core::str::from_utf8(b).ok()));
            }
            self.calendar.opened(self.date);
        }
        if app == App::Settings {
            self.settings_app.reload_time();
        }
        if app == App::Notes && !self.notes.loaded() {
            let t = self.read_own("Notes.txt");
            self.notes.load(t.as_deref().and_then(|b| core::str::from_utf8(b).ok()));
        }
        if app == App::Clock && !self.clock_app.loaded() {
            let t = self.storage.read_root_file(&mut self.usb, "Clock.txt");
            self.clock_app.load(t.as_deref().and_then(|b| core::str::from_utf8(b).ok()));
        }
        if app == App::Contacts && !self.contacts.loaded() {
            let t = self.read_own("Contacts.vcf");
            self.contacts.load(t.as_deref().and_then(|b| core::str::from_utf8(b).ok()));
            self.calendar.birthdays = self.contacts.birthdays();
        }
        if app == App::Files {
            self.files.refresh(&mut self.storage, &mut self.usb);
        }
        if app == App::Disks {
            self.disks.refresh(&mut self.storage, &mut self.usb);
        }
        if app == App::PhotoFrame {
            self.frame_app.photos = self.storage.all_photos(&mut self.usb).len();
        }
        if app == App::Backup && !self.backup.busy() {
            self.backup.refresh(&mut self.storage, &mut self.usb);
        }
        if let Some(k) = self.doc_index(app) {
            if !self.doc_apps[k].1.editing() {
                self.doc_apps[k].1.refresh(&mut self.storage, &mut self.usb);
            }
        }
        if app == App::Documents && !self.docs.editing() {
            self.docs.refresh(&mut self.storage, &mut self.usb);
        }
        if app == App::Movie {
            self.movie.opened(&mut self.storage, &mut self.usb);
        }
        if app == App::Videos {
            if !self.videos.resume_loaded() {
                let t = self.read_own("Videos.txt");
                self.videos.load_resume(t.as_deref().and_then(|b| core::str::from_utf8(b).ok()));
            }
            self.videos.opened(&mut self.storage, &mut self.usb);
        }
        if app == App::Music {
            self.music.opened(&mut self.storage, &mut self.usb);
        }
        if app == App::Books {
            if !self.books.places_loaded() {
                let t = self.read_own("Books.txt");
                self.books.load_places(t.as_deref().and_then(|b| core::str::from_utf8(b).ok()));
            }
            self.books.opened(&mut self.storage, &mut self.usb);
        }
        if app == App::Encyclopedia {
            self.wiki.opened(&mut self.storage, &mut self.usb);
        }
        if app == App::Mail {
            self.mail.opened(&mut self.storage, &mut self.usb);
        }
        if app == App::Guide {
            self.guide.opened();
        }
        if app == App::SoundEditor {
            let a = self.sound_edit.opened();
            self.edit_action(a);
        }
    }

    fn close_app(&mut self, app: App) {
        // (A program of its own ends with its window, and its memory is Solon's again.)
        if let Some(h) = self.hosted(app) {
            h.closed();
        }
        if app == App::Recorder {
            self.recorder.closed();
        }
        // (Ray traced pictures take tens of megabytes while they're refined.)
        if app == App::Lab {
            self.lab.closed();
        }
        if app == App::Viewer3d {
            self.viewer3d.closed();
        }
        if app == App::Editor3d {
            self.editor3d.closed();
        }
        if app == App::Camera {
            self.camera.closed();
        }
        if app == App::Studio {
            self.studio.closed();
        }
        if app == App::Studio && self.studio.busy() {
            // (A recording goes on: the window only goes out of the way.)
            if let Some(i) = self.index_of(App::Studio) {
                self.windows[i].minimized = true;
            }
            self.toast = Some((String::from("Still recording - stop it in the Recording Studio, or with Ctrl+Alt+R"), Self::now() + 5 * HZ));
            return;
        }
        if app == App::Movie {
            if self.movie.exporting() {
                self.toast = Some((String::from("Still making your video - wait for it to finish"), Self::now() + 4 * HZ));
                return;
            }
            self.movie.closed(&mut self.storage, &mut self.usb);
        }
        if app == App::Videos {
            self.videos.closed();
            if let Some(t) = self.videos.take_resume() {
                if self.storage.library.is_some() {
                    let _ = self.write_own("Videos.txt", t.as_bytes());
                }
            }
        }
        if app == App::Music {
            self.music.closed();
        }
        if app == App::Books {
            if let Some(t) = self.books.closed() {
                self.save_book_places(&t);
            }
        }
        // Closing what's being read aloud stops the reading.
        let reader = match app {
            App::Encyclopedia => Some(crate::speak::ENCYCLOPEDIA),
            App::Writer | App::TextEdit | App::Pdf | App::Documents => Some(crate::speak::DOCUMENTS),
            _ => None,
        };
        if reader.is_some_and(crate::speak::reading_for) {
            crate::speak::stop();
        }
        if app == App::SoundEditor {
            self.sound_edit.closed();
        }
        if app == App::Notes {
            if let Some(t) = self.notes.tick(None) {
                self.save_everyday("Notes.txt", &t, "notes");
            }
            if crate::speak::reading_for(crate::speak::DOCUMENTS) {
                crate::speak::stop();
            }
        }
        if app == App::Backup && self.backup.busy() {
            self.toast = Some((String::from("Still working - press Stop first if you want to close Backup"), Self::now() + 4 * HZ));
            return;
        }
        self.windows.retain(|w| w.app != app);
        self.order.retain(|a| *a != app);
        if matches!(self.drag, Some((a, ..)) if a == app) {
            self.drag = None;
        }
        if self.resize.is_some_and(|r| r.app == app) {
            self.resize = None;
        }
        self.capture = false;
        kprintln!("solon: close {}", app.name());
    }

    // ---- dock and Applications menu -------------------------------------------------------

    /// What the dock shows: the Applications button, then the apps that are open, in the
    /// order they were opened (everything else is in the Applications menu).
    fn dock_items(&self) -> Vec<DockItem> {
        let mut v = alloc::vec![DockItem::Apps];
        for &a in &self.order {
            let e = DockItem::Entry(MenuEntry::App(a));
            if !v.contains(&e) {
                v.push(e);
            }
        }
        if !self.windows.is_empty() {
            v.push(DockItem::Gather);
        }
        if self.settings.kids {
            v.push(DockItem::Lock);
        }
        if crate::touch::seen() || self.osk.open {
            v.push(DockItem::Keyboard);
        }
        v
    }

    /// Where the on-screen keyboard is (at the bottom of the screen with the taskbar).
    fn osk_rect(&self) -> Rect {
        crate::osk::Osk::rect(self.dock_screen(), BAR_H)
    }

    /// The gap (with a divider in it) between the Applications button and open apps.
    const DOCK_DIVIDER: i32 = 14;

    /// What the pointer is over in the taskbar, for the highlight and the name above it.
    fn dock_item_at(&self, x: i32, y: i32) -> Option<(DockItem, Rect)> {
        let k = self.dock_strip_at(x, y)?;
        let (_, items) = self.dock_layout_on(self.screens[k]);
        items.into_iter().find(|(_, r)| r.contains(x, y))
    }

    /// The name shown above a taskbar item while the pointer is on it.
    fn dock_label(&self, item: DockItem) -> Option<String> {
        match item {
            DockItem::Apps => Some(String::from("All apps")),
            DockItem::Entry(e) => Some(String::from(e.name())),
            DockItem::Battery => self.power.as_ref().map(crate::battery::status_text),
            DockItem::Gather => Some(String::from("Bring all windows back")),
            DockItem::Keyboard => Some(String::from(if self.osk.open { "Hide the on-screen keyboard" } else { "On-screen keyboard" })),
            DockItem::Lock => Some(String::from("Kids mode (grown-ups: click to turn it off)")),
            DockItem::Power => Some(String::from("Turn off or restart")),
        }
    }

    fn clock_strings(&self) -> (String, String) {
        let clock = self.settings.clock_text(self.clock.0, self.clock.1);
        let date = if self.settings.show_date { settings::short_date_text(self.date.0, self.date.1, self.date.2) } else { String::new() };
        (clock, date)
    }

    fn dock_clock_w(&self) -> i32 {
        let (clock, date) = self.clock_strings();
        text_width(&clock, Size::Medium, true).max(text_width(&date, Size::Small, false)) + 8
    }

    /// The taskbar in use and where everything in it is (the power button last).
    fn dock_layout(&self) -> (Rect, Vec<(DockItem, Rect)>) {
        self.dock_layout_on(self.dock_screen())
    }

    /// The battery's width in the taskbar (0 without one).
    fn dock_battery_w(&self) -> i32 {
        if self.power.is_some() { text_width("100%", Size::Small, false).max(34) + 8 } else { 0 }
    }

    /// The taskbar on screen `m` and where everything in it is. The power button is last.
    fn dock_layout_on(&self, m: Rect) -> (Rect, Vec<(DockItem, Rect)>) {
        let items = self.dock_items();
        let n = items.len() as i32;
        let clock_w = self.dock_clock_w();
        let battery_w = self.dock_battery_w();
        let divider = if n > 1 { Self::DOCK_DIVIDER } else { 0 };
        let fixed = 12 + 17 + clock_w + 10 + 40 + 10 + divider + if battery_w > 0 { battery_w + 6 } else { 0 };
        let step = (DOCK_ICON + DOCK_GAP).min((m.w - 24 - fixed) / n.max(1)).max(24);
        let width = 12 + n * step - DOCK_GAP + fixed;
        let dock = Rect::new(m.x + (m.w - width) / 2, m.y + m.h - DOCK_H - (BAR_H - DOCK_H) / 2, width, DOCK_H);
        let iy = dock.y + (DOCK_H - DOCK_ICON) / 2 - 1;
        let mut v: Vec<(DockItem, Rect)> = items
            .iter()
            .enumerate()
            .map(|(i, &it)| (it, Rect::new(dock.x + 12 + i as i32 * step + if i > 0 { divider } else { 0 }, iy, DOCK_ICON, DOCK_ICON)))
            .collect();
        let px = dock.x + dock.w - 10 - 40;
        if battery_w > 0 {
            v.push((DockItem::Battery, Rect::new(px - 10 - clock_w - 6 - battery_w, dock.y + 4, battery_w, DOCK_H - 8)));
        }
        v.push((DockItem::Power, Rect::new(px, dock.y + (DOCK_H - 40) / 2, 40, 40)));
        (dock, v)
    }

    fn apps_button(&self) -> Rect {
        self.dock_layout().1[0].1
    }

    fn power_button(&self) -> Rect {
        self.dock_layout().1.last().unwrap().1
    }

    /// The power menu's choices (kids mode: only Sleep), and "Switch person" when more than
    /// one person uses the computer.
    fn power_labels(&self) -> &'static [&'static str] {
        // (Hibernate where this computer can: a PC with Solon storage to save into.)
        match (self.settings.kids, self.people.several(), self.hibernate_ok && self.storage.cluster_bytes() != 0) {
            (true, false, _) => &["Sleep"],
            (true, true, _) => &["Switch person", "Sleep"],
            (false, false, false) => &["Sleep", "Restart", "Shut down"],
            (false, true, false) => &["Switch person", "Sleep", "Restart", "Shut down"],
            (false, false, true) => &["Sleep", "Hibernate", "Restart", "Shut down"],
            (false, true, true) => &["Switch person", "Sleep", "Hibernate", "Restart", "Shut down"],
        }
    }

    fn power_item(&self, i: i32) -> Rect {
        let p = self.power_button();
        let (dock, _) = self.dock_layout();
        let m = self.dock_screen();
        let n = self.power_labels().len() as i32;
        Rect::new((p.x + p.w - 220).min(m.x + m.w - 236), dock.y - 12 - n * 46 + i * 46, 220, 42)
    }

    /// Columns in the Applications menu: 5, or 6 where 5 would make it too tall for the
    /// screen (800 x 600), or 4 where 5 is too wide.
    fn menu_cols(&self) -> usize {
        let m = self.dock_screen();
        let (dock, _) = self.dock_layout();
        let room = dock.y - 14 - m.y - 4;
        let n = self.menu_entries_count();
        let fits = |cols: usize| (cols as i32) * MENU_COL + 48 <= m.w;
        let tall = |cols: usize| MENU_HEAD + n.div_ceil(cols) as i32 * MENU_ROW + 12;
        if !fits(5) {
            4
        } else if tall(5) > room && fits(6) {
            6
        } else {
            5
        }
    }

    /// How many places the menu has room for: while typing to find an app, as many as all
    /// the apps (so the menu doesn't change size with each letter).
    fn menu_entries_count(&self) -> usize {
        let n = self.menu_entries().len();
        if self.searching() {
            n.max(self.top_entries().len())
        } else {
            n
        }
    }

    fn searching(&self) -> bool {
        self.folder.is_none() && !self.menu_find.trim().is_empty()
    }

    /// The apps and folders the menu starts with (in kids mode only the apps a grown-up
    /// allowed, and a folder if any of its apps is).
    fn top_entries(&self) -> Vec<MenuEntry> {
        let s = &self.settings;
        APPS.iter()
            .copied()
            .filter(|e| match e {
                MenuEntry::App(a) => s.kids_allow(*a),
                MenuEntry::Folder(f) => f.apps().iter().any(|&a| s.kids_allow(a)),
                MenuEntry::Back => true,
            })
            .collect()
    }

    /// What the Applications menu shows: the apps and folders, or a folder's apps.
    fn menu_entries(&self) -> Vec<MenuEntry> {
        // In kids mode only the apps a grown-up allowed (a folder if any of its apps is).
        let s = &self.settings;
        match self.folder {
            Some(f) => core::iter::once(MenuEntry::Back).chain(f.apps().iter().filter(|&&a| s.kids_allow(a)).map(|&a| MenuEntry::App(a))).collect(),
            // Typing finds apps in the folders too.
            None if self.searching() => {
                let mut all = Vec::new();
                for e in APPS {
                    match e {
                        MenuEntry::App(a) => all.push(a),
                        MenuEntry::Folder(f) => all.extend_from_slice(f.apps()),
                        MenuEntry::Back => {}
                    }
                }
                let mut found: Vec<(u8, usize, App)> = all.into_iter().enumerate().filter(|&(_, a)| s.kids_allow(a)).filter_map(|(i, a)| app_rank(a, &self.menu_find).map(|r| (r, i, a))).collect();
                found.sort_by_key(|&(r, i, _)| (r, i));
                found.into_iter().map(|(_, _, a)| MenuEntry::App(a)).collect()
            }
            None => self.top_entries(),
        }
    }

    /// Boot option "open=<app>" (for tests and screenshots): open an app by its name, spaces
    /// as underscores, e.g. "open=Sound_Editor".
    /// Boot option "testwifi" (`lan::Net::pretend_wifi`).
    pub fn pretend_wifi(&mut self) {
        self.net.pretend_wifi = true;
    }

    /// Open the Applications menu (boot option "testmenu": for screenshots and checking its
    /// layout without a pointer).
    pub fn show_apps_menu(&mut self) {
        self.apps_menu = Some(0);
    }

    pub fn open_named(&mut self, name: &str) {
        let want = name.replace('_', " ");
        match app_named(&want) {
            Some(a) => self.open(a),
            None => kprintln!("solon: no app called {:?}", want),
        }
    }

    fn activate(&mut self, e: MenuEntry) {
        match e {
            MenuEntry::App(a) => {
                self.folder = None;
                self.open(a);
            }
            MenuEntry::Folder(f) => {
                self.folder = Some(f);
                self.apps_menu = Some(0);
            }
            MenuEntry::Back => {
                self.folder = None;
                self.apps_menu = Some(0);
            }
        }
    }

    /// The Applications menu with room round it for its shadow.
    fn menu_box_padded(&self) -> Rect {
        let b = self.menu_box();
        Rect::new(b.x - 40, b.y - 30, b.w + 80, b.h + 80)
    }

    /// How far `f` has faded in (0 to 255), if it's still fading.
    fn fade(&self, f: Fade, now: u64) -> Option<u32> {
        let &(_, t) = self.appear.iter().find(|e| e.0 == f)?;
        // (Quick at first, settling gently: `math::motion`'s decelerating curve.)
        Some((crate::math::motion::DECELERATE.at_time(now.saturating_sub(t), FADE) * 255.0 + 0.5) as u32)
    }

    fn menu_box(&self) -> Rect {
        let cols = self.menu_cols() as i32;
        let rows = self.menu_entries_count().div_ceil(cols as usize) as i32;
        let (dock, _) = self.dock_layout();
        let m = self.dock_screen();
        let (w, mut h) = (cols * MENU_COL + 40, MENU_HEAD + rows * self.menu_row() + 12);
        // The line saying what the app is for, where there's room for it.
        if h + MENU_FOOT <= dock.y - 14 - m.y - 4 {
            h += MENU_FOOT;
        }
        Rect::new(m.x + (m.w - w) / 2, (dock.y - 14 - h).max(m.y + 4), w, h)
    }

    /// Each row's height: MENU_ROW, or less on a short screen so every app still fits (names
    /// then stay on one line).
    fn menu_row(&self) -> i32 {
        let m = self.dock_screen();
        let (dock, _) = self.dock_layout();
        let room = dock.y - 14 - m.y - 4;
        let rows = self.menu_entries_count().div_ceil(self.menu_cols()).max(1) as i32;
        if MENU_HEAD + rows * MENU_ROW + 12 <= room {
            MENU_ROW
        } else {
            ((room - MENU_HEAD - 12) / rows).clamp(86, MENU_ROW)
        }
    }

    fn menu_has_foot(&self) -> bool {
        let rows = self.menu_entries_count().div_ceil(self.menu_cols()) as i32;
        self.menu_box().h > MENU_HEAD + rows * self.menu_row() + 12
    }

    // ---- the menu's search: your things -----------------------------------------------------

    /// What's typed in the Applications menu changed: find the things that match (files in
    /// Solon storage by name, people, notes, and an offer to look it up in the Encyclopedia).
    fn update_find(&mut self) {
        use crate::search::{rank, rank_near, Hit, Target};
        self.find_hits.clear();
        if !self.searching() {
            self.find_index = None;
            return;
        }
        if self.find_index.is_none() {
            // People and notes are looked through too: read them if their apps haven't yet.
            if self.storage.library.is_some() {
                if !self.notes.loaded() {
                    let t = self.read_own("Notes.txt");
                    self.notes.load(t.as_deref().and_then(|b| core::str::from_utf8(b).ok()));
                }
                if !self.contacts.loaded() {
                    let t = self.read_own("Contacts.vcf");
                    self.contacts.load(t.as_deref().and_then(|b| core::str::from_utf8(b).ok()));
                    self.calendar.birthdays = self.contacts.birthdays();
                }
            }
            self.find_index = Some(crate::search::Index::build(&mut self.storage, &mut self.usb));
        }
        let typed = String::from(self.menu_find.trim());
        let words = crate::search::words(&typed);
        // (One letter matches nearly everything.)
        if typed.chars().count() < 2 {
            return;
        }
        let s = self.settings;
        let allowed = |a: App| s.kids_allow(a);
        let Some(idx) = self.find_index.as_ref() else { return };
        let mut hits = idx.find(&words, &allowed, 12);
        if allowed(App::Contacts) {
            for (i, p) in self.contacts.list.iter().enumerate() {
                let r = rank(&p.name.to_lowercase(), &words)
                    .or_else(|| rank(&format!("{} {} {} {} {}", p.mobile, p.home, p.email, p.address, p.notes).to_lowercase(), &words).map(|_| 3))
                    .or_else(|| rank_near(&p.name.to_lowercase(), &words));
                if let Some(r) = r {
                    // Their phone number, or (found by something else) what has the words.
                    let phone = if p.mobile.is_empty() { &p.home } else { &p.mobile };
                    let by = [&p.address, &p.email, &p.notes].into_iter().find(|f| r == 3 && words.iter().any(|w| f.to_lowercase().contains(w.as_str())));
                    let shown = by.unwrap_or(phone);
                    let detail = if shown.is_empty() { String::from("In Contacts") } else { format!("In Contacts  \u{b7}  {}", shown.replace('\n', ", ")) };
                    hits.push(Hit { app: App::Contacts, title: p.name.clone(), detail, target: Target::Contact(i), rank: r });
                }
            }
        }
        if allowed(App::Notes) {
            for (i, n) in self.notes.notes.iter().enumerate() {
                let r = rank(&n.title().to_lowercase(), &words).or_else(|| rank(&n.text.to_lowercase(), &words).map(|_| 3)).or_else(|| rank_near(&n.title().to_lowercase(), &words));
                if let Some(r) = r {
                    // The line that has the words, if it isn't the title.
                    let line = n.text.lines().map(|l| l.trim()).find(|l| !l.is_empty() && *l != n.title() && words.iter().any(|w| l.to_lowercase().contains(w.as_str()))).unwrap_or("");
                    let detail = if line.is_empty() { String::from("Note") } else { format!("Note  \u{b7}  {}", line) };
                    hits.push(Hit { app: App::Notes, title: String::from(n.title()), detail, target: Target::Note(i), rank: r });
                }
            }
        }
        hits.sort_by_key(|h| h.rank);
        hits.truncate(10);
        if idx.has_encyclopedia && allowed(App::Encyclopedia) {
            hits.push(Hit { app: App::Encyclopedia, title: format!("Look up \"{}\"", typed), detail: String::from("In the Encyclopedia"), target: Target::LookUp(typed), rank: 9 });
        }
        self.find_hits = hits;
    }

    /// Where the things found go in the menu, under the apps found: (x, y of the first, width,
    /// how many are shown).
    fn find_area(&self) -> (i32, i32, i32, usize) {
        let b = self.menu_box();
        let app_rows = self.menu_entries().len().div_ceil(self.menu_cols()) as i32;
        let y0 = b.y + MENU_HEAD + app_rows * self.menu_row() + 30;
        let bottom = b.y + b.h - if self.menu_has_foot() { MENU_FOOT } else { 0 } - 6;
        let fit = ((bottom - y0) / FIND_ROW).max(0) as usize;
        (b.x + 20, y0, b.w - 40, self.find_hits.len().min(fit))
    }

    fn find_item(&self, k: usize) -> Rect {
        let (x, y, w, _) = self.find_area();
        Rect::new(x, y + k as i32 * FIND_ROW, w, FIND_ROW - 4)
    }

    /// Open something the menu's search found, in its app.
    fn open_hit(&mut self, h: crate::search::Hit) -> bool {
        use crate::search::Target;
        let now = Self::now();
        kprintln!("solon: found \"{}\" ({})", h.title, h.app.name());
        match h.target {
            Target::File { dir, entry } => match h.app {
                App::Photos => {
                    // With the other photos in its folder, for next and previous.
                    let beside = self.find_index.as_ref().map(|i| i.photos_beside(&dir)).unwrap_or_default();
                    let open_at = beside.iter().position(|(_, e)| e.name == entry.name);
                    let items: Vec<(String, Source)> = beside.into_iter().map(|(d, e)| (e.name.clone(), Source::Library { dir: d, entry: e })).collect();
                    let origin = if dir.name.is_empty() { String::from("Solon storage") } else { format!("Solon storage / {}", dir.name) };
                    self.photos.set(origin, items, open_at);
                    self.open(App::Photos);
                }
                App::Music => {
                    self.open(App::Music);
                    if !self.music.play_file(&entry.name, entry.size, &mut self.storage, &mut self.usb) {
                        self.toast = Some((String::from("Music couldn't find that song"), now + 4 * HZ));
                    }
                }
                App::Videos => {
                    self.open(App::Videos);
                    self.videos.play_file(&entry.name, entry.size, &mut self.storage, &mut self.usb);
                }
                App::Books => {
                    self.open(App::Books);
                    let a = self.books.open_file(&entry.name, &mut self.storage, &mut self.usb);
                    self.books_action(a);
                }
                _ => {
                    self.apps_menu = None;
                    return self.open_document(DocSrc::Library { dir, entry }, now);
                }
            },
            Target::Contact(i) => {
                self.open(App::Contacts);
                self.contacts.show(i);
            }
            Target::Note(i) => {
                self.open(App::Notes);
                self.notes.show(i);
            }
            Target::LookUp(q) => {
                self.open(App::Encyclopedia);
                self.wiki.look_up(&q, &mut self.storage, &mut self.usb);
            }
        }
        self.apps_menu = None;
        true
    }

    fn menu_item(&self, i: usize) -> Rect {
        let b = self.menu_box();
        let cols = self.menu_cols();
        let row = self.menu_row();
        Rect::new(b.x + 20 + (i % cols) as i32 * MENU_COL, b.y + MENU_HEAD - 4 + (i / cols) as i32 * row, MENU_COL - 4, row - 4)
    }

    fn icon_img(list: &[(icons::Icon, crate::image::Image)], icon: icons::Icon) -> Option<&crate::image::Image> {
        list.iter().find(|(i, _)| *i == icon).map(|(_, img)| img)
    }

    fn make_icons(&mut self) {
        let mut all: Vec<icons::Icon> = APPS.iter().map(|e| e.icon()).collect();
        // Every app inside a folder, so its tile is ready when the folder opens.
        for e in APPS {
            if let MenuEntry::Folder(f) = e {
                all.extend(f.apps().iter().map(|&a| icons::Icon::App(a)));
            }
        }
        all.push(icons::Icon::Back);
        self.dock_icons = all.iter().map(|&i| (i, icons::image(i, DOCK_ICON as u32))).collect();
        self.title_icons = all.iter().map(|&i| (i, icons::image(i, 22))).collect();
    }

    /// Every screen's taskbar.
    fn draw_docks(&self, c: &mut Canvas) {
        for k in 0..self.screens.len() {
            if self.has_dock(k) {
                self.draw_dock(c, self.screens[k]);
            }
        }
    }

    fn draw_dock(&self, c: &mut Canvas, s: Rect) {
        let (dock, items) = self.dock_layout_on(s);
        // The Applications and power menus belong to the taskbar in use.
        let in_use = s == self.dock_screen();
        c.elevation(dock.x, dock.y, dock.w, dock.h, 20, 2);
        c.glass(dock.x, dock.y, dock.w, dock.h, 20, GLASS, 118);
        let focus = self.focused_app();
        let hover = self.dock_hover.filter(|_| s.contains(self.pointer.0, self.pointer.1));
        if items.len() > 1 && items[1].0 != DockItem::Battery && items[1].0 != DockItem::Power {
            // A divider between the Applications button and the open apps.
            let x = items[0].1.x + items[0].1.w + (DOCK_GAP + Self::DOCK_DIVIDER) / 2;
            c.fill_rect_alpha(x, dock.y + 14, 1, dock.h - 28, 0, 40);
        }
        for &(item, r) in &items {
            if hover == Some(item) && matches!(item, DockItem::Entry(_) | DockItem::Battery | DockItem::Gather | DockItem::Lock) {
                c.round_rect_alpha(r.x - 4, r.y - 4, r.w + 8, r.h + 8, 14, rgb(255, 255, 255), 170);
            }
            match item {
                DockItem::Apps => {
                    let open = self.apps_menu.is_some() && in_use;
                    c.round_rect(r.x, r.y, r.w, r.h, 12, if open { crate::gfx::accent_deep() } else { crate::gfx::accent() });
                    for row in 0..3 {
                        for k in 0..3 {
                            c.round_rect(r.x + 10 + k * 8, r.y + 10 + row * 8, 6, 6, 2, rgb(255, 255, 255));
                        }
                    }
                }
                DockItem::Entry(e) => {
                    if let Some(img) = Self::icon_img(&self.dock_icons, e.icon()) {
                        c.draw_image(img, r.x, r.y);
                    }
                    if e == MenuEntry::App(App::Studio) && self.studio.recording() {
                        // Recording: a red dot on the studio's icon.
                        c.circle(r.x + r.w - 6, r.y + 6, 7, rgb(255, 255, 255));
                        c.circle(r.x + r.w - 6, r.y + 6, 5, rgb(224, 58, 58));
                    }
                    if let MenuEntry::App(app) = e {
                        if self.is_open(app) {
                            let focused = focus == Some(app);
                            let w = if focused { 16 } else { 6 };
                            c.round_rect(r.x + r.w / 2 - w / 2, dock.y + dock.h - 6, w, 4, 2, if focused { crate::gfx::accent() } else { INK_DIM });
                        }
                    }
                }
                DockItem::Battery => {
                    if let Some(p) = &self.power {
                        draw_battery(c, r, p);
                    }
                }
                DockItem::Keyboard => {
                    // A keyboard: its outline and three rows of keys.
                    let bg = if self.osk.open { crate::gfx::accent_pale() } else { rgb(234, 237, 242) };
                    c.round_rect(r.x + 2, r.y + 8, r.w - 4, r.h - 16, 10, bg);
                    c.round_rect(r.x + 7, r.y + 12, r.w - 14, r.h - 24, 4, INK_DIM);
                    for row in 0..2 {
                        for k in 0..5 {
                            c.fill_rect(r.x + 10 + k * 5, r.y + 15 + row * 5, 3, 3, rgb(255, 255, 255));
                        }
                    }
                    c.fill_rect(r.x + 14, r.y + 25, 14, 3, rgb(255, 255, 255));
                }
                DockItem::Gather => {
                    // Two windows, one in front of the other.
                    c.round_rect(r.x + 4, r.y + 8, r.w - 8, r.h - 16, 10, rgb(234, 237, 242));
                    let (bx, by) = (r.x + 11, r.y + 13);
                    c.round_rect(bx, by, 18, 14, 3, INK_DIM);
                    c.round_rect(bx + 1, by + 4, 16, 9, 2, rgb(234, 237, 242));
                    c.round_rect(bx + 8, by + 8, 18, 14, 3, INK);
                    c.round_rect(bx + 9, by + 12, 16, 9, 2, rgb(255, 255, 255));
                }
                DockItem::Lock => {
                    // A padlock.
                    c.round_rect(r.x + 4, r.y + 8, r.w - 8, r.h - 16, 10, rgb(255, 238, 214));
                    let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
                    c.circle(cx, cy - 5, 8, rgb(200, 120, 30));
                    c.circle(cx, cy - 5, 5, rgb(255, 238, 214));
                    c.fill_rect(cx - 8, cy - 5, 16, 5, rgb(255, 238, 214));
                    c.round_rect(cx - 10, cy - 2, 20, 15, 3, rgb(200, 120, 30));
                    c.circle(cx, cy + 4, 2, rgb(255, 238, 214));
                }
                DockItem::Power => {
                    let bg = if self.power_menu && in_use { rgb(214, 220, 230) } else { rgb(234, 237, 242) };
                    c.round_rect(r.x, r.y, r.w, r.h, 12, bg);
                    let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2 + 1);
                    c.circle(cx, cy, 9, INK);
                    c.circle(cx, cy, 7, bg);
                    c.fill_rect(cx - 3, cy - 11, 6, 7, bg);
                    c.round_rect(cx - 1, cy - 12, 3, 10, 1, INK);
                }
            }
        }
        // The name of what the pointer is on, in a small label above it (not while the
        // Applications menu is open there: it would only peep out from under it).
        if let Some((item, r)) = hover.filter(|_| self.apps_menu.is_none()).and_then(|h| items.iter().find(|(i, _)| *i == h)) {
            if let Some(label) = self.dock_label(*item) {
                let tw = text_width(&label, Size::Small, true) + 24;
                let x = (r.x + r.w / 2 - tw / 2).clamp(s.x + 4, s.x + s.w - tw - 4);
                let y = dock.y - 40;
                c.elevation(x, y, tw, 30, 10, 1);
                c.glass(x, y, tw, 30, 10, DARK_GLASS, 190);
                c.text_centered(x + tw / 2, y + 7, &label, Size::Small, true, rgb(255, 255, 255));
            }
        }
        // Separator, then the battery and the clock.
        let clock_w = self.dock_clock_w();
        let px = items.last().unwrap().1.x;
        let cx = px - 10 - clock_w;
        let sep = items.iter().find(|(it, _)| *it == DockItem::Battery).map_or(cx, |(_, r)| r.x);
        c.fill_rect_alpha(sep - 9, dock.y + 12, 1, dock.h - 24, 0, 40);
        let (clock, date) = self.clock_strings();
        if date.is_empty() {
            c.text_centered(cx + clock_w / 2, dock.y + (dock.h - 20) / 2, &clock, Size::Medium, true, INK);
        } else {
            c.text_centered(cx + clock_w / 2, dock.y + 7, &clock, Size::Medium, true, INK);
            c.text_centered(cx + clock_w / 2, dock.y + 30, &date, Size::Small, false, INK_DIM);
        }
    }

    fn draw_apps_menu(&self, c: &mut Canvas) {
        let Some(sel) = self.apps_menu else { return };
        let b = self.menu_box();
        c.elevation(b.x, b.y, b.w, b.h, 24, 3);
        c.glass(b.x, b.y, b.w, b.h, 24, GLASS, 152);
        // The heading, and the box to type in to find an app.
        let title = self.folder.map(|f| f.name()).unwrap_or("Applications");
        c.text(b.x + 26, b.y + 22, title, Size::Medium, true, INK);
        if self.folder.is_none() {
            let fw = (b.w - text_width(title, Size::Medium, true) - 90).min(300);
            let f = Rect::new(b.x + b.w - 24 - fw, b.y + 16, fw, 36);
            c.round_rect_alpha(f.x, f.y, f.w, f.h, 18, rgb(255, 255, 255), 190);
            // A magnifying glass.
            let (gx, gy) = (f.x + 20, f.y + 16);
            c.circle(gx, gy, 7, INK_DIM);
            c.circle(gx, gy, 5, rgb(250, 251, 253));
            c.line_thick(gx + 4, gy + 4, gx + 9, gy + 9, 3, INK_DIM);
            if self.menu_find.is_empty() {
                c.text(f.x + 38, f.y + 9, "Type to find anything", Size::Small, false, INK_DIM);
            } else {
                let tw = c.text(f.x + 38, f.y + 9, &self.menu_find, Size::Small, true, INK);
                c.fill_rect(f.x + 38 + tw + 2, f.y + 9, 2, 18, crate::gfx::accent());
            }
        }
        let entries = self.menu_entries();
        if entries.is_empty() && self.find_hits.is_empty() {
            let msg = format!("Nothing found for \"{}\"", self.menu_find.trim());
            c.text_centered(b.x + b.w / 2, b.y + MENU_HEAD + 40, &msg, Size::Medium, false, INK_DIM);
            c.text_centered(b.x + b.w / 2, b.y + MENU_HEAD + 76, "Backspace takes letters away; Esc shows all the apps", Size::Small, false, INK_DIM);
        }
        for (i, &e) in entries.iter().enumerate() {
            let r = self.menu_item(i);
            if i == sel {
                c.round_rect_alpha(r.x, r.y, r.w, r.h, 16, crate::gfx::accent_pale(), 200);
            }
            let compact = r.h < MENU_ROW - 4;
            let top = if compact { 3 } else { 8 };
            icons::draw_icon(c, e.icon(), r.x + (r.w - 64) / 2, r.y + top);
            // The whole name: on two lines if it's long (one on a short screen).
            let bold = i == sel;
            let full = e.name();
            let (first, second) = match full.rfind(' ').filter(|_| !compact && text_width(full, Size::Small, bold) > r.w - 6) {
                Some(k) => (&full[..k], Some(&full[k + 1..])),
                None => (full, None),
            };
            let first = crate::photos::ellipsize(first, r.w - 6, Size::Small, bold);
            c.text_centered(r.x + r.w / 2, r.y + top + 68, &first, Size::Small, bold, INK);
            if let Some(s) = second {
                let s = crate::photos::ellipsize(s, r.w - 6, Size::Small, bold);
                c.text_centered(r.x + r.w / 2, r.y + 92, &s, Size::Small, bold, INK);
            }
        }
        // Your things that match what's typed: files, people, notes.
        let (_, fy, _, shown) = self.find_area();
        if shown > 0 {
            c.text(b.x + 28, fy - 24, "Your things", Size::Small, true, INK_DIM);
        }
        for (k, h) in self.find_hits.iter().take(shown).enumerate() {
            let r = self.find_item(k);
            let on = sel == entries.len() + k;
            if on {
                c.round_rect(r.x, r.y, r.w, r.h, 12, crate::gfx::accent_pale());
            }
            if let Some(img) = Self::icon_img(&self.title_icons, icons::Icon::App(h.app)) {
                c.draw_image(img, r.x + 12, r.y + (r.h - img.h as i32) / 2);
            }
            let title = crate::photos::ellipsize(&h.title, r.w - 70, Size::Small, true);
            c.text(r.x + 48, r.y + 3, &title, Size::Small, true, INK);
            let detail = crate::photos::ellipsize(&h.detail, r.w - 70, Size::Small, false);
            c.text(r.x + 48, r.y + 22, &detail, Size::Small, false, INK_DIM);
        }
        // What the chosen app is for.
        if self.menu_has_foot() {
            if let Some(h) = sel.checked_sub(entries.len()).and_then(|k| self.find_hits.get(k)).filter(|_| sel < entries.len() + shown) {
                let y = b.y + b.h - MENU_FOOT;
                c.fill_rect(b.x + 24, y, b.w - 48, 1, rgb(222, 226, 234));
                let about = format!("Enter or a click opens it in {}", h.app.name());
                c.text_centered(b.x + b.w / 2, y + 12, &about, Size::Small, false, INK_DIM);
            }
            if let Some(&e) = entries.get(sel) {
                let y = b.y + b.h - MENU_FOOT;
                c.fill_rect(b.x + 24, y, b.w - 48, 1, rgb(222, 226, 234));
                let name = e.name();
                let nw = text_width(name, Size::Small, true);
                let about = crate::photos::ellipsize(e.about(), b.w - 64 - nw - 16, Size::Small, false);
                let total = nw + 12 + text_width(&about, Size::Small, false);
                let x = b.x + (b.w - total) / 2;
                c.text(x, y + 12, name, Size::Small, true, INK);
                c.text(x + nw + 12, y + 12, &about, Size::Small, false, INK_DIM);
            }
        }
    }

    // ---- drawing ------------------------------------------------------------------------

    pub fn draw(&mut self, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        // (Shapes' edges over pictures are drawn as the colour setting will show them.)
        crate::gfx::set_filter(self.settings.filter());

        if self.screen_off {
            c.fill_rect(0, 0, w, h, 0);
            return;
        }
        // Full-screen things go on the main screen; the others go dark meanwhile.
        if let Some(mut ss) = self.slideshow.take() {
            ss.time = self.clock;
            ss.date = self.date;
            let settings = self.settings;
            if self.screens.len() > 1 {
                c.fill_rect(0, 0, w, h, 0);
            }
            self.on_main(c, |sub| ss.draw(sub, &settings));
            self.slideshow = Some(ss);
            return;
        }
        if self.videos.fullscreen() {
            if self.screens.len() > 1 {
                c.fill_rect(0, 0, w, h, 0);
            }
            let main = self.main_screen();
            self.videos.draw(c, main);
            return;
        }

        if self.dock_icons.is_empty() {
            self.make_icons();
        }
        // Wallpaper (drawn once), with a big clock.
        let bg = self.settings.background;
        if !matches!(&self.wallpaper, Some(wp) if wp.bg == bg && wp.w == w && wp.h == h) {
            self.wallpaper = Some(self.make_layout_wallpaper(bg, w, h));
        }
        let (ink, shadow, hint_ink) = self.wallpaper.as_ref().map_or((INK, false, INK), |wp| (wp.ink.0, wp.ink.1, wp.hint.0));
        // The highlight colour: Solon's blue, or picked out of this background.
        if self.accent_for != Some((bg, self.settings.accent)) {
            self.accent_for = Some((bg, self.settings.accent));
            let pick = if self.settings.accent == 1 { self.wallpaper.as_ref().and_then(|wp| crate::gfx::accent_from(&wp.px)) } else { None };
            if crate::gfx::set_accent(pick) {
                let c = crate::gfx::accent();
                kprintln!("solon: highlight colour {:06x} ({})", c & 0xFF_FFFF, if pick.is_some() { "from the background" } else { "Solon's blue" });
            }
        }
        if let Some(Wall { px, .. }) = &self.wallpaper {
            if c.w == w as usize && c.px.len() == px.len() {
                c.px.copy_from_slice(px);
            }
        }
        // The clock, events and hints, on the main screen (unless a window fills it).
        let main = self.main_screen();
        let maximized = self.windows.iter().any(|w| !w.minimized && w.restore.is_some() && main.contains(w.x + w.w / 2, w.y + TITLE_H / 2));
        if !maximized {
            use crate::font::{width, Face};
            let (mx, mw, mh) = (main.x, main.w, main.h);
            let clock = self.settings.clock_text(self.clock.0, self.clock.1);
            let big = (mh / 9).clamp(56, 120) as u16;
            let top = main.y + mh / 5 + big as i32;
            c.text_face((mx + mw / 2 - width(&clock, Face::Sans, big) / 2) * 64, top, &clock, Face::Sans, big, ink);
            let date = settings::long_date_text(self.date.0, self.date.1, self.date.2);
            let dpx = (big / 4).max(18);
            c.text_face((mx + mw / 2 - width(&date, Face::Sans, dpx) / 2) * 64, top + dpx as i32 * 2, &date, Face::Sans, dpx, ink);
            // Today's holiday and events, from the Calendar.
            let (y, m, d) = self.date;
            let lines = self.today_lines(y, m, d);
            let mut ly = top + dpx as i32 * 2 + 24;
            for l in lines.iter().take(4) {
                let l = crate::photos::ellipsize(l, mw - 80, Size::Medium, false);
                let lw = text_width(&l, Size::Medium, false) + 36;
                c.round_rect_alpha(mx + mw / 2 - lw / 2, ly, lw, 32, 16, 0xFF_FFFF, 150);
                c.text_centered(mx + mw / 2, ly + 6, &l, Size::Medium, false, if shadow { rgb(30, 34, 42) } else { ink });
                ly += 40;
            }
            if let Some((msg, b)) = self.backup_nudge() {
                c.round_rect_alpha(b.x, b.y, b.w, b.h, 17, 0xFF_FFFF, 225);
                c.circle(b.x + 20, b.y + 17, 5, rgb(214, 120, 20));
                c.text(b.x + 34, b.y + 7, &msg, Size::Small, true, rgb(40, 44, 52));
            }
            // Carry on: the last video, book, document and song, a click away.
            for (r, b) in self.carry_on() {
                c.round_rect_alpha(b.x, b.y, b.w, b.h, 16, 0xFF_FFFF, 228);
                if let Some(img) = Self::icon_img(&self.dock_icons, icons::Icon::App(r.app)) {
                    c.draw_image(img, b.x + 10, b.y + (b.h - img.h as i32) / 2);
                }
                let what = match r.app {
                    App::Videos => "Carry on watching",
                    App::Books => "Carry on reading",
                    App::Music => "Play again",
                    _ => "Carry on with",
                };
                c.text(b.x + 64, b.y + 9, what, Size::Small, false, rgb(96, 102, 114));
                let title = crate::photos::ellipsize(&r.title, b.w - 76, Size::Small, true);
                c.text(b.x + 64, b.y + 30, &title, Size::Small, true, rgb(30, 34, 42));
            }
            if self.windows.is_empty() {
                let hint = "Click the blue button at the bottom to see all your apps";
                let hy = main.y + mh - BAR_H;
                if hint_ink == rgb(255, 255, 255) {
                    c.text_centered(mx + mw / 2 + 1, hy - 47, hint, Size::Small, false, rgb(0, 0, 0));
                }
                c.text_centered(mx + mw / 2, hy - 48, hint, Size::Small, false, hint_ink);
            }
        }

        // Windows, bottom to top.
        let focus = self.focused();
        // What's new since last time fades in (a window opened or brought back, a menu).
        let now = Self::now();
        for w in &self.windows {
            if !w.minimized && !self.seen_windows.contains(&w.app) {
                self.appear.push((Fade::Window(w.app), now));
            }
        }
        self.seen_windows = self.windows.iter().filter(|w| !w.minimized).map(|w| w.app).collect();
        let shown = [self.apps_menu.is_some(), self.desk_menu.is_some(), self.dock_menu.is_some(), self.power_menu];
        for (k, f) in [Fade::AppsMenu, Fade::DeskMenu, Fade::DockMenu, Fade::Power].into_iter().enumerate() {
            if shown[k] && !self.menus_shown[k] {
                self.appear.push((f, now));
            }
        }
        self.menus_shown = shown;
        self.appear.retain(|&(_, t)| now < t + FADE);
        for i in 0..self.windows.len() {
            let win = &self.windows[i];
            if win.minimized {
                continue;
            }
            let fading = self.fade(Fade::Window(win.app), now).map(|a| (a, Saved::take(c, Rect::new(win.x - 48, win.y - 40, win.w + 96, win.h + 100))));
            let title = if win.app == App::Documents {
                self.docs.title()
            } else if win.app == App::Music {
                self.music.title()
            } else if win.app == App::SoundEditor {
                self.sound_edit.title()
            } else {
                self.doc_index(win.app).and_then(|k| self.doc_apps[k].1.title())
            };
            let icon = Self::icon_img(&self.title_icons, icons::Icon::App(win.app));
            draw_frame(c, win, title.as_deref().unwrap_or(win.app.name()), focus == Some(i), icon);
            let body = win.body();
            let app = win.app;
            c.set_clip(body);
            self.draw_body(c, app, body);
            c.reset_clip();
            if let Some((a, saved)) = fading {
                saved.fade_in(c, a);
            }
        }

        self.draw_docks(c);
        self.draw_reading(c);
        if let Some((t, undo)) = self.toast_rects() {
            let msg = self.toast.as_ref().map(|(m, _)| m.as_str()).unwrap_or("");
            c.elevation(t.x, t.y, t.w, t.h, t.h / 2, 2);
            c.glass(t.x, t.y, t.w, t.h, t.h / 2, DARK_GLASS, 190);
            match undo {
                Some(u) => {
                    c.text(t.x + 22, t.y + (t.h - 16) / 2, msg, Size::Small, true, rgb(255, 255, 255));
                    c.round_rect(u.x, u.y, u.w, u.h, u.h / 2, rgb(255, 255, 255));
                    c.text_centered(u.x + u.w / 2, u.y + (u.h - 20) / 2, "Undo", Size::Medium, true, rgb(32, 36, 44));
                }
                None => c.text_centered(t.x + t.w / 2, t.y + 9, msg, Size::Small, true, rgb(255, 255, 255)),
            }
        }
        self.draw_handoff(c);
        self.draw_reminder(c);
        if self.osk.open {
            let r = self.osk_rect();
            self.osk.draw(c, r);
        }
        let menu = self.fade(Fade::AppsMenu, now).map(|a| (a, Saved::take(c, self.menu_box_padded())));
        self.draw_apps_menu(c);
        if let Some((a, saved)) = menu {
            saved.fade_in(c, a);
        }
        self.draw_hint(c);
        for (f, b) in [(Fade::DeskMenu, self.desk_menu_box()), (Fade::DockMenu, self.dock_menu_box())] {
            let saved = b.and_then(|b| self.fade(f, now).map(|a| (a, Saved::take(c, Rect::new(b.x - 30, b.y - 20, b.w + 60, b.h + 60)))));
            match f {
                Fade::DeskMenu => self.draw_desk_menu(c),
                _ => self.draw_dock_menu(c),
            }
            if let Some((a, s)) = saved {
                s.fade_in(c, a);
            }
        }
        if self.install_notice {
            self.draw_install_notice(c);
        }
        self.draw_display_trial(c);
        self.draw_screen_time(c);
        let power = self.fade(Fade::Power, now).map(|a| (a, Saved::take(c, self.main_screen())));
        self.draw_power(c);
        if let Some((a, s)) = power {
            s.fade_in(c, a);
        }
        if let Some(w) = &self.who {
            let m = self.main_screen();
            let clock = self.settings.clock_text(self.clock.0, self.clock.1);
            w.draw(c, m, &self.people, &clock);
        }
        if let Some(f) = &self.person_form {
            f.draw(c, self.main_screen());
        }
        self.draw_pin_pad(c);
        if self.show_log {
            self.on_main(c, |sub| self.draw_log(sub));
        }
        self.publish_touch_areas();
        // A screenshot: what's just been drawn (the pointer isn't part of it).
        if let Some(r) = self.shot_req.take() {
            let (x0, y0) = (r.x.clamp(0, c.w as i32), r.y.clamp(0, c.h as i32));
            let (x1, y1) = ((r.x + r.w).clamp(0, c.w as i32), (r.y + r.h).clamp(0, c.h as i32));
            let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
            if w > 0 && h > 0 {
                let mut px = Vec::with_capacity(w * h);
                for y in y0 as usize..y1 as usize {
                    px.extend(c.px[y * c.w + x0 as usize..y * c.w + x1 as usize].iter().map(|p| p | 0xFF00_0000));
                }
                self.shot_img = Some(crate::image::Image { w, h, px, opaque: true });
            }
        }
    }

    /// For touch screens (touch.rs): where a finger moving scrolls, swipes, or drags; the
    /// topmost first (menus, then windows top down: title bars drag).
    fn publish_touch_areas(&self) {
        use crate::touch::Kind;
        let mut a = Vec::new();
        if self.apps_menu.is_some() {
            let b = self.menu_box();
            a.push((b.x, b.y, b.w, b.h, Kind::Drag));
        }
        for &i in self.order_top_down().iter() {
            let win = &self.windows[i];
            if win.minimized {
                continue;
            }
            let body = win.body();
            let kind = match win.app {
                App::Photos => self.photos.touch_kind(),
                App::Settings | App::Files | App::Import | App::Music | App::Videos | App::Books | App::Mail | App::Encyclopedia | App::Guide | App::Contacts | App::Disks | App::Printers | App::Backup | App::Pdf => Kind::Scroll,
                _ => Kind::Drag,
            };
            a.push((body.x, body.y, body.w, body.h, kind));
            let r = win.rect();
            a.push((r.x, r.y, r.w, r.h, Kind::Drag));
        }
        crate::touch::set_areas(a);
    }

    /// Window indexes, the one in front first.
    fn order_top_down(&self) -> Vec<usize> {
        (0..self.windows.len()).rev().collect()
    }

    /// Save a screenshot taken while drawing, as a PNG in Photos > Screenshots.
    fn save_screenshot(&mut self, img: crate::image::Image) {
        if self.storage.library.is_none() {
            self.toast = Some((String::from("Screenshots are kept in Photos: set up Solon storage first (in Disks)"), Self::now() + 8 * HZ));
            return;
        }
        let t0 = Self::now();
        let png = crate::image::encode_png(&img);
        let (y, m, d) = crate::rtc::date();
        let (hh, mm, ss) = crate::rtc::time();
        let name = format!("Screenshot {:04}-{:02}-{:02} {:02}.{:02}.{:02}.png", y, m, d, hh, mm, ss);
        let usb = &mut self.usb;
        let saved = (|| {
            let photos = self.storage.photos_dir(usb)?;
            let dir = match self.storage.list(usb, &photos)?.into_iter().find(|e| e.is_dir && e.name == "Screenshots") {
                Some(e) => e,
                None => self.storage.mkdir_in(usb, &photos, "Screenshots")?,
            };
            let names = self.storage.names_in(usb, &dir)?;
            let name = crate::library::unique_name(&names, &name, png.len() as u64).unwrap_or_else(|| name.replace(".png", " (2).png"));
            self.storage.create_in(usb, &dir, &name, &png)
        })();
        match saved {
            Ok(e) => {
                kprintln!("screenshot: {}x{} saved as \"{}\" ({} KB, {} ms)", img.w, img.h, e.name, png.len() / 1024, (Self::now() - t0) * 1000 / HZ);
                self.toast = Some((String::from("Screenshot saved in Photos, in the Screenshots folder"), Self::now() + 5 * HZ));
                self.library_changed();
            }
            Err(e) => {
                kprintln!("screenshot: not saved: {}", e.message());
                self.toast = Some((format!("The screenshot couldn't be saved: {}", e.message()), Self::now() + 8 * HZ));
            }
        }
    }

    // ---- input --------------------------------------------------------------------------

    /// The 3D Editor's mouse: Blender works with all three buttons and with the pointer
    /// moving while none is held (G, R and S follow it). Everything over its window's body
    /// goes to it (but not its edges, which resize the window), and everything while it
    /// holds the mouse. None: not for it.
    fn editor3d_mouse(&mut self, x: i32, y: i32, buttons: u8, prev: u8, moved: bool) -> Option<bool> {
        if self.apps_menu.is_some() || self.power_menu || self.dock_menu.is_some() || self.desk_menu.is_some() || self.resize.is_some() || self.drag.is_some() {
            return None;
        }
        let i = self.index_of(App::Editor3d)?;
        if self.windows[i].minimized {
            return None;
        }
        let body = self.windows[i].body();
        let pressed = buttons & !prev != 0;
        if !self.editor3d.captured() {
            let top = self.windows.iter().rposition(|w| !w.minimized && w.rect().contains(x, y));
            if top != Some(i) || !body.contains(x, y) || (pressed && self.resize_target(x, y).is_some()) {
                return None;
            }
        }
        if !(moved || buttons != prev) {
            return None;
        }
        if pressed && self.focused() != Some(i) {
            self.raise(App::Editor3d);
        }
        let r = self.editor3d.on_mouse(x, y, buttons, prev, body, &mut self.storage, &mut self.usb);
        if self.editor3d.take_saved() {
            self.library_changed();
        }
        Some(r || pressed)
    }

    fn app_wheel(&mut self, app: App, wheel: i8, x: i32, y: i32, body: Rect) -> bool {
        self.guarded(app, |d| d.app_wheel_in(app, wheel, x, y, body)).unwrap_or(true)
    }

    fn app_wheel_in(&mut self, app: App, wheel: i8, x: i32, y: i32, body: Rect) -> bool {
        if let Some(h) = self.hosted(app) {
            return h.on_wheel(-(wheel as i32));
        }
        match app {
            App::Photos => self.photos.on_wheel(wheel, body),
            App::Import => self.import.on_wheel(wheel, body, &self.usb),
            App::Files => self.files.on_wheel(wheel, body),
            App::Disks => self.disks.on_wheel(wheel, body),
            App::Documents => self.docs.on_wheel(wheel, body),
            app if self.doc_index(app).is_some() => {
                let k = self.doc_index(app).unwrap();
                self.doc_apps[k].1.on_wheel(wheel, body)
            }
            App::Movie => self.movie.on_wheel(wheel, x, y, body),
            App::Videos => self.videos.on_wheel(wheel, body),
            App::Music => self.music.on_wheel(wheel, body),
            App::Books => {
                let a = self.books.on_wheel(wheel, body);
                self.books_action(a)
            }
            App::Encyclopedia => self.wiki.on_wheel(wheel, body),
            App::Mail => self.mail.on_wheel(wheel, body),
            App::SoundEditor => self.sound_edit.on_wheel(wheel, x, body),
            App::Viewer3d => self.viewer3d.on_wheel(wheel, x, body),
            App::Editor3d => self.editor3d.on_wheel(wheel, x, y, body),
            App::Calendar => self.calendar.on_wheel(wheel),
            App::Notes => self.notes.on_wheel(wheel, x, body),
            App::Contacts => self.contacts.on_wheel(wheel, x, body),
            App::Settings => self.settings_app.on_wheel(wheel, body, &self.settings, self.screen),
            _ => false,
        }
    }

    /// Where an app's scrolling list is, how far it scrolls and where it is now (for the
    /// scroll bar the desktop draws). None = no list to scroll right now.
    fn scroll_info(&self, app: App, body: Rect) -> Option<(Rect, i32, i32)> {
        match app {
            App::Photos => self.photos.scroll_info(body),
            App::Import => self.import.scroll_info(body, &self.usb),
            App::Files => self.files.scroll_info(body),
            App::Disks => self.disks.scroll_info(body),
            App::Documents => self.docs.scroll_info(body),
            App::Videos => self.videos.scroll_info(body),
            App::Music => self.music.scroll_info(body),
            App::Encyclopedia => self.wiki.scroll_info(body),
            App::Mail => self.mail.scroll_info(body),
            App::SoundEditor => self.sound_edit.scroll_info(body),
            App::Settings => self.settings_app.scroll_info(body, &self.settings, self.screen),
            app => self.doc_index(app).and_then(|k| self.doc_apps[k].1.scroll_info(body)),
        }
    }

    fn set_scroll(&mut self, app: App, body: Rect, v: i32) {
        match app {
            App::Photos => self.photos.set_scroll(v),
            App::Import => self.import.set_scroll(v),
            App::Files => self.files.set_scroll(v),
            App::Disks => self.disks.set_scroll(v),
            App::Documents => self.docs.set_scroll(v),
            App::Videos => self.videos.set_scroll(v),
            App::Music => self.music.set_scroll(v),
            App::Encyclopedia => self.wiki.set_scroll(v),
            App::Mail => self.mail.set_scroll(v),
            App::SoundEditor => self.sound_edit.set_scroll(v),
            App::Settings => self.settings_app.set_scroll(v),
            app => {
                if let Some(k) = self.doc_index(app) {
                    self.doc_apps[k].1.set_scroll(v, body);
                }
            }
        }
    }

    /// What the Music app asked for. True = redraw.
    fn books_action(&mut self, a: BooksAction) -> bool {
        match a {
            BooksAction::None => false,
            BooksAction::Redraw => true,
            BooksAction::SavePlaces(t) => {
                self.save_book_places(&t);
                true
            }
        }
    }

    fn save_book_places(&mut self, text: &str) {
        if self.storage.library.is_none() {
            return;
        }
        if let Err(e) = self.write_own("Books.txt", text.as_bytes()) {
            kprintln!("books: couldn't save Books.txt: {:?}", e);
        }
    }

    fn music_action(&mut self, a: MusicAction, now: u64) -> bool {
        match a {
            MusicAction::None => false,
            MusicAction::Redraw => true,
            MusicAction::Edit(src, name) => {
                let _ = now;
                self.open(App::SoundEditor);
                let mut io = crate::movieui::LibIo { storage: &mut self.storage, usb: &mut self.usb };
                self.sound_edit.open(src, name, &mut io);
                true
            }
        }
    }

    /// What the Sound Editor asked for. True = redraw.
    fn edit_action(&mut self, a: EditAction) -> bool {
        match a {
            EditAction::None => false,
            EditAction::Redraw => true,
            EditAction::WantSongs => {
                // The Music app's list of songs (looked for now if it hasn't been yet).
                if !self.music.scanned() {
                    self.music.opened(&mut self.storage, &mut self.usb);
                }
                self.sound_edit.choose_from(self.music.song_list());
                true
            }
        }
    }

    fn app_press(&mut self, app: App, x: i32, y: i32, body: Rect, now: u64) -> bool {
        self.guarded(app, |d| d.app_press_in(app, x, y, body, now)).unwrap_or(true)
    }

    fn app_press_in(&mut self, app: App, x: i32, y: i32, body: Rect, now: u64) -> bool {
        let mut redraw = false;
        if let Some((area, max, scroll)) = self.scroll_info(app, body) {
            if max > 0 && crate::scrollbar::hit(area).contains(x, y) {
                let (v, grab) = crate::scrollbar::press(area, max, scroll, y);
                self.set_scroll(app, body, v);
                self.sb_drag = Some((app, grab));
                return true;
            }
        }
        match app {
            App::Photos => {
                redraw |= self.photos.on_press(x, y, body, now);
                self.capture = true;
                redraw |= self.photo_action();
            }
            App::Import => {
                let a = self.import.on_press(x, y, body, now, &mut self.usb, &self.storage_view);
                redraw |= self.apply(a);
            }
            App::Files => {
                let a = self.files.on_press(x, y, body, now, &mut self.storage, &mut self.usb);
                redraw |= self.files_action(a, now);
            }
            App::Disks => {
                let a = self.disks.on_press(x, y, body, &self.storage, &self.usb);
                redraw |= self.disk_action(a, now);
            }
            App::Documents => {
                let a = self.docs.on_press(x, y, body, now, &mut self.storage, &mut self.usb);
                self.capture = true;
                redraw |= self.docs_action(a, now);
            }
            app if self.doc_index(app).is_some() => {
                let k = self.doc_index(app).unwrap();
                let a = self.doc_apps[k].1.on_press(x, y, body, now, &mut self.storage, &mut self.usb);
                self.capture = true;
                redraw |= self.doc_app_action(k, a, now);
            }
            App::Movie => {
                let a = self.movie.on_press(x, y, body, now, &mut self.storage, &mut self.usb);
                self.capture = true;
                redraw |= self.movie_action(a, now);
            }
            App::Videos => {
                let a = self.videos.on_press(x, y, body, now, &mut self.storage, &mut self.usb);
                self.capture = true;
                redraw |= matches!(a, VideosAction::Redraw);
            }
            App::Music => {
                let a = self.music.on_press(x, y, body, now, &mut self.storage, &mut self.usb);
                self.capture = true;
                redraw |= self.music_action(a, now);
            }
            App::Books => {
                let a = self.books.on_press(x, y, body, &mut self.storage, &mut self.usb);
                redraw |= self.books_action(a);
            }
            App::Encyclopedia => {
                let a = self.wiki.on_press(x, y, body, &mut self.storage, &mut self.usb);
                redraw |= matches!(a, WikiAction::Redraw);
            }
            App::Mail => {
                let a = self.mail.on_press(x, y, body, &mut self.storage, &mut self.usb);
                redraw |= matches!(a, MailAction::Redraw);
            }
            App::Guide => {
                let a = self.guide.on_press(x, y, body);
                redraw |= self.guide_action(a);
            }
            App::SoundEditor => {
                let a = self.sound_edit.on_press(x, y, body, now, &mut self.storage, &mut self.usb);
                self.capture = true;
                redraw |= self.edit_action(a);
            }
            App::Printers => {
                let v = self.printer_views();
                let s = scan_view_of(&self.scan);
                let n = self.net_view();
                let a = self.printers_app.on_press(x, y, body, &v, s.as_ref(), &n);
                redraw |= self.printers_action(a, now);
            }
            App::Calculator => {
                redraw |= self.calculator.on_press(x, y, body, false);
                self.capture = true;
            }
            App::Lab => {
                redraw |= self.lab.on_press(x, y, body, Self::now());
                self.capture = true;
            }
            App::Viewer3d => {
                redraw |= self.viewer3d.on_press(x, y, body, &mut self.storage, &mut self.usb);
                self.capture = true;
                // Its Edit button: the solid or model goes to the 3D Editor.
                if let Some(what) = self.viewer3d.take_edit() {
                    self.open(App::Editor3d);
                    self.editor3d.take_from_viewer(what, &mut self.storage, &mut self.usb);
                    self.capture = false;
                    redraw = true;
                }
            }
            App::Calendar => {
                let a = self.calendar.on_press(x, y, body, now);
                redraw |= self.cal_action(a);
            }
            App::Clock => {
                let a = self.clock_app.on_press(x, y, body, now);
                redraw |= self.clock_action(a);
            }
            App::Notes => match self.notes.on_press(x, y, body, now) {
                crate::notes::NotesAction::None => {}
                crate::notes::NotesAction::Redraw => redraw = true,
                crate::notes::NotesAction::Toast(m) => {
                    self.toast = Some((m, now + 4 * HZ));
                    redraw = true;
                }
            },
            App::Recorder => {
                let a = self.recorder.on_press(x, y, body, now);
                redraw |= self.recorder_action(a);
            }
            App::Camera => {
                let a = self.camera.on_press(x, y, body, now);
                redraw |= self.camera_action(a);
            }
            App::Studio => {
                let a = self.studio.on_press(x, y, body);
                self.capture = true;
                redraw |= matches!(a, crate::studio::StudioAction::Redraw);
            }
            App::Contacts => {
                let a = self.contacts.on_press(x, y, body);
                redraw |= self.contacts_action(a);
            }
            App::PhotoFrame => match self.frame_app.on_press(x, y, body, &self.settings) {
                crate::frame::FrameAction::None => {}
                crate::frame::FrameAction::Change(n) => {
                    self.apply_settings(n);
                    redraw = true;
                }
                crate::frame::FrameAction::Start => {
                    self.start_slideshow(true);
                    return true;
                }
            },
            App::Backup => {
                let a = self.backup.on_press(x, y, body, &mut self.storage, &mut self.usb);
                redraw |= self.backup_action(a, now);
            }
            app if app.game().is_some() => {
                redraw |= self.games[app.game().unwrap()].on_press(x, y, body, false);
                self.capture = true;
            }
            App::Settings => {
                let screen = self.screen;
                match self.settings_app.on_press(x, y, body, &self.settings, screen) {
                    SettingsAction::None => {}
                    SettingsAction::Redraw => redraw = true,
                    SettingsAction::Change(n) => {
                        self.apply_settings(n);
                        redraw = true;
                    }
                    SettingsAction::SetClock { y, mo, d, h, mi } => {
                        crate::rtc::set(y, mo, d, h, mi);
                        self.date = (y, mo, d);
                        self.clock = (h, mi);
                        // Whether that's summer or winter time is worked out afresh.
                        let mut s = self.settings;
                        s.dst_on = None;
                        self.apply_settings(s);
                        self.toast = Some((String::from("Clock set"), now + 3 * HZ));
                        redraw = true;
                    }
                    SettingsAction::Screensaver => {
                        self.open(App::PhotoFrame);
                        redraw = true;
                    }
                    SettingsAction::Recorder => {
                        self.open(App::Recorder);
                        redraw = true;
                    }
                    SettingsAction::Brightness(p) => {
                        kprintln!("backlight: {}%", p);
                        redraw = true;
                    }
                    SettingsAction::KidsPin { then_on } => {
                        self.pin_pad = Some(PinPad::new(PinFor::Choose { then_on }));
                        redraw = true;
                    }
                    SettingsAction::People(a) => {
                        self.people_action(a);
                        redraw = true;
                    }
                    SettingsAction::TrySpeech => {
                        crate::speak::say(crate::speak::SAMPLE, "Hello. This is how Solon reads books, the encyclopedia and your documents aloud.");
                        redraw = true;
                    }
                    SettingsAction::TestSound(key) => {
                        crate::hda::test(key);
                        redraw = true;
                    }
                    SettingsAction::Resolution(Some(m)) if crate::display::change_for(m) != crate::display::Change::Restart => {
                        // At once: the card switches, or the desktop is scaled to the screen.
                        let boot = crate::display::INFO.lock().as_ref().map(|i| i.boot).unwrap_or((0, 0));
                        let mut n = self.settings;
                        n.resolution = if m == boot { (0, 0) } else { m };
                        if !n.size_fits(n.size, m.0 as usize, m.1 as usize) {
                            n.size = 0;
                        }
                        kprintln!("display: {}x{} ({:?})", m.0, m.1, crate::display::change_for(m));
                        self.apply_settings(n);
                        self.toast = Some((format!("Resolution {} x {}", m.0, m.1), now + 3 * HZ));
                        redraw = true;
                    }
                    SettingsAction::Resolution(m) => {
                        redraw = true;
                        match self.try_resolution(m) {
                            Ok(()) => self.request = Some(PowerRequest::Restart),
                            Err(e) => {
                                kprintln!("display: {}", e);
                                self.toast = Some((format!("Couldn't change the resolution: {}", e), now + 8 * HZ));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        redraw
    }

    fn movie_action(&mut self, a: MovieAction, now: u64) -> bool {
        match a {
            MovieAction::None => false,
            MovieAction::Redraw => true,
            MovieAction::Toast(msg) => {
                self.toast = Some((msg, now + 5 * HZ));
                true
            }
        }
    }

    /// A key for an app. None = the app didn't want it.
    fn app_key(&mut self, app: App, sc: u8, body: Rect) -> Option<bool> {
        self.guarded(app, |d| d.app_key_in(app, sc, body)).unwrap_or(Some(true))
    }

    fn app_key_in(&mut self, app: App, sc: u8, body: Rect) -> Option<bool> {
        match app {
            App::Photos => self.photos.on_key(sc, body).map(|r| r | self.photo_action()),
            App::Import => self.import.on_key(sc, body, &mut self.usb, &self.storage_view).map(|a| self.apply(a)),
            App::Files => self.files.on_key(sc, body, &mut self.storage, &mut self.usb).map(|a| self.files_action(a, Self::now())),
            App::Disks => self.disks.on_key(sc).map(|a| self.disk_action(a, Self::now())),
            App::Documents => self.docs.on_key(sc, body, &mut self.storage, &mut self.usb).map(|a| self.docs_action(a, Self::now())),
            app if self.doc_index(app).is_some() => {
                let k = self.doc_index(app).unwrap();
                let a = self.doc_apps[k].1.on_key(sc, body, &mut self.storage, &mut self.usb)?;
                Some(self.doc_app_action(k, a, Self::now()))
            }
            App::Movie => self.movie.on_key(sc).map(|a| self.movie_action(a, Self::now())),
            App::Videos => self.videos.on_key(sc).map(|a| matches!(a, VideosAction::Redraw)),
            App::Music => Some(self.music.on_key(sc, &mut self.storage, &mut self.usb)),
            App::Editor3d => self.editor3d.on_key(sc),
            App::Books => self.books.on_key(sc).map(|a| self.books_action(a)),
            App::Encyclopedia => self.wiki.on_key(sc, &mut self.storage, &mut self.usb).map(|a| matches!(a, WikiAction::Redraw)),
            App::Mail => self.mail.on_key(sc, &mut self.storage, &mut self.usb).map(|a| matches!(a, MailAction::Redraw)),
            App::Guide => {
                let a = self.guide.on_key(sc);
                Some(self.guide_action(a))
            }
            App::SoundEditor => {
                let a = self.sound_edit.on_key(sc, &mut self.storage, &mut self.usb);
                Some(self.edit_action(a))
            }
            App::Calculator => self.calculator.on_key(sc),
            App::Printers => {
                let nv = self.net_view();
                match self.printers_app.wifi_key(sc, &nv) {
                    Some(a) => Some(self.printers_action(a, Self::now())),
                    None => {
                        let n = self.printer_views().len();
                        self.printers_app.on_key(sc, n)
                    }
                }
            }
            App::Calendar => self.calendar.on_key(sc).map(|a| self.cal_action(a)),
            App::Clock => self.clock_app.on_key(sc, Self::now()).map(|a| self.clock_action(a)),
            App::Notes => self.notes.on_key(sc, body, Self::now()),
            App::Contacts => self.contacts.on_key(sc, body).map(|a| self.contacts_action(a)),
            App::Recorder => self.recorder.on_key(sc, Self::now()).map(|a| self.recorder_action(a)),
            App::Camera => self.camera.on_key(sc, Self::now()).map(|a| self.camera_action(a)),
            App::Studio => self.studio.on_key(sc).map(|a| matches!(a, crate::studio::StudioAction::Redraw)),
            App::Settings if self.settings_app.on_key(sc) => Some(true),
            App::Backup => self.backup.on_key(sc, &mut self.storage, &mut self.usb).map(|a| self.backup_action(a, Self::now())),
            app if app.game().is_some() => self.games[app.game().unwrap()].on_key(sc),
            _ => None,
        }
    }

    /// Returns true if the screen needs redrawing.
    pub fn on_mouse(&mut self, x: i32, y: i32, buttons: u8, prev: u8, wheel: i8, now: u64) -> bool {
        if self.apps_menu.is_none() && !self.menu_find.is_empty() {
            self.menu_find.clear();
            self.find_hits.clear();
            self.find_index = None;
        }
        let pressed = buttons & 1 != 0 && prev & 1 == 0;
        let released = buttons & 1 == 0 && prev & 1 != 0;
        // A wobble while the button is down isn't a drag: the click stays where it began
        // until the pointer has moved further than that.
        let (x, y) = if pressed {
            self.press_at = Some((x, y));
            (x, y)
        } else if buttons & 1 != 0 || released {
            match self.press_at {
                Some((px, py)) if (x - px).abs().max((y - py).abs()) <= crate::clicks::slop() => {
                    if released {
                        self.press_at = None;
                    }
                    (px, py)
                }
                _ => {
                    self.press_at = None;
                    (x, y)
                }
            }
        } else {
            (x, y)
        };
        let mut redraw = false;
        if self.asleep {
            // A click wakes it (a mouse that's nudged doesn't).
            if buttons != 0 && prev == 0 {
                self.wake("a click");
                self.pointer = (x, y);
                return true;
            }
            return false;
        }

        let moved = (x, y) != self.pointer;
        self.pointer = (x, y);
        if moved && buttons == 0 {
            // Which taskbar item the pointer is on: highlighted, with its name above it.
            let hover = if self.apps_menu.is_none() { self.dock_item_at(x, y).map(|(i, _)| i) } else { None };
            if hover != self.dock_hover {
                self.dock_hover = hover;
                redraw = true;
            }
            // In the Applications menu, the app the pointer is on is the chosen one (its line
            // along the bottom says what it's for).
            if let Some(sel) = self.apps_menu {
                let apps = self.menu_entries().len();
                let hover = (0..apps).find(|&i| self.menu_item(i).contains(x, y)).or_else(|| (0..self.find_area().3).find(|&k| self.find_item(k).contains(x, y)).map(|k| apps + k));
                if let Some(i) = hover {
                    if i != sel {
                        self.apps_menu = Some(i);
                        redraw = true;
                    }
                }
            }
        }
        if moved || buttons != prev || wheel != 0 {
            if self.slideshow.is_some() {
                // Not straight after starting it (the click on Start).
                if Self::now() > self.last_input + HZ && (moved || pressed || wheel != 0) {
                    self.end_slideshow();
                    return true;
                }
                return false;
            }
            self.last_input = now;
        }
        if self.videos.fullscreen() && !self.screen_off {
            let full = self.main_screen();
            let released = buttons & 1 == 0 && prev & 1 != 0;
            let mut redraw = moved && self.videos.on_move();
            if wheel != 0 {
                redraw |= self.videos.on_wheel(wheel, full);
            }
            if pressed {
                let a = self.videos.on_press(x, y, full, now, &mut self.storage, &mut self.usb);
                self.capture = true;
                redraw |= matches!(a, VideosAction::Redraw);
            } else if released && self.capture {
                self.capture = false;
                redraw |= self.videos.on_release();
            } else if buttons & 1 != 0 && self.capture {
                redraw |= self.videos.on_drag(x, y, full);
            }
            // Leaving full screen (Back or Exit full) shows the desktop again.
            return redraw || !self.videos.fullscreen();
        }
        if self.screen_off {
            // Any mouse movement or click wakes the screen.
            self.screen_off = false;
            kprintln!("power: screen on");
            return true;
        }

        // "Who's using the computer?", or a person's name and picture: nothing else till
        // they're done.
        if self.who.is_some() || self.person_form.is_some() {
            if pressed {
                if self.pin_pad.is_some() {
                    self.pin_click(x, y);
                } else {
                    self.people_click(x, y);
                }
                return true;
            }
            return redraw;
        }
        // A break or bedtime covers everything: only its grown-ups' button (and the PIN pad).
        if self.screen_time_shown() {
            if pressed {
                if self.pin_pad.is_some() {
                    self.pin_click(x, y);
                } else if self.screen_time_button().contains(x, y) {
                    self.pin_pad = Some(PinPad::new(if self.bed_since.is_some() { PinFor::Bedtime } else { PinFor::SkipBreak }));
                }
            }
            return true;
        }
        // The notice's Undo (after deleting something).
        if pressed && matches!(self.toast_rects(), Some((_, Some(u))) if u.contains(x, y)) {
            self.undo_recycle();
            return true;
        }
        // Any click puts away a guide's "Show me" ring.
        if pressed && self.hint.take().is_some() {
            redraw = true;
        }
        // The reading-aloud bar sits above everything but menus.
        if pressed && self.apps_menu.is_none() && !self.power_menu && self.reading_click(x, y) {
            return true;
        }
        // A click stops a glide where it is.
        if pressed {
            self.glide = None;
        }
        // The wheel scrolls whichever window is under the pointer: the app moves its list as
        // it always has, then the list is put back where it was shown and glides there (a
        // spring: a second turn of the wheel before it arrives carries on from where it is,
        // going faster).
        if wheel != 0 && self.apps_menu.is_none() {
            if let Some(i) = self.windows.iter().rposition(|w| !w.minimized && w.rect().contains(x, y)) {
                let (app, body) = (self.windows[i].app, self.windows[i].body());
                let before = self.scroll_info(app, body).map(|s| s.2);
                redraw |= self.app_wheel(app, wheel, x, y, body);
                if let (Some(old), Some((_, max, new))) = (before, self.scroll_info(app, body)) {
                    if new != old {
                        let (from, speed, to) = match self.glide {
                            Some((a, t, s, _)) if a == app => (s.value, s.velocity, t + (new - old)),
                            _ => (old as f32, 0.0, new),
                        };
                        let mut s = crate::math::motion::Spring::new(from, 0.22);
                        s.velocity = speed;
                        self.set_scroll(app, body, libm::roundf(from) as i32);
                        self.glide = Some((app, to.clamp(0, max.max(0)), s, now));
                    }
                }
            }
        }


        // Right button: games use it (flags in Mines), editors show spelling suggestions.
        let rpressed = buttons & 2 != 0 && prev & 2 == 0;
        if rpressed && self.apps_menu.is_none() && !self.power_menu && !self.install_notice && !self.settings.kids {
            // On a taskbar: its menu of personal options.
            if let Some(k) = self.dock_strip_at(x, y) {
                if self.dock_layout_on(self.screens[k]).0.contains(x, y) {
                    self.here = k;
                    self.dock_menu = Some((x, y, None));
                    self.desk_menu = None;
                    return true;
                }
            }
            if self.dock_menu.take().is_some() {
                redraw = true;
            }
            let on_window = self.windows.iter().any(|w| !w.minimized && w.rect().contains(x, y));
            if !on_window && self.work_on(self.screen_at(x, y)).contains(x, y) {
                self.desk_menu = Some((x, y, None));
                return true;
            }
            if self.desk_menu.take().is_some() {
                redraw = true;
            }
        }
        // The pointer over the taskbar's menu highlights an item.
        if moved && self.dock_menu.is_some() {
            let hover = (0..self.dock_menu_items().len()).find(|&i| self.dock_menu_item(i).contains(x, y));
            if let Some(m) = &mut self.dock_menu {
                if m.2 != hover {
                    m.2 = hover;
                    redraw = true;
                }
            }
        }
        // The pointer over the desktop menu highlights an item.
        if moved && self.desk_menu.is_some() {
            let hover = (0..Self::DESK_MENU.len()).find(|&i| self.desk_menu_item(i).contains(x, y));
            if let Some(m) = &mut self.desk_menu {
                if m.2 != hover {
                    m.2 = hover;
                    redraw = true;
                }
            }
        }
        if rpressed && self.apps_menu.is_none() {
            if let Some(i) = self.windows.iter().rposition(|w| !w.minimized && w.rect().contains(x, y)) {
                let (app, body) = (self.windows[i].app, self.windows[i].body());
                if let Some(g) = app.game() {
                    if body.contains(x, y) {
                        self.raise(app);
                        return true | self.games[g].on_press(x, y, body, true);
                    }
                }
                if let Some(k) = self.doc_index(app) {
                    if body.contains(x, y) {
                        self.raise(app);
                        let a = self.doc_apps[k].1.on_right_press(x, y, body, &mut self.storage, &mut self.usb);
                        return true | self.doc_app_action(k, a, now);
                    }
                }
                // Spreadsheets: the cell menu (cut, copy, paste, rows and columns).
                if app == App::Documents && body.contains(x, y) {
                    self.raise(app);
                    let a = self.docs.on_right_press(x, y, body, &mut self.storage, &mut self.usb);
                    return true | self.docs_action(a, now);
                }
                // Music: a song's menu (Play next, Add to a playlist).
                if app == App::Music && body.contains(x, y) {
                    self.raise(app);
                    return self.music.on_right_press(x, y, body);
                }
            }
        }
        // The 3D Editor takes every button and the pointer's movement with none held.
        if let Some(r) = self.editor3d_mouse(x, y, buttons, prev, moved) {
            return redraw | r;
        }
        // A press inside Photos/Documents keeps getting moves until release (editor drags).
        if let Some((app, grab)) = self.sb_drag {
            if released || buttons & 1 == 0 {
                self.sb_drag = None;
                return true;
            }
            if let Some(i) = self.index_of(app) {
                let body = self.windows[i].body();
                if let Some((area, max, _)) = self.scroll_info(app, body) {
                    let v = crate::scrollbar::drag_to(area, max, y, grab);
                    self.set_scroll(app, body, v);
                    return true;
                }
            }
            self.sb_drag = None;
            return redraw;
        }
        if self.capture {
            if let Some(i) = self.focused() {
                let (app, body) = (self.windows[i].app, self.windows[i].body());
                if released {
                    self.capture = false;
                    return redraw | match app {
                        App::Documents => self.docs.on_release(),
                        app if self.doc_index(app).is_some() => {
                            let k = self.doc_index(app).unwrap();
                            self.doc_apps[k].1.on_release()
                        }
                        App::Movie => self.movie.on_release(),
                        App::Studio => self.studio.on_release(),
                        App::Videos => self.videos.on_release(),
                        App::Music => self.music.on_release(&mut self.storage, &mut self.usb),
                        App::SoundEditor => self.sound_edit.on_release(),
                        App::Calculator => self.calculator.on_release(x, y, body),
                        App::Viewer3d => self.viewer3d.on_release(),
                        App::Lab => self.lab.on_release(),
                        app if app.game().is_some() => self.games[app.game().unwrap()].on_release(x, y, body),
                        _ => self.photos.on_release(),
                    };
                }
                if buttons & 1 != 0 {
                    return redraw | match app {
                        App::Documents => self.docs.on_drag(x, y, body),
                        app if self.doc_index(app).is_some() => {
                            let k = self.doc_index(app).unwrap();
                            self.doc_apps[k].1.on_drag(x, y, body)
                        }
                        App::Movie => self.movie.on_drag(x, y, body),
                        App::Studio => self.studio.on_drag(x, y, body),
                        App::Videos => self.videos.on_drag(x, y, body),
                        App::Music => self.music.on_drag(x, y, body),
                        App::SoundEditor => self.sound_edit.on_drag(x, y, body),
                        App::Viewer3d => self.viewer3d.on_drag(x, y, body),
                        App::Lab => self.lab.on_drag(x, y, body, Self::now()),
                        App::Calculator => self.calculator.on_drag(x, y, body),
                        app if app.game().is_some() => self.games[app.game().unwrap()].on_drag(x, y, body),
                        _ => self.photos.on_drag(x, y, body),
                    };
                }
            }
            self.capture = false;
        }

        // Resizing a window: its edges follow the pointer until the button comes up.
        if let Some(rz) = self.resize {
            if released || buttons & 1 == 0 {
                self.resize = None;
                kprintln!("solon: {} resized to {}x{}", rz.app.name(), self.index_of(rz.app).map(|i| self.windows[i].w).unwrap_or(0), self.index_of(rz.app).map(|i| self.windows[i].h).unwrap_or(0));
                return true;
            }
            if moved {
                self.apply_resize(rz, x, y);
                return true;
            }
            return redraw;
        }
        if let Some((app, ox, oy)) = self.drag {
            if released {
                self.drag = None;
                return redraw;
            }
            // Anywhere on the desktop, the title bar on the screen under the pointer (above
            // the taskbar on the main one).
            let work = self.work_on(self.screen_at(x, y));
            let full_w = self.w;
            if let Some(i) = self.index_of(app) {
                let win = &mut self.windows[i];
                // At least 200 pixels stay on the desktop, so it can't be lost off an edge.
                win.x = (x - ox).clamp(-win.w + 200, full_w - 200);
                win.y = (y - oy).clamp(work.y, work.y + work.h - TITLE_H);
                return true;
            }
        }

        if !pressed {
            // (The photo editor's brush follows the pointer.)
            if moved && self.photos.editing() {
                if let Some(i) = self.focused().filter(|&i| self.windows[i].app == App::Photos) {
                    let body = self.windows[i].body();
                    redraw |= self.photos.on_hover(x, y, body);
                }
            }
            return redraw;
        }
        kprintln!("solon: click at {},{}", x, y);
        self.studio.clicked(x, y);
        if let Some(k) = self.screens.iter().position(|r| r.contains(x, y)) {
            self.here = k;
        }
        if !self.reminders.is_empty() {
            let (ok, later) = self.reminder_buttons();
            if ok.contains(x, y) || later.contains(x, y) {
                let r = self.reminders.remove(0);
                if later.contains(x, y) {
                    let (h, m) = self.clock;
                    self.snoozed.push((crate::calendar::abs_minutes(self.date, h, m) + 10, r));
                }
                return true;
            }
            if self.reminder_box().contains(x, y) {
                return true;
            }
        }
        if self.display_trial.is_some() {
            let (keep, back) = self.trial_buttons();
            if keep.contains(x, y) {
                self.end_display_trial(true);
            } else if back.contains(x, y) {
                self.end_display_trial(false);
            }
            return true;
        }
        if self.install_notice {
            let (open, later) = (self.notice_open(), self.notice_later());
            if open.contains(x, y) || later.contains(x, y) {
                self.dismiss_install_notice(open.contains(x, y));
            }
            return true;
        }
        if self.dock_menu.is_some() {
            let items = self.dock_menu_items();
            let picked = (0..items.len()).find(|&i| self.dock_menu_item(i).contains(x, y));
            let inside = self.dock_menu_box().is_some_and(|b| b.contains(x, y));
            self.dock_menu = None;
            if let Some(i) = picked {
                let mut n = self.settings;
                match items[i].1 {
                    DockOpt::Every => n.dock_all = !n.dock_all,
                    DockOpt::Date => n.show_date = !n.show_date,
                    DockOpt::Clock24 => n.clock24 = !n.clock24,
                    DockOpt::Sound => self.open_settings(Page::Sound, false),
                    DockOpt::Screens => self.open_settings(Page::Display, false),
                    DockOpt::Gather => self.gather(),
                }
                if n != self.settings {
                    self.apply_settings(n);
                }
            }
            if inside || picked.is_some() {
                return true;
            }
            redraw = true;
        }
        if self.desk_menu.is_some() {
            let picked = (0..Self::DESK_MENU.len()).find(|&i| self.desk_menu_item(i).contains(x, y));
            let inside = self.desk_menu_box().is_some_and(|b| b.contains(x, y));
            self.desk_menu = None;
            if let Some(i) = picked {
                let (_, page, bg) = Self::DESK_MENU[i];
                self.open_settings(page, bg);
            }
            if inside || picked.is_some() {
                return true;
            }
            redraw = true;
        }
        if self.pin_pad.is_some() {
            self.pin_click(x, y);
            return true;
        }
        // The on-screen keyboard: its keys go to the window in front, as typed ones do.
        if self.osk.open && self.apps_menu.is_none() && self.osk_rect().contains(x, y) {
            let r = self.osk_rect();
            match self.osk.press(x, y, r) {
                crate::osk::OskAction::Keys(keys) => {
                    for sc in keys {
                        crate::ps2::inject(crate::ps2::Event::Key(sc));
                    }
                }
                crate::osk::OskAction::None | crate::osk::OskAction::Redraw | crate::osk::OskAction::Hide => {}
            }
            return true;
        }
        if let Some(r) = self.handoff_click(x, y, now) {
            return r;
        }
        if let Some(r) = self.power_click(x, y) {
            self.apps_menu = None;
            return r;
        }

        // Applications menu and dock.
        let shown_folder = if self.apps_menu.is_some() { self.folder } else { None };
        if self.apps_menu.is_some() {
            let entries = self.menu_entries();
            if let Some(i) = (0..entries.len()).find(|&i| self.menu_item(i).contains(x, y)) {
                self.activate(entries[i]);
                return true;
            }
            if let Some(k) = (0..self.find_area().3).find(|&k| self.find_item(k).contains(x, y)) {
                let h = self.find_hits[k].clone();
                return self.open_hit(h);
            }
            let on_menu = self.menu_box().contains(x, y);
            let on_button = self.apps_button().contains(x, y);
            self.apps_menu = None;
            self.folder = None;
            if on_menu || on_button {
                return true;
            }
            redraw = true;
        } else if self.apps_button().contains(x, y) {
            self.apps_menu = Some(0);
            self.folder = None;
            return true;
        }
        if self.dock_strip_at(x, y).is_some() {
            let (_, items) = self.dock_layout();
            match items.into_iter().find(|(_, b)| b.contains(x, y)).map(|(it, _)| it) {
                Some(DockItem::Entry(MenuEntry::App(app))) => {
                    if !self.is_open(app) {
                        self.open(app);
                    } else if self.focused_app() == Some(app) {
                        if let Some(i) = self.index_of(app) {
                            self.windows[i].minimized = true;
                            self.capture = false;
                        }
                    } else {
                        self.raise(app);
                    }
                }
                Some(DockItem::Entry(MenuEntry::Folder(f))) if shown_folder != Some(f) => {
                    self.folder = Some(f);
                    self.apps_menu = Some(0);
                }
                Some(DockItem::Battery) => self.open_settings(Page::ThisPc, false),
                Some(DockItem::Gather) => self.gather(),
                Some(DockItem::Keyboard) => self.osk.open = !self.osk.open,
                Some(DockItem::Lock) => self.pin_pad = Some(PinPad::new(PinFor::Unlock)),
                None => {
                    // The clock and date open the Calendar.
                    let (dock, items) = self.dock_layout();
                    let px = items.last().map(|i| i.1.x).unwrap_or(dock.x + dock.w);
                    let cx = px - 10 - self.dock_clock_w();
                    if x >= cx - 4 && x < px - 4 && dock.contains(x, y) {
                        self.open(App::Calendar);
                    }
                }
                _ => {}
            }
            return true;
        }

        // The backup reminder on the desktop.
        if !self.windows.iter().any(|w| !w.minimized && (w.restore.is_some() || w.rect().contains(x, y))) {
            if matches!(self.backup_nudge(), Some((_, b)) if b.contains(x, y)) {
                self.open(App::Backup);
                return true;
            }
            if let Some((r, _)) = self.carry_on().into_iter().find(|(_, b)| b.contains(x, y)) {
                return self.open_recent(r);
            }
        }

        // A window's edge or corner: drag it to change the window's size.
        if let Some((app, edges)) = self.resize_target(x, y) {
            if self.focused_app() != Some(app) {
                self.raise(app);
            }
            if let Some(i) = self.index_of(app) {
                self.resize = Some(Resize { app, edges, start: self.windows[i].rect(), from: (x, y) });
            }
            return true;
        }
        // Windows, top first.
        let Some(i) = self.windows.iter().rposition(|w| !w.minimized && w.rect().contains(x, y)) else { return redraw };
        let app = self.windows[i].app;
        if self.focused_app() != Some(app) {
            self.raise(app);
            redraw = true;
        }
        let i = self.index_of(app).unwrap();
        let win = &self.windows[i];
        if win.close_box().contains(x, y) {
            self.close_app(app);
            return true;
        }
        if win.max_box().contains(x, y) {
            let max = win.restore.is_none();
            self.set_maximized(app, max);
            return true;
        }
        if win.min_box().contains(x, y) {
            self.windows[i].minimized = true;
            return true;
        }
        if win.title_bar().contains(x, y) {
            let double = matches!(self.last_title, Some((a, t)) if a == app && crate::clicks::double(t, now));
            self.last_title = Some((app, now));
            if double {
                let max = win.restore.is_none();
                self.set_maximized(app, max);
                self.last_title = None;
                return true;
            }
            if win.restore.is_none() {
                self.drag = Some((app, x - win.x, y - win.y));
            }
            return redraw;
        }
        let body = win.body();
        if body.contains(x, y) {
            redraw |= self.app_press(app, x, y, body, now);
        }
        redraw
    }

    /// Scancode set 1. Returns true if the screen needs redrawing.
    pub fn on_key(&mut self, sc: u8) -> bool {
        self.last_input = Self::now();
        // (What was typed in the Applications menu goes when it closes.)
        if self.apps_menu.is_none() && !self.menu_find.is_empty() {
            self.menu_find.clear();
            self.find_hits.clear();
            self.find_index = None;
        }
        match sc {
            // Alt and Shift together (either pressed while the other is held): the other
            // keyboard layout, where two are chosen in Settings.
            0x38 | 0x2A | 0x36 if !self.ctrl_held && (if sc == 0x38 { self.shift_held } else { self.alt_held }) => {
                if sc == 0x38 {
                    self.alt_held = true;
                } else {
                    self.shift_held = true;
                }
                if let Some(name) = crate::keys::switch_layout() {
                    kprintln!("keys: layout {}", name);
                    self.toast = Some((format!("Keyboard: {}", name), Self::now() + 2 * HZ));
                    return true;
                }
            }
            0x2A | 0x36 => self.shift_held = true,
            0xAA | 0xB6 => self.shift_held = false,
            0x38 => self.alt_held = true,
            0xB8 => self.alt_held = false,
            0x1D => self.ctrl_held = true,
            0x9D => self.ctrl_held = false,
            // Ctrl+Alt+R (or Windows+Alt+R): start or stop recording, from anywhere; Ctrl+Alt+P
            // pauses (the Recording Studio).
            0x13 if self.alt_held && (self.ctrl_held || self.win_down) && !self.asleep => {
                if self.studio.recording() || self.is_open(App::Studio) {
                    self.studio.toggle_record();
                } else {
                    self.studio.start_soon();
                    self.open(App::Studio);
                    if let Some(i) = self.index_of(App::Studio) {
                        self.windows[i].minimized = true;
                    }
                }
                return true;
            }
            0x19 if self.alt_held && (self.ctrl_held || self.win_down) && self.studio.recording() => {
                self.studio.toggle_pause();
                return true;
            }
            // Print Screen: a picture of the whole desktop; with Alt, of the window in front.
            0x54 if !self.asleep && !self.screen_off => {
                let front = self.focused().map(|i| self.windows[i].rect()).filter(|_| self.alt_held);
                self.shot_req = Some(front.unwrap_or(Rect::new(0, 0, self.w, self.h)));
                // (A video on the overlay plane is drawn into the picture for the shot.)
                crate::intel::overlay_hold();
                return true;
            }
            0xD4 => return false,
            _ => {}
        }
        if self.asleep {
            if sc & 0x80 == 0 && sc != 0xE0 {
                self.wake("a key");
            }
            return true;
        }
        if (self.who.is_some() || self.person_form.is_some()) && self.pin_pad.is_none() {
            return self.people_key(sc);
        }
        // The Windows key with + or - zooms the magnifier in or out (Esc turns it off).
        match sc {
            0x5B | 0x5C => self.win_down = true,
            0xDB | 0xDC => self.win_down = false,
            0x0D | 0x4E | 0x0C | 0x4A | 0x01 if self.win_down => {
                let mut s = self.settings;
                let last = settings::MAGNIFIER.len() - 1;
                s.magnifier = match sc {
                    0x0D | 0x4E => (s.magnifier + 1).min(last),
                    0x01 => 0,
                    _ => s.magnifier.saturating_sub(1),
                };
                if s != self.settings {
                    kprintln!("magnifier: {}", settings::MAGNIFIER[s.magnifier].0);
                    self.apply_settings(s);
                }
                return true;
            }
            _ => {}
        }
        // A reminder showing: Enter or Esc puts it away.
        if !self.reminders.is_empty() && matches!(sc, 0x1C | 0x01) {
            self.reminders.remove(0);
            return true;
        }
        if let Some(ss) = &mut self.slideshow {
            if sc & 0x80 != 0 {
                return false;
            }
            if ss.manual && sc == 0x4D {
                ss.skip(Self::now());
                return true;
            }
            self.end_slideshow();
            return true;
        }
        if self.videos.fullscreen() {
            return self.videos.on_key(sc).is_some_and(|a| matches!(a, VideosAction::Redraw));
        }
        if self.display_trial.is_some() && sc & 0x80 == 0 {
            match sc {
                0x1C => self.end_display_trial(true),
                0x01 => self.end_display_trial(false),
                _ => return false,
            }
            return true;
        }
        if self.pin_pad.is_some() {
            if sc & 0x80 == 0 {
                let key = match sc {
                    0x02..=0x0A => Some(char::from(b'1' + sc - 0x02)),
                    0x0B => Some('0'),
                    0x0E => Some('<'),
                    0x01 => Some('x'),
                    _ => None,
                };
                if let Some(k) = key {
                    self.pin_key(k);
                }
            }
            return true;
        }
        if self.screen_time_shown() {
            return false;
        }
        if self.install_notice && sc & 0x80 == 0 {
            match sc {
                0x1C => self.dismiss_install_notice(true),
                0x01 => self.dismiss_install_notice(false),
                _ => return false,
            }
            return true;
        }
        if sc == 0x58 {
            // F12: diagnostics (kernel log)
            self.show_log = !self.show_log;
            self.log_scroll = 0;
            return true;
        }
        if self.show_log {
            let page = ((self.main_screen().h - 90) / 18).max(1) as usize;
            match sc {
                0x01 => self.show_log = false,
                0x48 => self.log_scroll += 1,
                0x50 => self.log_scroll = self.log_scroll.saturating_sub(1),
                0x49 => self.log_scroll += page - 1,
                0x51 => self.log_scroll = self.log_scroll.saturating_sub(page - 1),
                0x47 => self.log_scroll = usize::MAX / 2,
                0x4F => self.log_scroll = 0,
                0x1F => self.save_diagnostics(),
                0x14 => {
                    // T: the NVIDIA driver's channel test (stage 3b).
                    let msg = crate::nvidia::channel_test();
                    kprintln!("diagnostics: {}", msg);
                    self.toast = Some((msg, Self::now() + 10 * HZ));
                }
                0x26 if crate::nvidia::present() || crate::intel::waiting().is_some() => {
                    // L: light the second monitor (the NVIDIA driver's stage 3c, or Intel's).
                    let msg = crate::display::light_waiting();
                    kprintln!("diagnostics: {}", msg);
                    self.toast = Some((msg, Self::now() + 15 * HZ));
                }
                _ => return false,
            }
            return true;
        }
        if self.screen_off {
            if sc & 0x80 == 0 {
                self.screen_off = false;
                kprintln!("power: screen on");
            }
            return true;
        }
        if let Some(req) = self.confirm {
            match sc {
                0x01 => self.confirm = None,
                0x1C => {
                    self.confirm = None;
                    kprintln!("power: {:?} confirmed", req);
                    self.request = Some(req);
                }
                _ => return false,
            }
            return true;
        }
        if self.power_menu {
            if sc == 0x01 {
                self.power_menu = false;
                return true;
            }
            return false;
        }
        if self.desk_menu.is_some() && sc & 0x80 == 0 {
            self.desk_menu = None;
            return true;
        }
        // Applications menu: arrows move, Enter opens, Esc closes; typing finds an app.
        if let Some(sel) = self.apps_menu {
            let entries = self.menu_entries();
            let n = entries.len().max(1);
            let typed = crate::keys::Keys::default().feed(sc);
            // The things found come after the apps: Down goes on into them, Up comes back.
            let (apps, things) = (entries.len(), self.find_area().3);
            match sc {
                0x01 if !self.menu_find.is_empty() => {
                    self.menu_find.clear();
                    self.update_find();
                    self.apps_menu = Some(0);
                }
                0x01 if self.folder.is_some() => self.activate(MenuEntry::Back),
                0x01 => self.apps_menu = None,
                0x1C if sel >= apps && sel - apps < things => {
                    let h = self.find_hits[sel - apps].clone();
                    self.open_hit(h);
                }
                0x1C if !entries.is_empty() => self.activate(entries[sel.min(n - 1)]),
                0x48 if sel >= apps && things > 0 => self.apps_menu = Some(if sel > apps { sel - 1 } else { apps.saturating_sub(1) }),
                0x50 if sel >= apps && things > 0 => self.apps_menu = Some((sel + 1).min(apps + things - 1)),
                0x4B | 0x4D if sel >= apps && things > 0 => {}
                0x50 if things > 0 && sel + self.menu_cols() >= apps => self.apps_menu = Some(apps),
                0x4B => self.apps_menu = Some((sel + n - 1) % n),
                0x4D => self.apps_menu = Some((sel + 1) % n),
                0x48 => self.apps_menu = Some((sel + n - self.menu_cols() % n) % n),
                0x50 => self.apps_menu = Some((sel + self.menu_cols()) % n),
                0x0E if !self.menu_find.is_empty() => {
                    self.menu_find.pop();
                    self.update_find();
                    self.apps_menu = Some(0);
                }
                _ => match typed {
                    Some(crate::keys::Key::Char(ch)) if (ch.is_ascii_alphanumeric() || ch == ' ') && self.menu_find.len() < 24 && !(ch == ' ' && self.menu_find.is_empty()) => {
                        if self.folder.is_some() {
                            self.folder = None;
                        }
                        self.menu_find.push(ch);
                        self.update_find();
                        self.apps_menu = Some(0);
                    }
                    _ => return false,
                },
            }
            return true;
        }
        if let Some(i) = self.focused() {
            let (app, body) = (self.windows[i].app, self.windows[i].body());
            if let Some(r) = self.app_key(app, sc, body) {
                return r;
            }
            if sc == 0x01 {
                // Esc closes the window
                self.close_app(app);
                return true;
            }
            return false;
        }
        // Nothing open: Enter or Space opens the Applications menu.
        if sc == 0x1C || sc == 0x39 {
            self.apps_menu = Some(0);
            self.folder = None;
            return true;
        }
        false
    }

    /// A new battery reading: the taskbar shows it; unplugging and plugging in, and a low
    /// battery, get a notice.
    // ---- sleeping, the lid, the buttons and brightness -----------------------------------------

    /// Go to sleep: what plays stops, the screen goes dark with its backlight off, and the disks
    /// stop spinning. The processor waits for a key, a click, the lid or the power button.
    pub fn sleep(&mut self, why: &str) {
        if self.asleep {
            return;
        }
        kprintln!("power: going to sleep ({})", why);
        self.music.pause();
        if self.videos.playing() {
            self.videos.play_pause();
        }
        self.apps_menu = None;
        self.power_menu = false;
        self.dock_menu = None;
        self.desk_menu = None;
        self.slideshow = None;
        self.asleep = true;
        self.screen_off = true;
        crate::backlight::sleep();
        self.storage.standby();
        // Deep sleep where it works (and nothing long is under way).
        let chosen = !self.deep_choose || self.settings.deep_chosen;
        if self.deep_ok && self.settings.deep_sleep && chosen && !self.backup.busy() && !self.movie.exporting() {
            self.request = Some(PowerRequest::DeepSleep);
        }
    }

    /// `ok`: deep sleep works here; `choose`: only once chosen in Settings (new on this kind
    /// of computer: Intel graphics).
    pub fn set_deep_sleep(&mut self, ok: bool, choose: bool) {
        self.deep_ok = ok;
        self.deep_choose = choose;
    }

    /// Before deep sleep: the log to the stick (SLEEPLOG.TXT) and a mark in the settings that
    /// deep sleep is under way; if the computer never comes back, the next start sees the
    /// mark and uses light sleep from then on.
    pub fn mark_deep_sleep(&mut self, under_way: bool) {
        let mut s = self.settings;
        s.deep_pending = under_way;
        self.apply_settings(s);
        if under_way {
            self.save_log_as("SLEEPLOG.TXT");
            self.toast = None;
        }
    }

    /// Note in the settings how the processor's deep idle states are doing (see
    /// `Settings::deep_idle`). True once it's saved.
    pub fn set_deep_idle_mark(&mut self, v: u8) -> bool {
        let mut s = self.settings;
        s.deep_idle = v;
        self.apply_settings(s);
        self.storage.library.is_some() && self.storage.read_root_file(&mut self.usb, "Settings.txt").is_some_and(|b| core::str::from_utf8(&b).is_ok_and(|t| t.lines().any(|l| l.trim() == alloc::format!("deep_idle={}", v))))
    }

    /// Note in the settings how the graphics chip's engines are doing (see
    /// `Settings::engines`). True once it's saved.
    pub fn set_engines_mark(&mut self, v: u8) -> bool {
        let mut s = self.settings;
        s.engines = v;
        self.apply_settings(s);
        self.storage.library.is_some() && self.storage.read_root_file(&mut self.usb, "Settings.txt").is_some_and(|b| core::str::from_utf8(&b).is_ok_and(|t| t.lines().any(|l| l.trim() == alloc::format!("engines={}", v))))
    }

    /// At start: a deep sleep that never came back last time.
    pub fn check_deep_sleep(&mut self) {
        if !self.settings.deep_pending {
            return;
        }
        kprintln!("sleep: the last deep sleep didn't come back; using light sleep from now on");
        let mut s = self.settings;
        s.deep_pending = false;
        s.deep_sleep = false;
        s.deep_chosen = false;
        self.apply_settings(s);
        self.toast = Some((String::from("Deep sleep didn't come back last time, so Solon now sleeps lightly (SLEEPLOG.TXT on the stick has the log)"), Self::now() + 15 * HZ));
    }

    /// Before deep sleep: USB controllers and sound stopped (they'd write into memory).
    pub fn prepare_deep_sleep(&mut self) {
        self.videos.closed();
        self.music.closed();
        self.usb.shutdown();
        crate::hda::shutdown();
    }

    /// After deep sleep: USB, disks, sound and the keyboard and mouse set up again, as at
    /// start (the devices lost everything).
    pub fn after_deep_sleep(&mut self) {
        let boot = self.usb.boot_disk_id();
        let on_stick = boot.is_some_and(|id| self.storage.boot_internal(id).is_none());
        let saved = self.usb.bt_saved.clone();
        self.usb = crate::usb::Usb::init(boot, on_stick);
        self.storage.after_sleep(&self.usb);
        self.usb.optical = crate::optical::take();
        if let Some(t) = saved {
            self.usb.bt_load(&t);
        }
        crate::hda::init(&crate::pci::scan());
        crate::hda::set_volume(self.settings.volume);
        crate::soundfx::set(self.settings.tone());
        crate::hda::choose(self.settings.sound_out);
        // With interrupts off, as at start: the interrupt handler would take the mouse's
        // answers to the set-up commands.
        crate::interrupts::without_interrupts(crate::ps2::init);
        self.drive_ids = self.usb.drives.iter().map(|d| d.id).chain(self.usb.phones.iter().map(|p| p.id)).collect();
        self.import.drives_changed(&self.usb);
        self.files.drives_changed(&mut self.storage, &mut self.usb);
    }

    pub fn wake(&mut self, why: &str) {
        if !self.asleep {
            return;
        }
        kprintln!("power: awake ({})", why);
        self.asleep = false;
        self.screen_off = false;
        self.last_input = Self::now();
        crate::backlight::wake();
        self.lock_after_sleep();
        // (Deep sleep cut the network card's power: it starts afresh.)
        if why.starts_with("deep sleep") {
            self.net.restart();
        }
    }

    pub fn asleep(&self) -> bool {
        self.asleep
    }

    /// The power button: a laptop sleeps (or wakes); a desktop shows the power menu.
    pub fn on_power_button(&mut self) -> bool {
        if self.asleep {
            self.wake("the power button");
        } else if self.lid_seen.is_some() || self.power.is_some() {
            self.sleep("the power button");
        } else {
            self.screen_off = false;
            self.power_menu = true;
        }
        true
    }

    /// Brightness up or down a step, with a notice.
    fn step_brightness(&mut self, up: bool) -> bool {
        if !crate::backlight::available() {
            return false;
        }
        let now = crate::backlight::get().unwrap_or(50) as i32;
        let next = (now + if up { 10 } else { -10 }).clamp(5, 100) as u8;
        crate::backlight::set(next);
        self.toast = Some((format!("Brightness {}%", next), Self::now() + 2 * HZ));
        true
    }

    /// Once a tick: the firmware's keys and buttons, the lid, sleeping when unused, and
    /// turning off before the battery runs out.
    fn tick_power(&mut self, now: u64) -> bool {
        let mut redraw = false;
        for e in crate::aml::take_events() {
            redraw |= match e {
                crate::aml::Event::BrightnessUp => self.step_brightness(true),
                crate::aml::Event::BrightnessDown => self.step_brightness(false),
                crate::aml::Event::PowerButton => self.on_power_button(),
                crate::aml::Event::SleepButton => {
                    if self.asleep { self.wake("the sleep button") } else { self.sleep("the sleep button") }
                    true
                }
            };
        }
        let lid = crate::aml::lid_open();
        if lid != self.lid_seen {
            match (self.lid_seen, lid) {
                (Some(true), Some(false)) if self.settings.lid_sleep => self.sleep("the lid was closed"),
                (Some(false), Some(true)) => self.wake("the lid was opened"),
                _ => {}
            }
            self.lid_seen = lid;
            redraw = true;
        }
        // Unused for a while (and not showing a video, playing music or a chosen slideshow).
        let wait = crate::settings::SLEEP_WAIT[self.settings.sleep_wait.min(crate::settings::SLEEP_WAIT.len() - 1)].1 * 60 * HZ;
        // (Nor while a ray traced picture is being refined: that's being waited for.)
        let tracing = self.tracing();
        let busy = self.videos.playing() || self.movie.playing() || self.music.is_playing() || self.slideshow.as_ref().is_some_and(|s| s.manual) || self.backup.busy() || tracing;
        if !self.asleep && wait > 0 && !busy && now >= self.last_input + wait {
            self.sleep("unused");
            redraw = true;
        }
        // The battery almost empty: turn off safely in a minute, unless the charger comes.
        let critical = self.power.as_ref().is_some_and(|p| p.on_battery() && p.percent().is_some_and(|pc| pc <= 3));
        match (critical, self.low_off_at) {
            (true, None) => {
                kprintln!("power: the battery is almost empty: turning off in a minute");
                self.wake("the battery is almost empty");
                self.low_off_at = Some(now + 60 * HZ);
                self.toast = Some((String::from("The battery is almost empty - plug in the charger, or Solon turns off in a minute"), now + 60 * HZ));
                redraw = true;
            }
            (false, Some(_)) => {
                self.low_off_at = None;
                self.toast = None;
                redraw = true;
            }
            (true, Some(at)) if now >= at => {
                kprintln!("power: turning off before the battery runs out");
                self.low_off_at = None;
                self.request = Some(PowerRequest::ShutDown);
            }
            _ => {}
        }
        redraw
    }

    pub fn set_power(&mut self, p: Option<crate::battery::Power>, now: u64) -> bool {
        use crate::battery::status_text;
        let Some(mut p) = p.filter(|p| p.has_battery()) else {
            let changed = self.power.is_some();
            self.power = None;
            return changed;
        };
        let pc = p.percent().unwrap_or(100);
        // "Time left" from the rate over the last few minutes, not this moment's.
        if let Some(old) = &self.power {
            p.smooth(old, now.saturating_sub(self.power_at) as f64 / HZ as f64);
        }
        self.power_at = now;
        if let Some(old) = &self.power {
            if old.on_battery() && !p.on_battery() {
                self.toast = Some((format!("Charger connected - {}", status_text(&p)), now + 5 * HZ));
            } else if !old.on_battery() && p.on_battery() {
                self.toast = Some((format!("Running on battery - {}", status_text(&p)), now + 5 * HZ));
            }
        }
        if !p.on_battery() {
            self.power_warned = 100;
        } else if pc <= 5 && self.power_warned > 5 {
            self.power_warned = 5;
            self.toast = Some((format!("Battery very low ({}%) - plug in the charger now", pc), now + 20 * HZ));
        } else if pc <= 10 && self.power_warned > 10 {
            self.power_warned = 10;
            self.toast = Some((format!("Battery low ({}%) - plug in the charger soon", pc), now + 12 * HZ));
        }
        let changed = self.power.as_ref() != Some(&p);
        self.power = Some(p);
        changed
    }

    /// A keyboard's volume and play keys: the volume in steps of 10 (with a notice), mute,
    /// and play/pause, next and previous for whatever plays (a video, else Music).
    pub fn on_media(&mut self, m: crate::hid::Media) -> bool {
        use crate::hid::Media;
        let now = Self::now();
        self.last_input = now;
        let mut s = self.settings;
        match m {
            Media::VolumeUp | Media::VolumeDown | Media::Mute => {
                s.volume = match m {
                    Media::VolumeUp => s.volume.saturating_add(10).min(100),
                    Media::VolumeDown => s.volume.saturating_sub(10),
                    _ if s.volume > 0 => {
                        self.volume_before_mute = s.volume;
                        0
                    }
                    _ => self.volume_before_mute.max(10),
                };
                let text = if s.volume == 0 { String::from("Sound off") } else { format!("Volume {}%", s.volume) };
                self.toast = Some((text, now + 2 * HZ));
                self.apply_settings(s);
                true
            }
            Media::BrightnessUp => self.step_brightness(true),
            Media::BrightnessDown => self.step_brightness(false),
            Media::Sleep => {
                if self.asleep { self.wake("the sleep key") } else { self.sleep("the sleep key") }
                true
            }
            Media::PlayPause if self.is_open(App::Videos) && self.videos.play_pause() => true,
            _ if self.is_open(App::Music) || m == Media::PlayPause => {
                if !self.is_open(App::Music) && m == Media::PlayPause {
                    self.open(App::Music);
                }
                self.music.media_key(m, &mut self.storage, &mut self.usb)
            }
            _ => false,
        }
    }

    pub fn set_clock(&mut self, h: u8, m: u8) -> bool {
        let changed = self.clock != (h, m);
        self.clock = (h, m);
        if changed {
            self.check_dst();
            self.check_reminders();
            if self.clock_app.loaded() {
                let (rung, save) = self.clock_app.due(self.date, h, m);
                for t in rung {
                    self.ring(t);
                }
                if let Some(t) = save {
                    self.save_everyday("Clock.txt", &t, "alarms");
                }
            }
        }
        changed
    }

    /// Night light: how far on it should be now (the setting, and for "Evenings" the hour:
    /// on from 9 in the evening to 7 in the morning, easing in over the half hour before
    /// and out over the half hour after), eased towards by a spring (a change in Settings
    /// fades over a couple of seconds), as gains for the screens. True if they changed.
    fn tick_night(&mut self, now: u64) -> bool {
        let (h, m) = self.clock;
        let minute = h as f32 * 60.0 + m as f32;
        // "At sunset": the town's sunset and sunrise today (worked out once a day); without a
        // town, as in the evenings.
        let sun = (self.settings.night == 3).then(|| crate::places::chosen(self.settings.place)).flatten().map(|pl| {
            let (y, m, d) = self.date;
            if self.night_sun.0 != (y, m, d, self.settings.place) {
                let t = crate::places::today(pl, y, m, d).sun;
                self.night_sun = ((y, m, d, self.settings.place), t.rise, t.set, t.up_all_day);
            }
            (self.night_sun.1, self.night_sun.2, self.night_sun.3)
        });
        let target = match (self.settings.night, sun) {
            (3, Some((Some(_), Some(set), _))) if minute >= 720.0 => ((minute - set as f32) / 30.0).clamp(0.0, 1.0),
            (3, Some((Some(rise), Some(_), _))) => 1.0 - ((minute - rise as f32) / 30.0).clamp(0.0, 1.0),
            (3, Some((_, _, up))) => if up { 0.0 } else { 1.0 },
            (1 | 3, _) if minute >= 720.0 => ((minute - 1230.0) / 30.0).clamp(0.0, 1.0),
            (1 | 3, _) => 1.0 - ((minute - 420.0) / 30.0).clamp(0.0, 1.0),
            (2, _) => 1.0,
            _ => 0.0,
        };
        let dt = (now.saturating_sub(self.night_at)) as f32 / HZ as f32;
        self.night_at = now;
        if self.night.settled(target, 0.002) {
            self.night.value = target;
            self.night.velocity = 0.0;
        } else {
            self.night.step(target, dt.min(0.25));
        }
        let k = self.night.value.clamp(0.0, 1.0);
        let warm = crate::settings::WARMTH[self.settings.warmth.min(crate::settings::WARMTH.len() - 1)].1;
        // Even steps in mireds (as the eye judges a light's colour) from daylight to the lamp.
        let mired = 1e6 / 6504.0 + k * (1e6 / warm - 1e6 / 6504.0);
        let g = crate::math::colour::screen_gains(6504.0, 1e6 / mired);
        // The gains are for light; a pixel's value is sRGB, which scaling by the gain to the
        // power 1/2.2 scales the light it gives by about the gain.
        let q = g.map(|v| (libm::powf(v, 1.0 / 2.2) * 256.0 + 0.5) as u32);
        let changed = crate::screen::set_tint(q);
        // The display engine's colour tables do it where they can (nothing spent on each
        // pixel); else the pixels are warmed on their way to the screen.
        let mut refresh = changed;
        if changed {
            let engine = crate::intel::set_night(q, self.main_fb_phys, crate::nvidia::light::second_screen().or_else(crate::nvidia::evo::second_screen).is_some());
            refresh |= crate::screen::set_tint_by_engine(engine);
        }
        if refresh {
            self.screen_refresh = true;
            return true;
        }
        false
    }

    /// Whether everything on the screens needs sending again (the night light changed).
    pub fn take_screen_refresh(&mut self) -> bool {
        core::mem::take(&mut self.screen_refresh)
    }

    /// Daylight saving time: move the clock an hour when the US changes it (or at the next
    /// start, if the computer was off then).
    fn check_dst(&mut self) {
        if !self.settings.dst_auto {
            return;
        }
        let (y, mo, d) = crate::rtc::date();
        let (h, _, _) = crate::rtc::time();
        let mut s = self.settings;
        let on = match s.dst_on {
            Some(on) => on,
            None => {
                // Not known yet: the clock is taken as right, showing the time of the season
                // (between 1 and 2 on November's change day, still summer time).
                let on = crate::calendar::us_dst(y, mo, d, h, mo == 11);
                s.dst_on = Some(on);
                self.apply_settings(s);
                on
            }
        };
        let want = crate::calendar::us_dst(y, mo, d, h, on);
        if want != on {
            crate::rtc::shift_hours(if want { 1 } else { -1 });
            s.dst_on = Some(want);
            self.apply_settings(s);
            let (h, m, _) = crate::rtc::time();
            self.clock = (h, m);
            self.date = crate::rtc::date();
            let msg = if want { "The clock moved forward an hour (daylight saving time)" } else { "The clock moved back an hour (standard time)" };
            kprintln!("clock: {}", msg);
            self.toast = Some((String::from(msg), Self::now() + 15 * HZ));
        }
    }

    /// Calendar reminders whose moment has come: shown with a chime until dismissed.
    fn check_reminders(&mut self) {
        if !self.calendar.loaded() {
            return;
        }
        let (h, m) = self.clock;
        let now = crate::calendar::abs_minutes(self.date, h, m);
        let mut new = crate::calendar::due(&self.calendar.events, self.date, h, m, &self.reminded);
        let (ready, later): (Vec<_>, Vec<_>) = core::mem::take(&mut self.snoozed).into_iter().partition(|(at, _)| *at <= now);
        self.snoozed = later;
        new.extend(ready.into_iter().map(|(_, d)| d));
        if new.is_empty() {
            return;
        }
        for d in &new {
            kprintln!("calendar: reminder \"{}\"", d.title);
            if !self.reminded.contains(&d.key) {
                self.reminded.push(d.key.clone());
            }
        }
        if self.reminded.len() > 200 {
            self.reminded.drain(..100);
        }
        self.reminders.extend(new);
        crate::hda::test(self.settings.sound_out);
    }

    fn reminder_box(&self) -> Rect {
        let m = self.main_screen();
        let w = 560.min(m.w - 40);
        Rect::new(m.x + (m.w - w) / 2, m.y + 24, w, 176)
    }

    fn reminder_buttons(&self) -> (Rect, Rect) {
        let b = self.reminder_box();
        (Rect::new(b.x + b.w - 24 - 110, b.y + b.h - 58, 110, 40), Rect::new(b.x + b.w - 24 - 110 - 12 - 160, b.y + b.h - 58, 160, 40))
    }

    /// The reminder showing: a bell, what it is and when, OK and "In 10 minutes".
    fn draw_reminder(&self, c: &mut Canvas) {
        let Some(r) = self.reminders.first() else { return };
        let b = self.reminder_box();
        c.elevation(b.x, b.y, b.w, b.h, 16, 4);
        c.round_rect(b.x, b.y, b.w, b.h, 16, rgb(255, 255, 255));
        c.round_rect(b.x, b.y, 8, b.h, 4, rgb(214, 64, 52));
        // A bell.
        let (bx, by) = (b.x + 46, b.y + 50);
        c.circle(bx, by, 16, rgb(240, 170, 40));
        c.fill_rect(bx - 16, by, 33, 14, rgb(240, 170, 40));
        c.round_rect(bx - 20, by + 12, 41, 6, 3, rgb(240, 170, 40));
        c.circle(bx, by + 22, 5, rgb(200, 130, 20));
        // (Alarms and timers ring through the same notice.)
        c.text(b.x + 84, b.y + 20, if r.key.starts_with("ring ") { "Clock" } else { "Reminder" }, Size::Small, true, rgb(214, 64, 52));
        let title = crate::photos::ellipsize(&r.title, b.w - 110, Size::Medium, true);
        c.text(b.x + 84, b.y + 44, &title, Size::Medium, true, INK);
        let day = if r.date == self.date { String::from("Today") } else { String::from("Tomorrow") };
        let when = match r.time {
            Some((h, m)) => format!("{} at {}", day, self.settings.clock_text(h, m)),
            None => day,
        };
        c.text(b.x + 84, b.y + 80, &when, Size::Small, false, INK_DIM);
        if self.reminders.len() > 1 {
            c.text(b.x + 28, b.y + b.h - 46, &format!("{} more", self.reminders.len() - 1), Size::Small, false, INK_DIM);
        }
        let (ok, later) = self.reminder_buttons();
        crate::docshell::button(c, later, "In 10 minutes", false, rgb(214, 64, 52));
        crate::docshell::button(c, ok, "OK", true, rgb(214, 64, 52));
    }
}

/// The battery in the taskbar: how full it is (green, then amber and red as it runs low), a
/// lightning bolt while charging, and the charge underneath.
fn draw_battery(c: &mut Canvas, r: Rect, p: &crate::battery::Power) {
    let pc = p.percent().unwrap_or(0) as i32;
    let (bw, bh) = (28, 14);
    let (x, y) = (r.x + (r.w - bw - 3) / 2, r.y + 6);
    c.round_rect(x, y, bw, bh, 4, INK);
    c.round_rect(x + 2, y + 2, bw - 4, bh - 4, 2, rgb(249, 250, 253));
    c.round_rect(x + bw, y + 4, 3, bh - 8, 1, INK);
    let fill = if p.charging() || !p.on_battery() {
        rgb(52, 168, 83)
    } else if pc <= 10 {
        rgb(217, 48, 37)
    } else if pc <= 25 {
        rgb(240, 160, 20)
    } else {
        rgb(52, 168, 83)
    };
    let fw = ((bw - 6) * pc + 50) / 100;
    if fw > 0 {
        c.fill_rect(x + 3, y + 3, fw.max(2), bh - 6, fill);
    }
    if p.charging() {
        // A bolt across the middle, outlined so it shows on any fill.
        let (mx, my) = (x + bw / 2, y + bh / 2);
        let bolt = [[(mx + 2, my - 7), (mx - 4, my + 1), (mx, my + 1)], [(mx, my - 1), (mx + 4, my - 1), (mx - 2, my + 7)]];
        for t in bolt {
            c.triangle(t.map(|(a, b)| (a + 1, b)), rgb(249, 250, 253));
            c.triangle(t.map(|(a, b)| (a - 1, b)), rgb(249, 250, 253));
        }
        for t in bolt {
            c.triangle(t, INK);
        }
    }
    let text = p.percent().map_or(String::from("?"), |v| format!("{}%", v));
    let ink = if p.on_battery() && pc <= 10 { rgb(217, 48, 37) } else { INK_DIM };
    c.text_centered(r.x + r.w / 2, r.y + 26, &text, Size::Small, false, ink);
}

/// The pretend scanner's "photo": a sunset over the sea with a caption, as a JPEG.
/// A scan under way, or the last one: on which device, with what choices, the pages of a
/// document still to be saved, the last page small, and where it went.
struct ScanSession {
    id: PrinterId,
    name: String,
    job: Option<crate::scan::Job>,
    settings: crate::scan::Settings,
    /// The pages become one PDF in Documents, pages of this size (in points).
    to_pdf: bool,
    page: (f32, f32),
    pages: Vec<Vec<u8>>,
    preview: Option<crate::image::Image>,
    saved: Option<String>,
}

fn test_scan_picture(r: &crate::scan::TestRequest) -> Vec<u8> {
    // At a tenth of the asked resolution: big enough to look at, quick to make.
    let w = (r.w as usize * r.dpi.max(30) as usize / 300 / 10).clamp(200, 1200);
    let h = (r.h as usize * r.dpi.max(30) as usize / 300 / 10).clamp(200, 1600);
    let mut c = Canvas::new(w, h);
    let document = r.feeder || matches!((r.w, r.h), (2550, 3300) | (2480, 3508));
    if document {
        // A letter: a heading, lines of "text", the page number.
        c.px.fill(rgb(252, 252, 250));
        c.text(w as i32 / 12, h as i32 / 14, &format!("Test document, page {}", r.page), Size::Small, true, rgb(30, 30, 30));
        let mut y = h as i32 / 6;
        let mut k = 0;
        while y < h as i32 * 9 / 10 {
            let len = (w as i32 * 5 / 6) - ((k * 37) % 5) * w as i32 / 14;
            c.fill_rect(w as i32 / 12, y, len, 3, rgb(90, 90, 90));
            y += 14;
            k += 1;
        }
        if r.color {
            c.circle(w as i32 * 5 / 6, h as i32 / 12, 18, rgb(200, 40, 40));
        }
    } else {
        for y in 0..h {
            let t = y as u32 * 255 / h as u32;
            let col = if y < h * 3 / 5 { rgb(250 - (t / 3) as u8, 170 - (t / 3) as u8, 90 + (t / 4) as u8) } else { rgb(30, 70 + (t / 8) as u8, 120 + (t / 6) as u8) };
            c.fill_rect(0, y as i32, w as i32, 1, col);
        }
        c.circle(w as i32 / 2, h as i32 * 11 / 20, (w.min(h) / 8) as i32, rgb(255, 220, 120));
        c.fill_rect(0, (h * 3 / 5) as i32, w as i32, (h * 2 / 5) as i32, rgb(30, 80, 130));
        c.text(20, h as i32 - 40, "Scanned by Solon's test scanner", Size::Small, true, rgb(255, 255, 255));
    }
    if !r.color {
        for p in c.px.iter_mut() {
            let (rr, gg, bb) = ((*p >> 16) & 255, (*p >> 8) & 255, *p & 255);
            let v = (rr * 30 + gg * 59 + bb * 11) / 100;
            *p = v << 16 | v << 8 | v;
        }
    }
    let mut img = crate::image::Image { w, h, px: c.px, opaque: true };
    crate::edit::encode_jpeg(&mut img, 90).unwrap_or_default()
}

fn draw_frame(c: &mut Canvas, win: &Window, title: &str, focused: bool, icon: Option<&crate::image::Image>) {
    let (x, y, w, h) = (win.x, win.y, win.w, win.h);
    let round = if win.restore.is_some() { 0 } else { 12 };
    if round > 0 {
        c.elevation(x, y, w, h, round, if focused { 4 } else { 2 });
        // A hairline edge so light windows stand apart from light wallpaper.
        c.round_rect(x - 1, y - 1, w + 2, h + 2, round + 1, rgb(206, 211, 220));
    }
    // The title bar is frosted glass over what's behind the window (the desktop takes on a
    // hint of the wallpaper's colours, as Windows' Mica does), the window below it solid.
    let bar = if focused { rgb(240, 243, 248) } else { WIN_BG };
    c.glass(x, y, w, TITLE_H + round, round, bar, if focused { 178 } else { 215 });
    c.fill_rect(x, y + TITLE_H, w, round, WIN_BG);
    c.round_rect(x, y + TITLE_H, w, h - TITLE_H, round, WIN_BG);
    c.fill_rect(x, y + TITLE_H, w, 1, rgb(222, 226, 232));

    // App icon and title.
    if let Some(img) = icon {
        c.draw_image(img, x + 12, y + (TITLE_H - 22) / 2);
    }
    let title = crate::photos::ellipsize(title, w - 3 * TITLE_H - 60, Size::Small, true);
    c.text(x + 44, y + (TITLE_H - 16) / 2, &title, Size::Small, true, if focused { INK } else { rgb(130, 136, 146) });

    let ink = if focused { rgb(60, 66, 78) } else { rgb(140, 146, 156) };
    // Minimize: a line.
    let m = win.min_box();
    c.round_rect(m.x + m.w / 2 - 7, m.y + m.h / 2, 14, 2, 1, ink);
    // Maximize / restore: a rounded square (two when maximized).
    let b = win.max_box();
    let (bx, by) = (b.x + b.w / 2 - 6, b.y + b.h / 2 - 6);
    if win.restore.is_some() {
        c.round_rect(bx + 3, by - 2, 10, 10, 2, ink);
        c.round_rect(bx + 4, by - 1, 8, 8, 1, bar);
        c.round_rect(bx, by + 2, 10, 10, 2, ink);
        c.round_rect(bx + 1, by + 3, 8, 8, 1, bar);
    } else {
        c.round_rect(bx, by, 12, 12, 3, ink);
        c.round_rect(bx + 2, by + 2, 8, 8, 2, bar);
    }
    // Close: a red circle with a white cross.
    let b = win.close_box();
    let (cx, cy) = (b.x + b.w / 2, b.y + b.h / 2);
    c.circle(cx, cy, 10, if focused { rgb(232, 72, 72) } else { rgb(214, 150, 150) });
    for d in -4..=4 {
        c.fill_rect(cx + d - 1, cy + d, 2, 1, rgb(255, 255, 255));
        c.fill_rect(cx + d - 1, cy - d, 2, 1, rgb(255, 255, 255));
    }
}

fn draw_placeholder(c: &mut Canvas, app: App, r: Rect) {
    icons::draw(c, app, r.x + r.w / 2 - 32, r.y + r.h / 2 - 110);
    let [a, b] = app.placeholder();
    c.text_centered(r.x + r.w / 2, r.y + r.h / 2 - 20, a, Size::Medium, true, rgb(40, 44, 52));
    c.text_centered(r.x + r.w / 2, r.y + r.h / 2 + 12, b, Size::Small, false, rgb(100, 106, 116));
}

/// Compose `pages` pages (made one at a time by `make`) into a PCL or IPP job.
fn build_job(pages: usize, layout: &Layout, printer: &PrinterInfo, make: &mut dyn FnMut(usize) -> print::Page) -> Result<Vec<u8>, &'static str> {
    use crate::printlang::{PclXlJob, PsJob, UrfJob};
    enum Job {
        Pcl(print::PclJob),
        Pwg(print::PwgJob),
        Urf(UrfJob),
        Xl(PclXlJob),
        Ps(PsJob),
    }
    let dpi = printer.dpi;
    let mut job = match printer.lang {
        print::Lang::Pwg => Job::Pwg(print::PwgJob::start()),
        print::Lang::Urf => Job::Urf(UrfJob::start()),
        print::Lang::Pcl => Job::Pcl(print::PclJob::start(layout)),
        print::Lang::PclXl => Job::Xl(PclXlJob::start(layout, dpi)),
        print::Lang::PostScript => Job::Ps(PsJob::start(layout)),
    };
    for n in 0..pages {
        let mut page = make(n);
        if !layout.color {
            for p in page.px.iter_mut() {
                let (r, g, b) = ((*p >> 16) & 0xFF, (*p >> 8) & 0xFF, *p & 0xFF);
                let y = (77 * r + 150 * g + 29 * b) >> 8;
                *p = y << 16 | y << 8 | y;
            }
        }
        match &mut job {
            Job::Pcl(j) => j.page(&page, layout.color, dpi),
            Job::Pwg(j) => j.page(&page, layout, dpi, pages as u32),
            Job::Urf(j) => j.page(&page, layout, dpi),
            Job::Xl(j) => j.page(&page, layout.color, dpi),
            Job::Ps(j) => j.page(&page, layout.color, dpi),
        }
        kprintln!("print: page {} of {} ready ({}x{} at {} dpi)", n + 1, pages, page.w, page.h, dpi);
    }
    Ok(match job {
        Job::Pcl(j) => j.finish(),
        Job::Pwg(j) => print::ipp_print_job(layout, &j.finish(), "image/pwg-raster"),
        Job::Urf(j) => print::ipp_print_job(layout, &j.finish(), "image/urf"),
        Job::Xl(j) => j.finish(),
        Job::Ps(j) => j.finish(),
    })
}
