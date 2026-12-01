//! Scanning with "driverless" scanners: eSCL (Apple's AirScan, also called Mopria Scan), which
//! nearly every printer-scanner made since about 2017 speaks (HP, Canon, Epson, Brother and
//! others). Over USB it's plain HTTP on the same IPP-over-USB connection Solon already prints
//! through (`usbprint.rs`): ask what the scanner can do (`/eSCL/ScannerCapabilities`), start
//! a scan (`POST /eSCL/ScanJobs`), watch its progress (`/eSCL/ScannerStatus`) and fetch each
//! page (`NextDocument`), a JPEG (or a PDF from scanners that only make those).
//!
//! What can be chosen (`Settings`): the glass or the document feeder (one side or both), colour
//! or black and white, the resolution, and how much to scan (the whole glass, a Letter or A4
//! page, a 4 x 6 inch photo). The scan runs a step at a time from the desktop's loop, so the
//! screen and mouse keep going while the scanner works; a feeder's pages come one by one. The
//! boot option "testscanner" adds a pretend scanner that answers like a real one.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// One HTTP exchange's answer.
pub struct Response {
    pub status: u32,
    /// The Location header (where a new scan job lives).
    pub location: Option<String>,
    pub body: Vec<u8>,
}

/// Something that carries HTTP requests to a scanner.
pub trait Http {
    fn request(&mut self, method: &str, path: &str, content_type: Option<&str>, body: &[u8]) -> Result<Response, &'static str>;
}

/// What one way of feeding the scanner (the glass, or the document feeder) can do.
#[derive(Clone, Debug, Default)]
pub struct SourceCaps {
    pub resolutions: Vec<u32>,
    pub color: bool,
    pub gray: bool,
    /// The largest page, in 300ths of an inch.
    pub max_w: u32,
    pub max_h: u32,
}

/// What a scanner can do.
#[derive(Clone, Debug, Default)]
pub struct Caps {
    pub model: String,
    /// The glass's resolutions (or every resolution listed, for scanners without a glass).
    pub resolutions: Vec<u32>,
    pub color: bool,
    pub jpeg: bool,
    pub pdf: bool,
    /// The glass's size, in 300ths of an inch.
    pub max_w: u32,
    pub max_h: u32,
    /// A document feeder as well as the glass.
    pub feeder: bool,
    pub platen: Option<SourceCaps>,
    pub adf: Option<SourceCaps>,
    /// The feeder scans both sides of each sheet.
    pub duplex: bool,
}

/// Where the paper is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Glass,
    Feeder,
    /// The feeder, both sides of each sheet.
    BothSides,
}

/// How much of the glass (or what size of page in the feeder).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Area {
    Whole,
    Letter,
    A4,
    /// A 4 x 6 inch photo in the corner of the glass.
    Photo,
}

impl Area {
    pub fn label(self) -> &'static str {
        match self {
            Area::Whole => "Whole glass",
            Area::Letter => "Letter",
            Area::A4 => "A4",
            Area::Photo => "4 x 6 photo",
        }
    }
    /// Width and height in 300ths of an inch (None: as big as the scanner goes).
    fn size(self) -> Option<(u32, u32)> {
        match self {
            Area::Whole => None,
            Area::Letter => Some((2550, 3300)),
            Area::A4 => Some((2480, 3508)),
            Area::Photo => Some((1200, 1800)),
        }
    }
}

/// One scan's choices.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings {
    pub source: Source,
    pub color: bool,
    pub dpi: u32,
    pub area: Area,
    /// Ask for a PDF instead of JPEG pictures (scanners that only make PDFs).
    pub pdf: bool,
}

