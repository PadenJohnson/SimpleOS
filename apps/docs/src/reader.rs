//! Laying out and drawing what `html.rs` read: words wrapped to a column in Noto Serif (or
//! Sans), headings larger, list items with their bullets, quotes indented, pictures scaled to
//! fit, links in blue. Books show it a page at a time (`pages`), the Encyclopedia as one long
//! scroll.
//!
//! Books' paragraphs are justified as printed books are: the lines chosen for the whole
//! paragraph at once (Knuth and Plass, `math::linebreak`) so the spaces come out even, with
//! words hyphenated where that helps (TeX's patterns, `math::hyphen`).

use alloc::string::String;
use alloc::vec::Vec;

use crate::font::{self, Face};
use crate::gfx::{rgb, Canvas, Rect};
use crate::html::{Block, Doc, Span};

pub struct Style {
    /// Body text size in pixels.
    pub px: u16,
    pub serif: bool,
    /// The column's width.
    pub width: i32,
    /// The tallest a picture may be (a page's height, for books).
    pub max_image_h: i32,
    pub ink: u32,
    /// Paragraphs justified and hyphenated (books), else ragged on the right.
    pub justify: bool,
}

pub enum Piece {
    Text { x: i32, w: i32, text: String, face: Face, px: u16, color: u32, link: Option<String> },
    Image { x: i32, w: i32, h: i32, src: String },
}

pub struct Line {
    pub y: i32,
    pub h: i32,
    /// From the line's top to the text's baseline.
    pub base: i32,
    pub pieces: Vec<Piece>,
    /// A heading's line: not left alone at the bottom of a page.
    pub keep_with_next: bool,
    /// It ends with a hyphen put in to break a word (the word goes on on the next line).
    pub hyphenated: bool,
}

#[derive(Default)]
pub struct Laid {
    pub lines: Vec<Line>,
    pub height: i32,
    /// Where each anchor (an element's id) is.
    pub anchors: Vec<(String, i32)>,
}

const LINK: u32 = rgb(28, 98, 196);

/// One word (with the space after it, if any) in a style.
struct Word<'a> {
    text: &'a str,
    span: &'a Span,
}

impl Laid {
    /// The words from `y` down, as plain text for reading aloud (each paragraph and heading on
    /// a line of its own), and where each line starts in that text with its place (y).
    pub fn text_from(&self, y: i32) -> (String, Vec<(usize, i32)>) {
        let mut text = String::new();
        let mut at = Vec::new();
        let mut prev: Option<&Line> = None;
        for l in self.lines.iter().filter(|l| l.y + l.h > y) {
            let words: Vec<&str> = l.pieces.iter().filter_map(|p| if let Piece::Text { text, .. } = p { Some(text.as_str()) } else { None }).collect();
            if words.is_empty() || words.iter().all(|w| w.chars().all(|c| c == '\u{2014}' || c.is_whitespace())) {
                continue;
            }
            if let Some(p) = prev {
                // A gap (a new paragraph) or a heading ending: a new line. A word broken
                // with a hyphen is put back together.
                if p.keep_with_next != l.keep_with_next || l.y > p.y + p.h + 4 {
                    text.push('\n');
                } else if p.hyphenated && text.ends_with('-') {
                    text.pop();
                } else if !text.ends_with(' ') {
                    text.push(' ');
                }
            }
            at.push((text.len(), l.y));
            // Pieces are runs of words, each with its space after it.
            for w in words {
                text.push_str(w);
            }
            prev = Some(l);
        }
        (text, at)
    }

    /// Where the book itself starts in a Project Gutenberg e-book: the line after "*** START OF
    /// THE PROJECT GUTENBERG EBOOK ... ***" (the notice before it says what the e-book is and
    /// that it's free to share). None without that line, or with nothing after it.
    pub fn story_start(&self) -> Option<i32> {
        let text = |l: &Line| -> String { l.pieces.iter().filter_map(|p| if let Piece::Text { text, .. } = p { Some(text.as_str()) } else { None }).collect() };
        let first = self.lines.iter().position(|l| text(l).contains("*** START OF"))?;
        // (The line may wrap: it ends at the "***" after the title.)
        let last = (first..(first + 6).min(self.lines.len())).find(|&k| text(&self.lines[k]).trim_end().ends_with("***"))?;
        self.lines.get(last + 1).map(|l| l.y)
    }

