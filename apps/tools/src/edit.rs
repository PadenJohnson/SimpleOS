//! A photo saved as JPEG (the kernel's `edit::encode_jpeg`).

use alloc::vec::Vec;

use crate::image::Image;

/// Encode as JPEG (transparent areas become white).
pub fn encode_jpeg(img: &mut Image, quality: u8) -> Result<Vec<u8>, &'static str> {
    if img.w > 65_535 || img.h > 65_535 {
        return Err("Image too large to save");
    }
    if !img.opaque {
        for p in img.px.iter_mut() {
            let a = *p >> 24;
            if a < 255 {
                *p = crate::gfx::mix(0xFF_FFFF, *p & 0xFF_FFFF, a) | 0xFF00_0000;
            }
        }
        img.opaque = true;
    }
    // Pixels are 0xAARRGGBB in memory = B, G, R, A bytes.
    let bytes = unsafe { core::slice::from_raw_parts(img.px.as_ptr() as *const u8, img.px.len() * 4) };
    let mut out = Vec::new();
    let enc = jpeg_encoder::Encoder::new(&mut out, quality);
    enc.encode(bytes, img.w as u16, img.h as u16, jpeg_encoder::ColorType::Bgra).map_err(|_| "Couldn't encode the photo")?;
    Ok(out)
}