impl Caps {
    /// What the given source can do (the glass's, the feeder's; one or the other if the
    /// scanner only told one).
    pub fn source(&self, s: Source) -> SourceCaps {
        let glass = || SourceCaps { resolutions: self.resolutions.clone(), color: self.color, gray: true, max_w: self.max_w, max_h: self.max_h };
        match s {
            Source::Glass => self.platen.clone().unwrap_or_else(glass),
            Source::Feeder | Source::BothSides => self.adf.clone().or_else(|| self.platen.clone()).unwrap_or_else(glass),
        }
    }

    /// The ways the paper can go in.
    pub fn sources(&self) -> Vec<Source> {
        let mut v = Vec::new();
        if self.platen.is_some() || !self.feeder {
            v.push(Source::Glass);
        }
        if self.feeder {
            v.push(Source::Feeder);
            if self.duplex {
                v.push(Source::BothSides);
            }
        }
        v
    }

    /// The sizes to offer for a source: the feeder takes pages, the glass anything.
    pub fn areas(&self, s: Source) -> Vec<Area> {
        let c = self.source(s);
        let fits = |a: Area| a.size().map_or(true, |(w, h)| w <= c.max_w + 30 && h <= c.max_h + 30);
        let all: &[Area] = if s == Source::Glass { &[Area::Whole, Area::Letter, Area::A4, Area::Photo] } else { &[Area::Letter, Area::A4] };
        let v: Vec<Area> = all.iter().copied().filter(|&a| fits(a)).collect();
        if v.is_empty() { Vec::from([if s == Source::Glass { Area::Whole } else { Area::Letter }]) } else { v }
    }

    /// For Printers: "Colour, up to 1200 dpi, glass and document feeder".
    pub fn describe(&self) -> String {
        let mut s = String::from(if self.color { "Colour" } else { "Black and white" });
        if let Some(max) = self.resolutions.iter().max() {
            s.push_str(&format!(", up to {} dpi", max));
        }
        s.push_str(match (self.platen.is_some() || !self.feeder, self.feeder, self.duplex) {
            (true, true, true) => ", glass and two-sided document feeder",
            (true, true, false) => ", glass and document feeder",
            (false, true, true) => ", two-sided document feeder",
            (false, true, false) => ", document feeder",
            _ => ", glass",
        });
        s
    }
}

/// The resolution in `list` nearest to `want`.
fn nearest(list: &[u32], want: u32) -> Option<u32> {
    list.iter().copied().min_by_key(|&r| (r as i32 - want as i32).unsigned_abs())
}

/// The quality choices for a list of resolutions: Quick (about 150 dpi), Good (300) and Best
/// (600), each the nearest the scanner has, without repeats.
pub fn qualities(resolutions: &[u32]) -> Vec<(&'static str, u32)> {
    let mut v: Vec<(&'static str, u32)> = Vec::new();
    for (name, want) in [("Quick", 150), ("Good", 300), ("Best", 600)] {
        if let Some(r) = nearest(resolutions, want) {
            if !v.iter().any(|&(_, d)| d == r) {
                v.push((name, r));
            }
        }
    }
    if v.is_empty() {
        v.push(("Good", 300));
    }
    v
}

/// The text of every element called `name` (any namespace prefix), in order.
fn tags<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else { break };
        let tag = &rest[..gt];
        if tag.starts_with('/') || tag.ends_with('/') {
            continue;
        }
        let tag_name = tag.split_whitespace().next().unwrap_or("");
        let local = tag_name.rsplit(':').next().unwrap_or("");
        if local == name {
            let body = &rest[gt + 1..];
            if let Some(end) = body.find("</") {
                out.push(body[..end].trim());
            }
        }
        rest = &rest[gt + 1..];
    }
    out
}

/// Everything inside the first element called `name` (any namespace prefix), elements and all.
fn section<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let mut at = 0;
    while let Some(lt) = xml[at..].find('<') {
        let start = at + lt + 1;
        let gt = start + xml[start..].find('>')?;
        let tag = &xml[start..gt];
        at = gt + 1;
        if tag.starts_with('/') || tag.ends_with('/') {
            continue;
        }
        let tag_name = tag.split_whitespace().next().unwrap_or("");
        if tag_name.rsplit(':').next() == Some(name) {
            let close = format!("</{}>", tag_name);
            let end = xml[at..].find(&close)?;
            return Some(&xml[at..at + end]);
        }
    }
    None
}