    /// Where an anchor is, by id.
    pub fn anchor(&self, id: &str) -> Option<i32> {
        self.anchors.iter().find(|(a, _)| a == id).map(|(_, y)| *y)
    }

    /// The link at (x, y), in the layout's own coordinates.
    pub fn link_at(&self, x: i32, y: i32) -> Option<String> {
        let line = self.lines.iter().find(|l| y >= l.y && y < l.y + l.h)?;
        line.pieces.iter().find_map(|p| match p {
            Piece::Text { x: px, w, link: Some(l), .. } if x >= *px && x < px + w => Some(l.clone()),
            _ => None,
        })
    }

    /// Page breaks for pages `page_h` tall: (top, bottom) of each, at line boundaries, never
    /// leaving a heading last on a page; and a new page at `break_at`, if given (where a book
    /// itself starts, after a notice about the e-book).
    pub fn pages(&self, page_h: i32, break_at: Option<i32>) -> Vec<(i32, i32)> {
        let mut out = Vec::new();
        let mut top = 0;
        let mut k = 0;
        while k < self.lines.len() {
            let mut end = k;
            let stop = |l: &Line| break_at.is_some_and(|b| top < b && l.y >= b);
            while end < self.lines.len() && self.lines[end].y + self.lines[end].h - top <= page_h && !(end > k && stop(&self.lines[end])) {
                end += 1;
            }
            if end == k {
                end = k + 1; // taller than a page: it gets one to itself
            }
            // Don't end a page on a heading if what follows could come along.
            while end > k + 1 && end < self.lines.len() && self.lines[end - 1].keep_with_next {
                end -= 1;
            }
            let bottom = self.lines[end - 1].y + self.lines[end - 1].h;
            out.push((top, bottom));
            if end < self.lines.len() {
                top = self.lines[end].y;
            }
            k = end;
        }
        if out.is_empty() {
            out.push((0, 0));
        }
        out
    }

    /// The page (of `pages`) that shows layout position `y`.
    pub fn page_of(pages: &[(i32, i32)], y: i32) -> usize {
        pages.iter().rposition(|p| p.0 <= y).unwrap_or(0)
    }

    /// Draw the part of the layout from `top` to `bottom` with its top at (x0, y0). `picture`
    /// draws a picture into the box (x, y, w, h), or says it can't (a grey box is drawn).
    pub fn draw(&self, c: &mut Canvas, x0: i32, y0: i32, top: i32, bottom: i32, picture: &mut dyn FnMut(&mut Canvas, &str, Rect) -> bool) {
        for l in self.lines.iter().filter(|l| l.y + l.h > top && l.y < bottom) {
            let ly = y0 + l.y - top;
            for p in &l.pieces {
                match p {
                    Piece::Text { x, w, text, face, px, color, link } => {
                        c.text_face((x0 + x) * 64, ly + l.base, text, *face, *px, *color);
                        if link.is_some() {
                            c.fill_rect(x0 + x, ly + l.base + 2, *w, 1, *color);
                        }
                    }
                    Piece::Image { x, w, h, src } => {
                        if !picture(c, src, Rect::new(x0 + x, ly, *w, *h)) {
                            c.round_rect(x0 + x, ly, *w, *h, 6, rgb(232, 235, 240));
                        }
                    }
                }
            }
        }
    }
}

