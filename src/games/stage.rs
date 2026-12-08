//! The games' side of the 3D stage (`g3d::stage`, where the stage itself is): showing it on
//! the screen, a canvas's picture for a thing's face, and popping into place.

pub use crate::g3d::stage::*;

use crate::g3d::Texture;
use crate::gfx::Canvas;

/// Popping into place: a little past, then back (CSS's "ease-out-back").
pub const POP: crate::math::motion::Ease = crate::math::motion::Ease { x1: 0.34, y1: 1.56, x2: 0.64, y2: 1.0 };

/// A canvas's picture for a thing's face.
pub fn picture(c: &Canvas) -> Texture {
    Texture::new(c.w, c.h, c.px.iter().map(|p| p | 0xFF00_0000).collect())
}

/// The stage's picture onto the screen.
pub trait Show {
    fn show(&self, c: &mut Canvas, x: i32, y: i32);
}

impl Show for Stage {
    fn show(&self, c: &mut Canvas, x: i32, y: i32) {
        self.show_into(&mut c.px, c.w, c.h, x, y, 0xFF00_0000);
    }
}
