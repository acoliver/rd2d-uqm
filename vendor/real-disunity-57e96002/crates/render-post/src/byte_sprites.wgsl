// Private ABI: four little-endian u32 params and nine little-endian u32s per record.
// Offsets and strides address words, not bytes. Rust validates the source spans and
// intersects every clip with the destination before uploading records.
struct Params {
    width: u32,
    height: u32,
    stamp_count: u32,
    padding: u32,
};

struct StampRecord {
    source_start: u32,
    source_stride: u32,
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
    // 0 = opaque RGBx, 1 = keyed RGBx, 2 = indexed (key 256 means no key).
    kind: u32,
    key: u32,
    palette_offset: u32,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read_write> destination_words: array<u32>;
@group(0) @binding(2) var<storage, read> records: array<StampRecord>;
@group(0) @binding(3) var<storage, read> source_words: array<u32>;

@compute @workgroup_size(8, 8, 1)
fn stamp(@builtin(global_invocation_id) pixel: vec3<u32>) {
    if pixel.x >= params.width || pixel.y >= params.height {
        return;
    }
    var word = 0u;
    var written = false;
    for (var i = 0u; i < params.stamp_count; i += 1u) {
        let record = records[i];
        if pixel.x < record.left || pixel.x >= record.right ||
           pixel.y < record.top || pixel.y >= record.bottom {
            continue;
        }
        let source_index = record.source_start + (pixel.y - record.top) * record.source_stride +
            (pixel.x - record.left);
        let candidate = source_words[source_index];
        if record.kind == 2u {
            let index = candidate & 0xffu;
            if index == record.key {
                continue;
            }
            word = source_words[record.palette_offset + index] & 0xffffff00u;
        } else if record.kind == 1u {
            if candidate == record.key {
                continue;
            }
            word = candidate & 0xffffff00u;
        } else {
            word = candidate;
        }
        written = true;
    }
    if written {
        destination_words[pixel.y * params.width + pixel.x] = word;
    }
}
