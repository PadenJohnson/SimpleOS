//! A picture, as Solon's drawing code takes one (`gfx::Canvas::draw_image`): only the
//! picture itself; decoding photos stays in Solon.

use alloc::vec::Vec;

#[derive(Clone)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    /// 0xAARRGGBB, row-major.
    pub px: Vec<u32>,
    /// True if every pixel has alpha 255 (lets drawing skip blending).
    pub opaque: bool,
}
