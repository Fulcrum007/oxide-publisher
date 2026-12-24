//! Small deterministic vector-path warps. Paths are normalized polygons; edges are subdivided
//! before warping so corners can bend smoothly without adding a Bezier model.

use crate::model::{PathNode, VectorPath};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WarpMode {
    #[default]
    Wave,
    Arc,
}

fn subdivide(path: &VectorPath, subdivisions: usize) -> Vec<PathNode> {
    if path.nodes.len() < 2 {
        return path.nodes.clone();
    }
    let subdivisions = subdivisions.clamp(1, 32);
    let count = path.nodes.len();
    let segments = if path.closed { count } else { count - 1 };
    let mut points = Vec::with_capacity(segments * subdivisions + 1);
    for segment in 0..segments {
        let a = path.nodes[segment];
        let b = path.nodes[(segment + 1) % count];
        for step in 0..subdivisions {
            let t = step as f32 / subdivisions as f32;
            points.push(PathNode {
                x: a.x + (b.x - a.x) * t,
                y: a.y + (b.y - a.y) * t,
            });
        }
    }
    if !path.closed {
        if let Some(last) = path.nodes.last() {
            points.push(*last);
        }
    }
    points
}

/// Warp a normalized path. `amount` is the displacement as a fraction of the element height;
/// `frequency` is only used by Wave.
pub fn warp_path(
    path: &VectorPath,
    mode: WarpMode,
    amount: f32,
    frequency: f32,
    subdivisions: usize,
) -> VectorPath {
    let amount = if amount.is_finite() {
        amount.clamp(-0.5_f32, 0.5_f32)
    } else {
        0.0_f32
    };
    let frequency = if frequency.is_finite() {
        frequency.clamp(0.1_f32, 8.0_f32)
    } else {
        1.0_f32
    };
    let nodes = subdivide(path, subdivisions)
        .into_iter()
        .map(|point| {
            let phase = match mode {
                WarpMode::Wave => (std::f32::consts::TAU * frequency * point.x).sin(),
                WarpMode::Arc => (std::f32::consts::PI * point.x).sin(),
            };
            let y = match mode {
                WarpMode::Wave => point.y + amount * phase,
                WarpMode::Arc => point.y - amount * phase,
            };
            PathNode {
                x: point.x.clamp(0.0_f32, 1.0_f32),
                y: y.clamp(0.0_f32, 1.0_f32),
            }
        })
        .collect();
    VectorPath {
        nodes,
        closed: path.closed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rectangle() -> VectorPath {
        VectorPath {
            nodes: vec![
                PathNode { x: 0.0, y: 0.0 },
                PathNode { x: 1.0, y: 0.0 },
                PathNode { x: 1.0, y: 1.0 },
                PathNode { x: 0.0, y: 1.0 },
            ],
            closed: true,
        }
    }

    #[test]
    fn wave_subdivides_and_moves_midpoints() {
        let warped = warp_path(&rectangle(), WarpMode::Wave, 0.1, 1.0, 4);
        assert!(warped.nodes.len() > 4);
        assert!(warped.closed);
        assert!(
            warped
                .nodes
                .iter()
                .any(|node| (node.y - 0.1_f32).abs() < 0.02_f32),
            "expected a wave crest"
        );
        assert!(warped
            .nodes
            .iter()
            .all(|node| (0.0..=1.0).contains(&node.x) && (0.0..=1.0).contains(&node.y)));
    }

    #[test]
    fn arc_moves_top_edge_without_changing_x() {
        let warped = warp_path(&rectangle(), WarpMode::Arc, 0.2, 1.0, 4);
        assert!(warped.nodes.len() > 4);
        let x_values: Vec<f32> = warped.nodes.iter().map(|node| node.x).collect();
        assert!(x_values.iter().any(|x| (*x - 0.5_f32).abs() < 0.001_f32));
        assert!(warped
            .nodes
            .iter()
            .any(|node| node.x == 0.0_f32 && node.y == 0.0_f32));
    }
}
