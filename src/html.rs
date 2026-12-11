//! A forgiving HTML reader for the Books and Encyclopedia apps: turns a chapter of an e-book
//! (XHTML) or a Wikipedia article into blocks of styled text (headings, paragraphs, list
//! items, quotes, pictures, rules, table rows), ready for `reader.rs` to lay out. Styling
//! sheets are ignored; what the tags mean is kept (bold, italic, links, centred headings).
//! Scripts, styles and the parts of Wikipedia pages that only make sense online (edit links,
//! reference markers, navigation boxes) are left out.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// A run of text in one style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    /// Where it links to (the href as written).
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// Level 1-6.
    Heading(u8, Vec<Span>),
    /// A paragraph: its text, centred or not, how far in (quotes and lists), and the bullet
    /// or number in front (list items).
    Para { spans: Vec<Span>, center: bool, indent: u8, bullet: Option<String> },
    /// A picture (its src as written) with its alternative text.
    /// A picture, with the size its tag gives (0 if none).
    Image { src: String, alt: String, w: u32, h: u32 },
    Rule,
    /// Text kept as written (code, poetry marked as preformatted).
    Pre(String),
    /// A place links can point at (an element's id).
    Anchor(String),
}

#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub title: String,
    pub blocks: Vec<Block>,
}

impl Doc {
    /// All the text of the first heading (a chapter's name when the book has no contents).
    pub fn first_heading(&self) -> Option<String> {
        self.blocks.iter().find_map(|b| match b {
            Block::Heading(_, s) => Some(s.iter().map(|x| x.text.as_str()).collect::<String>().trim().to_string()),
            _ => None,
        })
    }
}

/// Decode `&amp;`, `&#8217;`, `&eacute;` and the like.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return String::from(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(k) = rest.find('&') {
        out.push_str(&rest[..k]);
        rest = &rest[k..];
        let end = rest[1..].find(';').map(|e| e + 1).filter(|&e| e <= 12);
        let Some(end) = end else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let ch = if let Some(num) = name.strip_prefix('#') {
            let v = if let Some(h) = num.strip_prefix('x').or(num.strip_prefix('X')) { u32::from_str_radix(h, 16).ok() } else { num.parse().ok() };
            v.and_then(char::from_u32)
        } else {
            named(name)
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn named(n: &str) -> Option<char> {
    Some(match n {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201c}',
        "rdquo" => '\u{201d}',
        "laquo" => '\u{ab}',
        "raquo" => '\u{bb}',
        "copy" => '\u{a9}',
        "reg" => '\u{ae}',
        "trade" => '\u{2122}',
        "deg" => '\u{b0}',
        "middot" => '\u{b7}',
        "bull" => '\u{2022}',
        "times" => '\u{d7}',
        "divide" => '\u{f7}',
        "pound" => '\u{a3}',
        "euro" => '\u{20ac}',
        "cent" => '\u{a2}',
        "sect" => '\u{a7}',
        "para" => '\u{b6}',
        "frac12" => '\u{bd}',
        "frac14" => '\u{bc}',
        "frac34" => '\u{be}',
        "eacute" => 'é',
        "egrave" => 'è',
        "ecirc" => 'ê',
        "euml" => 'ë',
        "aacute" => 'á',
        "agrave" => 'à',
        "acirc" => 'â',
        "auml" => 'ä',
        "aring" => 'å',
        "ccedil" => 'ç',
        "iacute" => 'í',
        "iuml" => 'ï',
        "ntilde" => 'ñ',
        "oacute" => 'ó',
        "ouml" => 'ö',
        "uacute" => 'ú',
        "uuml" => 'ü',
        "szlig" => 'ß',
        "aelig" => 'æ',
        "oelig" => 'œ',
        "thinsp" | "ensp" | "emsp" => ' ',
        "zwnj" | "zwj" | "shy" => '\u{200b}',
        _ => return None,
    })
}

