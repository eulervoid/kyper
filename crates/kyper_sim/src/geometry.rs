//! Small 2D geometry helpers (convex hulls now; polygon cutting and shadows later).

use bevy::math::Vec2;

/// Convex hull of a point set (Andrew's monotone chain), counter-clockwise,
/// without collinear points. Returns fewer than 3 points for degenerate input.
pub fn convex_hull(points: &[Vec2]) -> Vec<Vec2> {
    let mut pts: Vec<Vec2> = points.to_vec();
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }

    let cross = |o: Vec2, a: Vec2, b: Vec2| (a - o).perp_dot(b - o);
    let mut hull: Vec<Vec2> = Vec::with_capacity(pts.len() * 2);

    // Lower hull, then upper hull.
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &Vec2>> = if pass == 0 {
            Box::new(pts.iter())
        } else {
            Box::new(pts.iter().rev())
        };
        for &p in iter {
            while hull.len() >= start + 2
                && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
            {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop(); // last point is the first point of the other half
    }
    hull
}

/// Signed area of a polygon (positive for counter-clockwise).
pub fn polygon_area(poly: &[Vec2]) -> f32 {
    let n = poly.len();
    (0..n)
        .map(|i| poly[i].perp_dot(poly[(i + 1) % n]))
        .sum::<f32>()
        * 0.5
}

/// Area-weighted centroid of a simple polygon.
pub fn polygon_centroid(poly: &[Vec2]) -> Vec2 {
    let n = poly.len();
    let area = polygon_area(poly);
    if area.abs() < f32::EPSILON {
        return poly.iter().copied().sum::<Vec2>() / n.max(1) as f32;
    }
    let mut c = Vec2::ZERO;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        c += (a + b) * a.perp_dot(b);
    }
    c / (6.0 * area)
}

/// Distance from `point` to the nearest edge of the polygon `outline`.
pub fn polygon_distance(outline: &[Vec2], point: Vec2) -> f32 {
    (0..outline.len())
        .map(|i| {
            let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
            let along = (point - a).dot(b - a) / (b - a).length_squared().max(1e-12);
            point.distance(a.lerp(b, along.clamp(0.0, 1.0)))
        })
        .fold(f32::INFINITY, f32::min)
}

/// Distance from `point` to the convex, counter-clockwise polygon `outline`: 0 inside.
pub fn convex_distance(outline: &[Vec2], point: Vec2) -> f32 {
    let inside = (0..outline.len()).all(|i| {
        let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
        (b - a).perp_dot(point - a) >= 0.0
    });
    if inside {
        0.0
    } else {
        polygon_distance(outline, point)
    }
}

/// Clip a convex polygon to the half-plane `(p - point) · normal >= 0`.
/// The result is convex and counter-clockwise (or has fewer than 3 points if empty).
pub fn clip_half_plane(poly: &[Vec2], point: Vec2, normal: Vec2) -> Vec<Vec2> {
    let n = poly.len();
    let mut out = Vec::with_capacity(n + 1);
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let (da, db) = ((a - point).dot(normal), (b - point).dot(normal));
        if da >= 0.0 {
            out.push(a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            out.push(a + (b - a) * (da / (da - db)));
        }
    }
    // Re-hull to drop duplicate/collinear points created by the cut.
    convex_hull(&out)
}

/// Minimum width of a convex polygon: the narrowest gap between two parallel lines that
/// enclose it. For a convex polygon one of the lines always lies along an edge.
pub fn polygon_width(poly: &[Vec2]) -> f32 {
    let n = poly.len();
    (0..n)
        .filter_map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            let normal = (b - a).perp().try_normalize()?;
            poly.iter()
                .map(|&p| (p - a).dot(normal).abs())
                .reduce(f32::max)
        })
        .reduce(f32::min)
        .unwrap_or(0.0)
}