/// Lay a document out. `image_size` gives a picture's own size (None: it isn't there, and is
/// left out); the size in the picture's tag is used when there is one.
pub fn layout(doc: &Doc, st: &Style, image_size: &mut dyn FnMut(&str) -> Option<(u32, u32)>) -> Laid {
    let mut out = Laid::default();
    let mut y = 0;
    let base = st.px as i32;
    for block in &doc.blocks {
        match block {
            Block::Anchor(id) => out.anchors.push((id.clone(), y)),
            Block::Rule => {
                y += base / 2;
                out.lines.push(Line { y, h: base, base: base / 2, pieces: Vec::new(), keep_with_next: false, hyphenated: false });
                // Drawn as a short centred line: an Image piece with no source would be a box,
                // so use a text piece of a long dash.
                let dash = "\u{2014}\u{2014}\u{2014}";
                let face = Face::new(st.serif, false, false);
                let w = font::width(dash, face, st.px);
                if let Some(l) = out.lines.last_mut() {
                    l.pieces.push(Piece::Text { x: (st.width - w) / 2, w, text: String::from(dash), face, px: st.px, color: rgb(150, 156, 166), link: None });
                }
                y += base + base / 2;
            }
            Block::Image { src, w, h, .. } => {
                // A size from the tag is how big it's meant to be shown: no bigger.
                // `image_size` also says whether the picture is there at all.
                let tagged = *w > 0 && *h > 0;
                let Some(own) = image_size(src) else { continue };
                let (iw, ih) = if tagged { (*w, *h) } else { own };
                if iw == 0 || ih == 0 {
                    continue;
                }
                let max_w = st.width;
                let max_h = st.max_image_h.max(40);
                // Small pictures (decorations) aren't blown up.
                let scale = (max_w as f32 / iw as f32).min(max_h as f32 / ih as f32).min(if tagged { 1.0 } else { 2.0 });
                let (w, h) = (((iw as f32 * scale) as i32).max(1), ((ih as f32 * scale) as i32).max(1));
                out.lines.push(Line { y, h: h + base / 2, base: 0, pieces: alloc::vec![Piece::Image { x: (st.width - w) / 2, w, h, src: src.clone() }], keep_with_next: false, hyphenated: false });
                y += h + base;
            }
            Block::Pre(text) => {
                let px = (st.px as i32 * 85 / 100) as u16;
                let face = Face::new(false, false, false);
                let lh = px as i32 * 14 / 10;
                for line in text.lines() {
                    let w = font::width(line, face, px);
                    out.lines.push(Line { y, h: lh, base: px as i32, pieces: alloc::vec![Piece::Text { x: 20, w, text: String::from(line), face, px, color: st.ink, link: None }], keep_with_next: false, hyphenated: false });
                    y += lh;
                }
                y += base / 2;
            }
            Block::Heading(level, spans) => {
                let scale = [100, 190, 155, 130, 115, 105, 100][(*level as usize).min(6)];
                let px = (base * scale / 100) as u16;
                y += base * 9 / 10;
                let first = out.lines.len();
                y = wrap(&mut out.lines, spans, st, px, true, 0, None, *level <= 2, y, px as i32 * 125 / 100);
                for l in &mut out.lines[first..] {
                    l.keep_with_next = true;
                }
                y += base * 4 / 10;
            }
            Block::Para { spans, center, indent, bullet } => {
                let ind = (*indent as i32 * 30).min(st.width / 3);
                y = wrap(&mut out.lines, spans, st, st.px, false, ind, bullet.as_deref(), *center, y, base * 145 / 100);
                y += base * 6 / 10;
            }
        }
    }
    out.height = y;
    out
}

