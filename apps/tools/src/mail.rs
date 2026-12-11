//! Reading email, the offline way. Theos has no internet by design, so "email" here is the
//! mailbox files that Gmail, Outlook, Apple Mail and Thunderbird can save and that someone
//! brings on a USB stick: a single message (`.eml`) or a whole mailbox of them (`.mbox`).
//!
//! This turns one message's bytes into a `Message`: the headers people care about (From, To,
//! Subject, Date — decoded from whatever language and encoding they were written in), the
//! text to read, and the attachments to save. A message is laid out as headers, a blank line,
//! then a body; the body may be one piece of text, or many "MIME" parts (some text, some
//! files) nested inside each other. `messages` splits an mbox into its messages first.
//!
//! Nothing is ever sent — Theos only reads these files. The Mail app can save a message you
//! write as a `.eml` file, to send from a computer that is online.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// One email message.
#[derive(Clone, Default)]
pub struct Message {
    pub from: String,
    pub to: String,
    pub cc: String,
    pub subject: String,
    /// The Date header as written (empty if none).
    pub date: String,
    /// Seconds since 1970 from the Date header (0 if it couldn't be read): for sorting.
    pub epoch: i64,
    pub message_id: String,
    /// The message to read, as plain text (HTML stripped to text when that's all there was).
    pub text: String,
    /// The raw HTML body, when the message had one (for the reader to show richly).
    pub html: Option<String>,
    pub attachments: Vec<Attachment>,
}

/// A file attached to a message.
#[derive(Clone)]
pub struct Attachment {
    pub name: String,
    pub mime: String,
    pub data: Vec<u8>,
}

impl Message {
    /// A one-line "who it's from" with no address angle-brackets, for a list.
    pub fn who(&self) -> String {
        display_name(&self.from)
    }
}

/// Every message in a file: an mbox split into its messages, or a single `.eml` as one.
pub fn messages(raw: &[u8]) -> Vec<Message> {
    let starts = mbox_starts(raw);
    if starts.is_empty() {
        return if raw.iter().any(|&b| b != b'\r' && b != b'\n' && b != b' ') { vec![parse(raw)] } else { Vec::new() };
    }
    let mut out = Vec::new();
    for w in 0..starts.len() {
        let from_line_end = raw[starts[w]..].iter().position(|&b| b == b'\n').map_or(raw.len(), |p| starts[w] + p + 1);
        let end = starts.get(w + 1).copied().unwrap_or(raw.len());
        if from_line_end < end {
            out.push(parse(&unescape_mbox(&raw[from_line_end..end])));
        }
        if out.len() >= 50_000 {
            break;
        }
    }
    out
}

/// Where each message starts in an mbox (a line beginning "From "), or empty if it isn't one.
fn mbox_starts(raw: &[u8]) -> Vec<usize> {
    // An mbox begins with "From " at the very start; messages after it begin with "From "
    // right after a blank line.
    if !raw.starts_with(b"From ") {
        return Vec::new();
    }
    let mut out = vec![0usize];
    let mut i = 0;
    while i + 1 < raw.len() {
        if raw[i] == b'\n' {
            // A blank line, then "From " at the next line.
            let mut j = i + 1;
            if raw.get(j) == Some(&b'\r') {
                j += 1;
            }
            if raw.get(j) == Some(&b'\n') {
                let k = j + 1;
                if raw[k..].starts_with(b"From ") {
                    out.push(k);
                }
            }
        }
        i += 1;
    }
    out
}

/// Undo an mbox's escaping of body lines that began with "From " (stored as ">From ").
fn unescape_mbox(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len());
    let mut at_line_start = true;
    let mut i = 0;
    while i < body.len() {
        if at_line_start && body[i] == b'>' {
            // ">...>From " at a line start had a '>' added; drop one before "From".
            let mut j = i;
            while body.get(j) == Some(&b'>') {
                j += 1;
            }
            if body[j..].starts_with(b"From ") {
                out.extend_from_slice(&body[i + 1..j]);
                out.extend_from_slice(b"From ");
                i = j + 5;
                at_line_start = false;
                continue;
            }
        }
        out.push(body[i]);
        at_line_start = body[i] == b'\n';
        i += 1;
    }
    out
}

