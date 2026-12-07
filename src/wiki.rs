//! The Encyclopedia app: Wikipedia (or any site Kiwix packs) read from a ZIM file, without the
//! internet. Files come from the "books" folder of Solon's stick, an Encyclopedia or Books
//! folder in Solon storage, and USB drives. Type in the box to find an article by its title;
//! links go to other articles, Back returns, Home shows the first page.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::epub::{dir_of, join};
use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::image::Image;
use crate::library::Storage;
use crate::movie::Io;
use crate::movieui::LibIo;
use crate::photos::{ellipsize, Source};
use crate::reader::{Laid, Style};
use crate::textfield::{TextEvent, TextField};
use crate::usb::Usb;
use crate::zim::{At, Kind, Zim};

const INK: u32 = rgb(32, 33, 36);
const DIM: u32 = rgb(108, 112, 120);
const BAR: i32 = 56;
const ROW: i32 = 34;

pub enum WikiAction {
    None,
    Redraw,
}

struct ZimIo<'a> {
    io: LibIo<'a>,
    src: &'a Source,
}

impl At for ZimIo<'_> {
    fn at(&mut self, off: u64, len: usize) -> Option<Vec<u8>> {
        self.io.read(self.src, off, len)
    }
}

struct File {
    name: String,
    src: Source,
    size: u64,
    title: String,
    about: String,
    zim: Option<Zim>,
    problem: Option<&'static str>,
}

struct Page {
    entry: u32,
    /// Its path with the namespace ("C/Paris"), for following its links.
    path: String,
    laid: Laid,
    doc: crate::html::Doc,
    made_for: i32,
    scroll: i32,
    goto_anchor: Option<String>,
    /// Reading aloud: where each line of the text being read starts in it, and its place.
    aloud: Option<Vec<(usize, i32)>>,
}

pub struct WikiApp {
    files: Vec<File>,
    scanned: bool,
    drives: Vec<(u32, usize)>,
    open: Option<usize>,
    page: Option<Page>,
    /// Pages to go back to: (entry, scroll).
    back: Vec<(u32, i32)>,
    search: TextField,
    search_focus: bool,
    results: Vec<(u32, String)>,
    sel: usize,
    /// Pictures on the page, decoded once, and scaled to how they're shown.
    pictures: Vec<(String, Option<Image>)>,
    scaled: Vec<(String, i32, i32, Image)>,
    list_scroll: i32,
    note: Option<String>,
    body: Rect,
}

fn is_zim(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".zim")
}

fn size_text(b: u64) -> String {
    if b >= 1 << 30 {
        format!("{}.{} GB", b >> 30, (b % (1 << 30)) * 10 >> 30)
    } else {
        format!("{} MB", (b >> 20).max(1))
    }
}

impl WikiApp {
    pub fn new() -> WikiApp {
        WikiApp {
            files: Vec::new(),
            scanned: false,
            drives: Vec::new(),
            open: None,
            page: None,
            back: Vec::new(),
            search: TextField::any("", 80, false),
            search_focus: false,
            results: Vec::new(),
            sel: 0,
            pictures: Vec::new(),
            scaled: Vec::new(),
            list_scroll: 0,
            note: None,
            body: Rect::new(0, 0, 0, 0),
        }
    }

