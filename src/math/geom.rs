//! Solon's coordinate systems in one place: which way each space's axes point, where its
//! origin is, what its unit is, and the vectors, boxes and transforms that go between them.
//! The 3D core, the physics engines, PDF, fonts, the photo editor and the apps all use these
//! instead of keeping their own.
//!
//! | Space    | Origin            | x      | y      | z            | Unit                         | Used by |
//! |----------|-------------------|--------|--------|--------------|------------------------------|---------|
//! | Screen   | top-left corner   | right  | down   | -            | a device pixel; pixel (i, j) covers i..i+1, its centre at i + ½ | `Canvas`, the display |
//! | Layout   | top-left corner   | right  | down   | -            | a layout pixel: `scale` / 2 device pixels (Settings > Size: 2, 3, 4) | windows, the apps' own coordinates |
//! | Page     | bottom-left       | right  | up     | -            | a point, 1/72 inch           | PDF, printing, Writer's pages |
//! | Glyph    | the pen, baseline | right  | up     | -            | font units (`units_per_em`)  | fonts |
//! | World    | the scene's middle| right  | up     | towards you  | as the scene says (metres in the physics) | `g3d`, the games, the Experiments (right-handed) |
//! | Editor   | the scene's middle| right  | away   | up           | Blender's metres             | the 3D Editor (Z up, as Blender) |
//! | Plane    | the scene's middle| right  | up     | -            | metres                       | the 2D physics (`rigid`) |
//! | Clip     | the view's middle | right  | down   | 0 near, 1 far| -1..1 across                 | `g3d`'s pipeline (Vulkan's) |
//! | Texture  | top-left corner   | right  | down   | -            | 0..1 across the picture      | `g3d`'s samplers |
//!
//! Turning: positive angles turn x towards y. In the y-up spaces that's anticlockwise as
//! seen; on the screen (y down) it is clockwise as seen. 3D turns are right-handed.
//!
//! **How vectors are laid out.** One point is an array (`[f32; 3]`): three numbers side by
//! side, as a model file and a vertex buffer hold them. Work over many points at once (a
//! row of pixels, the corners of a mesh, particles) is laid out four of each number together
//! (`f4`: x0 x1 x2 x3, then y0..y3), so each step of the arithmetic does four points in the
//! vector registers; `sdf` evaluates shapes that way. Matrices are kept a column at a time
//! (`Mat4`, as Vulkan and GLSL do); 2D transforms in PDF's order (`Affine`).

use core::ops::{Add, Div, Mul, Neg, Sub};

/// A number the vectors here are made of: `f32` (graphics) or `f64` (physics, astronomy).
pub trait Scalar: Copy + PartialOrd + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Div<Output = Self> + Neg<Output = Self> {
    const ZERO: Self;
    const ONE: Self;
    /// Shorter than this, a vector has no direction.
    const TINY: Self;
    fn sqrt(self) -> Self;
}

impl Scalar for f32 {
    const ZERO: f32 = 0.0;
    const ONE: f32 = 1.0;
    const TINY: f32 = 1e-20;
    #[inline]
    fn sqrt(self) -> f32 {
        libm::sqrtf(self)
    }
}

impl Scalar for f64 {
    const ZERO: f64 = 0.0;
    const ONE: f64 = 1.0;
    const TINY: f64 = 1e-300;
    #[inline]
    fn sqrt(self) -> f64 {
        libm::sqrt(self)
    }
}

pub type V2 = [f32; 2];
pub type V3 = [f32; 3];
pub type V4 = [f32; 4];
/// Double precision, for the physics and the sky.
pub type D2 = [f64; 2];
pub type D3 = [f64; 3];

// ---- vectors (any length, either precision) ---------------------------------------------------
// (Worked element by element in order, the first term first: the same arithmetic, to the bit,
// as writing them out by hand.)

#[inline]
pub fn add<T: Scalar, const N: usize>(a: [T; N], b: [T; N]) -> [T; N] {
    core::array::from_fn(|i| a[i] + b[i])
}

