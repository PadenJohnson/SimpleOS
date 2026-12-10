//! Vectors and 4 x 4 matrices for `g3d`: Solon's shared coordinate systems (`math::geom`),
//! with Vulkan's conventions: matrices are stored a column at a time (as GLSL and SPIR-V hold
//! them), a point is a column multiplied from the right (`m * v`), clip space has x to the
//! right, **y down** and depth from 0 (near) to 1 (far).

pub use crate::math::geom::{add, cross, dot, length, normalize, scale, sub, Mat4, V3};