/// Parse one message (headers, then a body of one or more MIME parts).
pub fn parse(raw: &[u8]) -> Message {
    let mut msg = Message::default();
    let (headers, body) = split(raw);
    let hs = parse_headers(headers);
    msg.from = decode_words(&header(&hs, "from"));
    msg.to = decode_words(&header(&hs, "to"));
    msg.cc = decode_words(&header(&hs, "cc"));
    msg.subject = decode_words(&header(&hs, "subject"));
    msg.message_id = header(&hs, "message-id");
    msg.date = header(&hs, "date");
    msg.epoch = parse_date(&msg.date);
    parse_part(&hs, body, &mut msg, 0);
    if msg.text.is_empty() {
        if let Some(h) = &msg.html {
            msg.text = strip_html(h);
        }
    }
    msg
}

/// Split bytes into the header block and the body (at the first blank line).
fn split(raw: &[u8]) -> (&[u8], &[u8]) {
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'\n' {
            let mut j = i + 1;
            if raw.get(j) == Some(&b'\r') {
                j += 1;
            }
            if raw.get(j) == Some(&b'\n') {
                return (&raw[..i + 1], &raw[j + 1..]);
            }
        }
        i += 1;
    }
    (raw, &[])
}

/// Headers as (lower-case name, value), with folded lines joined.
fn parse_headers(block: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(block);
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        if line.starts_with([' ', '\t']) {
            // A continuation of the header before.
            if let Some(last) = out.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim_start());
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            out.push((name.trim().to_ascii_lowercase(), value.trim().into()));
        }
    }
    out
}

fn header(hs: &[(String, String)], name: &str) -> String {
    hs.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).unwrap_or_default()
}

/// Parse a part: multipart (split and recurse), text (into the body), or an attachment.
fn parse_part(hs: &[(String, String)], body: &[u8], msg: &mut Message, depth: u32) {
    if depth > 24 {
        return;
    }
    let ct = header(hs, "content-type");
    let (mime, params) = content_type(&ct);
    let enc = header(hs, "content-transfer-encoding").to_ascii_lowercase();
    let disp = header(hs, "content-disposition").to_ascii_lowercase();
    let filename = param(&params, "name").or_else(|| disp_filename(&header(hs, "content-disposition")));

    if mime.starts_with("multipart/") {
        let Some(boundary) = param(&params, "boundary") else { return };
        for part in split_multipart(body, boundary.as_bytes()) {
            let (ph, pb) = split(part);
            let phs = parse_headers(ph);
            parse_part(&phs, pb, msg, depth + 1);
        }
        return;
    }
    if mime == "message/rfc822" {
        // An attached message: show it as an attachment to save, named sensibly.
        let data = decode_body(body, &enc);
        add_attachment(msg, filename.unwrap_or_else(|| String::from("message.eml")), "message/rfc822", data);
        return;
    }

    let is_attachment = disp.starts_with("attachment") || (filename.is_some() && !mime.starts_with("text/"));
    let data = decode_body(body, &enc);
    if !is_attachment && mime == "text/plain" {
        let text = decode_charset(&data, &param(&params, "charset").unwrap_or_default());
        if !msg.text.is_empty() {
            msg.text.push_str("\n\n");
        }
        msg.text.push_str(text.trim_end_matches(['\r', '\n']));
    } else if !is_attachment && mime == "text/html" {
        let html = decode_charset(&data, &param(&params, "charset").unwrap_or_default());
        if msg.html.is_none() {
            msg.html = Some(html);
        }
    } else if !data.is_empty() {
        let name = filename.unwrap_or_else(|| default_name(&mime, msg.attachments.len()));
        add_attachment(msg, name, &mime, data);
    }
}

fn add_attachment(msg: &mut Message, name: String, mime: &str, data: Vec<u8>) {
    if data.len() > 256 << 20 || msg.attachments.len() >= 200 {
        return;
    }
    msg.attachments.push(Attachment { name: safe_name(&name), mime: String::from(mime), data });
}

