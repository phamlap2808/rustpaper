// rustpaper sample wallpaper: starfield.
// Hash-placed stars on drifting grids with per-star twinkle.
// Uniforms are fixed by rustpaper: `time` (seconds since start) and
// `resolution` (drawable size in pixels).

struct Uniforms {
    time: f32,
    resolution: vec2<f32>,
}

@group(0) @binding(0) var<uniform> uniforms: Uniforms;

fn hash21(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453123);
}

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

    // Night-sky gradient.
    var color = mix(
        vec3<f32>(0.01, 0.01, 0.04),
        vec3<f32>(0.05, 0.02, 0.12),
        uv.y,
    );

    // Three star layers, each on its own slowly drifting grid.
    for (var layer: i32 = 0; layer < 3; layer = layer + 1) {
        let fi = f32(layer);
        let scale = 20.0 + fi * 18.0;
        let drift = vec2<f32>(t * (0.02 + fi * 0.01), t * 0.005 * fi);
        let cell = floor((uv + drift) * scale);
        let h = hash21(cell + vec2<f32>(fi * 100.0, fi * 37.0));

        if h > 0.90 {
            // Sub-cell position of this star, back in screen pixels.
            let jitter = vec2<f32>(hash21(cell + 1.0), hash21(cell + 2.0));
            let star_px = ((cell + jitter) / scale - drift) * uniforms.resolution;
            let d = length(frag_coord.xy - star_px);

            let twinkle = 0.6 + 0.4 * sin(t * (2.0 + h * 6.0) + h * 40.0);
            let radius = (1.0 + fi) * twinkle;
            let glow = smoothstep(radius * 2.5, 0.0, d);
            color = color + vec3<f32>(glow * twinkle);
        }
    }

    return vec4<f32>(color, 1.0);
}