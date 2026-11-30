//! EPUB books (versions 2 and 3): a zip of XHTML chapters, pictures and a package file that
//! names the title, the author, the cover and the reading order (the spine), with a table of
//! contents (nav.xhtml or toc.ncx) for chapter names.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::html::{attr, decode_entities};

pub struct Book {
    pub title: String,
    pub author: String,
    /// The chapters in reading order: (path in the zip, name).
    pub chapters: Vec<(String, String)>,
    /// The cover picture's path, if the book names one.
    pub cover: Option<String>,
    files: Vec<(String, Vec<u8>)>,
}

/// "OEBPS/text/" + "../images/a%20b.jpg" -> "OEBPS/images/a b.jpg".
pub fn join(base_dir: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or("");
    let href = percent_decode(href);
    let mut parts: Vec<&str> = if href.starts_with('/') { Vec::new() } else { base_dir.split('/').filter(|p| !p.is_empty()).collect() };
    for p in href.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(p),
        }
    }
    parts.join("/")
}

/// The folder part of a path ("a/b/c.xhtml" -> "a/b/").
pub fn dir_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(k) => &path[..k + 1],
        None => "",
    }
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Each tag `<name ...>` (any namespace prefix) with its attribute text, and the text up to
/// its end tag.
fn elements<'a>(xml: &'a str, name: &str) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else { break };
        let tag = &rest[..gt];
        let tname = tag.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        if tname.rsplit(':').next() == Some(name) && !tag.starts_with('/') {
            let body = &rest[gt + 1..];
            let inner = if tag.ends_with('/') {
                ""
            } else {
                // Up to the matching end tag (same local name).
                let mut end = body.len();
                let mut from = 0;
                while let Some(k) = body[from..].find("</") {
                    let at = from + k;
                    let t = &body[at + 2..];
                    let n = t.split(|c: char| c == '>' || c.is_whitespace()).next().unwrap_or("");
                    if n.rsplit(':').next() == Some(name) {
                        end = at;
                        break;
                    }
                    from = at + 2;
                }
                &body[..end]
            };
            out.push((tag, inner));
        }
        rest = &rest[gt + 1..];
    }
    out
}

fn text_of(xml: &str) -> String {
    // Tags stripped, entities decoded, spaces tidied.
    let mut s = String::new();
    let mut in_tag = false;
    for c in xml.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => s.push(c),
            _ => {}
        }
    }
    decode_entities(&s).split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Book {
    /// Open an EPUB file.
    pub fn open(bytes: &[u8]) -> Result<Book, &'static str> {
        let files = crate::doc::zip::read(bytes).map_err(|_| "This book file is damaged")?;
        let find = |name: &str| files.iter().find(|(n, _)| n == name).map(|(_, d)| String::from_utf8_lossy(d).into_owned());
        let container = find("META-INF/container.xml").ok_or("This isn't an EPUB book")?;
        let opf_path = elements(&container, "rootfile").iter().find_map(|(t, _)| attr(t, "full-path")).ok_or("This book has no contents")?;
        let opf = find(&opf_path).ok_or("This book has no contents")?;
        let base = String::from(dir_of(&opf_path));

        let title = elements(&opf, "title").first().map(|(_, t)| text_of(t)).unwrap_or_default();
        let author = elements(&opf, "creator").first().map(|(_, t)| text_of(t)).unwrap_or_default();
        // The manifest: id -> (href, media type, properties).
        let items: Vec<(String, String, String, String)> = elements(&opf, "item")
            .iter()
            .filter_map(|(t, _)| Some((attr(t, "id")?, join(&base, &attr(t, "href")?), attr(t, "media-type").unwrap_or_default(), attr(t, "properties").unwrap_or_default())))
            .collect();
        let by_id = |id: &str| items.iter().find(|i| i.0 == id);
        // The cover: EPUB 3's cover-image, or EPUB 2's <meta name="cover">.
        let cover = items.iter().find(|i| i.3.split_whitespace().any(|p| p == "cover-image")).map(|i| i.1.clone()).or_else(|| {
            let id = elements(&opf, "meta").iter().find(|(t, _)| attr(t, "name").as_deref() == Some("cover")).and_then(|(t, _)| attr(t, "content"))?;
            by_id(&id).map(|i| i.1.clone())
        });
        // Chapter names from the table of contents: path -> name.
        let mut names: Vec<(String, String)> = Vec::new();
        if let Some(nav) = items.iter().find(|i| i.3.split_whitespace().any(|p| p == "nav")) {
            if let Some(x) = find(&nav.1) {
                let nbase = String::from(dir_of(&nav.1));
                for (tag, inner) in elements(&x, "a") {
                    if let Some(h) = attr(tag, "href") {
                        names.push((join(&nbase, &h), text_of(inner)));
                    }
                }
            }
        }
        if names.is_empty() {
            if let Some(ncx) = items.iter().find(|i| i.2 == "application/x-dtbncx+xml") {
                if let Some(x) = find(&ncx.1) {
                    let nbase = String::from(dir_of(&ncx.1));
                    for (_, point) in elements(&x, "navPoint") {
                        let label = elements(point, "text").first().map(|(_, t)| text_of(t)).unwrap_or_default();
                        if let Some(src) = elements(point, "content").first().and_then(|(t, _)| attr(t, "src")) {
                            names.push((join(&nbase, &src), label));
                        }
                    }
                }
            }
        }
        // The spine: the reading order.
        let mut chapters = Vec::new();
        for (t, _) in elements(&opf, "itemref") {
            let Some(id) = attr(t, "idref") else { continue };
            let Some(item) = by_id(&id) else { continue };
            if !item.2.contains("html") {
                continue;
            }
            let name = names.iter().find(|(p, _)| *p == item.1).map(|(_, n)| n.clone()).unwrap_or_default();
            chapters.push((item.1.clone(), name));
        }
        if chapters.is_empty() {
            return Err("This book has no chapters");
        }
        let n = chapters.len();
        let mut book = Book { title: if title.is_empty() { String::from("Untitled") } else { title }, author, chapters, cover, files };
        // Chapters the contents didn't name: their first heading, or a number.
        for k in 0..n {
            if book.chapters[k].1.is_empty() {
                let name = book.chapter(k).and_then(|d| d.first_heading()).filter(|h| !h.is_empty() && h.len() < 80);
                book.chapters[k].1 = name.unwrap_or_else(|| format!("Part {}", k + 1));
            }
        }
        Ok(book)
    }

    pub fn file(&self, path: &str) -> Option<&[u8]> {
        self.files.iter().find(|(n, _)| n == path).map(|(_, d)| d.as_slice())
    }

    /// Chapter `k` read into blocks.
    pub fn chapter(&self, k: usize) -> Option<crate::html::Doc> {
        let (path, _) = self.chapters.get(k)?;
        let x = String::from_utf8_lossy(self.file(path)?).into_owned();
        Some(crate::html::parse(&x))
    }

    /// The chapter a link from chapter `from` goes to, and the anchor in it.
    pub fn resolve(&self, from: usize, href: &str) -> Option<(usize, Option<String>)> {
        if href.contains("://") || href.starts_with("mailto:") {
            return None;
        }
        let (path, frag) = match href.split_once('#') {
            Some((p, f)) => (p, Some(String::from(f))),
            None => (href, None),
        };
        let here = &self.chapters.get(from)?.0;
        let target = if path.is_empty() { here.clone() } else { join(dir_of(here), path) };
        let k = self.chapters.iter().position(|(p, _)| *p == target)?;
        Some((k, frag))
    }
}
