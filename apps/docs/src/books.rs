//! The Books app: e-books (EPUB) on a shelf, and a page-by-page reader. Books come from the
//! "books" folder of Theos's stick (nineteen public-domain books ship there, most with their
//! pictures: picture books for small children and illustrated classics), a Books folder in
//! Theos storage, and USB drives. The reader shows one page at a time in Noto Serif: click
//! the right side or press the right arrow for the next page, the left for the one before;
//! Contents jumps to a chapter, A- and A+ change the size, and each book opens where it was
//! left (Books.txt in Theos storage), or the first time where the book itself starts (past a
//! Project Gutenberg e-book's notice). A picture is kept to about two thirds of the page, so
//! the words that go with it can share the page, as in a picture book.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::epub::{self, Book};
use crate::gfx::{rgb, Canvas, Rect, Size};
use crate::image::Image;
use crate::library::Storage;
use crate::movie::Io;
use crate::movieui::LibIo;
use crate::photos::{ellipsize, Source};
use crate::reader::{Laid, Style};
use crate::usb::Usb;

const INK: u32 = rgb(40, 36, 32);
const DIM: u32 = rgb(120, 112, 104);
const PAPER: u32 = rgb(252, 249, 243);
const ACCENT: u32 = rgb(170, 90, 40);
const BAR: i32 = 52;
/// Text sizes A- and A+ step through.
const SIZES: [u16; 6] = [17, 19, 22, 25, 29, 34];

pub enum BooksAction {
    None,
    Redraw,
    /// Where each book was left changed: save this (Books.txt).
    SavePlaces(String),
}

struct Entry {
    name: String,
    src: Source,
    size: u64,
    title: String,
    author: String,
    cover: Option<Image>,
    chapters: usize,
    /// Read yet (title, author, cover), and why it can't be opened if not.
    read: bool,
    problem: Option<&'static str>,
}

impl Entry {
    fn key(&self) -> String {
        format!("{}:{}", self.name, self.size)
    }
}

struct Reading {
    entry: usize,
    book: Book,
    chapter: usize,
    laid: Laid,
    pages: Vec<(i32, i32)>,
    page: usize,
    /// What the layout was made for: (column width, text size, page height).
    made_for: (i32, u16, i32),
    /// Pictures, decoded once: (path, picture), and scaled copies (path, w, h, picture).
    pictures: Vec<(String, Option<Image>)>,
    scaled: Vec<(String, i32, i32, Image)>,
    contents: bool,
    contents_scroll: i32,
    /// After a relayout: show the page holding this point of the chapter (per mille).
    goto_permille: Option<u32>,
    goto_anchor: Option<String>,
    /// Opened for the first time: show where the book itself starts (past a Project
    /// Gutenberg e-book's notice), if it says.
    to_story: bool,
    /// The part with that notice's last line in it (where a new page starts after it).
    notice: Option<usize>,
    /// Reading aloud: where each line of the text being read starts in it, and its place on
    /// the chapter (to turn the pages along); and "start reading once laid out" (the next
    /// chapter, when one ends while reading).
    aloud: Option<Vec<(usize, i32)>>,
    read_on: bool,
}

pub struct BooksApp {
    entries: Vec<Entry>,
    scanned: bool,
    reading: Option<Reading>,
    size: usize,
    /// Where each book was left: (key, chapter, per mille of the chapter).
    places: Vec<(String, usize, u32)>,
    places_loaded: bool,
    scroll: i32,
    /// The USB volumes the shelf was made with.
    drives: Vec<(u32, usize)>,
}

/// A title without its subtitle, for the shelf and the reader's bar: "A Christmas Carol in
/// Prose; Being a Ghost Story of Christmas" is "A Christmas Carol in Prose".
fn short_title(title: &str) -> String {
    let cut = ["; ", ": ", " / "].iter().filter_map(|s| title.find(s)).filter(|&k| k >= 3).min();
    String::from(cut.map_or(title, |k| &title[..k]).trim())
}

