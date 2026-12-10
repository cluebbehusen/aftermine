//! Shader sources for the backend a build draws with. Apple platforms draw
//! with Metal and every other platform with OpenGL, so each material keeps a
//! Metal Shading Language program beside its GLSL pair.
//!
//! A Metal program receives macroquad's uniforms as one block at
//! `buffer(0)`: `Projection`, `Model` and `_Time` in that order, then the
//! material's own in the order it declares them, packed without padding, so
//! a material declares its uniforms widest first. Vertex attributes arrive
//! by position, `color0` as unnormalized bytes, and textures by binding:
//! the draw's own at 0, a material's from 2.

use macroquad::prelude::ShaderSource;

/// The program for the backend this build draws with.
pub(crate) fn source<'a>(vertex: &'a str, fragment: &'a str, metal: &'a str) -> ShaderSource<'a> {
    if cfg!(target_vendor = "apple") {
        ShaderSource::Msl { program: metal }
    } else {
        ShaderSource::Glsl { vertex, fragment }
    }
}

/// The start of every Metal program: the standard library and the vertex
/// layout macroquad draws with.
pub(crate) const METAL_VERTEX: &str = r"#include <metal_stdlib>
using namespace metal;

struct Vertex {
    float3 position [[attribute(0)]];
    float2 texcoord [[attribute(1)]];
    float4 color0 [[attribute(2)]];
    float4 normal [[attribute(3)]];
};
";
