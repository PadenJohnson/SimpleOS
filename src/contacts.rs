//! Contacts: an address book. The people in alphabetical order on the left (type to find one),
//! the chosen one's details on the right: phones, email, address, birthday (with the age they
//! turn) and notes. Add, change, delete (asked first). Birthdays show in the Calendar and on
//! the desktop on the day. Kept in Theos storage as "Contacts.vcf", a vCard file: the format
//! phones and email programs use, so contacts can move between them.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::gfx::{rgb, Canvas, Rect, Size};
use crate::textarea::TextArea;
use crate::textfield::{TextEvent, TextField};

const INK: u32 = rgb(28, 32, 40);
const DIM: u32 = rgb(110, 116, 126);
const ACCENT: u32 = rgb(0, 140, 120);
const LONG_MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
/// Colours for the round initials, picked by the name.
const AVATARS: [u32; 8] = [rgb(46, 134, 222), rgb(214, 64, 64), rgb(30, 150, 80), rgb(150, 70, 200), rgb(230, 130, 20), rgb(0, 140, 140), rgb(200, 80, 140), rgb(90, 100, 116)];

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Contact {
    pub name: String,
    pub mobile: String,
    pub home: String,
    pub email: String,
    pub address: String,
    /// (month, day, year or 0).
    pub birthday: Option<(u8, u8, u16)>,
    pub notes: String,
}

impl Contact {
    fn initials(&self) -> String {
        let mut s = String::new();
        for w in self.name.split_whitespace().take(2) {
            if let Some(c) = w.chars().next() {
                s.extend(c.to_uppercase());
            }
        }
        if s.is_empty() { String::from("?") } else { s }
    }
    fn color(&self) -> u32 {
        let h = self.name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
        AVATARS[(h % AVATARS.len() as u32) as usize]
    }
}

/// A birthday in words: "June 4", or "June 4, 1945 (turns 81 this year)".
pub fn birthday_text(b: (u8, u8, u16), today: (u16, u8, u8)) -> String {
    let (m, d, y) = b;
    let base = format!("{} {}", LONG_MONTHS[(m.clamp(1, 12) - 1) as usize], d);
    if y == 0 || y > today.0 {
        return base;
    }
    let had = (today.1, today.2) >= (m, d);
    let age = today.0 - y;
    if (today.1, today.2) == (m, d) {
        format!("{}, {} ({} today)", base, y, age)
    } else if had { format!("{}, {} ({} this year)", base, y, age) } else { format!("{}, {} (turns {} this year)", base, y, age) }
}

/// A birthday typed in: "June 4", "4 June 1945", "6/4/1945", "1945-06-04" (month first with
/// slashes, as in the US).
pub fn parse_birthday(s: &str) -> Option<(u8, u8, u16)> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let nums: Vec<u32> = s.split(|c: char| !c.is_ascii_digit()).filter(|t| !t.is_empty()).filter_map(|t| t.parse().ok()).collect();
    let lower = s.to_ascii_lowercase();
    let month_word = LONG_MONTHS.iter().position(|m| lower.contains(&m[..3].to_ascii_lowercase())).map(|i| i as u32 + 1);
    let (m, d, y) = if let Some(m) = month_word {
        let d = *nums.iter().find(|&&n| (1..=31).contains(&n))?;
        let y = nums.iter().copied().find(|&n| n > 31).unwrap_or(0);
        (m, d, y)
    } else if s.contains('-') && nums.len() == 3 && nums[0] > 31 {
        (nums[1], nums[2], nums[0])
    } else if nums.len() >= 2 {
        (nums[0], nums[1], nums.get(2).copied().unwrap_or(0))
    } else {
        return None;
    };
    let y = if (1..100).contains(&y) { if y + 2000 > crate::rtc::date().0 as u32 { y + 1900 } else { y + 2000 } } else { y };
    ((1..=12).contains(&m) && (1..=31).contains(&d) && (y == 0 || (1850..=2200).contains(&y))).then_some((m as u8, d as u8, y as u16))
}

// ---- vCard ------------------------------------------------------------------------------

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace(',', "\\,").replace(';', "\\;")
}

