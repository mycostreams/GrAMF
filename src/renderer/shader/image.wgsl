// Image chunks under the graph: one quad per chunk, placed in volume µm and moved into store µm.

struct Uniform {
    mvp: mat4x4<f32>,
    // store_to_volume: cos, sin, tx, ty (P' = R P + t)
    rigid: vec4<f32>,
    // x, y: grey values drawn black and white (0-1); z: opacity
    style: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniform;
@group(1) @binding(0) var chunk: texture_2d<f32>;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) texel: vec2<f32>,
};

@vertex
fn vertex_main(
    @builtin(vertex_index) vi: u32,
    @location(0) um: vec4<f32>,
    @location(1) texels: vec4<f32>,
) -> VertexOutput {
    let corner = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
    let d = mix(um.xy, um.zw, corner) - u.rigid.zw;
    let c = u.rigid.x;
    let s = u.rigid.y;
    var out: VertexOutput;
    out.position = u.mvp * vec4<f32>(c * d.x + s * d.y, c * d.y - s * d.x, 0.0, 1.0);
    out.texel = mix(texels.xy, texels.zw, corner);
    return out;
}

// Bilinear by hand, so that 0 (no data) does not bleed into the image's edge.
@fragment
fn fragment_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = in.texel - 0.5;
    let base = floor(p);
    let f = p - base;
    let last = vec2<i32>(textureDimensions(chunk)) - 1;
    var sum = 0.0;
    var weight = 0.0;
    for (var i = 0; i < 4; i++) {
        let o = vec2<i32>(i & 1, i / 2);
        let v = textureLoad(chunk, clamp(vec2<i32>(base) + o, vec2<i32>(0), last), 0).r;
        if v > 0.0 {
            let w = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
            sum += v * w;
            weight += w;
        }
    }
    if weight < 0.5 {
        discard;
    }
    let v = clamp((sum / weight - u.style.x) / max(u.style.y - u.style.x, 0.004), 0.0, 1.0);
    return vec4<f32>(v, v, v, u.style.z);
}