fn source_caps(xml: &str) -> SourceCaps {
    let num = |s: &str| s.parse::<u32>().ok();
    let mut resolutions: Vec<u32> = tags(xml, "XResolution").into_iter().filter_map(num).collect();
    resolutions.sort_unstable();
    resolutions.dedup();
    let modes = tags(xml, "ColorMode");
    SourceCaps {
        color: modes.contains(&"RGB24"),
        gray: modes.contains(&"Grayscale8") || modes.is_empty(),
        max_w: tags(xml, "MaxWidth").first().and_then(|s| num(s)).unwrap_or(2550),
        max_h: tags(xml, "MaxHeight").first().and_then(|s| num(s)).unwrap_or(3508),
        resolutions,
    }
}

/// Read ScannerCapabilities.
pub fn parse_caps(xml: &str) -> Option<Caps> {
    if !xml.contains("ScannerCapabilities") {
        return None;
    }
    let all = source_caps(xml);
    let platen = section(xml, "Platen").map(source_caps);
    let adf_xml = section(xml, "Adf");
    let adf = adf_xml.map(|a| source_caps(section(a, "AdfSimplexInputCaps").unwrap_or(a)));
    let duplex = adf_xml.is_some_and(|a| section(a, "AdfDuplexInputCaps").is_some() || tags(a, "AdfOption").contains(&"Duplex"));
    let formats: Vec<&str> = tags(xml, "DocumentFormat").into_iter().chain(tags(xml, "DocumentFormatExt")).collect();
    let main = platen.clone().unwrap_or_else(|| all.clone());
    Some(Caps {
        model: tags(xml, "MakeAndModel").first().map(|s| String::from(*s)).unwrap_or_default(),
        color: all.color,
        jpeg: formats.is_empty() || formats.contains(&"image/jpeg"),
        pdf: formats.contains(&"application/pdf"),
        max_w: main.max_w,
        max_h: main.max_h,
        resolutions: if main.resolutions.is_empty() { all.resolutions } else { main.resolutions },
        feeder: adf.is_some(),
        platen,
        adf,
        duplex,
    })
}

/// Ask a device whether it scans.
pub fn capabilities(h: &mut dyn Http) -> Option<Caps> {
    let r = h.request("GET", "/eSCL/ScannerCapabilities", None, &[]).ok()?;
    if r.status != 200 {
        return None;
    }
    parse_caps(core::str::from_utf8(&r.body).ok()?)
}

/// The area scanned, in 300ths of an inch.
pub fn region(caps: &Caps, s: &Settings) -> (u32, u32) {
    let c = caps.source(s.source);
    s.area.size().map_or((c.max_w, c.max_h), |(w, h)| (w.min(c.max_w), h.min(c.max_h)))
}