/// Read a vCard file (versions 2.1, 3.0 and 4.0, as phones write them).
pub fn parse(text: &str) -> Vec<Contact> {
    // Unfold: a line starting with a space or tab continues the one before.
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.trim_end_matches('\r');
        if (raw.starts_with(' ') || raw.starts_with('\t')) && !lines.is_empty() {
            lines.last_mut().unwrap().push_str(&raw[1..]);
        } else {
            lines.push(String::from(raw));
        }
    }
    let mut out = Vec::new();
    let mut cur: Option<Contact> = None;
    let mut structured = String::new();
    for line in &lines {
        let Some((key, value)) = line.split_once(':') else { continue };
        let mut parts = key.split(';');
        let name = parts.next().unwrap_or("").to_ascii_uppercase();
        let name = String::from(name.rsplit('.').next().unwrap_or("")); // "item1.TEL" groups
        let params = key.to_ascii_uppercase();
        match name.as_str() {
            "BEGIN" if value.eq_ignore_ascii_case("VCARD") => {
                cur = Some(Contact::default());
                structured.clear();
            }
            "END" if value.eq_ignore_ascii_case("VCARD") => {
                if let Some(mut c) = cur.take() {
                    if c.name.trim().is_empty() {
                        // N: family;given;middle;prefix;suffix
                        let n: Vec<String> = structured.split(';').map(unescape).collect();
                        c.name = [n.get(3), n.get(1), n.get(2), n.first()].iter().filter_map(|p| p.filter(|s| !s.is_empty()).cloned()).collect::<Vec<_>>().join(" ");
                    }
                    if !c.name.trim().is_empty() || !c.mobile.is_empty() || !c.email.is_empty() {
                        out.push(c);
                    }
                }
            }
            _ => {
                let Some(c) = cur.as_mut() else { continue };
                match name.as_str() {
                    "FN" => c.name = unescape(value),
                    "N" => structured = String::from(value),
                    "TEL" => {
                        let number = unescape(value);
                        let number = number.trim_start_matches("tel:").trim();
                        let home = params.contains("HOME") && !params.contains("CELL");
                        if home && c.home.is_empty() {
                            c.home = String::from(number);
                        } else if c.mobile.is_empty() {
                            c.mobile = String::from(number);
                        } else if c.home.is_empty() {
                            c.home = String::from(number);
                        }
                    }
                    "EMAIL" if c.email.is_empty() => c.email = unescape(value),
                    "ADR" if c.address.is_empty() => {
                        // post box;extended;street;city;region;postcode;country
                        let a: Vec<String> = value.split(';').map(unescape).collect();
                        c.address = a.iter().skip(2).filter(|s| !s.trim().is_empty()).cloned().collect::<Vec<_>>().join(", ");
                    }
                    "BDAY" => {
                        let v = value.trim();
                        c.birthday = if let Some(md) = v.strip_prefix("--") {
                            let d: String = md.chars().filter(|c| c.is_ascii_digit()).collect();
                            (d.len() >= 4).then(|| (d[0..2].parse().unwrap_or(1), d[2..4].parse().unwrap_or(1), 0))
                        } else {
                            let d: String = v.chars().filter(|c| c.is_ascii_digit()).collect();
                            (d.len() >= 8).then(|| (d[4..6].parse().unwrap_or(1), d[6..8].parse().unwrap_or(1), d[0..4].parse().unwrap_or(0)))
                        };
                    }
                    "NOTE" => c.notes = unescape(value),
                    _ => {}
                }
            }
        }
    }
    out
}