/// Split a multipart body on its boundary into the parts between `--boundary` lines.
fn split_multipart<'a>(body: &'a [u8], boundary: &[u8]) -> Vec<&'a [u8]> {
    let mut sep = Vec::with_capacity(boundary.len() + 2);
    sep.extend_from_slice(b"--");
    sep.extend_from_slice(boundary);
    let mut parts = Vec::new();
    let mut search = 0;
    let mut start: Option<usize> = None;
    while let Some(rel) = find(&body[search..], &sep) {
        let at = search + rel;
        // The separator must be at the start of a line.
        let line_start = at == 0 || body[at - 1] == b'\n';
        if line_start {
            if let Some(s) = start.take() {
                // The part ends just before the CRLF that precedes this boundary.
                let mut e = at;
                if e >= 1 && body[e - 1] == b'\n' {
                    e -= 1;
                }
                if e >= 1 && body[e - 1] == b'\r' {
                    e -= 1;
                }
                parts.push(&body[s..e.max(s)]);
            }
            let after = at + sep.len();
            if body.get(after..after + 2) == Some(b"--") {
                break; // the closing boundary
            }
            // Skip the rest of the boundary line to the body of the next part.
            let nl = body[after..].iter().position(|&b| b == b'\n').map_or(body.len(), |p| after + p + 1);
            start = Some(nl);
            search = nl;
        } else {
            search = at + sep.len();
        }
        if parts.len() >= 10_000 {
            break;
        }
    }
    parts
}

/// A content type split into the lower-case "type/subtype" and its parameters.
fn content_type(ct: &str) -> (String, Vec<(String, String)>) {
    let mut it = ct.split(';');
    let mime = it.next().unwrap_or("").trim().to_ascii_lowercase();
    let mime = if mime.is_empty() { String::from("text/plain") } else { mime };
    let params = it.filter_map(parse_param).collect();
    (mime, params)
}

fn parse_param(s: &str) -> Option<(String, String)> {
    let (k, v) = s.split_once('=')?;
    let v = v.trim();
    let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
    Some((k.trim().to_ascii_lowercase(), String::from(v)))
}

fn param(params: &[(String, String)], name: &str) -> Option<String> {
    // RFC 2231 may split or encode a value (name*, name*0, name*0*); take name or name*0,
    // and decode a leading "charset'lang'" if present.
    if let Some((_, v)) = params.iter().find(|(k, _)| k == name) {
        return Some(decode_words(v));
    }
    let star = format!("{name}*");
    if let Some((_, v)) = params.iter().find(|(k, _)| *k == star || k.starts_with(&format!("{name}*0"))) {
        let raw = v.splitn(3, '\'').last().unwrap_or(v);
        return Some(pct_decode(raw));
    }
    None
}

fn disp_filename(disp: &str) -> Option<String> {
    let (_, params) = content_type(disp);
    param(&params, "filename")
}

fn default_name(mime: &str, n: usize) -> String {
    let ext = match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "application/pdf" => "pdf",
        _ => "dat",
    };
    format!("attachment {}.{}", n + 1, ext)
}

/// Keep an attachment's name safe to save (no path parts, not empty).
fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    let cleaned: String = base.chars().filter(|&c| c != '\0' && c != ':').collect();
    if cleaned.is_empty() {
        String::from("attachment")
    } else {
        cleaned
    }
}

// ---- transfer encodings ------------------------------------------------------------------

fn decode_body(body: &[u8], enc: &str) -> Vec<u8> {
    match enc.trim() {
        "base64" => b64_decode(body),
        "quoted-printable" => qp_decode(body),
        _ => body.to_vec(),
    }
}

