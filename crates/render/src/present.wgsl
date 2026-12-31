// Cuts the part on the screen out of the finer copy of the video memory.

@group(0) @binding(0) var<uniform> origin: vec2<u32>;
@group(0) @binding(1) var source: texture_2d<f32>;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // One triangle that covers everything.
    let at = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(at * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let at = (origin + vec2<u32>(position.xy)) % textureDimensions(source);
    return vec4<f32>(textureLoad(source, at, 0).rgb, 1.0);
}