pub fn to_vcard(list: &[Contact]) -> String {
    let mut s = String::new();
    for c in list {
        s += "BEGIN:VCARD\r\nVERSION:3.0\r\n";
        s += &format!("FN:{}\r\n", escape(&c.name));
        // N: the last word as the family name, the rest as given names.
        let words: Vec<&str> = c.name.split_whitespace().collect();
        let (given, family) = match words.split_last() {
            Some((last, rest)) if !rest.is_empty() => (rest.join(" "), String::from(*last)),
            _ => (c.name.clone(), String::new()),
        };
        s += &format!("N:{};{};;;\r\n", escape(&family), escape(&given));
        if !c.mobile.is_empty() {
            s += &format!("TEL;TYPE=CELL:{}\r\n", escape(&c.mobile));
        }
        if !c.home.is_empty() {
            s += &format!("TEL;TYPE=HOME:{}\r\n", escape(&c.home));
        }
        if !c.email.is_empty() {
            s += &format!("EMAIL:{}\r\n", escape(&c.email));
        }
        if !c.address.is_empty() {
            s += &format!("ADR;TYPE=HOME:;;{};;;;\r\n", escape(&c.address));
        }
        if let Some((m, d, y)) = c.birthday {
            s += &if y > 0 { format!("BDAY:{:04}-{:02}-{:02}\r\n", y, m, d) } else { format!("BDAY:--{:02}{:02}\r\n", m, d) };
        }
        if !c.notes.is_empty() {
            s += &format!("NOTE:{}\r\n", escape(&c.notes));
        }
        s += "END:VCARD\r\n";
    }
    s
}

// ---- the app ----------------------------------------------------------------------------

/// The fields of the form, in order.
const FIELDS: [&str; 6] = ["Name", "Mobile phone", "Home phone", "Email", "Address", "Birthday"];

struct Form {
    editing: Option<usize>,
    fields: Vec<TextField>,
    notes: TextArea,
    /// The field being typed in (6: the notes).
    focus: usize,
    problem: Option<&'static str>,
}

pub enum ContactsAction {
    None,
    Redraw,
    /// The contacts changed: save this vCard text.
    Save(String),
}

pub struct ContactsApp {
    pub list: Vec<Contact>,
    sel: usize,
    search: TextField,
    form: Option<Form>,
    confirm_delete: bool,
    loaded: bool,
    scroll: usize,
    /// The person just deleted (the desktop offers to undo it).
    deleted: Option<Contact>,
}

impl ContactsApp {
    pub fn new() -> ContactsApp {
        ContactsApp { list: Vec::new(), sel: 0, search: TextField::any("", 40, false), form: None, confirm_delete: false, loaded: false, scroll: 0, deleted: None }
    }

    /// The person just deleted, once (the desktop then offers Undo).
    pub fn take_deleted(&mut self) -> Option<Contact> {
        self.deleted.take()
    }