/// The request that starts a scan.
pub fn settings_xml(caps: &Caps, s: &Settings) -> String {
    let (w, h) = region(caps, s);
    let format = if s.pdf { "application/pdf" } else { "image/jpeg" };
    let (input, duplex) = match s.source {
        Source::Glass => ("Platen", ""),
        Source::Feeder => ("Feeder", "<scan:Duplex>false</scan:Duplex>\n"),
        Source::BothSides => ("Feeder", "<scan:Duplex>true</scan:Duplex>\n"),
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <scan:ScanSettings xmlns:scan=\"http://schemas.hp.com/imaging/escl/2011/05/03\" xmlns:pwg=\"http://www.pwg.org/schemas/2010/12/sm\">\n\
         <pwg:Version>2.0</pwg:Version>\n\
         <pwg:ScanRegions><pwg:ScanRegion>\
         <pwg:ContentRegionUnits>escl:ThreeHundredthsOfInches</pwg:ContentRegionUnits>\
         <pwg:Height>{}</pwg:Height><pwg:Width>{}</pwg:Width><pwg:XOffset>0</pwg:XOffset><pwg:YOffset>0</pwg:YOffset>\
         </pwg:ScanRegion></pwg:ScanRegions>\n\
         <pwg:InputSource>{}</pwg:InputSource>\n{}\
         <scan:ColorMode>{}</scan:ColorMode>\n\
         <scan:XResolution>{}</scan:XResolution><scan:YResolution>{}</scan:YResolution>\n\
         <pwg:DocumentFormat>{}</pwg:DocumentFormat><scan:DocumentFormatExt>{}</scan:DocumentFormatExt>\n\
         </scan:ScanSettings>\n",
        h,
        w,
        input,
        duplex,
        if s.color && caps.source(s.source).color { "RGB24" } else { "Grayscale8" },
        s.dpi,
        s.dpi,
        format,
        format
    )
}

/// Where a scan is.
pub enum Step {
    /// Still going.
    Working,
    /// A page (JPEG, or PDF if asked for); more may follow from the feeder.
    Page(Vec<u8>),
    /// No more pages.
    Done,
    Failed(&'static str),
}

/// One scan, moved along by `step`.
pub struct Job {
    path: String,
    source: Source,
    started_ms: u64,
    /// When the last page came (or the scan started): the scanner gets 3 minutes a page.
    progress_ms: u64,
    last_poll_ms: u64,
    /// The scanner says how far it is (it lists our job in its status).
    tracks: bool,
    pages: u32,
    finished: bool,
}

/// What the scanner's status says about its document feeder (None: nothing wrong, or it
/// didn't say).
fn feeder_problem(status_xml: &str) -> Option<&'static str> {
    match tags(status_xml, "AdfState").first().copied() {
        Some("ScannerAdfEmpty") => Some("Put the pages in the document feeder first."),
        Some("ScannerAdfJam") => Some("Paper is stuck in the document feeder."),
        Some("ScannerAdfDoorOpen") | Some("ScannerAdfHatchOpen") => Some("The document feeder's cover is open."),
        _ => None,
    }
}

