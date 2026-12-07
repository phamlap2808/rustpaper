// rustpaper sample wallpaper: waves.
// Layered traveling wave crests over a deep-sea gradient.
// Uniforms are fixed by rustpaper: `time` (seconds since start) and
// `resolution` (drawable size in pixels).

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

    // Deep-sea vertical gradient.
    var color = mix(
        vec3<f32>(0.02, 0.09, 0.20),
        vec3<f32>(0.10, 0.35, 0.55),
        uv.y,
    );

    // Three traveling crests at different speeds and amplitudes.
    let w1 = sin(uv.x * 6.0 + t * 1.1) * 0.08 + 0.30;
    let w2 = sin(uv.x * 9.0 - t * 1.7) * 0.06 + 0.55;
    let w3 = sin(uv.x * 4.0 + t * 0.6) * 0.10 + 0.78;

    color = mix(color, vec3<f32>(0.35, 0.75, 0.95), smoothstep(0.020, 0.0, abs(uv.y - w1)));
    color = mix(color, vec3<f32>(0.55, 0.85, 1.00), smoothstep(0.016, 0.0, abs(uv.y - w2)));
    color = mix(color, vec3<f32>(0.80, 0.95, 1.00), smoothstep(0.012, 0.0, abs(uv.y - w3)));

    // Faint glow beneath each crest.
    color += vec3<f32>(0.05, 0.12, 0.16) *
        (smoothstep(0.10, 0.0, abs(uv.y - w1)) +
         smoothstep(0.08, 0.0, abs(uv.y - w2)) +
         smoothstep(0.06, 0.0, abs(uv.y - w3)));

    return vec4<f32>(color, 1.0);
}