//! The Mail app: reading email offline. Solon has no internet, so there is no inbox to fetch
//! from — instead this shows the mailbox files someone brings on a USB stick, the way Books
//! shows e-books. Gmail, Outlook, Apple Mail and Thunderbird can all save a message as a
//! `.eml` file or a whole folder of mail as a `.mbox` file; drop those on a USB drive, or in
//! a "Mail" folder in Solon storage, and they appear here.
//!
//! Three views: the list of mailbox files, the messages inside one, and a message open to
//! read (its From/To/Subject/Date, its text, and its attachments, which can be saved into
//! Solon storage). `mail.rs` does the parsing; nothing is ever sent.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{rgb, text_width, Canvas, Rect, Size};
use crate::library::Storage;
use crate::mail::{self, Message};
use crate::movie::Io;
use crate::movieui::LibIo;
use crate::photos::{ellipsize, Source};
use crate::usb::Usb;

const PAPER: u32 = rgb(248, 249, 251);
const INK: u32 = rgb(32, 36, 44);
const DIM: u32 = rgb(120, 128, 140);
const ACCENT: u32 = rgb(48, 96, 180);
const LINE: u32 = rgb(228, 231, 236);
const BAR: i32 = 46;
const ROW: i32 = 58;
const PAD: i32 = 16;

pub enum MailAction {
    None,
    Redraw,
}

/// A mailbox file found on a drive.
struct Box_ {
    name: String,
    src: Source,
    size: u64,
    /// An mbox holds many messages; an .eml one. Filled in when opened.
    count: Option<usize>,
}

enum View {
    /// The list of mailbox files.
    Shelf,
    /// The messages inside mailbox `.0`.
    Inbox(usize),
    /// Reading message `.1` of mailbox `.0`.
    Reading(usize, usize),
}

pub struct MailApp {
    boxes: Vec<Box_>,
    drives: Vec<(u32, usize)>,
    scanned: bool,
    view: View,
    scroll: i32,
    /// The messages of the open mailbox (parsed once).
    msgs: Vec<Message>,
    open_box: Option<usize>,
    /// The reading view's body, wrapped for a width (message index, width).
    laid: Vec<String>,
    laid_for: (usize, i32),
    content_h: i32,
    /// A short note shown after saving an attachment.
    status: Option<String>,
    /// The highlighted row in the list views (for the keyboard).
    sel: usize,
    /// The window area last drawn in (so the keyboard can scroll to the selected row).
    last_r: Rect,
}

impl MailApp {
    pub fn new() -> MailApp {
        MailApp { boxes: Vec::new(), drives: Vec::new(), scanned: false, view: View::Shelf, scroll: 0, msgs: Vec::new(), open_box: None, laid: Vec::new(), laid_for: (usize::MAX, 0), content_h: 0, status: None, sel: 0, last_r: Rect::new(0, 0, 0, 0) }
    }