/// A paragraph justified: its words split where they may be hyphenated, the lines chosen
/// for the whole paragraph (`math::linebreak`), each word placed with the spaces stretched
/// or squeezed evenly, the last line as it comes. None for what it can't do (a word wider
/// than the column), which is then wrapped as usual.
#[allow(clippy::too_many_arguments)]
fn justify(lines: &mut Vec<Line>, spans: &[Span], st: &Style, px: u16, indent: i32, bullet: Option<&str>, mut y: i32, lh: i32) -> Option<i32> {
    use crate::math::linebreak::{breaks, Item, FORCE, NEVER};
    let width = (st.width - indent).max(40);
    let base = px as i32 * 105 / 100 + (lh - px as i32 * 125 / 100).max(0) / 2;
    // Pieces: (text, its width in 1/64 px, a hyphen's width if a break may go after it, the
    // end of a word, its span, its face).
    let mut pieces: Vec<(&str, i32, Option<i32>, bool, &Span, Face)> = Vec::new();
    for sp in spans {
        let face = Face::new(st.serif, sp.bold, sp.italic);
        let mut rest = sp.text.as_str();
        while !rest.is_empty() {
            let end = rest.find(' ').map(|k| k + 1).unwrap_or(rest.len());
            let word = &rest[..end];
            rest = &rest[end..];
            let trimmed = word.trim_end();
            if trimmed.is_empty() {
                continue;
            }
            if font::width64(trimmed, face, px) > width * 64 {
                return None;
            }
            // The letters in the middle of it ("beautiful;" or "(paragraph)") may be broken.
            let lead = trimmed.len() - trimmed.trim_start_matches(|c: char| !c.is_ascii_alphabetic()).len();
            let core = trimmed[lead..].trim_end_matches(|c: char| !c.is_ascii_alphabetic());
            let mut cuts: Vec<usize> = crate::math::hyphen::points(core).into_iter().map(|p| lead + p).collect();
            cuts.push(word.len());
            let hyphen = font::width64("-", face, px);
            let mut from = 0;
            for (k, &c) in cuts.iter().enumerate() {
                let last = k + 1 == cuts.len();
                let text = &word[from..c];
                pieces.push((text, font::width64(text.trim_end(), face, px), (!last).then_some(hyphen), last && word.ends_with(' '), sp, face));
                from = c;
            }
        }
    }
    if pieces.is_empty() {
        return None;
    }
    let space = font::width64(" ", Face::new(st.serif, false, false), px) as f32;
    // The items, and which item each piece's box is.
    let mut items: Vec<Item> = Vec::new();
    let mut box_of: Vec<usize> = Vec::new();
    for (k, p) in pieces.iter().enumerate() {
        box_of.push(items.len());
        items.push(Item::Box(p.1 as f32));
        if k + 1 < pieces.len() {
            if p.3 {
                items.push(Item::Glue { w: space, stretch: space / 2.0, shrink: space / 3.0 });
            } else if let Some(h) = p.2 {
                items.push(Item::Penalty { w: h as f32, cost: 50.0, flagged: true });
            }
        }
    }
    items.push(Item::Penalty { w: 0.0, cost: NEVER, flagged: false });
    items.push(Item::Glue { w: 0.0, stretch: 1e6, shrink: 0.0 });
    items.push(Item::Penalty { w: 0.0, cost: FORCE, flagged: false });
    let chosen = breaks(&items, &|_| (width * 64) as f32, 2.0)?;
    let mut start = 0;
    let mut first = true;
    for line in &chosen {
        let last = line.end + 1 == items.len();
        // Spaces as they come on the last line (squeezed if it was chosen squeezed); at most
        // three times as wide elsewhere.
        let ratio = if last { line.ratio.clamp(-1.0, 0.0) } else { line.ratio.clamp(-1.0, 3.0) };
        let hyphenated = matches!(items[line.end], Item::Penalty { flagged: true, .. }) && !last;
        let mut placed: Vec<Piece> = Vec::new();
        let mut x = 0.0f32;
        let mut joined = false;
        for (i, it) in items.iter().enumerate().take(line.end).skip(start) {
            match *it {
                Item::Box(w) => {
                    let k = box_of.binary_search(&i).unwrap_or(0);
                    let (text, _, _, _, span, face) = pieces[k];
                    let color = if span.link.is_some() { LINK } else { st.ink };
                    match placed.last_mut() {
                        // A word's pieces not broken apart are one piece again.
                        Some(Piece::Text { text: t, face: f, link, .. }) if joined && *f == face && *link == span.link => t.push_str(text),
                        _ => placed.push(Piece::Text { x: indent + (x / 64.0) as i32, w: 0, text: String::from(text), face, px, color, link: span.link.clone() }),
                    }
                    x += w;
                    joined = true;
                }
                Item::Glue { w, stretch, shrink } => {
                    // (Spaces at the start of a line are dropped.)
                    if !placed.is_empty() {
                        x += w + if ratio >= 0.0 { ratio * stretch } else { ratio * shrink };
                    }
                    joined = false;
                }
                Item::Penalty { .. } => {}
            }
        }
        if hyphenated {
            if let Some(Piece::Text { text, .. }) = placed.last_mut() {
                text.push('-');
            }
        }
        for p in &mut placed {
            if let Piece::Text { text, face, w, .. } = p {
                *w = font::width(text.trim_end(), *face, px);
            }
        }
        if first {
            if let Some(b) = bullet {
                let face = Face::new(st.serif, false, false);
                let bw = font::width(b, face, px);
                placed.insert(0, Piece::Text { x: indent - bw - 8, w: bw, text: String::from(b), face, px, color: st.ink, link: None });
            }
        }
        lines.push(Line { y, h: lh, base, pieces: placed, keep_with_next: false, hyphenated });
        first = false;
        y += lh;
        start = line.end + 1;
    }
    Some(y)
}