#[inline]
pub fn sub<T: Scalar, const N: usize>(a: [T; N], b: [T; N]) -> [T; N] {
    core::array::from_fn(|i| a[i] - b[i])
}

/// Every element times `s`.
#[inline]
pub fn scale<T: Scalar, const N: usize>(a: [T; N], s: T) -> [T; N] {
    core::array::from_fn(|i| a[i] * s)
}

#[inline]
pub fn neg<T: Scalar, const N: usize>(a: [T; N]) -> [T; N] {
    core::array::from_fn(|i| -a[i])
}

#[inline]
pub fn dot<T: Scalar, const N: usize>(a: [T; N], b: [T; N]) -> T {
    let mut s = a[0] * b[0];
    for i in 1..N {
        s = s + a[i] * b[i];
    }
    s
}

#[inline]
pub fn length<T: Scalar, const N: usize>(a: [T; N]) -> T {
    dot(a, a).sqrt()
}

#[inline]
pub fn distance<T: Scalar, const N: usize>(a: [T; N], b: [T; N]) -> T {
    length(sub(a, b))
}

/// The same direction, one long (a vector too short to have one is left as it is).
#[inline]
pub fn normalize<T: Scalar, const N: usize>(a: [T; N]) -> [T; N] {
    let l = length(a);
    if l > T::TINY {
        scale(a, T::ONE / l)
    } else {
        a
    }
}