/// An attribute's value from a tag's text (`a href="x"` -> x).
pub fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(k) = lower[from..].find(name) {
        let at = from + k;
        let before_ok = at == 0 || lower.as_bytes()[at - 1].is_ascii_whitespace();
        let rest = &tag[at + name.len()..];
        let rest_trim = rest.trim_start();
        if before_ok && rest_trim.starts_with('=') {
            let v = rest_trim[1..].trim_start();
            let (q, body) = match v.chars().next() {
                Some(c @ ('"' | '\'')) => (Some(c), &v[1..]),
                _ => (None, v),
            };
            let end = match q {
                Some(c) => body.find(c).unwrap_or(body.len()),
                None => body.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(body.len()),
            };
            return Some(decode_entities(&body[..end]));
        }
        from = at + name.len();
    }
    None
}

/// Tags whose content is skipped altogether.
fn skipped(name: &str) -> bool {
    matches!(name, "script" | "style" | "head" | "noscript" | "template" | "svg" | "math" | "button" | "select" | "textarea" | "object")
}

/// Wikipedia's furniture that means nothing offline or out of place.
fn skipped_class(class: &str) -> bool {
    class.split_whitespace().any(|c| {
        matches!(
            c,
            "mw-editsection" | "reference" | "noprint" | "navbox" | "navbox-inner" | "metadata" | "mbox-small" | "ambox" | "hatnote"
                | "mw-jump-link" | "printfooter" | "catlinks" | "reflist" | "mw-references-wrap" | "sistersitebox" | "portalbox" | "toc"
                | "mw-empty-elt" | "shortdescription" | "authority-control"
        )
    })
}

struct Builder {
    doc: Doc,
    spans: Vec<Span>,
    bold: u32,
    italic: u32,
    links: Vec<Option<String>>,
    center: u32,
    indent: u8,
    /// Open lists: numbered (with the next number) or not.
    lists: Vec<Option<u32>>,
    bullet: Option<String>,
    heading: Option<u8>,
    pre: Option<String>,
    /// In a table row: cells so far.
    cells: u32,
}

impl Builder {
    fn text(&mut self, raw: &str) {
        if let Some(p) = &mut self.pre {
            p.push_str(&decode_entities(raw));
            return;
        }
        let t = decode_entities(raw);
        // Runs of white space become one space.
        let mut s = String::with_capacity(t.len());
        let mut space = self.spans.last().is_none_or(|l| l.text.ends_with(' ')) && self.spans.iter().all(|x| x.text.trim().is_empty());
        for c in t.chars() {
            if c.is_whitespace() && c != '\u{a0}' {
                if !space {
                    s.push(' ');
                    space = true;
                }
            } else if c != '\u{200b}' {
                s.push(c);
                space = false;
            }
        }
        if s.is_empty() {
            return;
        }
        let link = self.links.iter().rev().find_map(|l| l.clone());
        let (bold, italic) = (self.bold > 0 || self.heading.is_some(), self.italic > 0);
        match self.spans.last_mut() {
            Some(last) if last.bold == bold && last.italic == italic && last.link == link => last.text.push_str(&s),
            _ => self.spans.push(Span { text: s, bold, italic, link }),
        }
    }

    /// End the paragraph (or heading) being gathered.
    fn flush(&mut self) {
        if let Some(p) = self.pre.take() {
            if !p.trim().is_empty() {
                self.doc.blocks.push(Block::Pre(String::from(p.trim_end())));
            }
            self.pre = Some(String::new());
            return;
        }
        // A table row with only a heading cell: no ": " after it.
        while self.spans.last().is_some_and(|s| s.text.trim().is_empty()) {
            self.spans.pop();
        }
        if self.cells > 0 {
            if let Some(l) = self.spans.last_mut() {
                if l.text.ends_with(": ") {
                    l.text.truncate(l.text.len() - 2);
                }
            }
        }
        // Trim the ends.
        while self.spans.first().is_some_and(|s| s.text.trim().is_empty()) {
            self.spans.remove(0);
        }
        while self.spans.last().is_some_and(|s| s.text.trim().is_empty()) {
            self.spans.pop();
        }
        if let Some(f) = self.spans.first_mut() {
            f.text = String::from(f.text.trim_start());
            // A table heading that ended a paragraph of its own: its ": " isn't wanted here.
            if self.cells > 0 && f.text.starts_with(": ") {
                f.text = String::from(&f.text[2..]);
            }
        }
        if let Some(l) = self.spans.last_mut() {
            l.text = String::from(l.text.trim_end());
        }
        if self.spans.is_empty() {
            return;
        }
        let spans = core::mem::take(&mut self.spans);
        match self.heading {
            Some(level) => self.doc.blocks.push(Block::Heading(level, spans)),
            None => self.doc.blocks.push(Block::Para { spans, center: self.center > 0, indent: self.indent, bullet: self.bullet.take() }),
        }
    }
}