    /// Find the encyclopedias (when the window opens); one alone opens straight away.
    pub fn opened(&mut self, storage: &mut Storage, usb: &mut Usb) {
        let drives: Vec<(u32, usize)> = usb.sources().iter().filter(|s| !s.phone).map(|s| (s.drive, s.vol)).collect();
        if self.scanned && drives == self.drives {
            return;
        }
        // A drive with the open file went away: back to the list.
        self.drives = drives;
        let mut found: Vec<(String, Source, u64)> = Vec::new();
        if let Ok(list) = crate::display::boot_folder(storage, usb, "books") {
            for e in list.into_iter().filter(|e| !e.is_dir && is_zim(&e.name)) {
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
                            if depth < 2 && (depth > 0 || lower == "encyclopedia" || lower == "books" || lower == "documents") {
                                stack.push((e, depth + 1));
                            }
                        } else if is_zim(&e.name) {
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
                        if depth < 2 && !e.name.starts_with('.') {
                            stack.push((e, depth + 1));
                        }
                    } else if is_zim(&e.name) {
                        found.push((e.name.clone(), Source::Usb { drive: s.drive, vol: s.vol, entry: e.clone() }, e.size));
                    }
                }
            }
        }
        found.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        found.dedup_by(|a, b| a.0 == b.0 && a.2 == b.2);
        kprintln!("wiki: {} encyclopedia file(s) found", found.len());
        let keep = self.open.and_then(|k| self.files.get(k)).map(|f| (f.name.clone(), f.size));
        let mut old = core::mem::take(&mut self.files);
        self.files = found
            .into_iter()
            .map(|(name, src, size)| {
                // Already open ones stay open.
                if let Some(k) = old.iter().position(|f| f.name == name && f.size == size) {
                    let mut f = old.swap_remove(k);
                    f.src = src;
                    return f;
                }
                File { title: String::from(name.trim_end_matches(".zim")), name, src, size, about: String::new(), zim: None, problem: None }
            })
            .collect();
        self.open = keep.and_then(|(n, s)| self.files.iter().position(|f| f.name == n && f.size == s));
        if self.open.is_none() {
            self.page = None;
            self.back.clear();
        }
        for k in 0..self.files.len() {
            self.load(k, storage, usb);
        }
        if self.open.is_none() && self.files.len() == 1 && self.files[0].zim.is_some() {
            self.open_file(0, storage, usb);
        }
        self.scanned = true;
    }

    /// Read a file's header and what it's called.
    fn load(&mut self, k: usize, storage: &mut Storage, usb: &mut Usb) {
        let f = &mut self.files[k];
        if f.zim.is_some() || f.problem.is_some() {
            return;
        }
        let mut rd = ZimIo { io: LibIo { storage, usb }, src: &f.src };
        match Zim::open(&mut rd) {
            Ok(mut z) => {
                if let Some(t) = z.meta(&mut rd, "Title").filter(|t| !t.trim().is_empty()) {
                    f.title = t;
                }
                f.about = z.meta(&mut rd, "Description").unwrap_or_default();
                f.zim = Some(z);
            }
            Err(p) => f.problem = Some(p),
        }
    }

    fn open_file(&mut self, k: usize, storage: &mut Storage, usb: &mut Usb) {
        self.open = Some(k);
        self.back.clear();
        self.page = None;
        self.go_home(storage, usb);
    }

    fn go_home(&mut self, storage: &mut Storage, usb: &mut Usb) {
        let Some(k) = self.open else { return };
        let f = &mut self.files[k];
        let Some(z) = f.zim.as_mut() else { return };
        let mut rd = ZimIo { io: LibIo { storage, usb }, src: &f.src };
        match z.main_page(&mut rd) {
            Some(i) => {
                self.show(i, 0, None, storage, usb);
            }
            None => self.note = Some(String::from("This file has no first page: type what you're looking for above")),
        }
    }

    /// "Surprise me": an article picked at random.
    fn surprise(&mut self, storage: &mut Storage, usb: &mut Usb) {
        let Some(k) = self.open else { return };
        let seed = crate::cpu::now_us() ^ (crate::interrupts::TICKS.load(core::sync::atomic::Ordering::Relaxed) << 20);
        let f = &mut self.files[k];
        let Some(z) = f.zim.as_mut() else { return };
        let mut rd = ZimIo { io: LibIo { storage, usb }, src: &f.src };
        match z.random_article(&mut rd, seed) {
            Some(i) => {
                self.show(i, 0, None, storage, usb);
            }
            None => self.note = Some(String::from("Couldn't find an article to show")),
        }
    }

    /// Show entry `i` (an article), scrolled to `scroll` or to an anchor.
    fn show(&mut self, i: u32, scroll: i32, anchor: Option<String>, storage: &mut Storage, usb: &mut Usb) -> bool {
        let Some(k) = self.open else { return false };
        // Another article: stop reading the last one aloud.
        if crate::speak::reading_for(crate::speak::ENCYCLOPEDIA) {
            crate::speak::stop();
        }
        let f = &mut self.files[k];
        let Some(z) = f.zim.as_mut() else { return false };
        let mut rd = ZimIo { io: LibIo { storage, usb }, src: &f.src };
        let Some((i, e)) = z.resolve(&mut rd, i) else { return false };
        let Kind::Blob { mime, .. } = e.kind else { return false };
        if !z.mime(mime).starts_with("text/html") {
            self.note = Some(String::from("That's not an article"));
            return false;
        }
        let Some((_, html)) = z.content(&mut rd, i) else {
            self.note = Some(String::from("That article can't be read"));
            return false;
        };
        let doc = crate::html::parse(&String::from_utf8_lossy(&html));
        kprintln!("wiki: \"{}\" ({} bytes)", e.name(), html.len());
        if let Some(p) = self.page.take() {
            if p.entry != i {
                self.back.push((p.entry, p.scroll));
                if self.back.len() > 100 {
                    self.back.remove(0);
                }
            }
        }
        self.pictures.clear();
        self.scaled.clear();
        self.note = None;
        self.page = Some(Page { entry: i, path: format!("{}/{}", e.ns as char, e.url), laid: Laid::default(), doc, made_for: 0, scroll, goto_anchor: anchor, aloud: None });
        true
    }

    /// Follow a link on the page.
    fn follow(&mut self, href: &str, storage: &mut Storage, usb: &mut Usb) -> bool {
        if href.contains("://") || href.starts_with("mailto:") || href.starts_with("//") {
            self.note = Some(String::from("That link is to a website: Solon stays offline"));
            return true;
        }
        let (path, frag) = match href.split_once('#') {
            Some((p, f)) => (p, Some(String::from(f))),
            None => (href, None),
        };
        let Some(page) = &mut self.page else { return false };
        if path.is_empty() {
            page.goto_anchor = frag;
            return true;
        }
        let path = path.split('?').next().unwrap_or("");
        let full = join(dir_of(&page.path), path);
        let Some(k) = self.open else { return false };
        let f = &mut self.files[k];
        let Some(z) = f.zim.as_mut() else { return false };
        let mut rd = ZimIo { io: LibIo { storage, usb }, src: &f.src };
        let found = match full.split_once('/') {
            Some((ns, rest)) if ns.len() == 1 => z.find(&mut rd, ns.as_bytes()[0], rest),
            _ => None,
        }
        .or_else(|| {
            let ns = z.content_ns;
            z.find(&mut rd, ns, &full)
        });
        match found {
            Some(i) => {
                self.show(i, 0, frag, storage, usb);
            }
            None => self.note = Some(String::from("That article isn't in this file")),
        }
        true
    }

    // ---- layout ---------------------------------------------------------------------------

    fn column(r: Rect) -> (i32, i32) {
        let w = (r.w - 80).clamp(240, 860);
        (r.x + (r.w - w) / 2, w)
    }
    fn area(r: Rect) -> Rect {
        Rect::new(r.x, r.y + BAR, r.w, r.h - BAR)
    }
    fn back_btn(r: Rect) -> Rect {
        Rect::new(r.x + 12, r.y + 12, 40, 32)
    }
    fn home_btn(r: Rect) -> Rect {
        Rect::new(r.x + 58, r.y + 12, 70, 32)
    }
    fn surprise_btn(r: Rect) -> Rect {
        Rect::new(r.x + 134, r.y + 12, 124, 32)
    }
    fn files_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 12 - 120, r.y + 12, 120, 32)
    }
    fn aloud_btn(r: Rect) -> Rect {
        Rect::new(r.x + r.w - 12 - 120 - 8 - 130, r.y + 12, 130, 32)
    }
    fn search_box(r: Rect) -> Rect {
        let w = (r.w - 620).clamp(200, 560);
        Rect::new(r.x + (r.w - w) / 2, r.y + 12, w, 32)
    }
    fn results_box(&self, r: Rect) -> Rect {
        let s = Self::search_box(r);
        Rect::new(s.x, s.y + s.h + 4, s.w, self.results.len() as i32 * ROW + 8)
    }

    fn ensure_layout(&mut self, r: Rect, storage: &mut Storage, usb: &mut Usb) {
        let (_, w) = Self::column(r);
        let ah = Self::area(r).h;
        let Some(p) = &mut self.page else { return };
        if p.made_for != w {
            let st = Style { px: 17, serif: false, width: w, max_image_h: (ah * 2 / 3).max(120), ink: INK, justify: false };
            // Only pictures that are in the file.
            let f = &mut self.files[self.open.unwrap_or(0)];
            let mut rd = ZimIo { io: LibIo { storage, usb }, src: &f.src };
            let mut z = f.zim.as_mut();
            let dir = String::from(dir_of(&p.path));
            let pictures = &mut self.pictures;
            let mut size_of = |src: &str| -> Option<(u32, u32)> {
                let full = join(&dir, src.split('?').next().unwrap_or(""));
                if let Some((_, img)) = pictures.iter().find(|(p, _)| *p == full) {
                    return img.as_ref().map(|i| (i.w as u32, i.h as u32));
                }
                let z = z.as_mut()?;
                let (ns, rest) = full.split_once('/')?;
                let i = z.find(&mut rd, *ns.as_bytes().first()?, rest)?;
                z.resolve(&mut rd, i)?;
                // There; its size is the tag's (Wikipedia's pictures all have one).
                Some((0, 0))
            };
            p.laid = crate::reader::layout(&p.doc, &st, &mut size_of);
            p.made_for = w;
            self.scaled.clear();
        }
        if let Some(a) = p.goto_anchor.take() {
            if let Some(y) = p.laid.anchor(&a) {
                p.scroll = y - 10;
            }
        }
        let max = (p.laid.height + 40 - ah).max(0);
        p.scroll = p.scroll.clamp(0, max);
    }

    /// While reading aloud: keep the sentence being read on screen. True if it scrolled.
    pub fn follow_reading(&mut self) -> bool {
        let r = self.body;
        let Some(p) = &mut self.page else { return false };
        let Some(map) = &p.aloud else { return false };
        if !crate::speak::reading_for(crate::speak::ENCYCLOPEDIA) {
            p.aloud = None;
            return true;
        }
        let Some(st) = crate::speak::state() else { return false };
        let y = map.iter().rev().find(|(at, _)| *at <= st.start).map(|(_, y)| *y).unwrap_or(0);
        let h = Self::area(r).h;
        if y < p.scroll || y > p.scroll + h - 120 {
            p.scroll = (y - 40).max(0);
            return true;
        }
        false
    }

    pub fn scroll_info(&self, r: Rect) -> Option<(Rect, i32, i32)> {
        let p = self.page.as_ref()?;
        let a = Self::area(r);
        let max = (p.laid.height + 40 - a.h).max(0);
        (max > 0).then_some((a, max, p.scroll))
    }

    pub fn set_scroll(&mut self, v: i32) {
        if let Some(p) = &mut self.page {
            p.scroll = v.max(0);
        }
    }

    // ---- drawing ---------------------------------------------------------------------------

    pub fn draw(&mut self, c: &mut Canvas, r: Rect, storage: &mut Storage, usb: &mut Usb) {
        self.body = r;
        c.fill_rect(r.x, r.y, r.w, r.h, rgb(255, 255, 255));
        if self.open.is_none() {
            self.draw_list(c, r);
            return;
        }
        self.ensure_layout(r, storage, usb);
        let area = Self::area(r);
        if let Some(p) = &self.page {
            let (x0, _) = Self::column(r);
            let top = p.scroll;
            let k = self.open.unwrap();
            let f = &mut self.files[k];
            let path = p.path.clone();
            let pictures = &mut self.pictures;
            let scaled = &mut self.scaled;
            let mut rd = ZimIo { io: LibIo { storage, usb }, src: &f.src };
            let mut z = f.zim.as_mut();
            let mut pic = |c: &mut Canvas, src: &str, b: Rect| -> bool {
                let full_path = join(dir_of(&path), src.split('?').next().unwrap_or(""));
                let k = match scaled.iter().position(|(p, w, h, _)| *p == full_path && *w == b.w && *h == b.h) {
                    Some(k) => k,
                    None => {
                        if !pictures.iter().any(|(p, _)| *p == full_path) {
                            let img = z.as_mut().and_then(|z| {
                                let (ns, rest) = full_path.split_once('/')?;
                                let i = z.find(&mut rd, *ns.as_bytes().first()?, rest)?;
                                let (_, d) = z.content(&mut rd, i)?;
                                crate::image::decode(&d).ok()
                            });
                            pictures.push((full_path.clone(), img));
                        }
                        let Some(img) = pictures.iter().find(|(p, _)| *p == full_path).and_then(|(_, i)| i.as_ref()) else { return false };
                        scaled.push((full_path, b.w, b.h, img.shrink_to_fit(b.w.max(1) as usize, b.h.max(1) as usize)));
                        scaled.len() - 1
                    }
                };
                let img = &scaled[k].3;
                c.draw_image(img, b.x + (b.w - img.w as i32) / 2, b.y + (b.h - img.h as i32) / 2);
                true
            };
            c.set_clip(area);
            p.laid.draw(c, x0, area.y + 20, top, top + area.h, &mut pic);
            c.reset_clip();
        } else if let Some(n) = &self.note {
            c.text_centered(r.x + r.w / 2, area.y + 80, n, Size::Small, false, DIM);
        }
        self.draw_bar(c, r);
    }

    fn draw_bar(&self, c: &mut Canvas, r: Rect) {
        c.fill_rect(r.x, r.y, r.w, BAR, rgb(248, 249, 250));
        c.fill_rect(r.x, r.y + BAR - 1, r.w, 1, rgb(222, 226, 230));
        let btn = |c: &mut Canvas, b: Rect, label: &str, on: bool| {
            c.round_rect(b.x, b.y, b.w, b.h, 8, rgb(234, 236, 240));
            c.text_centered(b.x + b.w / 2, b.y + 7, label, Size::Small, true, if on { INK } else { rgb(180, 184, 190) });
        };
        btn(c, Self::back_btn(r), "<", !self.back.is_empty());
        btn(c, Self::home_btn(r), "Home", true);
        if self.open.is_some() && Self::search_box(r).x > Self::surprise_btn(r).x + Self::surprise_btn(r).w + 8 {
            btn(c, Self::surprise_btn(r), "Surprise me", true);
        }
        btn(c, Self::files_btn(r), if self.files.len() > 1 { "Other files" } else { "About" }, true);
        if let Some(p) = &self.page {
            btn(c, Self::aloud_btn(r), if p.aloud.is_some() { "Stop reading" } else { "Read aloud" }, true);
        }
        let s = Self::search_box(r);
        if self.search_focus {
            self.search.draw(c, s);
        } else {
            c.round_rect(s.x, s.y, s.w, s.h, 6, rgb(255, 255, 255));
            c.outline_rect(s.x, s.y, s.w, s.h, rgb(200, 204, 210));
            let t = if self.search.text.is_empty() { "Search" } else { self.search.text.as_str() };
            c.text(s.x + 12, s.y + 8, t, Size::Small, false, if self.search.text.is_empty() { rgb(150, 154, 160) } else { INK });
        }
        if let Some(n) = &self.note {
            if self.page.is_some() {
                let w = text_width(n, Size::Small, false) + 32;
                c.round_rect(r.x + (r.w - w) / 2, r.y + r.h - 52, w, 36, 18, rgb(50, 54, 62));
                c.text_centered(r.x + r.w / 2, r.y + r.h - 43, n, Size::Small, false, rgb(255, 255, 255));
            }
        }
        if self.search_focus && !self.results.is_empty() {
            let b = self.results_box(r);
            c.shadow(b.x, b.y + 4, b.w, b.h, 10, 16, 80);
            c.round_rect(b.x, b.y, b.w, b.h, 10, rgb(255, 255, 255));
            for (k, (_, t)) in self.results.iter().enumerate() {
                let y = b.y + 4 + k as i32 * ROW;
                if k == self.sel {
                    c.round_rect(b.x + 4, y, b.w - 8, ROW, 6, rgb(232, 241, 252));
                }
                c.text(b.x + 16, y + 8, &ellipsize(t, b.w - 32, Size::Small, false), Size::Small, false, INK);
            }
        }
    }

    fn draw_list(&self, c: &mut Canvas, r: Rect) {
        c.text(r.x + 24, r.y + 20, "Encyclopedia", Size::Large, true, INK);
        if self.files.is_empty() {
            let x = r.x + 40;
            let mut y = r.y + 96;
            c.text(x, y, "Wikipedia, without the internet", Size::Medium, true, INK);
            y += 44;
            for l in [
                "Kiwix packs all of Wikipedia, with its pictures, into one file you can keep. To get one:",
                "",
                "1.  On a computer with the internet, go to  library.kiwix.org  and choose Wikipedia",
                "     in your language. The \"top\" files have the best-known articles (\"mini\": the start of",
                "     each, about 300 MB); the whole of Wikipedia is about 100 GB, or 50 GB with no pictures.",
                "2.  Save the .zim file onto a USB drive (exFAT or NTFS for files over 4 GB).",
                "3.  Plug the drive in here, or copy the file into a folder called Encyclopedia in",
                "     Solon storage with Files.",
                "",
                "Wiktionary, Project Gutenberg, WikiHow and many more come the same way.",
            ] {
                c.text(x, y, l, Size::Small, false, DIM);
                y += 28;
            }
            return;
        }
        c.text(r.x + 24, r.y + 64, "Choose one to open:", Size::Small, false, DIM);
        for (k, f) in self.files.iter().enumerate() {
            let b = self.file_row(r, k);
            if b.y + b.h < r.y + 90 || b.y > r.y + r.h {
                continue;
            }
            c.round_rect(b.x, b.y, b.w, b.h, 10, rgb(246, 247, 249));
            c.text(b.x + 18, b.y + 12, &ellipsize(&f.title, b.w - 160, Size::Small, true), Size::Small, true, INK);
            let sub = match f.problem {
                Some(p) => String::from(p),
                None => format!("{}   \u{b7}   {}", f.about, f.name),
            };
            c.text(b.x + 18, b.y + 38, &ellipsize(&sub, b.w - 160, Size::Small, false), Size::Small, false, DIM);
            let s = size_text(f.size);
            c.text(b.x + b.w - 18 - text_width(&s, Size::Small, false), b.y + 12, &s, Size::Small, false, DIM);
        }
    }

    fn file_row(&self, r: Rect, k: usize) -> Rect {
        Rect::new(r.x + 24, r.y + 96 + k as i32 * 76 - self.list_scroll, (r.w - 48).min(900), 66)
    }

    // ---- input ---------------------------------------------------------------------------

    /// Start a search for these words (from the Applications menu's search): the box holds
    /// them and shows what was found, ready to pick from.
    pub fn look_up(&mut self, text: &str, storage: &mut Storage, usb: &mut Usb) {
        if self.open.is_none() {
            return;
        }
        self.search = TextField::any(text, 80, false);
        self.search_focus = true;
        self.run_search(storage, usb);
    }

    fn run_search(&mut self, storage: &mut Storage, usb: &mut Usb) {
        self.results.clear();
        self.sel = 0;
        let Some(k) = self.open else { return };
        let f = &mut self.files[k];
        let Some(z) = f.zim.as_mut() else { return };
        let mut rd = ZimIo { io: LibIo { storage, usb }, src: &f.src };
        self.results = z.search(&mut rd, &self.search.text, 10);
    }

    fn pick(&mut self, n: usize, storage: &mut Storage, usb: &mut Usb) -> WikiAction {
        if let Some((i, _)) = self.results.get(n).cloned() {
            self.search_focus = false;
            self.search = TextField::any("", 80, false);
            self.results.clear();
            self.show(i, 0, None, storage, usb);
        }
        WikiAction::Redraw
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, storage: &mut Storage, usb: &mut Usb) -> WikiAction {
        self.note = None;
        if self.open.is_none() {
            for k in 0..self.files.len() {
                if self.file_row(r, k).contains(x, y) && y > r.y + 90 && self.files[k].zim.is_some() {
                    self.open_file(k, storage, usb);
                    return WikiAction::Redraw;
                }
            }
            return WikiAction::None;
        }
        if self.search_focus && !self.results.is_empty() {
            let b = self.results_box(r);
            if b.contains(x, y) {
                let n = ((y - b.y - 4) / ROW).max(0) as usize;
                return self.pick(n, storage, usb);
            }
        }
        let was = self.search_focus;
        self.search_focus = Self::search_box(r).contains(x, y);
        if self.search_focus {
            return WikiAction::Redraw;
        }
        if Self::back_btn(r).contains(x, y) {
            if let Some((i, s)) = self.back.pop() {
                let n = self.back.len();
                self.page = None; // not put on the back list again
                self.show(i, s, None, storage, usb);
                self.back.truncate(n);
            }
            return WikiAction::Redraw;
        }
        if Self::home_btn(r).contains(x, y) {
            self.go_home(storage, usb);
            return WikiAction::Redraw;
        }
        if self.open.is_some() && Self::surprise_btn(r).contains(x, y) && Self::search_box(r).x > Self::surprise_btn(r).x + Self::surprise_btn(r).w + 8 {
            self.surprise(storage, usb);
            return WikiAction::Redraw;
        }
        if Self::aloud_btn(r).contains(x, y) {
            if let Some(p) = &mut self.page {
                if p.aloud.take().is_some() {
                    crate::speak::stop();
                } else {
                    // From the top of what's on screen to the end of the article.
                    let (text, map) = p.laid.text_from(p.scroll);
                    crate::speak::say(crate::speak::ENCYCLOPEDIA, &text);
                    p.aloud = crate::speak::reading_for(crate::speak::ENCYCLOPEDIA).then_some(map);
                }
                return WikiAction::Redraw;
            }
        }
        if Self::files_btn(r).contains(x, y) {
            if self.files.len() > 1 {
                self.open = None;
                self.page = None;
                self.back.clear();
            } else if let Some(f) = self.open.and_then(|k| self.files.get(k)) {
                self.note = Some(format!("{}: {} ({})", f.title, if f.about.is_empty() { f.name.as_str() } else { f.about.as_str() }, size_text(f.size)));
            }
            return WikiAction::Redraw;
        }
        let area = Self::area(r);
        if let Some(p) = &self.page {
            if area.contains(x, y) {
                let (x0, _) = Self::column(r);
                if let Some(href) = p.laid.link_at(x - x0, y - area.y - 20 + p.scroll) {
                    self.follow(&href, storage, usb);
                    return WikiAction::Redraw;
                }
            }
        }
        if was { WikiAction::Redraw } else { WikiAction::None }
    }

    pub fn on_wheel(&mut self, delta: i8, r: Rect) -> bool {
        if self.open.is_none() {
            let max = (self.files.len() as i32 * 76 + 120 - r.h).max(0);
            self.list_scroll = (self.list_scroll + delta as i32 * 76).clamp(0, max);
            return true;
        }
        match &mut self.page {
            Some(p) => {
                p.scroll = (p.scroll + delta as i32 * 90).max(0);
                true
            }
            None => false,
        }
    }

    pub fn on_key(&mut self, sc: u8, storage: &mut Storage, usb: &mut Usb) -> Option<WikiAction> {
        if self.open.is_none() {
            return None;
        }
        if self.search_focus {
            if sc & 0x80 != 0 && sc != 0xE0 {
                // (The box must hear Shift being let go, or everything after a capital
                // letter comes out in capitals.)
                if matches!(sc, 0xAA | 0xB6) {
                    let _ = self.search.on_key(sc);
                }
                return Some(WikiAction::None);
            }
            match sc {
                0x48 if !self.results.is_empty() => {
                    self.sel = self.sel.saturating_sub(1);
                    return Some(WikiAction::Redraw);
                }
                0x50 if !self.results.is_empty() => {
                    self.sel = (self.sel + 1).min(self.results.len() - 1);
                    return Some(WikiAction::Redraw);
                }
                _ => {}
            }
            return Some(match self.search.on_key(sc) {
                TextEvent::Changed => {
                    self.run_search(storage, usb);
                    WikiAction::Redraw
                }
                TextEvent::Submit => {
                    let n = self.sel;
                    self.pick(n, storage, usb)
                }
                TextEvent::Cancel => {
                    self.search_focus = false;
                    self.results.clear();
                    WikiAction::Redraw
                }
                TextEvent::None => WikiAction::None,
            });
        }
        if sc & 0x80 != 0 {
            return Some(WikiAction::None);
        }
        let page_h = Self::area(self.body).h - 60;
        let p = self.page.as_mut()?;
        let d = match sc {
            0x48 => -60,
            0x50 => 60,
            0x49 => -page_h,
            0x51 | 0x39 => page_h,
            0x47 => -p.scroll,
            0x4F => i32::MAX / 2,
            0x0E => {
                // Backspace: back.
                if let Some((i, s)) = self.back.pop() {
                    let n = self.back.len();
                    self.page = None;
                    self.show(i, s, None, storage, usb);
                    self.back.truncate(n);
                }
                return Some(WikiAction::Redraw);
            }
            _ => {
                // Typing a letter anywhere starts a search.
                if matches!(sc, 0x10..=0x19 | 0x1E..=0x26 | 0x2C..=0x32) {
                    self.search_focus = true;
                    self.search = TextField::any("", 80, false);
                    let _ = self.search.on_key(sc);
                    self.run_search(storage, usb);
                    return Some(WikiAction::Redraw);
                }
                return None;
            }
        };
        p.scroll = (p.scroll + d).max(0);
        Some(WikiAction::Redraw)
    }
}