/// From `a` (t = 0) to `b` (t = 1).
#[inline]
pub fn lerp<T: Scalar, const N: usize>(a: [T; N], b: [T; N], t: T) -> [T; N] {
    core::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// At right angles to both, the right-hand way.
#[inline]
pub fn cross<T: Scalar>(a: [T; 3], b: [T; 3]) -> [T; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// In the plane: how far `b` turns from `a` (positive towards y), the z of their 3D cross.
#[inline]
pub fn cross2<T: Scalar>(a: [T; 2], b: [T; 2]) -> T {
    a[0] * b[1] - a[1] * b[0]
}

/// A quarter turn (x towards y).
#[inline]
pub fn perp<T: Scalar>(a: [T; 2]) -> [T; 2] {
    [-a[1], a[0]]
}

/// Turned by the angle whose cosine and sine are `c` and `s`.
#[inline]
pub fn rotate2<T: Scalar>(a: [T; 2], c: T, s: T) -> [T; 2] {
    [c * a[0] - s * a[1], s * a[0] + c * a[1]]
}

// ---- 2D transforms ------------------------------------------------------------------------------

/// A 2D transform as PDF and PostScript write it: `[a, b, c, d, e, f]` takes (x, y) to
/// (a·x + c·y + e, b·x + d·y + f).
pub type Affine = [f32; 6];

pub mod affine {
    use super::{Affine, V2};

    pub const IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    /// `m`, then `n`.
    #[inline]
    pub fn mul(m: &Affine, n: &Affine) -> Affine {
        [m[0] * n[0] + m[1] * n[2], m[0] * n[1] + m[1] * n[3], m[2] * n[0] + m[3] * n[2], m[2] * n[1] + m[3] * n[3], m[4] * n[0] + m[5] * n[2] + n[4], m[4] * n[1] + m[5] * n[3] + n[5]]
    }

    /// A point through it.
    #[inline]
    pub fn apply(m: &Affine, x: f32, y: f32) -> (f32, f32) {
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }

    #[inline]
    pub fn point(m: &Affine, p: V2) -> V2 {
        [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]
    }

    /// A direction through it (not moved).
    #[inline]
    pub fn direction(m: &Affine, d: V2) -> V2 {
        [m[0] * d[0] + m[2] * d[1], m[1] * d[0] + m[3] * d[1]]
    }

    /// The transform back (None if it squashes the plane flat).
    pub fn invert(m: &Affine) -> Option<Affine> {
        let det = m[0] * m[3] - m[1] * m[2];
        if det.abs() < 1e-12 {
            return None;
        }
        let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
        Some([a, b, c, d, -(m[4] * a + m[5] * c), -(m[4] * b + m[5] * d)])
    }

    /// How much it enlarges lengths, on average (the square root of how much it enlarges areas):
    /// for a line's width.
    pub fn scale_of(m: &Affine) -> f32 {
        libm::sqrtf((m[0] * m[3] - m[1] * m[2]).abs())
    }

    pub fn translate(x: f32, y: f32) -> Affine {
        [1.0, 0.0, 0.0, 1.0, x, y]
    }

    pub fn scale(sx: f32, sy: f32) -> Affine {
        [sx, 0.0, 0.0, sy, 0.0, 0.0]
    }

    /// Turned by `turns` of a whole turn, x towards y.
    pub fn rotate(turns: f32) -> Affine {
        let (s, c) = crate::math::trig::sincos_turns(turns);
        [c, s, -s, c, 0.0, 0.0]
    }

    /// Only moves and enlarges evenly (no turning or shearing): what a layout's scale is, and
    /// what lets a shape be drawn exactly by its distance.
    pub fn is_even(m: &Affine) -> bool {
        m[1] == 0.0 && m[2] == 0.0 && m[0] == m[3]
    }
}

// ---- boxes ----------------------------------------------------------------------------------------

/// A box with sides along the axes, from (x0, y0) to (x1, y1) (empty when x1 <= x0 or y1 <= y0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Box2 {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Box2 {
    pub const EMPTY: Box2 = Box2 { x0: f32::INFINITY, y0: f32::INFINITY, x1: f32::NEG_INFINITY, y1: f32::NEG_INFINITY };

    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Box2 {
        Box2 { x0: x, y0: y, x1: x + w, y1: y + h }
    }

    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    pub fn centre(&self) -> V2 {
        [(self.x0 + self.x1) * 0.5, (self.y0 + self.y1) * 0.5]
    }

    pub fn contains(&self, p: V2) -> bool {
        p[0] >= self.x0 && p[0] < self.x1 && p[1] >= self.y0 && p[1] < self.y1
    }

    /// Grown by `d` on every side.
    pub fn grow(&self, d: f32) -> Box2 {
        Box2 { x0: self.x0 - d, y0: self.y0 - d, x1: self.x1 + d, y1: self.y1 + d }
    }

    pub fn union(&self, o: &Box2) -> Box2 {
        Box2 { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }

    pub fn intersect(&self, o: &Box2) -> Box2 {
        Box2 { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }

    /// The box round this one after a transform.
    pub fn transform(&self, m: &Affine) -> Box2 {
        let mut b = Box2::EMPTY;
        for p in [[self.x0, self.y0], [self.x1, self.y0], [self.x0, self.y1], [self.x1, self.y1]] {
            let q = affine::point(m, p);
            b = b.union(&Box2 { x0: q[0], y0: q[1], x1: q[0], y1: q[1] });
        }
        b
    }

    /// The whole pixels it touches (x0, y0, x1, y1), on a screen.
    pub fn pixels(&self) -> (i32, i32, i32, i32) {
        (libm::floorf(self.x0) as i32, libm::floorf(self.y0) as i32, libm::ceilf(self.x1) as i32, libm::ceilf(self.y1) as i32)
    }
}

// ---- layout units and screens ---------------------------------------------------------------------

/// How layout pixels become device pixels: `scale` halves (Settings > Size: 2 normal, 3 large,
/// 4 extra large). A window's layout is the same at every size; drawn at the screen's own
/// pixels, its edges and words stay sharp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Units {
    pub scale: u32,
}

impl Units {
    pub const NORMAL: Units = Units { scale: 2 };

    /// Device pixels per layout pixel.
    pub fn factor(&self) -> f32 {
        self.scale as f32 / 2.0
    }

    /// A length in layout pixels as device pixels.
    pub fn len(&self, v: f32) -> f32 {
        v * self.factor()
    }

    /// A place in whole layout pixels as whole device pixels (rounded half up). Map both edges
    /// of a thing, not its width: things laid out edge to edge then still meet.
    pub fn px(&self, v: i32) -> i32 {
        (v * self.scale as i32 + 1).div_euclid(2)
    }

    /// The transform from layout to device pixels.
    pub fn affine(&self) -> Affine {
        affine::scale(self.factor(), self.factor())
    }

    /// A device pixel's place in layout pixels (the pointer, for hit-testing).
    pub fn to_layout(&self, x: f32, y: f32) -> (f32, f32) {
        let f = self.factor();
        (x / f, y / f)
    }
}

/// Lengths on paper.
pub mod paper {
    pub const POINTS_PER_INCH: f32 = 72.0;
    pub const MM_PER_INCH: f32 = 25.4;

    pub fn mm_to_points(mm: f32) -> f32 {
        mm * POINTS_PER_INCH / MM_PER_INCH
    }

    pub fn points_to_mm(pt: f32) -> f32 {
        pt * MM_PER_INCH / POINTS_PER_INCH
    }

    /// Points as pixels at `dpi` pixels an inch.
    pub fn points_to_pixels(pt: f32, dpi: f32) -> f32 {
        pt * dpi / POINTS_PER_INCH
    }

    /// The transform from a page's points (y up, from its bottom-left) to pixels (y down, from
    /// the top-left) of a page `height_pt` tall at `dpi`.
    pub fn page_to_pixels(height_pt: f32, dpi: f32) -> super::Affine {
        let s = dpi / POINTS_PER_INCH;
        [s, 0.0, 0.0, -s, 0.0, height_pt * s]
    }
}

// ---- 4 x 4 matrices (3D) ------------------------------------------------------------------------

/// A 4 x 4 matrix, kept a column at a time (`m.0[column][row]`) as GLSL and SPIR-V hold them;
/// a point is a column multiplied from the right (`m * v`). Vulkan's clip space: x right,
/// **y down**, depth 0 (near) to 1 (far).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Mat4 {
    pub const IDENTITY: Mat4 = Mat4([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);

    /// `self * b`: `b` is applied to a point first.
    pub fn mul(&self, b: &Mat4) -> Mat4 {
        let mut out = [[0.0f32; 4]; 4];
        for (c, col) in out.iter_mut().enumerate() {
            for (r, v) in col.iter_mut().enumerate() {
                *v = (0..4).map(|k| self.0[k][r] * b.0[c][k]).sum();
            }
        }
        Mat4(out)
    }

    pub fn transform(&self, v: V4) -> V4 {
        let m = &self.0;
        core::array::from_fn(|r| m[0][r] * v[0] + m[1][r] * v[1] + m[2][r] * v[2] + m[3][r] * v[3])
    }

    /// A point (w = 1) through the matrix, without the perspective divide.
    pub fn point(&self, p: V3) -> V3 {
        let v = self.transform([p[0], p[1], p[2], 1.0]);
        [v[0], v[1], v[2]]
    }

    /// A direction (w = 0) through the matrix.
    pub fn direction(&self, d: V3) -> V3 {
        let v = self.transform([d[0], d[1], d[2], 0.0]);
        [v[0], v[1], v[2]]
    }

    pub fn translate(t: V3) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        m.0[3] = [t[0], t[1], t[2], 1.0];
        m
    }

    pub fn scale(s: V3) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        m.0[0][0] = s[0];
        m.0[1][1] = s[1];
        m.0[2][2] = s[2];
        m
    }

    pub fn rotate_x(a: f32) -> Mat4 {
        let (s, c) = (libm::sinf(a), libm::cosf(a));
        let mut m = Mat4::IDENTITY;
        m.0[1] = [0.0, c, s, 0.0];
        m.0[2] = [0.0, -s, c, 0.0];
        m
    }

    pub fn rotate_y(a: f32) -> Mat4 {
        let (s, c) = (libm::sinf(a), libm::cosf(a));
        let mut m = Mat4::IDENTITY;
        m.0[0] = [c, 0.0, -s, 0.0];
        m.0[2] = [s, 0.0, c, 0.0];
        m
    }

    pub fn rotate_z(a: f32) -> Mat4 {
        let (s, c) = (libm::sinf(a), libm::cosf(a));
        let mut m = Mat4::IDENTITY;
        m.0[0] = [c, s, 0.0, 0.0];
        m.0[1] = [-s, c, 0.0, 0.0];
        m
    }

    /// The view from `eye` towards `at`, `up` being up: a right-handed world (x right, y up,
    /// the camera looking down -z), as OpenGL's and most model files'.
    pub fn look_at(eye: V3, at: V3, up: V3) -> Mat4 {
        let f = normalize(sub(at, eye));
        let s = normalize(cross(f, up));
        let u = cross(s, f);
        Mat4([[s[0], u[0], -f[0], 0.0], [s[1], u[1], -f[1], 0.0], [s[2], u[2], -f[2], 0.0], [-dot(s, eye), -dot(u, eye), dot(f, eye), 1.0]])
    }

    /// The view from `eye` with these directions for the screen's right and up and the one
    /// towards the viewer (all one long and at right angles).
    pub fn view(eye: V3, right: V3, up: V3, back: V3) -> Mat4 {
        Mat4([[right[0], up[0], back[0], 0.0], [right[1], up[1], back[1], 0.0], [right[2], up[2], back[2], 0.0], [-dot(right, eye), -dot(up, eye), -dot(back, eye), 1.0]])
    }

    /// A parallel projection (no perspective) for Vulkan's clip space: `half_h` of the view
    /// space from the middle to the top edge; depth 0 at `near`, 1 at `far`.
    pub fn orthographic(half_h: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
        Mat4([[1.0 / (half_h * aspect), 0.0, 0.0, 0.0], [0.0, -1.0 / half_h, 0.0, 0.0], [0.0, 0.0, -1.0 / (far - near), 0.0], [0.0, 0.0, -near / (far - near), 1.0]])
    }

    /// Turning by angles about x, then y, then z (Blender's "XYZ Euler").
    pub fn euler_xyz(r: V3) -> Mat4 {
        Mat4::rotate_z(r[2]).mul(&Mat4::rotate_y(r[1])).mul(&Mat4::rotate_x(r[0]))
    }

    /// Turning by `angle` about the direction `axis` (one long), the right-hand way.
    pub fn rotate_axis(axis: V3, angle: f32) -> Mat4 {
        let (s, c) = (libm::sinf(angle), libm::cosf(angle));
        let [x, y, z] = axis;
        let t = 1.0 - c;
        Mat4([[t * x * x + c, t * x * y + s * z, t * x * z - s * y, 0.0], [t * x * y - s * z, t * y * y + c, t * y * z + s * x, 0.0], [t * x * z + s * y, t * y * z - s * x, t * z * z + c, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }

    /// The angles `euler_xyz` takes to make this turning (the matrix must only turn).
    pub fn to_euler_xyz(&self) -> V3 {
        let m = |r: usize, c: usize| self.0[c][r];
        let sb = (-m(2, 0)).clamp(-1.0, 1.0);
        let b = libm::asinf(sb);
        if libm::fabsf(sb) < 0.999_999 {
            [libm::atan2f(m(2, 1), m(2, 2)), b, libm::atan2f(m(1, 0), m(0, 0))]
        } else {
            // Straight up or down: x and z turn about the same line; all of it goes to z.
            [0.0, b, libm::atan2f(-m(0, 1), m(1, 1))]
        }
    }

    /// Perspective for Vulkan's clip space from that right-handed view space: `fovy` is the
    /// whole vertical angle; y is flipped (clip y points down) and depth runs 0 at `near` to
    /// 1 at `far`.
    pub fn perspective(fovy: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
        let f = 1.0 / libm::tanf(fovy / 2.0);
        Mat4([[f / aspect, 0.0, 0.0, 0.0], [0.0, -f, 0.0, 0.0], [0.0, 0.0, far / (near - far), -1.0], [0.0, 0.0, near * far / (near - far), 0.0]])
    }

    /// The 3D Editor's world (Z up, Y away, as Blender) as `g3d`'s (Y up, Z towards you).
    pub const Z_UP_TO_Y_UP: Mat4 = Mat4([[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
}
