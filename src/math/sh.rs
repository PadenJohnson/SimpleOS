//! Spherical harmonics up to the second band (nine numbers a colour): light arriving from
//! all round, smoothed to what a matt surface can tell apart. Ramamoorthi and Hanrahan
//! ("An Efficient Representation for Irradiance Environment Maps", 2001) showed that the
//! light a matt surface gathers, facing any way, is within a few percent of what these nine
//! give: the cosine a surface weighs light by is almost entirely in the first three bands.

type V3 = [f32; 3];

/// The nine basis functions at direction `d` (one long), in the usual order: band 0; band 1
/// (y, z, x); band 2 (xy, yz, 3z²-1, xz, x²-y²).
pub fn basis(d: V3) -> [f32; 9] {
    let (x, y, z) = (d[0], d[1], d[2]);
    [
        0.282_095,
        0.488_603 * y,
        0.488_603 * z,
        0.488_603 * x,
        1.092_548 * x * y,
        1.092_548 * y * z,
        0.315_392 * (3.0 * z * z - 1.0),
        1.092_548 * x * z,
        0.546_274 * (x * x - y * y),
    ]
}

/// Light from all round as nine numbers a colour.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sh9(pub [V3; 9]);

/// What a matt surface's cosine keeps of each band (π, 2π/3, π/4).
const COSINE: [f32; 3] = [core::f32::consts::PI, 2.0 * core::f32::consts::PI / 3.0, core::f32::consts::PI / 4.0];

impl Sh9 {
    /// The light `f` gives from each direction, measured at `n` directions spread evenly
    /// over the sphere (a Fibonacci spiral; a few hundred are plenty for a smooth sky).
    pub fn project(n: usize, f: impl Fn(V3) -> V3) -> Sh9 {
        let mut s = Sh9::default();
        let golden = core::f32::consts::PI * (3.0 - libm::sqrtf(5.0));
        let w = 4.0 * core::f32::consts::PI / n.max(1) as f32;
        for i in 0..n {
            let z = 1.0 - (2.0 * i as f32 + 1.0) / n as f32;
            let r = libm::sqrtf((1.0 - z * z).max(0.0));
            let (sn, cs) = super::trig::sincos(golden * i as f32);
            let d = [r * cs, r * sn, z];
            let c = f(d);
            for (k, b) in basis(d).iter().enumerate() {
                for j in 0..3 {
                    s.0[k][j] += c[j] * b * w;
                }
            }
        }
        s
    }

    /// The light arriving from direction `d`, as far as nine numbers tell.
    pub fn eval(&self, d: V3) -> V3 {
        let b = basis(d);
        core::array::from_fn(|j| (0..9).map(|k| self.0[k][j] * b[k]).sum())
    }

    /// Light gathered by a surface facing each way (irradiance), as nine numbers: each band
    /// times what the cosine keeps of it. `eval` of this at a normal is the light that
    /// surface gathers; over π, what it gives back per unit of its colour.
    pub fn irradiance(&self) -> Sh9 {
        let mut s = *self;
        for (k, c) in s.0.iter_mut().enumerate() {
            let band = if k == 0 { 0 } else if k < 4 { 1 } else { 2 };
            *c = c.map(|v| v * COSINE[band]);
        }
        s
    }
}

/// Light that depends only on the height above the horizon (a sky round an up direction),
/// given by its integrals against Legendre's first three polynomials over the height `t`
/// from -1 to 1 (`i[l]` = ∫ L(t) P_l(t) dt): the light gathered by a matt surface facing
/// at height `c`, over π (what it gives back per unit of its colour).
pub fn zonal_ambient(i: [V3; 3], c: f32) -> V3 {
    // E(c) = Σ A_l (2l + 1) / 2 · i_l · P_l(c), with A_l the cosine's share of band l.
    let p2 = 0.5 * (3.0 * c * c - 1.0);
    core::array::from_fn(|j| 0.5 * i[0][j] + i[1][j] * c + 0.625 * i[2][j] * p2)
}
