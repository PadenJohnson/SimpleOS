//! Scanning with "driverless" scanners: eSCL (Apple's AirScan, also called Mopria Scan), which
//! nearly every printer-scanner made since about 2017 speaks (HP, Canon, Epson, Brother and
//! others). Over USB it's plain HTTP on the same IPP-over-USB connection Solon already prints
//! through (`usbprint.rs`): ask what the scanner can do (`/eSCL/ScannerCapabilities`), start
//! a scan (`POST /eSCL/ScanJobs`), watch its progress (`/eSCL/ScannerStatus`) and fetch the
//! picture (`NextDocument`), a JPEG.
//!
//! The scan runs a step at a time from the desktop's loop, so the screen and mouse keep
//! going while the scanner works; only fetching the finished picture waits. The boot option
//! "testscanner" adds a pretend scanner that answers like a real one.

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

/// What a scanner can do.
#[derive(Clone, Debug, Default)]
pub struct Caps {
    pub model: String,
    pub resolutions: Vec<u32>,
    pub color: bool,
    pub jpeg: bool,
    /// The glass's size, in 300ths of an inch.
    pub max_w: u32,
    pub max_h: u32,
    /// A document feeder as well as the glass.
    pub feeder: bool,
}

impl Caps {
    /// The resolution for photos: 300 dpi, or the nearest the scanner has.
    pub fn photo_dpi(&self) -> u32 {
        self.resolutions.iter().copied().min_by_key(|&r| (r as i32 - 300).unsigned_abs()).unwrap_or(300)
    }