/// The point on the outline of a convex counter-clockwise polygon nearest to `point`, and
/// the outward surface normal there. Near a corner the normal is the bisector of the two
/// edges, so a cut along the surface takes the corner off.
pub fn nearest_surface(poly: &[Vec2], point: Vec2) -> Option<(Vec2, Vec2)> {
    /// Share of an edge at either end that counts as its corner.
    const CORNER: f32 = 0.05;
    let n = poly.len();
    let outward = |i: usize| -> Vec2 { -(poly[(i + 1) % n] - poly[i]).perp().normalize_or_zero() };
    let (edge, along) = (0..n)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            let along =
                ((point - a).dot(b - a) / (b - a).length_squared().max(1e-12)).clamp(0.0, 1.0);
            (i, along, (a + (b - a) * along).distance_squared(point))
        })
        .min_by(|x, y| x.2.total_cmp(&y.2))
        .map(|(i, along, _)| (i, along))?;
    let nearest = poly[edge].lerp(poly[(edge + 1) % n], along);
    let normal = if along < CORNER {
        outward(edge) + outward((edge + n - 1) % n)
    } else if along > 1.0 - CORNER {
        outward(edge) + outward((edge + 1) % n)
    } else {
        outward(edge)
    };
    Some((nearest, normal.try_normalize()?))
}

/// Whether a polygon is convex and counter-clockwise (no reflex corners).
pub fn is_convex(poly: &[Vec2]) -> bool {
    let n = poly.len();
    n >= 3
        && (0..n).all(|i| {
            (poly[(i + 1) % n] - poly[i]).perp_dot(poly[(i + 2) % n] - poly[(i + 1) % n]) >= -1e-5
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_surface_on_an_edge_and_at_a_corner() {
        let square = convex_hull(&[
            Vec2::new(-1.0, -1.0),
            Vec2::new(1.0, -1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(-1.0, 1.0),
        ]);
        let (nearest, normal) = nearest_surface(&square, Vec2::new(0.2, 1.3)).unwrap();
        assert!(nearest.distance(Vec2::new(0.2, 1.0)) < 1e-6);
        assert!(normal.distance(Vec2::Y) < 1e-6);
        let (_, corner) = nearest_surface(&square, Vec2::new(1.2, 1.2)).unwrap();
        assert!(corner.distance(Vec2::ONE.normalize()) < 1e-5);
    }

    #[test]
    fn hull_of_square_with_interior_point() {
        let pts = [
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(0.0, 1.0),
            Vec2::new(0.5, 0.5),
            Vec2::new(0.5, 0.0), // collinear
        ];
        let hull = convex_hull(&pts);
        assert_eq!(hull.len(), 4);
        assert!((polygon_area(&hull) - 1.0).abs() < 1e-6);
        assert!(polygon_centroid(&hull).distance(Vec2::splat(0.5)) < 1e-6);
    }

    #[test]
    fn clipping_splits_area() {
        let square = convex_hull(&[
            Vec2::new(-1.0, -1.0),
            Vec2::new(1.0, -1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(-1.0, 1.0),
        ]);
        let (p, n) = (Vec2::new(0.3, 0.0), Vec2::new(1.0, 0.2).normalize());
        let a = clip_half_plane(&square, p, n);
        let b = clip_half_plane(&square, p, -n);
        let total = polygon_area(&a) + polygon_area(&b);
        assert!(
            (total - 4.0).abs() < 1e-4,
            "areas should add up, got {total}"
        );
        assert!(polygon_area(&a) > 0.0 && polygon_area(&b) > 0.0);
    }

    #[test]
    fn width_of_a_rectangle_is_its_short_side() {
        let rectangle = convex_hull(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(4.0, 0.5),
            Vec2::new(0.0, 0.5),
        ]);
        assert!((polygon_width(&rectangle) - 0.5).abs() < 1e-6);
        let rotated: Vec<Vec2> = rectangle
            .iter()
            .map(|&p| Vec2::from_angle(0.7).rotate(p))
            .collect();
        assert!((polygon_width(&rotated) - 0.5).abs() < 1e-5);
    }
}