impl Job {
    /// Start a scan.
    pub fn start(h: &mut dyn Http, caps: &Caps, s: &Settings, now_ms: u64) -> Result<Job, &'static str> {
        if !s.pdf && !caps.jpeg {
            return Err("This scanner only makes PDFs: choose \"Documents (PDF)\".");
        }
        if s.pdf && !caps.pdf {
            return Err("This scanner sends its scans in a kind of file Solon can't keep.");
        }
        if s.source != Source::Glass {
            if let Ok(r) = h.request("GET", "/eSCL/ScannerStatus", None, &[]) {
                if let Some(problem) = feeder_problem(core::str::from_utf8(&r.body).unwrap_or("")) {
                    return Err(problem);
                }
            }
        }
        let xml = settings_xml(caps, s);
        let r = h.request("POST", "/eSCL/ScanJobs", Some("text/xml"), xml.as_bytes())?;
        match r.status {
            201 => {}
            409 | 503 if s.source != Source::Glass => return Err("The scanner is busy, or there are no pages in the feeder."),
            409 | 503 => return Err("The scanner is busy. Try again in a moment."),
            _ => return Err("The scanner didn't start the scan."),
        }
        let loc = r.location.ok_or("The scanner didn't say where the scan is.")?;
        // "http://localhost:60000/eSCL/ScanJobs/abc" -> "/eSCL/ScanJobs/abc"
        let path = match loc.find("://") {
            Some(k) => loc[k + 3..].find('/').map(|s| String::from(&loc[k + 3 + s..])).unwrap_or(loc.clone()),
            None => loc.clone(),
        };
        Ok(Job { path: String::from(path.trim_end_matches('/')), source: s.source, started_ms: now_ms, progress_ms: now_ms, last_poll_ms: now_ms, tracks: false, pages: 0, finished: false })
    }

    /// Pages so far.
    pub fn pages(&self) -> u32 {
        self.pages
    }

    /// Stop the scan at the scanner.
    pub fn cancel(&self, h: &mut dyn Http) {
        let _ = h.request("DELETE", &self.path, None, &[]);
    }

    /// Call every frame or so. Asks the scanner about once a second; fetches each page once
    /// it's ready.
    pub fn step(&mut self, h: &mut dyn Http, now_ms: u64) -> Step {
        if self.finished {
            return Step::Done;
        }
        if now_ms.saturating_sub(self.progress_ms) > 180_000 {
            return Step::Failed("The scanner took too long.");
        }
        let pace = if self.pages > 0 { 500 } else { 1000 };
        if now_ms.saturating_sub(self.last_poll_ms) < pace {
            return Step::Working;
        }
        self.last_poll_ms = now_ms;
        // Before the first page, wait until the scanner says it has one; after that (the
        // feeder's next pages) just ask for the next.
        if self.pages == 0 {
            let ready = match h.request("GET", "/eSCL/ScannerStatus", None, &[]) {
                Ok(r) if r.status == 200 => {
                    let xml = core::str::from_utf8(&r.body).unwrap_or("");
                    match job_state(xml, &self.path) {
                        Some((state, images)) => {
                            self.tracks = true;
                            if matches!(state, "Aborted" | "Canceled") {
                                return Step::Failed(if self.source != Source::Glass { feeder_problem(xml).unwrap_or("The scan was stopped at the scanner.") } else { "The scan was stopped at the scanner." });
                            }
                            images > 0 || state == "Completed"
                        }
                        // Not listed: some scanners don't; just ask for the page after a moment.
                        None => !self.tracks && now_ms - self.started_ms > 3000,
                    }
                }
                _ => now_ms - self.started_ms > 3000,
            };
            if !ready {
                return Step::Working;
            }
        }
        let doc = format!("{}/NextDocument", self.path);
        match h.request("GET", &doc, None, &[]) {
            Ok(r) if r.status == 200 && !r.body.is_empty() => {
                self.pages += 1;
                self.progress_ms = now_ms;
                if self.source == Source::Glass {
                    self.finished = true;
                }
                Step::Page(r.body)
            }
            Ok(r) if r.status == 503 => Step::Working,
            // No more pages: the end of the feeder's stack.
            Ok(r) if (r.status == 404 || r.status == 410) && self.pages > 0 => {
                self.finished = true;
                Step::Done
            }
            Ok(_) if self.source != Source::Glass => Step::Failed("The scanner sent no pages. Are they in the feeder?"),
            Ok(_) => Step::Failed("The scanner sent no picture."),
            Err(e) => Step::Failed(e),
        }
    }
}

/// Our job's state and how many pictures wait, from ScannerStatus.
fn job_state<'a>(xml: &'a str, path: &str) -> Option<(&'a str, u32)> {
    let mut rest = xml;
    while let Some(k) = rest.find("JobInfo>") {
        let after = &rest[k + 8..];
        let end = after.find("JobInfo>").unwrap_or(after.len());
        let info = &after[..end];
        if tags(info, "JobUri").iter().any(|u| path.ends_with(*u) || u.ends_with(path)) {
            let state = tags(info, "JobState").first().copied().unwrap_or("");
            let images = tags(info, "ImagesToTransfer").first().and_then(|s| s.parse().ok()).unwrap_or(0);
            return Some((state, images));
        }
        rest = &after[end.min(after.len())..];
        if end >= after.len() {
            break;
        }
    }
    None
}

/// What the pretend scanner was asked for, so it can make a fitting picture.
pub struct TestRequest {
    /// Which page of the scan (1, 2, ...).
    pub page: u32,
    pub feeder: bool,
    pub color: bool,
    /// The region, in 300ths of an inch, and the resolution.
    pub w: u32,
    pub h: u32,
    pub dpi: u32,
}