    /// Look for mailbox files again (when the app opens or USB drives change).
    pub fn opened(&mut self, storage: &mut Storage, usb: &mut Usb) {
        let drives: Vec<(u32, usize)> = usb.sources().iter().filter(|s| !s.phone).map(|s| (s.drive, s.vol)).collect();
        if self.scanned && drives == self.drives && !matches!(self.view, View::Shelf) {
            return;
        }
        if self.scanned && drives == self.drives {
            return;
        }
        self.drives = drives;
        let mut found: Vec<(String, Source, u64)> = Vec::new();
        if storage.library.is_some() {
            if let Ok(root) = storage.root(usb) {
                let mut stack = alloc::vec![(root, 0u32)];
                while let Some((dir, depth)) = stack.pop() {
                    for e in storage.list(usb, &dir).unwrap_or_default() {
                        if e.is_dir {
                            let lower = e.name.to_ascii_lowercase();
                            if depth == 0 && (lower == "mail" || lower == "email") {
                                stack.push((e, depth + 1));
                            }
                        } else if is_mail(&e.name) {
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
                    } else if is_mail(&e.name) {
                        found.push((e.name.clone(), Source::Usb { drive: s.drive, vol: s.vol, entry: e.clone() }, e.size));
                    }
                }
            }
        }
        found.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        found.dedup_by(|a, b| a.0 == b.0 && a.2 == b.2);
        kprintln!("mail: {} mailbox file(s) found", found.len());
        self.boxes = found.into_iter().map(|(name, src, size)| Box_ { name, src, size, count: None }).collect();
        self.scanned = true;
        if !matches!(self.view, View::Shelf) {
            // A drive was unplugged while reading: back to a safe view.
            self.view = View::Shelf;
            self.msgs.clear();
            self.open_box = None;
        }
        self.scroll = 0;
    }

    fn open_box(&mut self, k: usize, storage: &mut Storage, usb: &mut Usb) {
        let Some(b) = self.boxes.get(k) else { return };
        let mut io = LibIo { storage, usb };
        let bytes = io.read_all(&b.src).unwrap_or_default();
        self.msgs = mail::messages(&bytes);
        // Newest first.
        self.msgs.sort_by(|a, b| b.epoch.cmp(&a.epoch));
        self.boxes[k].count = Some(self.msgs.len());
        self.open_box = Some(k);
        kprintln!("mail: \"{}\" has {} message(s)", self.boxes[k].name, self.msgs.len());
        self.view = View::Inbox(k);
        self.sel = 0;
        self.scroll = 0;
    }

    // ---- drawing -------------------------------------------------------------------------

    pub fn draw(&mut self, c: &mut Canvas, r: Rect) {
        self.last_r = r;
        self.scroll = self.scroll.clamp(0, self.max_scroll(r));
        c.fill_rect(r.x, r.y, r.w, r.h, PAPER);
        match self.view {
            View::Shelf => self.draw_shelf(c, r),
            View::Inbox(k) => self.draw_inbox(c, r, k),
            View::Reading(_, m) => self.draw_reading(c, r, m),
        }
    }

    fn draw_shelf(&self, c: &mut Canvas, r: Rect) {
        c.text(r.x + 22, r.y + 14, "Mail", Size::Large, true, INK);
        if self.boxes.is_empty() {
            let x = r.x + 40;
            c.text(x, r.y + 96, "No mail yet", Size::Medium, true, INK);
            for (k, l) in [
                "Solon reads email that you bring on a USB stick — it never goes online.",
                "In Gmail, Outlook, Apple Mail or Thunderbird, save a message as a file",
                "(.eml), or export a mailbox (.mbox), and put it on a USB drive or in a",
                "folder called Mail in Solon storage. Your messages and their attachments",
                "show up here to read and save.",
            ]
            .iter()
            .enumerate()
            {
                c.text(x, r.y + 140 + k as i32 * 28, l, Size::Small, false, DIM);
            }
            return;
        }
        let area = Rect::new(r.x, r.y + BAR, r.w, r.h - BAR);
        c.set_clip(area);
        for (k, b) in self.boxes.iter().enumerate() {
            let y = area.y + PAD + k as i32 * ROW - self.scroll;
            if y + ROW < area.y || y > area.y + area.h {
                continue;
            }
            if k == self.sel {
                c.fill_rect(r.x, y - 2, r.w, ROW, rgb(234, 240, 250));
            }
            self.row_sep(c, r, y + ROW);
            let mbox = b.name.to_ascii_lowercase().ends_with(".mbox");
            icon_square(c, r.x + 22, y + 12, if mbox { rgb(90, 140, 90) } else { ACCENT }, if mbox { "M" } else { "@" });
            c.text(r.x + 74, y + 10, &ellipsize(&b.name, r.w - 220, Size::Medium, true), Size::Medium, true, INK);
            let detail = match b.count {
                Some(n) => format!("{} message{}", n, if n == 1 { "" } else { "s" }),
                None => if mbox { String::from("mailbox") } else { String::from("message") },
            };
            c.text(r.x + 74, y + 32, &format!("{}     {}", detail, human_size(b.size)), Size::Small, false, DIM);
        }
        c.reset_clip();
    }

    fn draw_inbox(&self, c: &mut Canvas, r: Rect, k: usize) {
        self.bar(c, r, "< Mail", self.boxes.get(k).map(|b| b.name.as_str()).unwrap_or("Mail"));
        if self.msgs.is_empty() {
            c.text(r.x + 40, r.y + BAR + 40, "This mailbox has no messages Solon could read.", Size::Small, false, DIM);
            return;
        }
        let area = Rect::new(r.x, r.y + BAR, r.w, r.h - BAR);
        c.set_clip(area);
        for (i, m) in self.msgs.iter().enumerate() {
            let y = area.y + PAD + i as i32 * ROW - self.scroll;
            if y + ROW < area.y || y > area.y + area.h {
                continue;
            }
            if i == self.sel {
                c.fill_rect(r.x, y - 2, r.w, ROW, rgb(234, 240, 250));
            }
            self.row_sep(c, r, y + ROW);
            let date = short_date(m);
            let dw = text_width(&date, Size::Small, false);
            c.text(r.x + 22, y + 10, &ellipsize(&who_or(m), r.w - 60 - dw, Size::Small, true), Size::Small, true, INK);
            c.text(r.x + r.w - 22 - dw, y + 10, &date, Size::Small, false, DIM);
            let subj = if m.subject.trim().is_empty() { String::from("(no subject)") } else { m.subject.clone() };
            c.text(r.x + 22, y + 32, &ellipsize(&subj, r.w - 60, Size::Small, false), Size::Small, false, rgb(70, 76, 86));
            if !m.attachments.is_empty() {
                sheet(c, r.x + r.w - 40 - dw, y + 32, 11, 14, DIM);
                c.text(r.x + r.w - 26 - dw, y + 32, &format!("{}", m.attachments.len()), Size::Small, false, DIM);
            }
        }
        c.reset_clip();
    }

    fn draw_reading(&mut self, c: &mut Canvas, r: Rect, m: usize) {
        let subject = self.msgs.get(m).map(|x| x.subject.clone()).unwrap_or_default();
        self.bar(c, r, "< Back", if subject.trim().is_empty() { "(no subject)" } else { &subject });
        self.ensure_laid(r, m);
        let Some(msg) = self.msgs.get(m) else { return };
        let area = Rect::new(r.x, r.y + BAR, r.w, r.h - BAR);
        c.set_clip(area);
        let x = r.x + 24;
        let w = r.w - 48;
        let mut y = area.y + PAD - self.scroll;
        // Headers.
        let subj = if msg.subject.trim().is_empty() { String::from("(no subject)") } else { msg.subject.clone() };
        for l in crate::docshell::wrap_lines(&subj, w, 3) {
            c.text(x, y, &l, Size::Medium, true, INK);
            y += 26;
        }
        y += 4;
        for (label, value) in [("From", &msg.from), ("To", &msg.to), ("Cc", &msg.cc)] {
            if value.trim().is_empty() {
                continue;
            }
            c.text(x, y, label, Size::Small, true, DIM);
            c.text(x + 46, y, &ellipsize(value, w - 46, Size::Small, false), Size::Small, false, INK);
            y += 22;
        }
        if !msg.date.trim().is_empty() {
            c.text(x, y, "Date", Size::Small, true, DIM);
            c.text(x + 46, y, &ellipsize(&msg.date, w - 46, Size::Small, false), Size::Small, false, INK);
            y += 22;
        }
        y += 8;
        c.fill_rect(x, y, w, 1, LINE);
        y += 16;
        // Attachments, above the body so they're easy to find.
        if !msg.attachments.is_empty() {
            for (i, a) in msg.attachments.iter().enumerate() {
                let box_y = y;
                c.round_rect(x, box_y, w, 40, 8, rgb(240, 243, 247));
                sheet(c, x + 14, box_y + 7, 20, 26, rgb(150, 120, 60));
                c.text(x + 52, box_y + 5, &ellipsize(&a.name, w - 200, Size::Small, true), Size::Small, true, INK);
                c.text(x + 52, box_y + 22, &format!("{}     {}", kind_label(&a.mime), human_size(a.data.len() as u64)), Size::Small, false, DIM);
                let b = Self::save_btn(r, box_y);
                c.round_rect(b.x, b.y, b.w, b.h, 7, ACCENT);
                c.text_centered(b.x + b.w / 2, b.y + 6, "Save", Size::Small, true, rgb(255, 255, 255));
                let _ = i;
                y += 48;
            }
            y += 6;
        }
        // Body.
        if msg.html.is_some() && msg.text.trim().is_empty() {
            c.text(x, y, "(This message is in HTML; shown as plain text.)", Size::Small, false, DIM);
            y += 24;
        }
        for l in &self.laid {
            if y + 20 >= area.y && y <= area.y + area.h {
                c.text(x, y, l, Size::Small, false, INK);
            }
            y += 20;
        }
        c.reset_clip();
        if let Some(s) = &self.status {
            let sw = text_width(s, Size::Small, true) + 32;
            let bx = r.x + (r.w - sw) / 2;
            let by = r.y + r.h - 54;
            c.shadow(bx, by + 2, sw, 34, 10, 14, 80);
            c.round_rect(bx, by, sw, 34, 10, rgb(50, 54, 62));
            c.text_centered(bx + sw / 2, by + 9, s, Size::Small, true, rgb(255, 255, 255));
        }
    }

    /// Wrap the body for the current width (once per message/width).
    fn ensure_laid(&mut self, r: Rect, m: usize) {
        let w = r.w - 48;
        if self.laid_for == (m, w) {
            return;
        }
        let mut lines = Vec::new();
        if let Some(msg) = self.msgs.get(m) {
            for para in msg.text.split('\n') {
                if para.trim().is_empty() {
                    lines.push(String::new());
                } else {
                    lines.extend(crate::docshell::wrap_lines(para, w, 2000));
                }
            }
        }
        self.laid = lines;
        self.laid_for = (m, w);
        // Content height: headers (~ up to 200) + attachments + body. Measured in draw by y,
        // but for the scroll bar, estimate from the parts.
        let msg = self.msgs.get(m);
        let att = msg.map_or(0, |x| x.attachments.len()) as i32 * 48;
        self.content_h = PAD + 200 + att + self.laid.len() as i32 * 20 + 40;
    }

    fn bar(&self, c: &mut Canvas, r: Rect, back: &str, title: &str) {
        c.fill_rect(r.x, r.y + BAR - 1, r.w, 1, LINE);
        let b = Self::back_btn(r);
        c.round_rect(b.x, b.y, b.w, b.h, 8, rgb(238, 241, 246));
        c.text_centered(b.x + b.w / 2, b.y + 7, back, Size::Small, true, ACCENT);
        c.text_centered(r.x + r.w / 2, r.y + 14, &ellipsize(title, r.w - 260, Size::Small, true), Size::Small, true, DIM);
    }

    fn row_sep(&self, c: &mut Canvas, r: Rect, y: i32) {
        c.fill_rect(r.x + 22, y, r.w - 44, 1, LINE);
    }

    fn back_btn(r: Rect) -> Rect {
        Rect::new(r.x + 14, r.y + 8, 96, 30)
    }

    fn save_btn(r: Rect, row_y: i32) -> Rect {
        Rect::new(r.x + r.w - 24 - 76, row_y + 5, 76, 30)
    }

    // ---- input ---------------------------------------------------------------------------

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect, storage: &mut Storage, usb: &mut Usb) -> MailAction {
        self.status = None;
        match self.view {
            View::Shelf => {
                let area_y = r.y + BAR;
                if y < area_y {
                    return MailAction::None;
                }
                let k = ((y - area_y - PAD + self.scroll) / ROW).max(0) as usize;
                if y - area_y - PAD + self.scroll >= 0 && k < self.boxes.len() {
                    self.open_box(k, storage, usb);
                    return MailAction::Redraw;
                }
            }
            View::Inbox(k) => {
                if Self::back_btn(r).contains(x, y) {
                    self.view = View::Shelf;
                    self.sel = k;
                    self.scroll = 0;
                    return MailAction::Redraw;
                }
                let area_y = r.y + BAR;
                if y >= area_y {
                    let i = ((y - area_y - PAD + self.scroll) / ROW).max(0) as usize;
                    if y - area_y - PAD + self.scroll >= 0 && i < self.msgs.len() {
                        self.sel = i;
                        self.view = View::Reading(k, i);
                        self.laid_for = (usize::MAX, 0);
                        self.scroll = 0;
                        return MailAction::Redraw;
                    }
                }
            }
            View::Reading(k, m) => {
                if Self::back_btn(r).contains(x, y) {
                    self.view = View::Inbox(k);
                    self.sel = m;
                    self.scroll = 0;
                    return MailAction::Redraw;
                }
                // A Save button? Recompute each attachment row's position as in draw.
                if let Some(i) = self.attachment_at(r, x, y, m) {
                    self.save_attachment(i, m, storage, usb);
                    return MailAction::Redraw;
                }
            }
        }
        MailAction::None
    }