/// Wrap styled text into lines starting at `y`; returns the y after them.
#[allow(clippy::too_many_arguments)]
fn wrap(lines: &mut Vec<Line>, spans: &[Span], st: &Style, px: u16, heading: bool, indent: i32, bullet: Option<&str>, center: bool, mut y: i32, lh: i32) -> i32 {
    if st.justify && !heading && !center {
        if let Some(y2) = justify(lines, spans, st, px, indent, bullet, y, lh) {
            return y2;
        }
    }
    // Words, each with the space after it.
    let mut words: Vec<Word> = Vec::new();
    for s in spans {
        let mut rest = s.text.as_str();
        while !rest.is_empty() {
            let end = rest.find(' ').map(|k| k + 1).unwrap_or(rest.len());
            words.push(Word { text: &rest[..end], span: s });
            rest = &rest[end..];
        }
    }
    let width = (st.width - indent).max(40);
    let base = px as i32 * 105 / 100 + (lh - px as i32 * 125 / 100).max(0) / 2;
    // The line being filled: (x in 1/64 px, text, its span, face).
    let mut line: Vec<(i32, String, &Span, Face)> = Vec::new();
    let mut x = 0;
    let mut first = true;
    let finish = |lines: &mut Vec<Line>, line: &mut Vec<(i32, String, &Span, Face)>, y: i32, used: i32, first: bool| {
        let off = indent + if center { (width - used).max(0) / 2 } else { 0 };
        let mut pieces: Vec<Piece> = Vec::new();
        // Neighbouring words in the same style become one piece.
        for (wx, text, span, face) in line.drain(..) {
            match pieces.last_mut() {
                Some(Piece::Text { text: t, face: f, link, .. }) if *f == face && *link == span.link => t.push_str(&text),
                _ => {
                    let color = if span.link.is_some() { LINK } else { st.ink };
                    pieces.push(Piece::Text { x: off + wx / 64, w: 0, text, face, px, color, link: span.link.clone() });
                }
            }
        }
        for p in &mut pieces {
            if let Piece::Text { text, face, w, .. } = p {
                *w = font::width(text.trim_end(), *face, px);
            }
        }
        if first {
            if let Some(b) = bullet {
                let face = Face::new(st.serif, false, false);
                let bw = font::width(b, face, px);
                pieces.insert(0, Piece::Text { x: indent - bw - 8, w: bw, text: String::from(b), face, px, color: st.ink, link: None });
            }
        }
        lines.push(Line { y, h: lh, base, pieces, keep_with_next: false, hyphenated: false });
    };
    for wd in &words {
        let face = Face::new(st.serif, wd.span.bold || heading, wd.span.italic);
        let w = font::width64(wd.text, face, px);
        let trimmed = font::width64(wd.text.trim_end(), face, px);
        if x > 0 && x + trimmed > width * 64 {
            finish(lines, &mut line, y, x / 64, first);
            first = false;
            y += lh;
            x = 0;
        }
        if x == 0 && trimmed > width * 64 {
            // A word longer than the line (a web address): break it wherever it has to.
            let mut piece = String::new();
            let mut pw = 0;
            for ch in wd.text.chars() {
                let cw = font::width64(ch.encode_utf8(&mut [0u8; 4]), face, px);
                if pw + cw > width * 64 && !piece.is_empty() {
                    line.push((0, core::mem::take(&mut piece), wd.span, face));
                    finish(lines, &mut line, y, pw / 64, first);
                    first = false;
                    y += lh;
                    pw = 0;
                }
                piece.push(ch);
                pw += cw;
            }
            line.push((0, piece, wd.span, face));
            x = pw;
            continue;
        }
        line.push((x, String::from(wd.text), wd.span, face));
        x += w;
    }
    if !line.is_empty() {
        finish(lines, &mut line, y, x / 64, first);
        y += lh;
    }
    y
}