/// The picture for a book on the shelf: its cover; but where the cover is one Project
/// Gutenberg made up (its title on a pattern, for books that had no cover: named
/// "<number>-cover.png"), the book's first real picture, which shows far better what's
/// inside: a picture book's first page, an old book's frontispiece.
fn shelf_picture(b: &Book) -> Option<Image> {
    let made_up = |path: &str| {
        let name = path.rsplit('/').next().unwrap_or(path);
        name.strip_suffix("-cover.png").and_then(|s| s.rsplit('_').next()).is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
    };
    let cover = b.cover.as_deref();
    if let Some(c) = cover.filter(|c| !made_up(c)) {
        return b.file(c).and_then(|d| crate::image::decode(d).ok());
    }
    // (In the first few parts, the first picture at least 200 pixels each way: smaller ones
    // are decorations. Sizes are read from the files' headers; only the one chosen is
    // decoded: a book of rhymes has hundreds of little pictures.)
    let mut looked = 0;
    for (path, _) in b.chapters.iter().take(6) {
        let Some(d) = b.file(path) else { continue };
        let html = String::from_utf8_lossy(d);
        let dir = epub::dir_of(path);
        let mut rest: &str = &html;
        while let Some(i) = rest.find("<img") {
            rest = &rest[i + 4..];
            let tag = &rest[..rest.find('>').unwrap_or(rest.len())];
            let Some(at) = tag.find("src=\"") else { continue };
            let Some(len) = tag[at + 5..].find('"') else { continue };
            let src = epub::join(dir, &tag[at + 5..at + 5 + len]);
            looked += 1;
            if looked > 200 {
                break;
            }
            let Some(data) = b.file(&src).filter(|_| Some(src.as_str()) != cover) else { continue };
            if crate::image::peek_size(data).is_some_and(|(w, h)| w >= 200 && h >= 200) {
                if let Ok(img) = crate::image::decode(data) {
                    return Some(img);
                }
            }
        }
    }
    cover.and_then(|c| b.file(c)).and_then(|d| crate::image::decode(d).ok())
}

/// Whether a part of a Project Gutenberg e-book has nothing after its "*** START OF ... ***"
/// line but markup (a rule, the part's end): the book itself starts in the next part.
fn nothing_after_notice(html: &[u8]) -> bool {
    let Some(at) = html.windows(12).position(|w| w == b"*** START OF") else { return false };
    let rest = &html[at + 12..];
    let Some(close) = rest.windows(3).position(|w| w == b"***") else { return false };
    let mut words = 0;
    let mut in_tag = false;
    for &c in &rest[close + 3..] {
        match c {
            b'<' => in_tag = true,
            b'>' => in_tag = false,
            _ if !in_tag && c.is_ascii_alphanumeric() => words += 1,
            _ => {}
        }
    }
    let pictures = rest[close + 3..].windows(4).any(|w| w == b"<img");
    words < 3 && !pictures
}

fn is_book(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".epub")
}

impl BooksApp {
    pub fn new() -> BooksApp {
        BooksApp { entries: Vec::new(), scanned: false, reading: None, size: 2, places: Vec::new(), places_loaded: false, scroll: 0, drives: Vec::new() }
    }

    pub fn places_loaded(&self) -> bool {
        self.places_loaded
    }

    /// Someone else is using the computer: their places are read when Books next opens.
    pub fn forget_places(&mut self) {
        self.places.clear();
        self.places_loaded = false;
        self.size = 2;
    }

    /// Books.txt: "size=n" (the text size), then "key|chapter|per mille" per book.
    pub fn load_places(&mut self, text: Option<&str>) {
        let text = text.unwrap_or("");
        if let Some(n) = text.lines().find_map(|l| l.strip_prefix("size=")?.trim().parse::<usize>().ok()) {
            self.size = n.min(SIZES.len() - 1);
        }
        self.places = text
            .lines()
            .filter_map(|l| {
                let mut f = l.rsplitn(3, '|');
                let pm = f.next()?.parse().ok()?;
                let ch = f.next()?.parse().ok()?;
                Some((String::from(f.next()?), ch, pm))
            })
            .collect();
        self.places_loaded = true;
    }

    fn places_text(&self) -> String {
        let mut t = format!("size={}\n", self.size);
        for (k, c, p) in &self.places {
            t.push_str(&format!("{}|{}|{}\n", k, c, p));
        }
        t
    }

