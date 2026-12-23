// Slice visibility rows (see `slice_rows.rs`): for each row, from its origin in the plane,
// the distance to the first cross-section in each of its directions, and which body's.
// One thread per direction, one row per workgroup row.

/// `GpuRowJob` in `slice_rows.rs`: one row to build.
struct RowJob {
    origin: vec2<f32>,
    /// Farther than this, nothing matters: what is hit beyond it is stored as a miss.
    range: f32,
    /// Index of its first direction in `rows`.
    first: u32,
    /// Its directions, evenly around the circle, the first along +x.
    directions: u32,
    /// How many of `parts` are this frame's: the buffer can hold stale ones past them.
    part_count: u32,
    /// The occluder id of the body it shines out of, whose parts don't block it; 0 for none.
    within: u32,
}

/// `GpuSectionPart` in `slice_rows.rs`: one convex part of a body's cross-section.
struct SectionPart {
    center: vec2<f32>,
    /// Farthest vertex from `center`.
    radius: f32,
    first_vertex: u32,
    vertex_count: u32,
    /// The body's occluder id (`OccluderId`), never 0.
    occluder: u32,
}

@group(0) @binding(0) var<storage, read> jobs: array<RowJob>;
@group(0) @binding(1) var<storage, read> parts: array<SectionPart>;
@group(0) @binding(2) var<storage, read> vertices: array<vec2<f32>>;
// x = distance (m) to the first cross-section, y = its occluder id (0: none within range).
@group(0) @binding(3) var<storage, read_write> rows: array<vec2<f32>>;

const TAU: f32 = 6.28318530718;

/// Distance along the ray from `origin` in `direction` to the segment `a`–`b`, or `miss`.
fn hit_segment(origin: vec2<f32>, direction: vec2<f32>, a: vec2<f32>, b: vec2<f32>, miss: f32) -> f32 {
    let edge = b - a;
    let denominator = direction.x * edge.y - direction.y * edge.x;
    if abs(denominator) < 1e-9 {
        return miss;
    }
    let to_a = a - origin;
    let along_ray = (to_a.x * edge.y - to_a.y * edge.x) / denominator;
    let along_edge = (to_a.x * direction.y - to_a.y * direction.x) / denominator;
    if along_ray < 0.0 || along_edge < 0.0 || along_edge > 1.0 {
        return miss;
    }
    return along_ray;
}

@compute @workgroup_size(64, 1, 1)
fn build_rows(@builtin(global_invocation_id) id: vec3<u32>) {
    let job = jobs[id.y];
    let index = id.x;
    if index >= job.directions {
        return;
    }
    let angle = (f32(index) + 0.5) / f32(job.directions) * TAU;
    let direction = vec2(cos(angle), sin(angle));
    var nearest = job.range;
    var occluder = 0u;
    for (var i = 0u; i < job.part_count; i++) {
        let part = parts[i];
        if part.occluder == job.within {
            continue;
        }
        // Skip parts the ray can't reach before what it already hit: behind it, beside it
        // or farther away.
        let to_center = part.center - job.origin;
        let along = dot(to_center, direction);
        let across = to_center.x * direction.y - to_center.y * direction.x;
        if along + part.radius < 0.0 || abs(across) > part.radius || along - part.radius > nearest {
            continue;
        }
        for (var k = 0u; k < part.vertex_count; k++) {
            let a = vertices[part.first_vertex + k];
            let b = vertices[part.first_vertex + (k + 1u) % part.vertex_count];
            let distance = hit_segment(job.origin, direction, a, b, nearest);
            if distance < nearest {
                nearest = distance;
                occluder = part.occluder;
            }
        }
    }
    rows[job.first + index] = vec2(nearest, f32(occluder));
}