/// A pretend scanner (boot option "testscanner"): a glass and a two-sided document feeder
/// holding two sheets; it answers as a real one does, takes a couple of status requests to
/// "scan", and sends made-up pictures.
pub struct TestScanner {
    polls: u32,
    /// Pages left to send in this job (0: none, the job is over).
    left: u32,
    sent: u32,
    req: Option<TestRequest>,
    picture: fn(&TestRequest) -> Vec<u8>,
}

impl TestScanner {
    pub fn new(picture: fn(&TestRequest) -> Vec<u8>) -> TestScanner {
        TestScanner { polls: 0, left: 0, sent: 0, req: None, picture }
    }
}

pub const TEST_CAPS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<scan:ScannerCapabilities xmlns:scan=\"http://schemas.hp.com/imaging/escl/2011/05/03\" xmlns:pwg=\"http://www.pwg.org/schemas/2010/12/sm\">\
<pwg:Version>2.63</pwg:Version><pwg:MakeAndModel>Test scanner</pwg:MakeAndModel>\
<scan:Platen><scan:PlatenInputCaps><scan:MinWidth>8</scan:MinWidth><scan:MaxWidth>2550</scan:MaxWidth>\
<scan:MinHeight>8</scan:MinHeight><scan:MaxHeight>3508</scan:MaxHeight><scan:SettingProfiles><scan:SettingProfile>\
<scan:ColorModes><scan:ColorMode>Grayscale8</scan:ColorMode><scan:ColorMode>RGB24</scan:ColorMode></scan:ColorModes>\
<scan:DocumentFormats><pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat><pwg:DocumentFormat>application/pdf</pwg:DocumentFormat></scan:DocumentFormats>\
<scan:SupportedResolutions><scan:DiscreteResolutions>\
<scan:DiscreteResolution><scan:XResolution>75</scan:XResolution><scan:YResolution>75</scan:YResolution></scan:DiscreteResolution>\
<scan:DiscreteResolution><scan:XResolution>150</scan:XResolution><scan:YResolution>150</scan:YResolution></scan:DiscreteResolution>\
<scan:DiscreteResolution><scan:XResolution>300</scan:XResolution><scan:YResolution>300</scan:YResolution></scan:DiscreteResolution>\
<scan:DiscreteResolution><scan:XResolution>600</scan:XResolution><scan:YResolution>600</scan:YResolution></scan:DiscreteResolution>\
<scan:DiscreteResolution><scan:XResolution>1200</scan:XResolution><scan:YResolution>1200</scan:YResolution></scan:DiscreteResolution>\
</scan:DiscreteResolutions></scan:SupportedResolutions></scan:SettingProfile></scan:SettingProfiles></scan:PlatenInputCaps></scan:Platen>\
<scan:Adf><scan:AdfSimplexInputCaps><scan:MinWidth>8</scan:MinWidth><scan:MaxWidth>2550</scan:MaxWidth>\
<scan:MinHeight>8</scan:MinHeight><scan:MaxHeight>4200</scan:MaxHeight><scan:SettingProfiles><scan:SettingProfile>\
<scan:ColorModes><scan:ColorMode>Grayscale8</scan:ColorMode><scan:ColorMode>RGB24</scan:ColorMode></scan:ColorModes>\
<scan:SupportedResolutions><scan:DiscreteResolutions>\
<scan:DiscreteResolution><scan:XResolution>150</scan:XResolution><scan:YResolution>150</scan:YResolution></scan:DiscreteResolution>\
<scan:DiscreteResolution><scan:XResolution>300</scan:XResolution><scan:YResolution>300</scan:YResolution></scan:DiscreteResolution>\
</scan:DiscreteResolutions></scan:SupportedResolutions></scan:SettingProfile></scan:SettingProfiles></scan:AdfSimplexInputCaps>\
<scan:AdfDuplexInputCaps><scan:MaxWidth>2550</scan:MaxWidth><scan:MaxHeight>4200</scan:MaxHeight></scan:AdfDuplexInputCaps>\
<scan:AdfOptions><scan:AdfOption>Duplex</scan:AdfOption></scan:AdfOptions></scan:Adf>\
</scan:ScannerCapabilities>";