    /// Find the books (when the window opens).
    pub fn opened(&mut self, storage: &mut Storage, usb: &mut Usb) {
        // Look again when USB drives were plugged in or taken out.
        let drives: Vec<(u32, usize)> = usb.sources().iter().filter(|s| !s.phone).map(|s| (s.drive, s.vol)).collect();
        if self.scanned && drives == self.drives || self.reading.is_some() {
            return;
        }
        self.drives = drives;
        let mut found: Vec<(String, Source, u64)> = Vec::new();
        if let Ok(list) = crate::display::boot_folder(storage, usb, "books") {
            for e in list.into_iter().filter(|e| !e.is_dir && is_book(&e.name)) {
                found.push((e.name.clone(), Source::Boot { entry: e.clone() }, e.size));
            }
        }
        if storage.library.is_some() {
            if let Ok(root) = storage.root(usb) {
                let mut stack = alloc::vec![(root, 0u32)];
                while let Some((dir, depth)) = stack.pop() {
                    for e in storage.list(usb, &dir).unwrap_or_default() {
                        if e.is_dir {
                            let lower = e.name.to_ascii_lowercase();
                            if depth < 3 && (depth > 0 || lower == "books" || lower == "documents") {
                                stack.push((e, depth + 1));
                            }
                        } else if is_book(&e.name) {
                            found.push((e.name.clone(), Source::Library { dir: dir.clone(), entry: e.clone() }, e.size));
                        }
                    }
                }
            }
        }
        for s in usb.sources().into_iter().filter(|s| !s.phone) {
            let Some(root) = usb.source_root(s.drive, s.vol) else { continue };
            let mut stack = alloc::vec![(root, 0u32)];
            while let Some((dir, depth)) = stack.pop() {
                let Ok(list) = usb.list(s.drive, s.vol, &dir) else { continue };
                for e in list {
                    if e.is_dir {
                        if depth < 2 && !e.name.starts_with('.') && !e.name.eq_ignore_ascii_case("books") || depth == 0 && e.name.eq_ignore_ascii_case("books") {
                            stack.push((e, depth + 1));
                        }
                    } else if is_book(&e.name) {
                        let (drive, vol) = (s.drive, s.vol);
                        found.push((e.name.clone(), Source::Usb { drive, vol, entry: e.clone() }, e.size));
                    }
                }
            }
        }
        // The same book in two places, or two editions under one name (the stick's illustrated
        // one and a plain one in Theos storage): once, the bigger copy (the one with pictures).
        found.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then(b.2.cmp(&a.2)));
        found.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
        kprintln!("books: {} found", found.len());
        self.entries = found
            .into_iter()
            .map(|(name, src, size)| Entry { title: crate::docapps::title_from_name(&name), name, src, size, author: String::new(), cover: None, chapters: 0, read: false, problem: None })
            .collect();
        self.scanned = true;
        self.scroll = 0;
    }


    pub fn busy(&self) -> bool {
        self.entries.iter().any(|e| !e.read)
    }

    /// Read the next book's title, author and cover (one per call, so the screen keeps up).
    pub fn tick(&mut self, storage: &mut Storage, usb: &mut Usb) -> bool {
        let Some(e) = self.entries.iter_mut().find(|e| !e.read) else { return false };
        e.read = true;
        let mut io = LibIo { storage, usb };
        let Some(bytes) = io.read_all(&e.src) else {
            e.problem = Some("Can't be read");
            return true;
        };
        match Book::open(&bytes) {
            Ok(b) => {
                e.title = short_title(&b.title);
                e.author = b.author.clone();
                e.chapters = b.chapters.len();
                e.cover = shelf_picture(&b).map(|i| i.shrink_to_fit(132, 196));
            }
            Err(p) => e.problem = Some(p),
        }
        true
    }

    // ---- layout ---------------------------------------------------------------------------

    fn column(r: Rect, px: u16) -> (i32, i32) {
        // About 70 characters a line at most.
        let w = (px as i32 * 34).min(r.w - 80).max(200);
        (r.x + (r.w - w) / 2, w)
    }
    fn page_area(r: Rect) -> Rect {
        // While the book is read aloud, the reading bar at the bottom of the screen mustn't
        // hide the page's last lines.
        let bar = if crate::speak::reading_for(crate::speak::BOOKS) { 110 } else { 0 };
        Rect::new(r.x, r.y + BAR + 20, r.w, r.h - BAR - 20 - 48 - bar)
    }
    fn back_btn(r: Rect) -> Rect {
        Rect::new(r.x + 12, r.y + 10, 100, 32)
    }
    fn aloud_btn(r: Rect) -> Rect {
        let c = Self::contents_btn(r);
        Rect::new(c.x - 8 - 136, c.y, 136, 32)
    }
    fn contents_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 12 - 44 - 8 - 44 - 12 - 110, r.y + 10, 110, 32)
    }
    fn smaller_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 12 - 44 - 8 - 44, r.y + 10, 44, 32)
    }
    fn bigger_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 12 - 44, r.y + 10, 44, 32)
    }
    fn contents_box(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 12 - 420, r.y + BAR + 4, 420, (r.h - BAR - 20).min(560))
    }
    fn tile(&self, r: Rect, k: usize) -> Rect {
        let cols = ((r.w - 40) / 172).max(1);
        Rect::new(r.x + 20 + (k as i32 % cols) * 172, r.y + 76 + (k as i32 / cols) * 300 - self.scroll, 160, 290)
    }

    /// Lay the chapter out again if the window or the size changed.
    fn ensure_layout(&mut self, r: Rect) {
        let px = SIZES[self.size];
        let (_, w) = Self::column(r, px);
        let ph = Self::page_area(r).h;
        let Some(rd) = &mut self.reading else { return };
        if rd.made_for == (w, px, ph) && rd.goto_permille.is_none() && rd.goto_anchor.is_none() {
            return;
        }
        // Keep the reader's place: the point of the chapter at the top of the page.
        let keep = rd.goto_permille.take().unwrap_or_else(|| {
            let top = rd.pages.get(rd.page).map(|p| p.0).unwrap_or(0);
            if rd.laid.height > 0 { (top as i64 * 1000 / rd.laid.height as i64) as u32 } else { 0 }
        });
        let doc = rd.book.chapter(rd.chapter).unwrap_or_default();
        let dir = String::from(epub::dir_of(&rd.book.chapters[rd.chapter].0));
        let book = &rd.book;
        let pictures = &mut rd.pictures;
        let mut size_of = |src: &str| -> Option<(u32, u32)> {
            let path = epub::join(&dir, src);
            if let Some((_, p)) = pictures.iter().find(|(p, _)| *p == path) {
                return p.as_ref().map(|i| (i.w as u32, i.h as u32));
            }
            let img = book.file(&path).and_then(|d| crate::image::decode(d).ok()).map(|i| i.shrink_to_fit(1600, 1600));
            let size = img.as_ref().map(|i| (i.w as u32, i.h as u32));
            pictures.push((path, img));
            size
        };
        // (A picture no taller than about two thirds of the page, so the words that go with it
        // can be on the same page: picture books are made that way.)
        let st = Style { px, serif: true, width: w, max_image_h: (ph * 7 / 10).max(200), ink: INK, justify: true };
        rd.laid = crate::reader::layout(&doc, &st, &mut size_of);
        let story_y = (rd.notice == Some(rd.chapter)).then(|| rd.laid.story_start()).flatten();
        rd.pages = rd.laid.pages(ph, story_y);
        rd.made_for = (w, px, ph);
        rd.scaled.clear();
        let story = core::mem::take(&mut rd.to_story).then_some(story_y).flatten();
        let y = match rd.goto_anchor.take().and_then(|a| rd.laid.anchor(&a)).or(story) {
            Some(y) => y,
            None => (keep as i64 * rd.laid.height as i64 / 1000) as i32,
        };
        rd.page = Laid::page_of(&rd.pages, y);
        if core::mem::take(&mut rd.read_on) {
            Self::read_page(rd);
        }
    }

    /// Remember where the open book is.
    fn note_place(&mut self) -> Option<String> {
        let rd = self.reading.as_ref()?;
        let e = self.entries.get(rd.entry)?;
        let top = rd.pages.get(rd.page).map(|p| p.0).unwrap_or(0);
        let pm = if rd.laid.height > 0 { (top as i64 * 1000 / rd.laid.height as i64) as u32 } else { 0 };
        let key = e.key();
        self.places.retain(|(k, _, _)| *k != key);
        self.places.insert(0, (key, rd.chapter, pm));
        self.places.truncate(200);
        Some(self.places_text())
    }

    // ---- drawing ---------------------------------------------------------------------------

    pub fn draw(&mut self, c: &mut Canvas, r: Rect) {
        if self.reading.is_some() {
            self.ensure_layout(r);
            self.draw_reading(c, r);
        } else {
            self.draw_shelf(c, r);
        }
    }

    fn draw_shelf(&self, c: &mut Canvas, r: Rect) {
        c.fill_rect(r.x, r.y, r.w, r.h, rgb(246, 242, 236));
        c.text(r.x + 22, r.y + 18, "Books", Size::Large, true, INK);
        if self.entries.is_empty() {
            let x = r.x + 40;
            c.text(x, r.y + 100, "No books yet", Size::Medium, true, INK);
            for (k, l) in [
                "E-books in the EPUB format (.epub) show up here, from:",
                "  -  a folder called Books in Theos storage (copy them there with Files),",
                "  -  a USB stick or drive that's plugged in.",
                "Thousands of free classics are at Standard Ebooks and Project Gutenberg.",
            ]
            .iter()
            .enumerate()
            {
                c.text(x, r.y + 144 + k as i32 * 28, l, Size::Small, false, DIM);
            }
            return;
        }
        let n = self.entries.len();
        c.text(r.x + 130, r.y + 26, &if n == 1 { String::from("1 book") } else { format!("{} books", n) }, Size::Small, false, DIM);
        let area = Rect::new(r.x, r.y + 64, r.w, r.h - 64);
        c.set_clip(area);
        for (k, e) in self.entries.iter().enumerate() {
            let t = self.tile(r, k);
            if t.y + t.h < area.y || t.y > area.y + area.h {
                continue;
            }
            let (cx, cy, cw, ch) = (t.x + 14, t.y, 132, 196);
            c.shadow(cx, cy + 3, cw, ch, 4, 10, 60);
            match &e.cover {
                Some(img) => {
                    c.fill_rect(cx, cy, cw, ch, rgb(230, 224, 214));
                    c.draw_image(img, cx + (cw - img.w as i32) / 2, cy + (ch - img.h as i32) / 2);
                }
                None => {
                    // A plain cloth cover with the title on it.
                    let hue = e.name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
                    let colors = [rgb(120, 40, 40), rgb(40, 70, 110), rgb(40, 90, 60), rgb(100, 70, 30), rgb(70, 50, 100)];
                    let cloth = colors[hue as usize % colors.len()];
                    let gold = rgb(222, 190, 120);
                    c.round_rect(cx, cy, cw, ch, 4, cloth);
                    // The spine's fold, and gold rules around the title.
                    c.fill_rect(cx + 8, cy, 3, ch, crate::gfx::mix(cloth, 0, 40));
                    c.fill_rect(cx + 22, cy + 22, cw - 36, 2, gold);
                    let lines = crate::docshell::wrap_lines(&e.title, cw - 36, 5);
                    for (j, l) in lines.iter().enumerate() {
                        c.text_centered(cx + 8 + (cw - 8) / 2, cy + 34 + j as i32 * 22, l, Size::Small, true, rgb(250, 240, 220));
                    }
                    c.fill_rect(cx + 22, cy + 42 + lines.len() as i32 * 22, cw - 36, 2, gold);
                    if !e.author.is_empty() {
                        let a = ellipsize(&e.author, cw - 30, Size::Small, false);
                        c.text_centered(cx + 8 + (cw - 8) / 2, cy + ch - 34, &a, Size::Small, false, gold);
                    }
                }
            }
            // How far through it is.
            if let Some((_, ch_at, _)) = self.places.iter().find(|(k2, _, _)| *k2 == e.key()) {
                if e.chapters > 0 {
                    let f = ((*ch_at + 1) as i32 * cw / e.chapters as i32).min(cw);
                    c.fill_rect(cx, cy + ch + 4, cw, 4, rgb(220, 212, 200));
                    c.fill_rect(cx, cy + ch + 4, f, 4, ACCENT);
                }
            }
            let lines = crate::docshell::wrap_lines(&e.title, t.w - 4, 2);
            for (j, l) in lines.iter().enumerate() {
                c.text_centered(t.x + t.w / 2, t.y + ch + 14 + j as i32 * 20, l, Size::Small, true, INK);
            }
            let who = e.problem.unwrap_or(&e.author);
            let who = ellipsize(who, t.w - 4, Size::Small, false);
            c.text_centered(t.x + t.w / 2, t.y + ch + 16 + lines.len() as i32 * 20, &who, Size::Small, false, DIM);
        }
        c.reset_clip();
    }

    fn draw_reading(&mut self, c: &mut Canvas, r: Rect) {
        c.fill_rect(r.x, r.y, r.w, r.h, PAPER);
        let px = SIZES[self.size];
        let size = self.size;
        let Some(rd) = &mut self.reading else { return };
        // The bar: back, the book's title, Contents, smaller and bigger.
        c.fill_rect(r.x, r.y + BAR - 1, r.w, 1, rgb(232, 226, 216));
        let btn = |c: &mut Canvas, b: Rect, label: &str, on: bool| {
            c.round_rect(b.x, b.y, b.w, b.h, 8, if on { rgb(236, 228, 216) } else { rgb(242, 237, 228) });
            c.text_centered(b.x + b.w / 2, b.y + 7, label, Size::Small, true, if on { INK } else { rgb(190, 182, 172) });
        };
        btn(c, Self::back_btn(r), "< Books", true);
        btn(c, Self::aloud_btn(r), if rd.aloud.is_some() { "Stop reading" } else { "Read aloud" }, true);
        btn(c, Self::contents_btn(r), "Contents", true);
        btn(c, Self::smaller_btn(r), "A-", size > 0);
        btn(c, Self::bigger_btn(r), "A+", size + 1 < SIZES.len());
        let title = ellipsize(&short_title(&rd.book.title), Self::aloud_btn(r).x - Self::back_btn(r).x - 140, Size::Small, true);
        c.text_centered(r.x + r.w / 2 - 30, r.y + 17, &title, Size::Small, true, DIM);

        let (x0, _) = Self::column(r, px);
        let area = Self::page_area(r);
        let (top, bottom) = rd.pages.get(rd.page).copied().unwrap_or((0, 0));
        let book = &rd.book;
        let pictures = &mut rd.pictures;
        let scaled = &mut rd.scaled;
        let dir = String::from(epub::dir_of(&rd.book.chapters[rd.chapter].0));
        let mut pic = |c: &mut Canvas, src: &str, b: Rect| -> bool {
            let path = epub::join(&dir, src);
            let k = match scaled.iter().position(|(p, sw, sh, _)| *p == path && *sw == b.w && *sh == b.h) {
                Some(k) => k,
                None => {
                    // Decoded once per chapter, scaled once per size.
                    if !pictures.iter().any(|(p, _)| *p == path) {
                        let img = book.file(&path).and_then(|d| crate::image::decode(d).ok()).map(|i| i.shrink_to_fit(1600, 1600));
                        pictures.push((path.clone(), img));
                    }
                    let Some(full) = pictures.iter().find(|(p, _)| *p == path).and_then(|(_, i)| i.as_ref()) else { return false };
                    scaled.push((path, b.w, b.h, full.shrink_to_fit(b.w.max(1) as usize, b.h.max(1) as usize)));
                    scaled.len() - 1
                }
            };
            let img = &scaled[k].3;
            c.draw_image(img, b.x + (b.w - img.w as i32) / 2, b.y + (b.h - img.h as i32) / 2);
            true
        };
        c.set_clip(area);
        rd.laid.draw(c, x0, area.y, top, bottom.max(top + 1), &mut pic);
        c.reset_clip();

        // Where we are.
        let foot = format!(
            "{}   \u{b7}   page {} of {}   \u{b7}   part {} of {}",
            ellipsize(&rd.book.chapters[rd.chapter].1, r.w / 3, Size::Small, false),
            rd.page + 1,
            rd.pages.len(),
            rd.chapter + 1,
            rd.book.chapters.len()
        );
        c.text_centered(r.x + r.w / 2, r.y + r.h - 34, &foot, Size::Small, false, DIM);

        if rd.contents {
            let b = Self::contents_box(r);
            c.shadow(b.x, b.y + 4, b.w, b.h, 12, 18, 90);
            c.round_rect(b.x, b.y, b.w, b.h, 12, rgb(255, 255, 255));
            c.set_clip(Rect::new(b.x, b.y + 6, b.w, b.h - 12));
            for (k, (_, name)) in rd.book.chapters.iter().enumerate() {
                let y = b.y + 10 + k as i32 * 36 - rd.contents_scroll;
                if y + 36 < b.y || y > b.y + b.h {
                    continue;
                }
                if k == rd.chapter {
                    c.round_rect(b.x + 8, y, b.w - 16, 32, 6, rgb(246, 236, 222));
                }
                let n = ellipsize(name, b.w - 40, Size::Small, k == rd.chapter);
                c.text(b.x + 20, y + 7, &n, Size::Small, k == rd.chapter, INK);
            }
            c.reset_clip();
        }
    }

    // ---- input ---------------------------------------------------------------------------

    /// Open book `k` where it was left.
    /// The book being read: its file's name and size, and its title.
    pub fn now_reading(&self) -> Option<(String, u64, String)> {
        let e = self.entries.get(self.reading.as_ref()?.entry)?;
        Some((e.name.clone(), e.size, e.title.clone()))
    }

    /// Open one book by its file (from the Applications menu's search).
    pub fn open_file(&mut self, name: &str, storage: &mut Storage, usb: &mut Usb) -> BooksAction {
        match self.entries.iter().position(|e| e.name == name) {
            Some(k) => self.open_book(k, storage, usb),
            None => BooksAction::None,
        }
    }

    fn open_book(&mut self, k: usize, storage: &mut Storage, usb: &mut Usb) -> BooksAction {
        let Some(e) = self.entries.get(k) else { return BooksAction::None };
        let mut io = LibIo { storage, usb };
        let Some(bytes) = io.read_all(&e.src) else { return BooksAction::None };
        let book = match Book::open(&bytes) {
            Ok(b) => b,
            Err(p) => {
                self.entries[k].problem = Some(p);
                return BooksAction::Redraw;
            }
        };
        let place = self.places.iter().find(|(key, _, _)| *key == e.key()).map(|(_, c, p)| (*c, *p));
        // Never opened: a Project Gutenberg book opens where the book starts, past the notice
        // about the e-book (in one of its first parts), as a printed book's first page would.
        let notice = (0..book.chapters.len().min(4)).find(|&k| book.file(&book.chapters[k].0).is_some_and(|d| d.windows(12).any(|w| w == b"*** START OF")));
        // (Where the notice ends its part, the book starts with the next.)
        let story = place.is_none().then_some(notice).flatten().map(|k| if book.file(&book.chapters[k].0).is_some_and(nothing_after_notice) { (k + 1).min(book.chapters.len() - 1) } else { k });
        let (chapter, pm) = place.unwrap_or((story.unwrap_or(0), 0));
        let chapter = chapter.min(book.chapters.len() - 1);
        kprintln!("books: reading \"{}\" ({} parts), from part {}", book.title, book.chapters.len(), chapter + 1);
        self.reading = Some(Reading {
            entry: k,
            book,
            chapter,
            laid: Laid::default(),
            pages: Vec::new(),
            page: 0,
            made_for: (0, 0, 0),
            pictures: Vec::new(),
            scaled: Vec::new(),
            contents: false,
            contents_scroll: 0,
            goto_permille: Some(pm),
            goto_anchor: None,
            to_story: story.is_some() && story == notice,
            notice,
            aloud: None,
            read_on: false,
        });
        BooksAction::Redraw
    }

    /// Read aloud from the top of the page shown.
    fn read_page(rd: &mut Reading) {
        let top = rd.pages.get(rd.page).map(|p| p.0).unwrap_or(0);
        let (text, map) = rd.laid.text_from(top);
        if text.trim().is_empty() {
            return;
        }
        crate::speak::say(crate::speak::BOOKS, &text);
        rd.aloud = crate::speak::reading_for(crate::speak::BOOKS).then_some(map);
    }

    /// While reading aloud: turn to the page being read, and go on into the next chapter at
    /// the end of one. True if the page changed.
    pub fn follow(&mut self) -> bool {
        let Some(rd) = &mut self.reading else { return false };
        let Some(map) = &rd.aloud else { return false };
        if crate::speak::reading_for(crate::speak::BOOKS) {
            let Some(st) = crate::speak::state() else { return false };
            let y = map.iter().rev().find(|(at, _)| *at <= st.start).map(|(_, y)| *y).unwrap_or(0);
            let page = Laid::page_of(&rd.pages, y);
            if page != rd.page {
                rd.page = page;
                return true;
            }
            return false;
        }
        rd.aloud = None;
        if crate::speak::finished(crate::speak::BOOKS) && rd.chapter + 1 < rd.book.chapters.len() {
            let next = rd.chapter + 1;
            self.go_chapter(next, false, None);
            if let Some(rd) = &mut self.reading {
                rd.read_on = true;
            }
        }
        true
    }

    fn go_chapter(&mut self, k: usize, at_end: bool, anchor: Option<String>) {
        let Some(rd) = &mut self.reading else { return };
        if k >= rd.book.chapters.len() {
            return;
        }
        rd.chapter = k;
        rd.pictures.clear();
        rd.scaled.clear();
        rd.goto_permille = Some(if at_end { 1000 } else { 0 });
        rd.goto_anchor = anchor;
        rd.contents = false;
    }

    /// Next (or previous) page, into the next chapter at the end of one.
    fn turn(&mut self, forward: bool) -> BooksAction {
        let Some(rd) = &mut self.reading else { return BooksAction::None };
        if forward {
            if rd.page + 1 < rd.pages.len() {
                rd.page += 1;
            } else if rd.chapter + 1 < rd.book.chapters.len() {
                let next = rd.chapter + 1;
                self.go_chapter(next, false, None);
                return self.note_place().map(BooksAction::SavePlaces).unwrap_or(BooksAction::Redraw);
            } else {
                return BooksAction::None;
            }
        } else if rd.page > 0 {
            rd.page -= 1;
        } else if rd.chapter > 0 {
            let prev = rd.chapter - 1;
            self.go_chapter(prev, true, None);
        } else {
            return BooksAction::None;
        }
        BooksAction::Redraw
    }

    fn close_book(&mut self) -> BooksAction {
        if crate::speak::reading_for(crate::speak::BOOKS) {
            crate::speak::stop();
        }
        let save = self.note_place();
        self.reading = None;
        match save {
            Some(t) => BooksAction::SavePlaces(t),
            None => BooksAction::Redraw,
        }
    }

    /// Where the book being read is open now, with every book's place, to keep (Books.txt).
    pub fn place_now(&mut self) -> Option<String> {
        self.note_place()
    }

    /// The window is closing: keep the place.
    pub fn closed(&mut self) -> Option<String> {
        if crate::speak::reading_for(crate::speak::BOOKS) {
            crate::speak::stop();
        }
        let save = self.note_place();
        self.reading = None;
        save
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, storage: &mut Storage, usb: &mut Usb) -> BooksAction {
        if self.reading.is_none() {
            for k in 0..self.entries.len() {
                if self.tile(r, k).contains(x, y) && y > r.y + 64 {
                    return self.open_book(k, storage, usb);
                }
            }
            return BooksAction::None;
        }
        let px = SIZES[self.size];
        // The contents list, if open.
        if let Some(rd) = &mut self.reading {
            if rd.contents {
                let b = Self::contents_box(r);
                if b.contains(x, y) {
                    let k = ((y - b.y - 10 + rd.contents_scroll) / 36) as usize;
                    if k < rd.book.chapters.len() {
                        self.go_chapter(k, false, None);
                        return self.note_place().map(BooksAction::SavePlaces).unwrap_or(BooksAction::Redraw);
                    }
                    return BooksAction::None;
                }
                rd.contents = false;
                if !Self::contents_btn(r).contains(x, y) {
                    return BooksAction::Redraw;
                }
                return BooksAction::Redraw;
            }
        }
        if Self::back_btn(r).contains(x, y) {
            return self.close_book();
        }
        if Self::aloud_btn(r).contains(x, y) {
            if let Some(rd) = &mut self.reading {
                if rd.aloud.take().is_some() {
                    crate::speak::stop();
                } else {
                    Self::read_page(rd);
                }
            }
            return BooksAction::Redraw;
        }
        if Self::contents_btn(r).contains(x, y) {
            if let Some(rd) = &mut self.reading {
                rd.contents = true;
                rd.contents_scroll = (rd.chapter as i32 * 36 - 100).max(0);
            }
            return BooksAction::Redraw;
        }
        if Self::smaller_btn(r).contains(x, y) && self.size > 0 {
            self.size -= 1;
            return BooksAction::SavePlaces(self.places_text());
        }
        if Self::bigger_btn(r).contains(x, y) && self.size + 1 < SIZES.len() {
            self.size += 1;
            return BooksAction::SavePlaces(self.places_text());
        }
        // A link on the page.
        let area = Self::page_area(r);
        if let Some(rd) = &self.reading {
            let (x0, _) = Self::column(r, px);
            let top = rd.pages.get(rd.page).map(|p| p.0).unwrap_or(0);
            if let Some(href) = rd.laid.link_at(x - x0, y - area.y + top) {
                if let Some((k, anchor)) = rd.book.resolve(rd.chapter, &href) {
                    self.go_chapter(k, false, anchor);
                    return BooksAction::Redraw;
                }
            }
        }
        if area.contains(x, y) {
            // The left third goes back a page, the rest forward.
            return self.turn(x >= r.x + r.w / 3);
        }
        BooksAction::None
    }

    pub fn on_wheel(&mut self, delta: i8, r: Rect) -> BooksAction {
        match &mut self.reading {
            Some(rd) if rd.contents => {
                let max = (rd.book.chapters.len() as i32 * 36 - Self::contents_box(r).h + 20).max(0);
                rd.contents_scroll = (rd.contents_scroll + delta as i32 * 72).clamp(0, max);
                BooksAction::Redraw
            }
            Some(_) => self.turn(delta > 0),
            None => {
                let cols = ((r.w - 40) / 172).max(1) as usize;
                let rows = self.entries.len().div_ceil(cols) as i32;
                let max = (rows * 300 + 90 - r.h).max(0);
                self.scroll = (self.scroll + delta as i32 * 80).clamp(0, max);
                BooksAction::Redraw
            }
        }
    }

    /// Keys: None if not used here.
    pub fn on_key(&mut self, sc: u8) -> Option<BooksAction> {
        if sc & 0x80 != 0 {
            return Some(BooksAction::None);
        }
        self.reading.as_ref()?;
        Some(match sc {
            0x4D | 0x51 | 0x39 => self.turn(true),
            0x4B | 0x49 => self.turn(false),
            0x01 => {
                if let Some(rd) = &mut self.reading {
                    if rd.contents {
                        rd.contents = false;
                        return Some(BooksAction::Redraw);
                    }
                }
                self.close_book()
            }
            _ => BooksAction::None,
        })
    }
}