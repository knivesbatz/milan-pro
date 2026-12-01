// The draw's source as composite.wgsl reads it: an RGBA picture (Rgba8Uint). GPU upload: yuv.wgsl reads planes instead.

fn texel(x: i32, y: i32) -> vec4<u32> {
    return textureLoad(src, vec2<i32>(x, y), 0);
}

fn src_size() -> vec2<i32> {
    return vec2<i32>(textureDimensions(src));
}