    /// Undo: a deleted person comes back (and is the one shown). Returns what to save.
    pub fn restore(&mut self, p: Contact) -> String {
        self.list.push(p.clone());
        self.sort();
        self.sel = self.list.iter().position(|o| *o == p).unwrap_or(0);
        to_vcard(&self.list)
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn load(&mut self, text: Option<&str>) {
        self.list = text.map(parse).unwrap_or_default();
        self.sort();
        self.loaded = true;
    }

    fn sort(&mut self) {
        self.list.sort_by_key(|c| c.name.to_ascii_lowercase());
    }

    /// Show one person (from the Applications menu's search).
    pub fn show(&mut self, i: usize) {
        if i < self.list.len() {
            self.search = TextField::any("", 40, false);
            self.form = None;
            self.confirm_delete = false;
            self.sel = i;
            self.scroll = if i >= 6 { i - 5 } else { 0 };
        }
    }

    /// Everyone's birthday: (month, day, name).
    pub fn birthdays(&self) -> Vec<(u8, u8, String)> {
        self.list.iter().filter_map(|c| c.birthday.map(|(m, d, _)| (m, d, c.name.clone()))).collect()
    }

    /// The people shown (those matching what's typed in the search box): indices into `list`.
    fn shown(&self) -> Vec<usize> {
        let q = self.search.text.trim().to_ascii_lowercase();
        (0..self.list.len())
            .filter(|&i| {
                let c = &self.list[i];
                q.is_empty() || c.name.to_ascii_lowercase().contains(&q) || c.mobile.contains(&q) || c.home.contains(&q) || c.email.to_ascii_lowercase().contains(&q)
            })
            .collect::<Vec<usize>>()
            .into_iter()
            .chain(
                // Then the names a slip or two away ("Jonh", `math::fuzzy`).
                (0..self.list.len()).filter(|&i| {
                    let c = &self.list[i];
                    let name = c.name.to_ascii_lowercase();
                    !q.is_empty() && !name.contains(&q) && !c.mobile.contains(&q) && !c.home.contains(&q) && !c.email.to_ascii_lowercase().contains(&q) && crate::math::fuzzy::near_all(&name, &q.split_whitespace().collect::<Vec<_>>()).is_some()
                }),
            )
            .collect()
    }

    // ---- layout ---------------------------------------------------------------------------

    fn list_w(r: Rect) -> i32 {
        (r.w * 2 / 5).clamp(220, 320)
    }
    fn search_box(r: Rect) -> Rect {
        Rect::new(r.x + 14, r.y + 14, Self::list_w(r) - 28, 40)
    }
    fn add_btn(r: Rect) -> Rect {
        Rect::new(r.x + 14, r.y + r.h - 56, Self::list_w(r) - 28, 44)
    }
    fn row(r: Rect, k: usize) -> Rect {
        Rect::new(r.x + 8, r.y + 64 + k as i32 * 56, Self::list_w(r) - 16, 52)
    }
    fn rows_shown(r: Rect) -> usize {
        ((r.h - 64 - 64) / 56).max(1) as usize
    }
    fn panel(r: Rect) -> Rect {
        let x = r.x + Self::list_w(r) + 20;
        Rect::new(x, r.y + 16, r.x + r.w - 20 - x, r.h - 32)
    }
    fn edit_btn(r: Rect) -> Rect {
        let p = Self::panel(r);
        Rect::new(p.x + p.w - 230, p.y + p.h - 46, 110, 44)
    }
    fn delete_btn(r: Rect) -> Rect {
        let p = Self::panel(r);
        Rect::new(p.x + p.w - 110, p.y + p.h - 46, 110, 44)
    }
    fn field(r: Rect, k: usize) -> Rect {
        let p = Self::panel(r);
        Rect::new(p.x + 130, p.y + 50 + k as i32 * 48, p.w - 130, 38)
    }
    fn notes_box(r: Rect) -> Rect {
        let p = Self::panel(r);
        let top = p.y + 50 + 6 * 48;
        Rect::new(p.x + 130, top, p.w - 130, (p.y + p.h - 60 - top).max(44))
    }
    fn form_btns(r: Rect) -> (Rect, Rect) {
        let p = Self::panel(r);
        (Rect::new(p.x + p.w - 110, p.y + p.h - 46, 110, 44), Rect::new(p.x + p.w - 230, p.y + p.h - 46, 110, 44))
    }
    fn confirm_btns(r: Rect) -> (Rect, Rect) {
        let p = Self::panel(r);
        (Rect::new(p.x + p.w / 2 - 170, p.y + p.h / 2 + 10, 160, 44), Rect::new(p.x + p.w / 2 + 10, p.y + p.h / 2 + 10, 160, 44))
    }

    fn avatar(c: &mut Canvas, p: &Contact, cx: i32, cy: i32, rad: i32, size: Size) {
        c.circle(cx, cy, rad, p.color());
        c.text_centered(cx, cy - size.px() as i32 / 2 - 2, &p.initials(), size, true, rgb(255, 255, 255));
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect) {
        c.fill_rect(r.x, r.y, r.w, r.h, rgb(250, 250, 252));
        let lw = Self::list_w(r);
        c.fill_rect(r.x, r.y, lw, r.h, rgb(243, 244, 247));
        // The search box (a hint until something's typed).
        let sb = Self::search_box(r);
        if self.form.is_none() {
            self.search.draw(c, sb);
            if self.search.text.is_empty() {
                c.text(sb.x + 14, sb.y + 10, "Type to find someone", Size::Small, false, rgb(150, 155, 165));
            }
        }
        let shown = self.shown();
        for (k, &i) in shown.iter().enumerate().skip(self.scroll).take(Self::rows_shown(r)) {
            let b = Self::row(r, k - self.scroll);
            let p = &self.list[i];
            if i == self.sel {
                c.round_rect(b.x, b.y, b.w, b.h, 10, rgb(214, 238, 232));
            }
            Self::avatar(c, p, b.x + 26, b.y + b.h / 2, 18, Size::Small);
            c.text(b.x + 54, b.y + 6, &crate::photos::ellipsize(&p.name, b.w - 64, Size::Small, true), Size::Small, true, INK);
            let sub = if !p.mobile.is_empty() { &p.mobile } else if !p.home.is_empty() { &p.home } else { &p.email };
            c.text(b.x + 54, b.y + 28, &crate::photos::ellipsize(sub, b.w - 64, Size::Small, false), Size::Small, false, DIM);
        }
        if self.list.is_empty() {
            c.text(r.x + 22, r.y + 80, "No one yet", Size::Small, true, DIM);
        } else if shown.is_empty() {
            c.text(r.x + 22, r.y + 80, "No one matches", Size::Small, true, DIM);
        }
        crate::docshell::button(c, Self::add_btn(r), "+  Add someone", true, ACCENT);
        let p = Self::panel(r);
        if let Some(f) = &self.form {
            self.draw_form(c, r, f);
            return;
        }
        let Some(person) = self.list.get(self.sel).filter(|_| shown.contains(&self.sel)) else {
            if self.list.is_empty() {
                crate::icons::empty_state(c, crate::desktop::App::Contacts, p.x + p.w / 2, p.y + p.h / 2 - 110, "Your address book is empty", "Click \"Add someone\" for family, friends, the doctor...", INK, DIM);
            } else {
                c.text_centered(p.x + p.w / 2, p.y + p.h / 2 - 40, "Choose someone on the left", Size::Medium, true, INK);
            }
            return;
        };
        Self::avatar(c, person, p.x + 44, p.y + 44, 40, Size::Large);
        c.text(p.x + 104, p.y + 20, &crate::photos::ellipsize(&person.name, p.w - 110, Size::Large, true), Size::Large, true, INK);
        let mut y = p.y + 112;
        let today = crate::rtc::date();
        let mut row = |c: &mut Canvas, label: &str, value: &str| {
            if value.trim().is_empty() {
                return;
            }
            c.text(p.x, y, label, Size::Small, true, DIM);
            for (k, l) in crate::docshell::wrap_lines(value, p.w - 140, 6).iter().enumerate() {
                c.text(p.x + 130, y + k as i32 * 24, l, Size::Medium, false, INK);
            }
            y += 24 * crate::docshell::wrap_lines(value, p.w - 140, 6).len().max(1) as i32 + 16;
        };
        row(c, "Mobile", &person.mobile);
        row(c, "Home", &person.home);
        row(c, "Email", &person.email);
        row(c, "Address", &person.address);
        if let Some(b) = person.birthday {
            row(c, "Birthday", &birthday_text(b, today));
        }
        row(c, "Notes", &person.notes);
        crate::docshell::button(c, Self::edit_btn(r), "Change", false, ACCENT);
        crate::docshell::button(c, Self::delete_btn(r), "Delete", false, ACCENT);
        if self.confirm_delete {
            c.round_rect(p.x + 10, p.y + p.h / 2 - 70, p.w - 20, 150, 14, rgb(255, 255, 255));
            c.text_centered(p.x + p.w / 2, p.y + p.h / 2 - 50, &format!("Delete {}?", person.name), Size::Medium, true, INK);
            c.text_centered(p.x + p.w / 2, p.y + p.h / 2 - 18, "They can't be brought back.", Size::Small, false, DIM);
            let (yes, no) = Self::confirm_btns(r);
            crate::docshell::button(c, yes, "Delete", true, rgb(214, 64, 52));
            crate::docshell::button(c, no, "Keep", false, ACCENT);
        }
    }

    fn draw_form(&self, c: &mut Canvas, r: Rect, f: &Form) {
        let p = Self::panel(r);
        c.text(p.x, p.y + 6, if f.editing.is_some() { "Change the details" } else { "Someone new" }, Size::Medium, true, INK);
        for (k, label) in FIELDS.iter().enumerate() {
            let b = Self::field(r, k);
            c.text(p.x, b.y + 10, label, Size::Small, true, DIM);
            if k == f.focus {
                f.fields[k].draw(c, b);
            } else {
                c.round_rect(b.x, b.y, b.w, b.h, 6, rgb(255, 255, 255));
                c.outline_rect(b.x, b.y, b.w, b.h, rgb(214, 218, 226));
                c.text(b.x + 10, b.y + 11, &crate::photos::ellipsize(&f.fields[k].text, b.w - 20, Size::Small, false), Size::Small, false, INK);
            }
            if k == 5 && f.fields[5].text.is_empty() && k != f.focus {
                c.text(b.x + 10, b.y + 11, "For example \"June 4, 1945\" or \"June 4\"", Size::Small, false, rgb(160, 165, 175));
            }
        }
        let nb = Self::notes_box(r);
        c.text(p.x, nb.y + 10, "Notes", Size::Small, true, DIM);
        f.notes.draw(c, nb, rgb(255, 255, 255), f.focus == 6);
        if f.focus != 6 {
            c.outline_rect(nb.x, nb.y, nb.w, nb.h, rgb(214, 218, 226));
        }
        if let Some(why) = f.problem {
            c.text(p.x, p.y + p.h - 34, why, Size::Small, true, rgb(200, 60, 50));
        } else {
            c.text(p.x, p.y + p.h - 34, "Tab or Enter: the next box", Size::Small, false, DIM);
        }
        let (save, cancel) = Self::form_btns(r);
        crate::docshell::button(c, save, "Save", true, ACCENT);
        crate::docshell::button(c, cancel, "Cancel", false, ACCENT);
        if f.focus < 6 {
            f.fields[f.focus].draw_menu(c, Self::field(r, f.focus));
        }
    }

    fn open_form(&mut self, editing: Option<usize>) {
        let p = editing.and_then(|i| self.list.get(i)).cloned().unwrap_or_default();
        let bday = p.birthday.map(|(m, d, y)| if y > 0 { format!("{} {}, {}", LONG_MONTHS[(m - 1) as usize], d, y) } else { format!("{} {}", LONG_MONTHS[(m - 1) as usize], d) }).unwrap_or_default();
        let values = [p.name.as_str(), p.mobile.as_str(), p.home.as_str(), p.email.as_str(), p.address.as_str(), bday.as_str()];
        let fields = values.iter().map(|v| TextField::any(v, 120, false)).collect();
        self.form = Some(Form { editing, fields, notes: TextArea::new(&p.notes, Size::Small, 4000), focus: 0, problem: None });
        self.confirm_delete = false;
    }

    fn save_form(&mut self) -> ContactsAction {
        let Some(f) = &mut self.form else { return ContactsAction::Redraw };
        let t = |k: usize| String::from(f.fields[k].text.trim());
        if t(0).is_empty() {
            f.problem = Some("A name is needed.");
            f.focus = 0;
            return ContactsAction::Redraw;
        }
        let birthday = if t(5).is_empty() {
            None
        } else {
            match parse_birthday(&t(5)) {
                Some(b) => Some(b),
                None => {
                    f.problem = Some("That birthday isn't a date Theos understands: try \"June 4, 1945\".");
                    f.focus = 5;
                    return ContactsAction::Redraw;
                }
            }
        };
        let person = Contact { name: t(0), mobile: t(1), home: t(2), email: t(3), address: t(4), birthday, notes: String::from(f.notes.text().trim_end()) };
        let editing = f.editing;
        self.form = None;
        match editing {
            Some(i) if i < self.list.len() => self.list[i] = person.clone(),
            _ => self.list.push(person.clone()),
        }
        self.sort();
        self.sel = self.list.iter().position(|c| *c == person).unwrap_or(0);
        self.search = TextField::any("", 40, false);
        ContactsAction::Save(to_vcard(&self.list))
    }

    pub fn on_press(&mut self, x: i32, y: i32, r: Rect) -> ContactsAction {
        if let Some(f) = &mut self.form {
            let (save, cancel) = Self::form_btns(r);
            if save.contains(x, y) {
                return self.save_form();
            }
            if cancel.contains(x, y) {
                self.form = None;
                return ContactsAction::Redraw;
            }
            for k in 0..FIELDS.len() {
                if Self::field(r, k).contains(x, y) {
                    f.focus = k;
                    return ContactsAction::Redraw;
                }
            }
            let nb = Self::notes_box(r);
            if f.notes.on_press(x, y, nb) {
                f.focus = 6;
                return ContactsAction::Redraw;
            }
            return ContactsAction::None;
        }
        if self.confirm_delete {
            let (yes, no) = Self::confirm_btns(r);
            if yes.contains(x, y) && self.sel < self.list.len() {
                self.deleted = Some(self.list.remove(self.sel));
                self.sel = self.sel.min(self.list.len().saturating_sub(1));
                self.confirm_delete = false;
                return ContactsAction::Save(to_vcard(&self.list));
            }
            if no.contains(x, y) {
                self.confirm_delete = false;
            }
            return ContactsAction::Redraw;
        }
        if Self::add_btn(r).contains(x, y) {
            self.open_form(None);
            return ContactsAction::Redraw;
        }
        let shown = self.shown();
        for k in 0..shown.len().saturating_sub(self.scroll).min(Self::rows_shown(r)) {
            if Self::row(r, k).contains(x, y) {
                self.sel = shown[k + self.scroll];
                return ContactsAction::Redraw;
            }
        }
        if self.list.get(self.sel).is_some() && shown.contains(&self.sel) {
            if Self::edit_btn(r).contains(x, y) {
                let s = self.sel;
                self.open_form(Some(s));
                return ContactsAction::Redraw;
            }
            if Self::delete_btn(r).contains(x, y) {
                self.confirm_delete = true;
                return ContactsAction::Redraw;
            }
        }
        ContactsAction::None
    }

    pub fn on_wheel(&mut self, delta: i8, x: i32, r: Rect) -> bool {
        if let Some(f) = &mut self.form {
            return f.notes.on_wheel(delta, Self::notes_box(r));
        }
        if x >= r.x + Self::list_w(r) {
            return false;
        }
        let max = self.shown().len().saturating_sub(Self::rows_shown(r));
        let new = if delta > 0 { self.scroll.saturating_sub(1) } else { (self.scroll + 1).min(max) };
        let changed = new != self.scroll;
        self.scroll = new;
        changed
    }

    /// None: not handled (Esc closes the window).
    pub fn on_key(&mut self, sc: u8, r: Rect) -> Option<ContactsAction> {
        if let Some(f) = &mut self.form {
            if sc == 0x0F {
                f.focus = (f.focus + 1) % 7;
                return Some(ContactsAction::Redraw);
            }
            if f.focus == 6 {
                return Some(match f.notes.on_key(sc, Self::notes_box(r)) {
                    None => {
                        self.form = None;
                        ContactsAction::Redraw
                    }
                    Some(true) => ContactsAction::Redraw,
                    Some(false) => ContactsAction::None,
                });
            }
            let focus = f.focus;
            return Some(match f.fields[focus].on_key(sc) {
                TextEvent::Submit => {
                    f.focus += 1;
                    ContactsAction::Redraw
                }
                TextEvent::Cancel => {
                    self.form = None;
                    ContactsAction::Redraw
                }
                TextEvent::Changed => {
                    f.problem = None;
                    ContactsAction::Redraw
                }
                TextEvent::None => ContactsAction::None,
            });
        }
        if self.confirm_delete {
            if sc == 0x01 {
                self.confirm_delete = false;
                return Some(ContactsAction::Redraw);
            }
            return Some(ContactsAction::None);
        }
        // Arrows move through the list; anything typed goes to the search box.
        let shown = self.shown();
        let at = shown.iter().position(|&i| i == self.sel);
        match sc {
            0x01 if !self.search.text.is_empty() => {
                self.search = TextField::any("", 40, false);
                Some(ContactsAction::Redraw)
            }
            0x01 => None,
            0x48 | 0x50 => {
                if !shown.is_empty() {
                    let k = match (at, sc) {
                        (Some(k), 0x48) => k.saturating_sub(1),
                        (Some(k), _) => (k + 1).min(shown.len() - 1),
                        (None, _) => 0,
                    };
                    self.sel = shown[k];
                    if k < self.scroll {
                        self.scroll = k;
                    } else if k >= self.scroll + Self::rows_shown(r) {
                        self.scroll = k + 1 - Self::rows_shown(r);
                    }
                }
                Some(ContactsAction::Redraw)
            }
            _ => Some(match self.search.on_key(sc) {
                TextEvent::Changed => {
                    self.scroll = 0;
                    if let Some(&first) = self.shown().first() {
                        self.sel = first;
                    }
                    ContactsAction::Redraw
                }
                _ => ContactsAction::None,
            }),
        }
    }
}
