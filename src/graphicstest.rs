//! Boot option "selftest=graphics": the graphics mathematics (`math::colour`, `blur`,
//! `resize`, `curve`, `motion`) with this processor's vector instructions and cores, and
//! where Solon uses them: a PDF's line joins, the photo editor's page, glow, background blur
//! and white balance, and a highlight colour picked out of a picture.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::image::Image;
use crate::math::{blur, colour, curve, motion, resize};

/// A one-page PDF (200 by 200 points) of a thick blue Λ with joins of the kind given
/// (0 mitred, 1 round, 2 bevelled).
fn join_pdf(join: u8) -> Vec<u8> {
    let content = format!("q 20 w 0 0 1 RG {} j 30 30 m 100 170 l 170 30 l S Q", join);
    let objs = [
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        String::from("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        String::from("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>"),
        format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), content),
    ];
    let mut out = String::from("%PDF-1.4\n");
    let mut at = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        at.push(out.len());
        out += &format!("{} 0 obj\n{}\nendobj\n", i + 1, o);
    }
    let xref = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
    for a in at {
        out += &format!("{:010} 00000 n \n", a);
    }
    out += &format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n", objs.len() + 1, xref);
    out.into_bytes()
}

pub fn run() -> Result<String, String> {
    let mut said = Vec::new();
    // Colour: OKLab's red as Ottosson gives it; sRGB's white is D65 (6504 K, Duv +0.0032).
    let red = colour::oklab([1.0, 0.0, 0.0]);
    if (red[0] - 0.62796).abs() > 2e-4 || (red[1] - 0.22486).abs() > 2e-4 || (red[2] - 0.12585).abs() > 2e-4 {
        return Err(format!("OKLab red {:?}", red));
    }
    let (k, duv) = colour::temperature_of([1.0, 1.0, 1.0]);
    if (k - 6504.0).abs() > 25.0 || (duv - 0.0032).abs() > 4e-4 {
        return Err(format!("sRGB white {} K {}", k, duv));
    }
    said.push(format!("white {:.0} K", k));
    // Blur: a point's light all kept and spread as far as the boxes say; an even picture
    // stays even; a screen's worth timed.
    let (w, h) = (201usize, 201usize);
    let mut img = vec![0.0f32; w * h];
    img[100 * w + 100] = 1.0;
    blur::gauss_f32(&mut img, w, h, 12.0);
    let total: f32 = img.iter().sum();
    let var: f32 = (0..w * h).map(|i| { let d = (i % w) as f32 - 100.0; img[i] * d * d }).sum::<f32>() / total;
    let s = blur::spread(&blur::boxes(12.0, 3));
    if (total - 1.0).abs() > 1e-3 || (libm::sqrtf(var) / s - 1.0).abs() > 0.01 {
        return Err(format!("blur: total {} spread {} (boxes {})", total, libm::sqrtf(var), s));
    }
    if blur::gauss_u8(&vec![77u8; 64 * 48], 64, 48, 5.0).iter().any(|&v| v != 77) {
        return Err(String::from("blur: an even picture changed"));
    }
    let mut screen: Vec<u32> = (0..1920 * 1080u32).map(|i| 0xFF00_0000 | i.wrapping_mul(2_654_435_761) >> 8).collect();
    let t0 = crate::TICKS.load(core::sync::atomic::Ordering::Relaxed);
    blur::gauss_argb(&mut screen, 1920, 1080, 20.0);
    let ms = (crate::TICKS.load(core::sync::atomic::Ordering::Relaxed) - t0) * 1000 / crate::HZ;
    said.push(format!("1920x1080 blurred in {} ms", ms));
    // Resizing: the same size is the same picture; stripes too fine to keep average out.
    let pic: Vec<u32> = (0..96 * 64u32).map(|i| 0xFF00_0000 | (i * 37 % 256) * 0x010101).collect();
    if resize::resize(&pic, 96, 64, 96, 64, resize::Filter::Lanczos) != pic {
        return Err(String::from("resize: the same size changed the picture"));
    }
    let stripes: Vec<u32> = (0..400 * 300usize).map(|i| if ((i % 400) * 7 / 3) % 2 == 0 { 0xFFFF_FFFF } else { 0xFF00_0000 }).collect();
    let small = resize::resize(&stripes, 400, 300, 100, 75, resize::Filter::Lanczos);
    let mean = small.iter().map(|&p| (p & 255) as f32).sum::<f32>() / small.len() as f32;
    let sd = libm::sqrtf(small.iter().map(|&p| { let d = (p & 255) as f32 - mean; d * d }).sum::<f32>() / small.len() as f32);
    if sd > 10.0 {
        return Err(format!("resize: stripes shrunk spread {}", sd));
    }
    // Curves: an L 100 by 100 pixels, 10 wide, mitred, through the shared rasteriser: 2000.
    let polys = curve::stroke(&[(20.0, 20.0), (120.0, 20.0), (120.0, 120.0)], false, &curve::Style::new(10.0), 0.1);
    let mut r = crate::raster::Raster::new(140, 140);
    for p in &polys {
        r.move_to(p[0].0, p[0].1);
        for &(x, y) in &p[1..] {
            r.line_to(x, y);
        }
        r.close();
    }
    let mut area = 0u32;
    r.rows(false, |_, _, cov| area += cov.iter().map(|&c| c as u32).sum::<u32>());
    let area = area as f32 / 255.0;
    if (area / 2000.0 - 1.0).abs() > 0.01 {
        return Err(format!("curve: an L covered {} (2000)", area));
    }
    said.push(format!("a mitred L {:.0} of 2000", area));
    // A PDF's joins: a mitre reaches past the apex of a Λ (to 192 points up), a round join
    // to 180, a bevel to 174.
    let mut tips = [(false, false); 3];
    for (j, tip) in tips.iter_mut().enumerate() {
        let file = crate::pdf::file::PdfFile::open(join_pdf(j as u8)).map_err(|e| format!("PDF: {}", e))?;
        let doc = crate::pdf::render::PdfDoc::new(file);
        let c = doc.render(0, 1.0, 0);
        let blue = |x: usize, y: usize| { let p = c.px[y * c.w + x]; (p & 255) > 200 && ((p >> 16) & 255) < 80 };
        *tip = (blue(100, 12), blue(100, 22));
    }
    if tips != [(true, true), (false, true), (false, false)] {
        return Err(format!("PDF joins (mitred, round, bevelled; 12 and 22 below the top): {:?}", tips));
    }
    said.push(String::from("PDF joins mitred, round and bevelled"));
    // The photo editor: a page found on a dark table and flattened to fill the picture.
    let (pw, ph) = (400usize, 300usize);
    let corners = [(70.0f32, 50.0f32), (330.0, 72.0), (312.0, 262.0), (88.0, 246.0)];
    let inside = |x: f32, y: f32| (0..4).all(|k| { let (a, b) = (corners[k], corners[(k + 1) % 4]); (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0) >= 0.0 });
    let photo = Image { w: pw, h: ph, px: (0..pw * ph).map(|i| if inside((i % pw) as f32 + 0.5, (i / pw) as f32 + 0.5) { 0xFFF0_EEE8 } else { 0xFF30_3438 }).collect(), opaque: true };
    let lum: Vec<u8> = photo.px.iter().map(|&p| (p & 255) as u8).collect();
    let found = resize::find_page(&lum, pw, ph).ok_or("the page wasn't found")?;
    let off = (0..4).map(|k| libm::sqrtf((found[k].0 - corners[k].0) * (found[k].0 - corners[k].0) + (found[k].1 - corners[k].1) * (found[k].1 - corners[k].1))).fold(0.0f32, f32::max);
    if off > 3.0 {
        return Err(format!("page corners {} pixels off", off));
    }
    let q: [u16; 8] = core::array::from_fn(|i| { let c = found[i / 2]; ((if i % 2 == 0 { c.0 / pw as f32 } else { c.1 / ph as f32 }) * crate::edit::FULL as f32) as u16 });
    let e = crate::edit::Edits { page: Some(q), ..Default::default() };
    let flat = crate::edit::apply(Image { w: pw, h: ph, px: photo.px.clone(), opaque: true }, &e, &[]);
    let dark = flat.px.iter().filter(|&&p| (p & 255) < 128).count();
    if dark * 200 > flat.px.len() {
        return Err(format!("the flattened page has {} of {} pixels of table", dark, flat.px.len()));
    }
    said.push(format!("a page found within {:.1} px and flattened to {}x{}", off, flat.w, flat.h));
    // Background blur: the corners soften, the focus stays sharp; glow lifts the light.
    let checks = Image { w: 300, h: 200, px: (0..300 * 200usize).map(|i| if ((i % 300) / 4 + (i / 300) / 4) % 2 == 0 { 0xFFFF_FFFF } else { 0xFF00_0000 }).collect(), opaque: true };
    let e = crate::edit::Edits { blur: 100, ..Default::default() };
    let soft = crate::edit::apply(Image { w: 300, h: 200, px: checks.px.clone(), opaque: true }, &e, &[]);
    let contrast_at = |img: &Image, x0: usize, y0: usize| { let v: Vec<i32> = (0..8).flat_map(|j| (0..8).map(move |i| (x0 + i, y0 + j))).map(|(x, y)| (img.px[y * img.w + x] & 255) as i32).collect(); v.iter().max().unwrap() - v.iter().min().unwrap() };
    let (edge, middle) = (contrast_at(&soft, 4, 4), contrast_at(&soft, 146, 96));
    if edge > 60 || middle < 200 {
        return Err(format!("background blur: corner spread {}, focus {}", edge, middle));
    }
    let e = crate::edit::Edits { glow: 100, ..Default::default() };
    let grey = Image { w: 400, h: 100, px: (0..400 * 100usize).map(|i| if (160..240).contains(&(i % 400)) { 0xFFFF_FFFF } else { 0xFF60_6060 }).collect(), opaque: true };
    let glowed = crate::edit::apply(Image { w: 400, h: 100, px: grey.px.clone(), opaque: true }, &e, &[]);
    let (near, far) = (glowed.px[50 * 400 + 154] & 255, glowed.px[50 * 400 + 10] & 255);
    if near < 0x68 || far != 0x60 {
        return Err(format!("glow: beside the light {:x}, far off {:x}", near, far));
    }
    said.push(format!("glow beside a light {:x} (was 60), far off unchanged", near));
    // White balance: a room lit by 4000 K comes out cooled by its 96 mireds (-60).
    let lit = colour::white(4000.0, 0.0);
    let base = colour::white(6504.0, 0.0);
    let mut seed = 7u32;
    let warm = Image { w: 200, h: 150, px: (0..200 * 150).map(|_| {
        let mut ch = [0.0f32; 3];
        for (k, c) in ch.iter_mut().enumerate() {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *c = (0.05 + 0.6 * (seed % 1000) as f32 / 1000.0) * lit[k] / base[k] * 0.8;
        }
        0xFF00_0000 | colour::pack(ch)
    }).collect(), opaque: true };
    let (t, m) = crate::edit::auto_white(&warm);
    if !(-66..=-54).contains(&t) || m.abs() > 10 {
        return Err(format!("auto white balance on 4000 K: temperature {} tint {}", t, m));
    }
    said.push(format!("auto white balance on 4000 K: temperature {} (-60 takes it out)", t));
    // A highlight colour out of an orange picture: orange, and white text reads on it as on
    // Solon's blue.
    let orange: Vec<u32> = (0..10_000).map(|i| if i % 3 == 0 { 0xFF20_2020 } else { 0xFFE0_7020 }).collect();
    let a = crate::gfx::accent_from(&orange).ok_or("no highlight from an orange picture")?;
    let hue = colour::oklch(colour::unpack(a))[2];
    let need = colour::contrast(colour::unpack(crate::gfx::BLUE), [1.0; 3]);
    if !(0.3..1.4).contains(&hue) || colour::contrast(colour::unpack(a), [1.0; 3]) + 0.01 < need {
        return Err(format!("highlight {:06x}, hue {}", a & 0xFF_FFFF, hue));
    }
    said.push(format!("highlight {:06x} from orange", a & 0xFF_FFFF));
    // Motion: CSS's ease where browsers put it; a spring settles when asked.
    let mut sp = motion::Spring::new(0.0, 0.3);
    for _ in 0..18 {
        sp.step(1.0, 1.0 / 60.0);
    }
    if (motion::EASE.at(0.5) - 0.8024).abs() > 1e-3 || (sp.value - 1.0).abs() > 2e-3 {
        return Err(format!("ease {} spring {}", motion::EASE.at(0.5), sp.value));
    }
    Ok(said.join("; "))
}
