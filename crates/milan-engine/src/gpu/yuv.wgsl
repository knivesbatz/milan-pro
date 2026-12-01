// GPU upload: the draw's source as decoded planes (`engine/yuv.rs`), in place of texel.wgsl ahead of composite.wgsl:
// `src` is an R8Uint texture with Y at the top left and U and V side by side under it, and each texel is converted
// as swscale's unscaled SIMD converter makes RGBA of the planes (the RGBA decoders' picture, bit for bit): each chroma
// sample for its 2x2 (4:2:0) or 2x1 (4:2:2) pixels, `pmulhw` products of the values shifted left 3 by the 2.13
// coefficients, summed, clamped. `fs_draw` then draws the planes straight onto the frame; `fs_yuv` converts them into
// a picture of their own (for the steps that read the source more than once: resampling, FX, transitions).

struct Yuv {
    // Picture width and height, chroma planes' width, log2 of the chroma's vertical subsampling (1 for 4:2:0).
    size: vec4<u32>,
    // Luma gain, V to R, U to B, U to G (2.13).
    k: vec4<i32>,
    // V to G (2.13), the luma offset (<< 3).
    k2: vec4<i32>,
}

@group(0) @binding(4) var<uniform> yuv: Yuv;

// pmulhw: the high half of the product (an arithmetic shift, rounding down).
fn mulhi(a: i32, b: i32) -> i32 {
    return (a * b) >> 16u;
}

fn texel(x: i32, y: i32) -> vec4<u32> {
    let luma = i32(textureLoad(src, vec2<i32>(x, y), 0).r);
    let c = vec2<i32>(x >> 1u, i32(yuv.size.y) + (y >> yuv.size.w));
    let cb = (i32(textureLoad(src, c, 0).r) << 3u) - 1024;
    let cr = (i32(textureLoad(src, c + vec2<i32>(i32(yuv.size.z), 0), 0).r) << 3u) - 1024;
    let yy = mulhi((luma << 3u) - yuv.k2.y, yuv.k.x);
    let r = yy + mulhi(cr, yuv.k.y);
    let g = yy + mulhi(cb, yuv.k.w) + mulhi(cr, yuv.k2.x);
    let b = yy + mulhi(cb, yuv.k.z);
    return vec4<u32>(vec3<u32>(clamp(vec3<i32>(r, g, b), vec3<i32>(0), vec3<i32>(255))), 255u);
}

fn src_size() -> vec2<i32> {
    return vec2<i32>(yuv.size.xy);
}

// The planes as a picture of their own.
@fragment
fn fs_yuv(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<u32> {
    return texel(i32(pos.x), i32(pos.y));
}