/// Read a page of HTML or XHTML.
pub fn parse(html: &str) -> Doc {
    let mut b = Builder {
        doc: Doc::default(),
        spans: Vec::new(),
        bold: 0,
        italic: 0,
        links: Vec::new(),
        center: 0,
        indent: 0,
        lists: Vec::new(),
        bullet: None,
        heading: None,
        pre: None,
        cells: 0,
    };
    // Tags being skipped with their content: the tag's name and how deep.
    let mut skip: Option<(String, u32)> = None;
    let mut in_title = false;
    // Block elements that centre their text, innermost last.
    let mut centers: Vec<String> = Vec::new();
    let mut rest = html;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            if skip.is_none() {
                b.text(rest);
            }
            break;
        };
        if lt > 0 {
            let t = &rest[..lt];
            if in_title {
                b.doc.title.push_str(&decode_entities(t));
            } else if skip.is_none() {
                b.text(t);
            }
        }
        rest = &rest[lt..];
        // Comments, doctypes and CDATA.
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map(|e| &r[e + 3..]).unwrap_or("");
            continue;
        }
        if let Some(r) = rest.strip_prefix("<![CDATA[") {
            let end = r.find("]]>").unwrap_or(r.len());
            if skip.is_none() {
                b.text(&r[..end]);
            }
            rest = r.get(end + 3..).unwrap_or("");
            continue;
        }
        let Some(gt) = rest.find('>') else { break };
        let tag = &rest[1..gt];
        rest = &rest[gt + 1..];
        if tag.starts_with('!') || tag.starts_with('?') {
            continue;
        }
        let closing = tag.starts_with('/');
        let body = tag.trim_start_matches('/');
        let self_closing = body.ends_with('/');
        let name_end = body.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(body.len());
        let name = body[..name_end].to_ascii_lowercase();
        let name = name.rsplit(':').next().unwrap_or("").to_string(); // "epub:switch" etc.

        if let Some((sname, depth)) = &mut skip {
            // (A picture inside an SVG drawing is still shown: it's how most e-books wrap
            // their cover.)
            if sname.as_str() == "svg" && name == "image" && !closing {
                if let Some(src) = attr(body, "xlink:href").or_else(|| attr(body, "href")).filter(|s| !s.starts_with("data:")) {
                    b.flush();
                    let num = |n: &str| attr(body, n).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).map(|v| v as u32).unwrap_or(0);
                    let (w, h) = (num("width"), num("height"));
                    b.doc.blocks.push(Block::Image { src, alt: String::new(), w, h });
                }
            }
            if name == *sname {
                if closing {
                    *depth -= 1;
                    if *depth == 0 {
                        skip = None;
                    }
                } else if !self_closing {
                    *depth += 1;
                }
            }
            continue;
        }
        if name == "title" {
            in_title = !closing;
            continue;
        }
        if !closing && !self_closing && (skipped(&name) && name != "head" || attr(body, "class").is_some_and(|c| skipped_class(&c)) || attr(body, "style").is_some_and(|s| s.replace(' ', "").contains("display:none"))) {
            skip = Some((name, 1));
            continue;
        }
        if name == "head" {
            continue; // its title is wanted; the rest is skipped by name
        }
        if !closing {
            // Wikipedia gives every element an id like "mwSg": only real ones are kept.
            let auto = |id: &str| id.len() <= 7 && id.starts_with("mw");
            if let Some(id) = attr(body, "id").filter(|id| !auto(id)) {
                // Inside a paragraph (a footnote's link) the anchor is the paragraph's start.
                let inline = matches!(
                    name.as_str(),
                    "span" | "a" | "b" | "i" | "em" | "strong" | "sup" | "sub" | "small" | "abbr" | "cite" | "code" | "q" | "u" | "s" | "mark" | "font" | "big" | "tt" | "time" | "var" | "dfn" | "bdi" | "img"
                );
                if !inline {
                    b.flush();
                }
                b.doc.blocks.push(Block::Anchor(id));
            }
        }
        match name.as_str() {
            "p" | "div" | "section" | "article" | "header" | "footer" | "figure" | "figcaption" | "caption" | "dd" | "dt" | "address" | "main" | "nav" | "aside" | "hgroup" | "dl" | "body" | "center" => {
                b.flush();
                if closing {
                    if centers.last().is_some_and(|c| *c == name) {
                        centers.pop();
                        b.center = b.center.saturating_sub(1);
                    }
                } else if !self_closing
                    && (name == "center" || name == "hgroup"
                        || attr(body, "class").is_some_and(|c| c.split_whitespace().any(|w| w.contains("center") || w == "dedication" || w == "epigraph"))
                        || attr(body, "style").is_some_and(|s| s.replace(' ', "").contains("text-align:center")))
                {
                    centers.push(name.clone());
                    b.center += 1;
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                b.flush();
                b.heading = if closing { None } else { Some(name.as_bytes()[1] - b'0') };
            }
            "br" => {
                // A line break inside a paragraph: start a new one (poems, addresses).
                b.flush();
            }
            "hr" => {
                b.flush();
                b.doc.blocks.push(Block::Rule);
            }
            "b" | "strong" | "th" => {
                if name == "th" && !closing {
                    if b.cells > 0 {
                        b.text("  \u{b7}  ");
                    }
                    b.cells += 1;
                }
                if closing { b.bold = b.bold.saturating_sub(1) } else if !self_closing { b.bold += 1 }
                if name == "th" && closing {
                    b.text(": ");
                }
            }
            "i" | "em" | "cite" | "var" | "dfn" => {
                if closing { b.italic = b.italic.saturating_sub(1) } else if !self_closing { b.italic += 1 }
            }
            "a" => {
                if closing {
                    b.links.pop();
                } else if !self_closing {
                    b.links.push(attr(body, "href"));
                }
            }
            "blockquote" => {
                b.flush();
                if closing { b.indent = b.indent.saturating_sub(1) } else { b.indent += 1 }
            }
            "ul" | "ol" => {
                b.flush();
                if closing {
                    b.lists.pop();
                    b.indent = b.indent.saturating_sub(1);
                } else {
                    let start = attr(body, "start").and_then(|s| s.parse().ok()).unwrap_or(1);
                    b.lists.push(if name == "ol" { Some(start) } else { None });
                    b.indent += 1;
                }
            }
            "li" => {
                b.flush();
                if !closing {
                    b.bullet = Some(match b.lists.last_mut() {
                        Some(Some(n)) => {
                            let s = alloc::format!("{}.", n);
                            *n += 1;
                            s
                        }
                        _ => String::from("\u{2022}"),
                    });
                }
            }
            "tr" => {
                b.flush();
                b.cells = 0;
            }
            "td" => {
                if !closing {
                    if b.cells > 0 && !b.spans.last().is_some_and(|s| s.text.ends_with(": ")) {
                        b.text("  \u{b7}  ");
                    }
                    b.cells += 1;
                }
            }
            "table" | "tbody" | "thead" => b.flush(),
            "pre" => {
                b.flush();
                if closing {
                    b.flush();
                    b.pre = None;
                } else {
                    b.pre = Some(String::new());
                }
            }
            "img" | "image" => {
                if !closing {
                    let src = attr(body, "src").or_else(|| attr(body, "xlink:href")).or_else(|| attr(body, "href"));
                    // "data:" pictures are placeholders (Wikipedia files without pictures).
                    if let Some(src) = src.filter(|s| !s.starts_with("data:")) {
                        b.flush();
                        let num = |n: &str| attr(body, n).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).map(|v| v as u32).unwrap_or(0);
                        let (w, h) = (num("width"), num("height"));
                        b.doc.blocks.push(Block::Image { src, alt: attr(body, "alt").unwrap_or_default(), w, h });
                    }
                }
            }
            "sup" | "sub" | "small" | "span" | "abbr" | "u" | "s" | "code" | "q" | "mark" | "font" | "big" | "tt" | "time" => {
                if name == "q" {
                    b.text(if closing { "\u{201d}" } else { "\u{201c}" });
                }
            }
            _ => {}
        }
    }
    b.flush();
    b.doc.title = String::from(b.doc.title.trim());
    b.doc
}
