// Reusable byte-color composition of UQM-style packed layers. One invocation writes one
// destination texel of an `rgba8unorm` storage texture from an ordered list of layers packed
// as 0xRRGGBBAA words. Values stay integer bytes end to end: no sRGB transfer, no hardware
// blending, and the composition below is the only mix.
//
// Layer records are plain u32 fields, three `vec4<u32>` rows per layer, laid out as:
//   [kind, offset, width, height, x0, y0, x1, y1,
//    opacity, has_alpha, packed_fade, unused]
// `kind` selects the source sampling path: 0 is a byte layer (alpha from the word), 1 uses
// `packed_fade` with source alpha forced opaque. The records buffer must hold 48 bytes per
// layer; the storage array is declared at runtime size, so the layer count from the uniform
// decides the real extent.
//
// Coordinates: `(x0, y0)` is the layer's clip rectangle top-left and `(x1, y1)` is exclusive.
// Clip coordinates stay absolute (destination) coordinates, not layer-local; the source word
// is addressed as `offset + row * width + p.x`, i.e. the flipped destination row indexes the
// source rows directly. `offset` indexes the first source word and each source row is
// `width` words, top-first. The destination logical bounds and the layer count arrive
// in the uniform.
//
// Per layer the effective alpha is `source.a * opacity / 255` (integer). `kind == 1` is the
// fade path: the fade is a full frame, so the source word comes from `packed_fade` and
// `opacity` itself is the fade weight.
// Each channel composites with integer truncation, `(s * a + d * (255 - a)) / 255`,
// including the alpha channel.
//
// The `bottom_first` flag in the uniform `w` field addresses rows from the bottom when set,
// for a surface whose first stored row is the displayed bottom row. It flips only the source
// row lookup; the destination write always uses the unflipped `p.y`.
struct Params {
    // x: logical destination width in texels, y: height, z: layer count, w: flags (bottom_first).
    params: vec4<u32>,
};

// Bindings at module scope, as WGSL requires.
@group(0) @binding(0) var<storage, read> words: array<u32>;
@group(0) @binding(1) var<storage, read> layers: array<vec4<u32>>;
@group(0) @binding(2) var<uniform> params: Params;
@group(0) @binding(3) var destination: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8, 1)
fn compose(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    let p = vec2<u32>(group.x * 8u + local.x, group.y * 8u + local.y);
    let width = params.params.x;
    let height = params.params.y;
    if p.x >= width || p.y >= height {
        return;
    }
    // The caller declares row order via the uniform flag; the default path addresses top-first.
    let bottom_first = (params.params.w != 0u);
    let row = select(p.y, height - 1u - p.y, bottom_first);

    // Opaque black destination with alpha = 255.
    var d = vec4<u32>(0u, 0u, 0u, 255u);
    let count = params.params.z;
    for (var i = 0u; i < count; i = i + 1u) {
        let row0 = layers[i * 3u];
        let row1 = layers[i * 3u + 1u];
        let row2 = layers[i * 3u + 2u];
        let kind = row0.x;
        let opacity = row2.x;
        if opacity == 0u {
            continue;
        }
        var word = row2.z;
        if kind == 0u {
            let lw = row0.z;
            let lh = row0.w;
            if p.x < row1.x || p.x >= row1.z || row < row1.y || row >= row1.w
                || p.x >= lw || row >= lh {
                continue;
            }
            let index = row0.y + row * lw + p.x;
            if index >= arrayLength(&words) {
                continue;
            }
            word = words[index];
        } else if kind != 1u {
            continue;
        }
        var s = vec4<u32>(word >> 24u, (word >> 16u) & 255u, (word >> 8u) & 255u, word & 255u);
        // Kind 1 takes the packed_fade path: the fade is a full frame, so the stored alpha is
        // forced opaque and the blend uses the per-layer opacity as the fade weight.
        if kind == 1u || row2.y == 0u {
            s.w = 255u;
        }
        let a = s.w;
        let alpha = (a * opacity) / 255u;
        d = (s * alpha + d * (255u - alpha)) / 255u;
    }
    textureStore(destination, vec2<i32>(vec2<u32>(p.x, p.y)), vec4<f32>(d) / 255.0);
}