    /// Which attachment's Save button is at (x, y), if any.
    fn attachment_at(&self, r: Rect, x: i32, y: i32, m: usize) -> Option<usize> {
        let msg = self.msgs.get(m)?;
        if msg.attachments.is_empty() {
            return None;
        }
        // The attachments start after the header block (mirrors draw_reading's layout).
        let w = r.w - 48;
        let xx = r.x + 24;
        let mut yy = r.y + BAR + PAD - self.scroll;
        let subj = if msg.subject.trim().is_empty() { String::from("(no subject)") } else { msg.subject.clone() };
        yy += crate::docshell::wrap_lines(&subj, w, 3).len() as i32 * 26 + 4;
        for (label, value) in [("From", &msg.from), ("To", &msg.to), ("Cc", &msg.cc)] {
            let _ = label;
            if !value.trim().is_empty() {
                yy += 22;
            }
        }
        if !msg.date.trim().is_empty() {
            yy += 22;
        }
        yy += 8 + 1 + 16;
        for i in 0..msg.attachments.len() {
            if Self::save_btn(r, yy).contains(x, y) {
                return Some(i);
            }
            yy += 48;
        }
        let _ = xx;
        None
    }

    fn save_attachment(&mut self, i: usize, m: usize, storage: &mut Storage, usb: &mut Usb) {
        let Some(att) = self.msgs.get(m).and_then(|x| x.attachments.get(i)) else { return };
        let (name, data) = (att.name.clone(), att.data.clone());
        // Where it belongs: pictures in Photos (a dated folder, as imports get), songs in
        // Music, videos in Videos, everything else in Documents, each in "Saved from email".
        let lower = name.to_ascii_lowercase();
        let ext = lower.rsplit('.').next().unwrap_or("");
        let home = if att.mime.starts_with("image/") || matches!(ext, "jpg" | "jpeg" | "png" | "heic" | "gif" | "bmp" | "webp") {
            "Photos"
        } else if att.mime.starts_with("audio/") || matches!(ext, "mp3" | "m4a" | "flac" | "ogg" | "wav") {
            "Music"
        } else if att.mime.starts_with("video/") || matches!(ext, "mp4" | "mov" | "avi" | "mkv") {
            "Videos"
        } else {
            "Documents"
        };
        let r = (|| -> Result<Option<String>, crate::fs::FsError> {
            let folder = if home == "Photos" {
                storage.import_folder(usb, "Saved from email")?
            } else {
                let root = storage.root(usb)?;
                let find = |storage: &mut Storage, usb: &mut Usb, dir: &crate::fs::DirEntry, n: &str| -> Result<crate::fs::DirEntry, crate::fs::FsError> {
                    match storage.list(usb, dir)?.into_iter().find(|e| e.is_dir && e.name.eq_ignore_ascii_case(n)) {
                        Some(e) => Ok(e),
                        None => storage.mkdir_in(usb, dir, n),
                    }
                };
                let top = find(storage, usb, &root, home)?;
                find(storage, usb, &top, "Saved from email")?
            };
            let existing = storage.list(usb, &folder)?;
            let pairs: Vec<(String, u64)> = existing.iter().map(|e| (e.name.clone(), e.size)).collect();
            // None means a file of this name and size is already there.
            let Some(fname) = crate::library::unique_name(&pairs, &name, data.len() as u64) else {
                return Ok(None);
            };
            storage.create_in(usb, &folder, &fname, &data)?;
            Ok(Some(fname))
        })();
        self.status = Some(match r {
            Ok(Some(fname)) => format!("Saved \"{}\" in {} (Saved from email)", fname, home),
            Ok(None) => format!("\"{}\" is already saved", name),
            Err(_) => format!("Couldn't save \"{}\" (is Solon storage set up?)", name),
        });
    }

