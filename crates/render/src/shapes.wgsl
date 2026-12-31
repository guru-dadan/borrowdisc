// Shapes and written pixels, drawn into the finer copy of the video memory.
// The alpha channel holds the mask bit.

const TEXTURED = 1u;
const RAW = 8u;
const DITHER = 16u;
const SET_MASK = 32u;
const SOLID_TEXELS = 64u;
const SEE_THROUGH_TEXELS = 128u;
const FROM_NATIVE = 256u;

struct Scene {
    scale: u32,
}

@group(0) @binding(0) var<uniform> scene: Scene;
@group(0) @binding(1) var native: texture_2d<u32>;

struct Input {
    @location(0) position: vec2<f32>,
    @location(1) color: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) page_clut: vec4<u32>,
    @location(4) window: u32,
    @location(5) flags: u32,
    @location(6) clip: vec4<u32>,
}

struct Varying {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) page_clut: vec4<u32>,
    @location(3) @interpolate(flat) window: u32,
    @location(4) @interpolate(flat) flags: u32,
    @location(5) @interpolate(flat) clip: vec4<u32>,
}

@vertex
fn vertex(input: Input) -> Varying {
    let size = vec2<f32>(1024.0, 512.0) * f32(scene.scale);
    let at = input.position / size * 2.0 - 1.0;
    var out: Varying;
    out.position = vec4<f32>(at.x, -at.y, 0.0, 1.0);
    out.color = input.color;
    out.uv = input.uv;
    out.page_clut = input.page_clut;
    out.window = input.window;
    out.flags = input.flags;
    out.clip = input.clip;
    return out;
}

fn load(x: u32, y: u32) -> u32 {
    return textureLoad(native, vec2<u32>(x % 1024u, y % 512u), 0).r;
}

fn texel(in: Varying) -> u32 {
    // Positions that should be whole may come out a hair below.
    let at = vec2<u32>(vec2<i32>(floor(in.uv + 0.002))) & vec2<u32>(255u);
    let mask = vec2<u32>(in.window, in.window >> 5u) & vec2<u32>(31u);
    let offset = vec2<u32>(in.window >> 10u, in.window >> 15u) & vec2<u32>(31u);
    let uv = (at & ~(mask * 8u)) | ((offset & mask) * 8u);
    let page = in.page_clut.xy;
    let clut = in.page_clut.zw;
    switch (in.flags >> 1u) & 3u {
        case 0u: {
            let word = load(page.x + uv.x / 4u, page.y + uv.y);
            return load(clut.x + ((word >> ((uv.x % 4u) * 4u)) & 15u), clut.y);
        }
        case 1u: {
            let word = load(page.x + uv.x / 2u, page.y + uv.y);
            return load(clut.x + ((word >> ((uv.x % 2u) * 8u)) & 255u), clut.y);
        }
        default: {
            return load(page.x + uv.x, page.y + uv.y);
        }
    }
}

fn five_bits(pixel: u32) -> vec3<i32> {
    return vec3<i32>(vec3<u32>(pixel, pixel >> 5u, pixel >> 10u) & vec3<u32>(31u));
}

fn shade(parts: vec3<i32>, mask: u32) -> vec4<f32> {
    let eight = parts * 8 + parts / 4;
    return vec4<f32>(vec3<f32>(eight) / 255.0, f32(mask));
}

@fragment
fn fragment(in: Varying) -> @location(0) vec4<f32> {
    let at = vec2<u32>(in.position.xy);
    if (in.flags & FROM_NATIVE) != 0u {
        let pixel = load(at.x / scene.scale, at.y / scene.scale);
        return shade(five_bits(pixel), pixel >> 15u);
    }
    if any(at < in.clip.xy) || any(at >= in.clip.zw) {
        discard;
    }

    var dither = 0;
    if (in.flags & DITHER) != 0u {
        var table = array<i32, 16>(-4, 0, -3, 1, 2, -2, 3, -1, -3, 1, -4, 0, 3, -1, 2, -2);
        // As on the console: by the real pixel this one is a part of.
        let real = (at / scene.scale) % vec2<u32>(4u);
        dither = table[real.y * 4u + real.x];
    }
    let color = vec3<i32>(floor(in.color + 0.002));
    var mask = select(0u, 1u, (in.flags & SET_MASK) != 0u);
    var parts: vec3<i32>;
    if (in.flags & TEXTURED) != 0u {
        let pixel = texel(in);
        let see_through = (pixel >> 15u) != 0u;
        if pixel == 0u
            || (see_through && (in.flags & SOLID_TEXELS) != 0u)
            || (!see_through && (in.flags & SEE_THROUGH_TEXELS) != 0u) {
            discard;
        }
        mask |= pixel >> 15u;
        parts = five_bits(pixel);
        if (in.flags & RAW) == 0u {
            let lit = (parts * color) >> vec3<u32>(4u);
            parts = clamp(lit + dither, vec3<i32>(0), vec3<i32>(255)) >> vec3<u32>(3u);
        }
    } else {
        parts = clamp(color + dither, vec3<i32>(0), vec3<i32>(255)) >> vec3<u32>(3u);
    }
    return shade(parts, mask);
}
