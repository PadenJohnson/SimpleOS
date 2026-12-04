//! Vectors and 4 x 4 matrices for `g3d`, with Vulkan's conventions: matrices are stored a
//! column at a time (as GLSL and SPIR-V hold them), a point is a column multiplied from the
//! right (`m * v`), clip space has x to the right, **y down** and depth from 0 (near) to 1 (far).

pub type V3 = [f32; 3];
pub type V4 = [f32; 4];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn length(a: V3) -> f32 {
    libm::sqrtf(dot(a, a))
}

/// The same direction, one long (a zero vector stays zero).
pub fn normalize(a: V3) -> V3 {
    let l = length(a);
    if l > 1e-20 { scale(a, 1.0 / l) } else { a }
}

/// A 4 x 4 matrix: `m.0[column][row]`.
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
}
