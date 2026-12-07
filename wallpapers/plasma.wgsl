// rustpaper sample wallpaper: plasma.
// Animated interference pattern. Uniforms are fixed by rustpaper:
// `time` (seconds since start) and `resolution` (drawable size in pixels).

struct Uniforms {
    time: f32,
    resolution: vec2<f32>,
}

@group(0) @binding(0) var<uniform> uniforms: Uniforms;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // Fullscreen triangle (no vertex buffer needed).
    let positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(positions[index], 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) frag_coord: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = frag_coord.xy / uniforms.resolution;
    let t = uniforms.time;

    // Classic plasma: sum of moving sine fields, normalized to [-1, 1].
    var v = sin(uv.x * 8.0 + t);
    v = v + sin((uv.y * 8.0 + t) * 0.7);
    v = v + sin((uv.x + uv.y) * 8.0 + t * 1.3);
    v = v + sin(length(uv - vec2<f32>(0.5)) * 16.0 - t * 2.0);
    v = v * 0.25;

    // Map the field to a cycling RGB palette.
    let color = vec3<f32>(
        0.5 + 0.5 * sin(v * 6.28318 + 0.0),
        0.5 + 0.5 * sin(v * 6.28318 + 2.09439),
        0.5 + 0.5 * sin(v * 6.28318 + 4.18879),
    );
    return vec4<f32>(color, 1.0);
}