// CRT post-process shader.
//
// Samples the tiny-skia frame texture and applies authentic CRT effects:
// subtle barrel distortion, scanlines, phosphor glow (cheap neighbor bloom),
// and a vignette. A fullscreen triangle provides the UVs.

struct Params {
    resolution: vec2<f32>,
    time: f32,
    scanlines: f32, // 1.0 = on, 0.0 = off
    brightness: f32,
    quality: f32,
    padding: vec2<f32>,
};

@group(0) @binding(0) var frame_tex: texture_2d<f32>;
@group(0) @binding(1) var frame_sampler: sampler;
@group(0) @binding(2) var<uniform> params: Params;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    // Fullscreen triangle.
    var out: VsOut;
    let x = f32((vid << 1u) & 2u);
    let y = f32(vid & 2u);
    out.uv = vec2<f32>(x, y);
    out.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    return out;
}

fn barrel(uv: vec2<f32>) -> vec2<f32> {
    // Very mild barrel distortion — just enough to suggest curved glass without
    // bending text noticeably.
    let c = uv * 2.0 - 1.0;
    let r2 = dot(c, c);
    let k = 0.0016;
    let d = c * (1.0 + k * r2);
    return d * 0.5 + 0.5;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = barrel(in.uv);

    // Outside the tube -> black.
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    let texel = 1.0 / params.resolution;

    // Sharp sample with only a whisper of phosphor glow so text stays crisp.
    var color = textureSample(frame_tex, frame_sampler, uv).rgb * 0.9;
    let glow = 0.0125 + params.quality * 0.0125;
    color += textureSample(frame_tex, frame_sampler, uv + vec2<f32>(texel.x, 0.0)).rgb * glow;
    color += textureSample(frame_tex, frame_sampler, uv - vec2<f32>(texel.x, 0.0)).rgb * glow;
    color += textureSample(frame_tex, frame_sampler, uv + vec2<f32>(0.0, texel.y)).rgb * glow;
    color += textureSample(frame_tex, frame_sampler, uv - vec2<f32>(0.0, texel.y)).rgb * glow;

    // Scanlines / grille: very subtle so readability is preserved.
    if (params.scanlines > 0.5) {
        let line = sin(uv.y * params.resolution.y * 3.14159);
        let scan = 0.97 + 0.03 * line * line;
        color *= scan;

        let mask = 0.98 + 0.02 * cos(uv.x * params.resolution.x * 3.14159 * 2.0);
        color *= mask;
    }

    // Faint vignette.
    let vc = in.uv * 2.0 - 1.0;
    let vig = clamp(1.0 - 0.06 * dot(vc, vc), 0.0, 1.0);
    color *= vig;


    return vec4<f32>(color * params.brightness, 1.0);
}