impl Http for TestScanner {
    fn request(&mut self, method: &str, path: &str, _ct: Option<&str>, body: &[u8]) -> Result<Response, &'static str> {
        let ok = |body: Vec<u8>| Ok(Response { status: 200, location: None, body });
        let none = |status: u32| Ok(Response { status, location: None, body: Vec::new() });
        match (method, path) {
            ("GET", "/eSCL/ScannerCapabilities") => ok(Vec::from(TEST_CAPS.as_bytes())),
            ("POST", "/eSCL/ScanJobs") => {
                let xml = core::str::from_utf8(body).unwrap_or("");
                if !xml.contains("ScanSettings") || !xml.contains("XResolution") {
                    return none(400);
                }
                let get = |name: &str| tags(xml, name).first().map(|s| String::from(*s)).unwrap_or_default();
                let num = |name: &str| get(name).parse::<u32>().unwrap_or(0);
                let feeder = get("InputSource") == "Feeder";
                let duplex = get("Duplex") == "true";
                let mode = get("ColorMode");
                crate::serial::_print(format_args!(
                    "testscanner: scan from {} {}, {}, {} dpi, {}x{}, {}\n",
                    get("InputSource"),
                    if duplex { "(both sides)" } else { "(one side)" },
                    mode,
                    num("XResolution"),
                    num("Width"),
                    num("Height"),
                    get("DocumentFormat")
                ));
                self.polls = 0;
                self.sent = 0;
                // The feeder holds two sheets: two pages, or four sides.
                self.left = if !feeder { 1 } else if duplex { 4 } else { 2 };
                self.req = Some(TestRequest { page: 0, feeder, color: mode == "RGB24", w: num("Width"), h: num("Height"), dpi: num("XResolution") });
                Ok(Response { status: 201, location: Some(String::from("http://localhost:60000/eSCL/ScanJobs/test-1")), body: Vec::new() })
            }
            ("DELETE", "/eSCL/ScanJobs/test-1") => {
                crate::serial::_print(format_args!("testscanner: scan cancelled\n"));
                self.left = 0;
                none(200)
            }
            ("GET", "/eSCL/ScannerStatus") => {
                self.polls += 1;
                let (state, images) = if self.left == 0 { ("Completed", 0) } else if self.polls < 3 { ("Processing", 0) } else { ("Processing", 1) };
                let xml = format!(
                    "<scan:ScannerStatus xmlns:scan=\"x\" xmlns:pwg=\"y\"><pwg:State>Processing</pwg:State>\
                     <scan:AdfState>ScannerAdfLoaded</scan:AdfState><scan:Jobs><scan:JobInfo>\
                     <pwg:JobUri>/eSCL/ScanJobs/test-1</pwg:JobUri><pwg:JobState>{}</pwg:JobState>\
                     <scan:ImagesToTransfer>{}</scan:ImagesToTransfer></scan:JobInfo></scan:Jobs></scan:ScannerStatus>",
                    state, images
                );
                ok(xml.into_bytes())
            }
            ("GET", "/eSCL/ScanJobs/test-1/NextDocument") => {
                if self.left == 0 {
                    return none(404);
                }
                if self.polls < 3 {
                    return none(503);
                }
                self.left -= 1;
                self.sent += 1;
                let Some(r) = self.req.as_mut() else { return none(404) };
                r.page = self.sent;
                ok((self.picture)(r))
            }
            _ => none(404),
        }
    }
}