    /// For Printers: "Colour, up to 1200 dpi, glass and document feeder".
    pub fn describe(&self) -> String {
        let mut s = String::from(if self.color { "Colour" } else { "Black and white" });
        if let Some(max) = self.resolutions.iter().max() {
            s.push_str(&format!(", up to {} dpi", max));
        }
        s.push_str(if self.feeder { ", glass and document feeder" } else { ", glass" });
        s
    }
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

/// Read ScannerCapabilities.
pub fn parse_caps(xml: &str) -> Option<Caps> {
    if !xml.contains("ScannerCapabilities") {
        return None;
    }
    let num = |s: &str| s.parse::<u32>().ok();
    let mut resolutions: Vec<u32> = tags(xml, "XResolution").into_iter().filter_map(num).collect();
    resolutions.sort_unstable();
    resolutions.dedup();
    let formats: Vec<&str> = tags(xml, "DocumentFormat").into_iter().chain(tags(xml, "DocumentFormatExt")).collect();
    Some(Caps {
        model: tags(xml, "MakeAndModel").first().map(|s| String::from(*s)).unwrap_or_default(),
        color: tags(xml, "ColorMode").contains(&"RGB24"),
        jpeg: formats.is_empty() || formats.contains(&"image/jpeg"),
        max_w: tags(xml, "MaxWidth").first().and_then(|s| num(s)).unwrap_or(2550),
        max_h: tags(xml, "MaxHeight").first().and_then(|s| num(s)).unwrap_or(3508),
        feeder: xml.contains("Adf"),
        resolutions,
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

/// The request that starts a scan of the whole glass.
pub fn settings_xml(caps: &Caps, dpi: u32, color: bool) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <scan:ScanSettings xmlns:scan=\"http://schemas.hp.com/imaging/escl/2011/05/03\" xmlns:pwg=\"http://www.pwg.org/schemas/2010/12/sm\">\n\
         <pwg:Version>2.0</pwg:Version>\n\
         <pwg:ScanRegions><pwg:ScanRegion>\
         <pwg:ContentRegionUnits>escl:ThreeHundredthsOfInches</pwg:ContentRegionUnits>\
         <pwg:Height>{}</pwg:Height><pwg:Width>{}</pwg:Width><pwg:XOffset>0</pwg:XOffset><pwg:YOffset>0</pwg:YOffset>\
         </pwg:ScanRegion></pwg:ScanRegions>\n\
         <pwg:InputSource>Platen</pwg:InputSource>\n\
         <scan:ColorMode>{}</scan:ColorMode>\n\
         <scan:XResolution>{}</scan:XResolution><scan:YResolution>{}</scan:YResolution>\n\
         <pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat><scan:DocumentFormatExt>image/jpeg</scan:DocumentFormatExt>\n\
         </scan:ScanSettings>\n",
        caps.max_h,
        caps.max_w,
        if color && caps.color { "RGB24" } else { "Grayscale8" },
        dpi,
        dpi
    )
}

/// Where a scan is.
pub enum Step {
    /// Still going.
    Working,
    /// The picture (JPEG).
    Done(Vec<u8>),
    Failed(&'static str),
}

/// One scan, moved along by `step`.
pub struct Job {
    path: String,
    started_ms: u64,
    last_poll_ms: u64,
    /// The scanner says how far it is (it lists our job in its status).
    tracks: bool,
}

impl Job {
    /// Start scanning what's on the glass.
    pub fn start(h: &mut dyn Http, caps: &Caps, now_ms: u64) -> Result<Job, &'static str> {
        if !caps.jpeg {
            return Err("This scanner only sends PDFs, which Solon can't keep as photos.");
        }
        let xml = settings_xml(caps, caps.photo_dpi(), true);
        let r = h.request("POST", "/eSCL/ScanJobs", Some("text/xml"), xml.as_bytes())?;
        match r.status {
            201 => {}
            409 | 503 => return Err("The scanner is busy. Try again in a moment."),
            _ => return Err("The scanner didn't start the scan."),
        }
        let loc = r.location.ok_or("The scanner didn't say where the scan is.")?;
        // "http://localhost:60000/eSCL/ScanJobs/abc" -> "/eSCL/ScanJobs/abc"
        let path = match loc.find("://") {
            Some(k) => loc[k + 3..].find('/').map(|s| String::from(&loc[k + 3 + s..])).unwrap_or(loc.clone()),
            None => loc.clone(),
        };
        Ok(Job { path: String::from(path.trim_end_matches('/')), started_ms: now_ms, last_poll_ms: now_ms, tracks: false })
    }

    /// Call every frame or so. Asks the scanner about once a second; fetches the picture once
    /// it's ready.
    pub fn step(&mut self, h: &mut dyn Http, now_ms: u64) -> Step {
        if now_ms.saturating_sub(self.started_ms) > 180_000 {
            return Step::Failed("The scanner took too long.");
        }
        if now_ms.saturating_sub(self.last_poll_ms) < 1000 {
            return Step::Working;
        }
        self.last_poll_ms = now_ms;
        let ready = match h.request("GET", "/eSCL/ScannerStatus", None, &[]) {
            Ok(r) if r.status == 200 => {
                let xml = core::str::from_utf8(&r.body).unwrap_or("");
                match job_state(xml, &self.path) {
                    Some((state, images)) => {
                        self.tracks = true;
                        if matches!(state, "Aborted" | "Canceled") {
                            return Step::Failed("The scan was stopped at the scanner.");
                        }
                        images > 0 || state == "Completed"
                    }
                    // Not listed: some scanners don't; just ask for the picture after a moment.
                    None => !self.tracks && now_ms - self.started_ms > 3000,
                }
            }
            _ => now_ms - self.started_ms > 3000,
        };
        if !ready {
            return Step::Working;
        }
        let doc = format!("{}/NextDocument", self.path);
        match h.request("GET", &doc, None, &[]) {
            Ok(r) if r.status == 200 && !r.body.is_empty() => Step::Done(r.body),
            Ok(r) if r.status == 503 => Step::Working,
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

/// A pretend scanner (boot option "testscanner"): answers as a real one does, takes a couple
/// of status requests to "scan", and sends a made-up photo.
pub struct TestScanner {
    polls: u32,
    taken: bool,
    picture: fn() -> Vec<u8>,
}

impl TestScanner {
    pub fn new(picture: fn() -> Vec<u8>) -> TestScanner {
        TestScanner { polls: 0, taken: true, picture }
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
<scan:DiscreteResolution><scan:XResolution>300</scan:XResolution><scan:YResolution>300</scan:YResolution></scan:DiscreteResolution>\
<scan:DiscreteResolution><scan:XResolution>1200</scan:XResolution><scan:YResolution>1200</scan:YResolution></scan:DiscreteResolution>\
</scan:DiscreteResolutions></scan:SupportedResolutions></scan:SettingProfile></scan:SettingProfiles></scan:PlatenInputCaps></scan:Platen>\
</scan:ScannerCapabilities>";

impl Http for TestScanner {
    fn request(&mut self, method: &str, path: &str, _ct: Option<&str>, body: &[u8]) -> Result<Response, &'static str> {
        let ok = |body: Vec<u8>| Ok(Response { status: 200, location: None, body });
        match (method, path) {
            ("GET", "/eSCL/ScannerCapabilities") => ok(Vec::from(TEST_CAPS.as_bytes())),
            ("POST", "/eSCL/ScanJobs") => {
                let xml = core::str::from_utf8(body).unwrap_or("");
                if !xml.contains("ScanSettings") || !xml.contains("XResolution") {
                    return Ok(Response { status: 400, location: None, body: Vec::new() });
                }
                self.polls = 0;
                self.taken = false;
                Ok(Response { status: 201, location: Some(String::from("http://localhost:60000/eSCL/ScanJobs/test-1")), body: Vec::new() })
            }
            ("GET", "/eSCL/ScannerStatus") => {
                self.polls += 1;
                let (state, images) = if self.taken { ("Completed", 0) } else if self.polls < 3 { ("Processing", 0) } else { ("Processing", 1) };
                let xml = format!(
                    "<scan:ScannerStatus xmlns:scan=\"x\" xmlns:pwg=\"y\"><pwg:State>Processing</pwg:State><scan:Jobs><scan:JobInfo>\
                     <pwg:JobUri>/eSCL/ScanJobs/test-1</pwg:JobUri><pwg:JobState>{}</pwg:JobState>\
                     <scan:ImagesToTransfer>{}</scan:ImagesToTransfer></scan:JobInfo></scan:Jobs></scan:ScannerStatus>",
                    state, images
                );
                ok(xml.into_bytes())
            }
            ("GET", "/eSCL/ScanJobs/test-1/NextDocument") => {
                if self.taken {
                    return Ok(Response { status: 404, location: None, body: Vec::new() });
                }
                if self.polls < 3 {
                    return Ok(Response { status: 503, location: None, body: Vec::new() });
                }
                self.taken = true;
                ok((self.picture)())
            }
            _ => Ok(Response { status: 404, location: None, body: Vec::new() }),
        }
    }
}
