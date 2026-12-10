//! Which app opens which documents: Writer, PDF, the Text Editor, Paint and Spreadsheets
//! (run separately, `apps/docs`, which builds this file too), for Files, the search and
//! the desktop to send a document to the right one.

use alloc::string::String;
use alloc::vec::Vec;

use crate::desktop::App;
use crate::docshell::has_ext;

pub const WRITER: &[&str] = &["docx"];
pub const PDF: &[&str] = &["pdf"];
pub const TEXT: &[&str] = &["txt", "text", "md", "log", "ini", "cfg", "conf", "json", "xml", "html", "htm", "css", "js", "py", "rs", "c", "h", "cpp", "sh", "bat", "toml", "yaml", "yml", "srt", "nfo"];

/// The app a document opens in (Spreadsheets for anything else).
pub fn app_for(name: &str) -> App {
    if has_ext(name, WRITER) {
        App::Writer
    } else if has_ext(name, PDF) {
        App::Pdf
    } else if has_ext(name, TEXT) {
        App::TextEdit
    } else {
        App::Documents
    }
}

/// Does Writer, PDF or the Text Editor open this file?
pub fn opens_any(name: &str) -> bool {
    has_ext(name, WRITER) || has_ext(name, PDF) || has_ext(name, TEXT)
}

/// A title from a file name, until the book's own is read: "the-wind-in-the-willows.epub"
/// becomes "The Wind in the Willows" (small words stay small, except first).
pub fn title_from_name(name: &str) -> String {
    let stem = name.strip_suffix(".epub").or_else(|| name.strip_suffix(".EPUB")).unwrap_or(name).replace(['-', '_'], " ");
    // Already capitalised by someone: leave it.
    if stem.chars().any(|c| c.is_uppercase()) {
        return stem;
    }
    const SMALL: [&str; 12] = ["a", "an", "and", "at", "by", "for", "in", "of", "on", "or", "the", "to"];
    stem.split_whitespace()
        .enumerate()
        .map(|(i, w)| {
            if i > 0 && SMALL.contains(&w) {
                String::from(w)
            } else {
                let mut c = w.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
            }
        })
        .collect::<Vec<String>>()
        .join(" ")
}