fn b64_decode(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for &c in src {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue, // whitespace, '=', newlines
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

fn qp_decode(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    let mut i = 0;
    while i < src.len() {
        let c = src[i];
        if c == b'=' {
            if src.get(i + 1) == Some(&b'\r') && src.get(i + 2) == Some(&b'\n') {
                i += 3; // a soft line break
                continue;
            }
            if src.get(i + 1) == Some(&b'\n') {
                i += 2;
                continue;
            }
            if let (Some(h), Some(l)) = (hex(src.get(i + 1).copied()), hex(src.get(i + 2).copied())) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn hex(c: Option<u8>) -> Option<u8> {
    match c? {
        b'0'..=b'9' => Some(c? - b'0'),
        b'A'..=b'F' => Some(c? - b'A' + 10),
        b'a'..=b'f' => Some(c? - b'a' + 10),
        _ => None,
    }
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if let (Some(h), Some(l)) = (hex(b.get(i + 1).copied()), hex(b.get(i + 2).copied())) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---- character sets ----------------------------------------------------------------------

/// Bytes in a named charset as a Rust String (UTF-8, Latin-1, Windows-1252, ASCII; else lossy
/// UTF-8).
fn decode_charset(data: &[u8], charset: &str) -> String {
    let cs = charset.trim().to_ascii_lowercase();
    if cs.is_empty() || cs.contains("utf-8") || cs.contains("utf8") || cs == "us-ascii" || cs == "ascii" {
        return String::from_utf8_lossy(data).into_owned();
    }
    if cs.contains("8859-1") || cs == "latin1" || cs.contains("8859_1") {
        return data.iter().map(|&b| b as char).collect();
    }
    if cs.contains("1252") {
        return data.iter().map(|&b| cp1252(b)).collect();
    }
    String::from_utf8_lossy(data).into_owned()
}

/// Windows-1252: Latin-1, but 0x80..0x9F are printable characters.
fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = ['€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ'];
    if (0x80..=0x9F).contains(&b) {
        HIGH[(b - 0x80) as usize]
    } else {
        b as char
    }
}

// ---- RFC 2047 encoded words (any language in a header) ------------------------------------

/// Decode a header value's "=?charset?B/Q?text?=" words into readable text. Plain stretches
/// (which may themselves be raw UTF-8) are kept as they are.
fn decode_words(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let mut plain_start = 0;
    let mut last_was_word = false;
    while i < b.len() {
        if b[i] == b'=' && b.get(i + 1) == Some(&b'?') {
            if let Some((text, span)) = decode_word(&b[i..]) {
                let plain = &s[plain_start..i];
                // Whitespace between two encoded words is dropped; other text is kept.
                if !(last_was_word && plain.trim().is_empty()) {
                    out.push_str(plain);
                }
                out.push_str(&text);
                i += span;
                plain_start = i;
                last_was_word = true;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&s[plain_start..]);
    out
}

/// One "=?charset?enc?text?=" word: the decoded text and how many bytes it spanned.
fn decode_word(b: &[u8]) -> Option<(String, usize)> {
    // =?charset?E?encoded?=
    let rest = &b[2..];
    let q1 = rest.iter().position(|&c| c == b'?')?;
    let charset = core::str::from_utf8(&rest[..q1]).ok()?;
    let enc = *rest.get(q1 + 1)?;
    if rest.get(q1 + 2) != Some(&b'?') {
        return None;
    }
    let after = &rest[q1 + 3..];
    let end = find(after, b"?=")?;
    let text = &after[..end];
    let bytes = match enc.to_ascii_uppercase() {
        b'B' => b64_decode(text),
        b'Q' => qp_word(text),
        _ => return None,
    };
    let span = 2 + q1 + 3 + end + 2;
    Some((decode_charset(&bytes, charset), span))
}

/// The "Q" encoding of an encoded word: like quoted-printable, but '_' is a space.
fn qp_word(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    let mut i = 0;
    while i < src.len() {
        match src[i] {
            b'_' => {
                out.push(b' ');
                i += 1;
            }
            b'=' if i + 2 < src.len() => {
                if let (Some(h), Some(l)) = (hex(Some(src[i + 1])), hex(Some(src[i + 2]))) {
                    out.push(h << 4 | l);
                    i += 3;
                } else {
                    out.push(b'=');
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

// ---- helpers -----------------------------------------------------------------------------

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
}

/// A From/To value's display part ("Ada Lovelace <ada@x>" -> "Ada Lovelace"; a bare address
/// as itself).
pub fn display_name(addr: &str) -> String {
    let a = addr.trim();
    if let Some(lt) = a.find('<') {
        let name = a[..lt].trim().trim_matches('"').trim();
        if !name.is_empty() {
            return String::from(name);
        }
        if let Some(gt) = a.find('>') {
            return a[lt + 1..gt].trim().into();
        }
    }
    String::from(a)
}

/// A rough HTML-to-text for the message list and for reading when there is no plain part.
/// (The Mail app lays out the real HTML itself for rich display.)
fn strip_html(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::new();
    let mut i = 0;
    let bytes = html.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let end = lower[i..].find('>').map(|p| i + p).unwrap_or(bytes.len());
            let raw = lower[i + 1..end].trim();
            let closing = raw.starts_with('/');
            let tag = raw.trim_start_matches('/').split([' ', '\t', '\r', '\n']).next().unwrap_or("");
            if matches!(tag, "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "table" | "blockquote") && !out.ends_with('\n') {
                out.push('\n');
            }
            // Drop the contents of these elements (only on the opening tag).
            if !closing && matches!(tag, "style" | "script" | "head" | "title") {
                let close = format!("</{tag}");
                i = lower[end..].find(&close).map(|p| end + p).unwrap_or(bytes.len());
                continue;
            }
            i = end + 1;
            continue;
        }
        // Copy a run of text up to the next tag (UTF-8 safe).
        let next = html[i..].find('<').map(|p| i + p).unwrap_or(bytes.len());
        out.push_str(&html[i..next]);
        i = next;
    }
    let decoded = crate::html::decode_entities(&out);
    let mut tidy = String::new();
    for line in decoded.lines() {
        let t = line.trim();
        if t.is_empty() {
            if !tidy.is_empty() && !tidy.ends_with("\n\n") {
                tidy.push('\n');
            }
        } else {
            tidy.push_str(t);
            tidy.push('\n');
        }
    }
    tidy.trim().into()
}

// ---- dates -------------------------------------------------------------------------------

/// Seconds since 1970 from an RFC 5322 Date header (0 if it can't be read), for sorting.
fn parse_date(s: &str) -> i64 {
    parse_date_opt(s).unwrap_or(0)
}

fn parse_date_opt(s: &str) -> Option<i64> {
    // [DOW,] DD Mon YYYY HH:MM[:SS] +ZZZZ
    let s = s.split(',').last().unwrap_or(s).trim();
    let mut it = s.split_whitespace();
    let day: i64 = it.next()?.parse().ok()?;
    let mon = month(it.next()?)?;
    let y: i64 = it.next()?.parse().ok()?;
    let year = if y < 70 {
        2000 + y
    } else if y < 100 {
        1900 + y
    } else {
        y
    };
    let time = it.next().unwrap_or("00:00:00");
    let mut tp = time.split(':');
    let h: i64 = tp.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mi: i64 = tp.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let sec: i64 = tp.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let zoff = zone_offset(it.next().unwrap_or("+0000"));
    let days = days_from_civil(year, mon, day);
    Some(days * 86400 + h * 3600 + mi * 60 + sec - zoff)
}

fn month(m: &str) -> Option<i64> {
    let m = m.get(..3)?.to_ascii_lowercase();
    ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|&x| x == m).map(|i| i as i64 + 1)
}

fn zone_offset(z: &str) -> i64 {
    let z = z.trim();
    if let Some(sign) = z.strip_prefix('+').map(|r| (1i64, r)).or_else(|| z.strip_prefix('-').map(|r| (-1i64, r))) {
        if sign.1.len() >= 4 {
            let h: i64 = sign.1[..2].parse().unwrap_or(0);
            let m: i64 = sign.1[2..4].parse().unwrap_or(0);
            return sign.0 * (h * 3600 + m * 60);
        }
    }
    match z {
        "UT" | "GMT" | "Z" | "UTC" => 0,
        "EST" => -5 * 3600,
        "EDT" => -4 * 3600,
        "CST" => -6 * 3600,
        "CDT" => -5 * 3600,
        "MST" => -7 * 3600,
        "MDT" => -6 * 3600,
        "PST" => -8 * 3600,
        "PDT" => -7 * 3600,
        _ => 0,
    }
}

/// Days from 1970-01-01 to this date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