    pub fn on_wheel(&mut self, delta: i8, r: Rect) -> bool {
        let max = self.max_scroll(r);
        let was = self.scroll;
        self.scroll = (self.scroll - delta as i32 * 48).clamp(0, max);
        self.scroll != was
    }

    pub fn scroll_info(&self, r: Rect) -> Option<(Rect, i32, i32)> {
        let max = self.max_scroll(r);
        let area = Rect::new(r.x, r.y + BAR, r.w, r.h - BAR);
        (max > 0).then_some((area, max, self.scroll))
    }

    pub fn set_scroll(&mut self, v: i32) {
        self.scroll = v.max(0);
    }

    fn max_scroll(&self, r: Rect) -> i32 {
        let view_h = r.h - BAR;
        let content = match self.view {
            View::Shelf => PAD + self.boxes.len() as i32 * ROW + PAD,
            View::Inbox(_) => PAD + self.msgs.len() as i32 * ROW + PAD,
            View::Reading(..) => self.content_h,
        };
        (content - view_h).max(0)
    }

    pub fn on_key(&mut self, sc: u8, storage: &mut Storage, usb: &mut Usb) -> Option<MailAction> {
        if sc & 0x80 != 0 {
            return None; // a key being let go
        }

        // Esc / Backspace: up a level.
        if sc == 0x01 || sc == 0x0E {
            match self.view {
                View::Shelf => return None,
                View::Inbox(k) => {
                    self.view = View::Shelf;
                    self.sel = k;
                    self.scroll = 0;
                }
                View::Reading(k, m) => {
                    self.view = View::Inbox(k);
                    self.sel = m;
                    self.scroll = 0;
                }
            }
            return Some(MailAction::Redraw);
        }
        match self.view {
            View::Shelf | View::Inbox(_) => {
                let len = if matches!(self.view, View::Shelf) { self.boxes.len() } else { self.msgs.len() };
                match sc {
                    0x50 if len > 0 => {
                        self.sel = (self.sel + 1).min(len - 1);
                        self.show_row();
                    }
                    0x48 => {
                        self.sel = self.sel.saturating_sub(1);
                        self.show_row();
                    }
                    0x1C if self.sel < len => match self.view {
                        View::Shelf => self.open_box(self.sel, storage, usb),
                        View::Inbox(k) => {
                            self.view = View::Reading(k, self.sel);
                            self.laid_for = (usize::MAX, 0);
                            self.scroll = 0;
                        }
                        _ => {}
                    },
                    _ => return None,
                }
                Some(MailAction::Redraw)
            }
            View::Reading(..) => {
                let step = match sc {
                    0x50 => 48,
                    0x48 => -48,
                    0x51 => self.last_r.h - BAR - 40, // Page Down
                    0x49 => -(self.last_r.h - BAR - 40),
                    _ => return None,
                };
                self.scroll = (self.scroll + step).clamp(0, self.max_scroll(self.last_r));
                Some(MailAction::Redraw)
            }
        }
    }

    /// Scroll so the highlighted list row is on screen.
    fn show_row(&mut self) {
        let view_h = self.last_r.h - BAR;
        let top = PAD + self.sel as i32 * ROW;
        if top < self.scroll {
            self.scroll = top;
        } else if top + ROW > self.scroll + view_h {
            self.scroll = top + ROW - view_h;
        }
        self.scroll = self.scroll.max(0);
    }
}

/// A file that might be email Solon can read.
fn is_mail(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".eml") || l.ends_with(".mbox") || l.ends_with(".emlx")
}

fn who_or(m: &Message) -> String {
    let who = m.who();
    if who.trim().is_empty() {
        String::from("(unknown sender)")
    } else {
        who
    }
}

/// A short date for the list (the day part of the Date header, or nothing).
fn short_date(m: &Message) -> String {
    let d = m.date.trim();
    // "Wed, 03 Dec 2026 15:04:05 +0000" -> "03 Dec 2026"
    let part = d.split(',').next_back().unwrap_or(d).trim();
    let mut it = part.split_whitespace();
    match (it.next(), it.next(), it.next()) {
        (Some(a), Some(b), Some(c)) if c.parse::<u32>().is_ok() => format!("{} {} {}", a, b, c),
        _ => String::new(),
    }
}

/// A friendly name for an attachment's type.
fn kind_label(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "JPEG image",
        "image/png" => "PNG image",
        "image/gif" => "GIF image",
        "image/heic" | "image/heif" => "HEIC image",
        "application/pdf" => "PDF",
        "message/rfc822" => "Email",
        m if m.starts_with("image/") => "Image",
        m if m.starts_with("text/") => "Text",
        m if m.starts_with("video/") => "Video",
        m if m.starts_with("audio/") => "Audio",
        _ => "File",
    }
}

fn human_size(n: u64) -> String {
    if n >= 1 << 20 {
        format!("{:.1} MB", n as f64 / (1 << 20) as f64)
    } else if n >= 1024 {
        format!("{} KB", n / 1024)
    } else {
        format!("{} bytes", n)
    }
}

/// A small rounded badge with a letter or glyph.
fn icon_square(c: &mut Canvas, x: i32, y: i32, color: u32, glyph: &str) {
    c.round_rect(x, y, 34, 34, 8, color);
    c.text_centered(x + 17, y + 8, glyph, Size::Small, true, rgb(255, 255, 255));
}

/// A small document icon (a bordered sheet with a few lines), for attachments. Drawn rather
/// than a glyph so it shows in Solon's font.
fn sheet(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, color: u32) {
    c.round_rect(x, y, w, h, 2, color);
    c.round_rect(x + 1, y + 1, w - 2, h - 2, 2, rgb(252, 253, 255));
    let lw = (w - 6).max(2);
    for k in 0..3 {
        let ly = y + 4 + k * ((h - 6) / 3).max(2);
        c.fill_rect(x + 3, ly, if k == 2 { lw / 2 } else { lw }, 1, color);
    }
}

impl Default for MailApp {
    fn default() -> Self {
        Self::new()
    }
}
