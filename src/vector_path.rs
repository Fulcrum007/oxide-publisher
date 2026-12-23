//! Editable polygon paths, shape-to-path conversion, and boolean operations.

use crate::model::{ElementPayload, LayoutElement, PathNode, ShapeKind, VectorPath};
use eframe::egui::{pos2, Pos2, Rect};
use geo::{BooleanOps, LineString, Polygon};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathBooleanOp {
    Union,
    Intersect,
    Subtract,
}

impl PathBooleanOp {
    pub fn label(self) -> &'static str {
        match self {
            Self::Union => "Unite",
            Self::Intersect => "Intersect",
            Self::Subtract => "Subtract",
        }
    }
}

#[derive(Clone, Debug)]
pub struct PathBooleanResult {
    pub nodes: Vec<PathNode>,
    pub bounds: Rect,
    pub simplified: bool,
}

fn star_nodes(points: usize, inner_ratio: f32) -> Vec<PathNode> {
    let mut nodes = Vec::with_capacity(points * 2);
    let count = points * 2;
    for index in 0..count {
        let angle =
            -std::f32::consts::FRAC_PI_2 + index as f32 * std::f32::consts::TAU / count as f32;
        let radius = if index % 2 == 0 {
            0.5_f32
        } else {
            inner_ratio * 0.5_f32
        };
        nodes.push(PathNode {
            x: 0.5_f32 + angle.cos() * radius * 0.96_f32,
            y: 0.5_f32 + angle.sin() * radius * 0.96_f32,
        });
    }
    nodes
}

fn regular_polygon_nodes(sides: usize) -> Vec<PathNode> {
    let mut nodes = Vec::with_capacity(sides);
    for index in 0..sides {
        let angle =
            -std::f32::consts::FRAC_PI_2 + index as f32 * std::f32::consts::TAU / sides as f32;
        nodes.push(PathNode {
            x: 0.5_f32 + angle.cos() * 0.5_f32,
            y: 0.5_f32 + angle.sin() * 0.5_f32,
        });
    }
    nodes
}

/// Return a closed normalized polygon for shape kinds that can be converted losslessly (or
/// intentionally approximately, such as rounded corners and ellipse sampling).
pub fn shape_local_polygon(kind: ShapeKind) -> Option<Vec<PathNode>> {
    let nodes = match kind {
        ShapeKind::Rectangle { .. } | ShapeKind::RoundedRect { .. } => vec![
            PathNode {
                x: 0.0_f32,
                y: 0.0_f32,
            },
            PathNode {
                x: 1.0_f32,
                y: 0.0_f32,
            },
            PathNode {
                x: 1.0_f32,
                y: 1.0_f32,
            },
            PathNode {
                x: 0.0_f32,
                y: 1.0_f32,
            },
        ],
        ShapeKind::Ellipse | ShapeKind::Circle => {
            let mut points = Vec::with_capacity(64);
            for index in 0..64 {
                let angle = index as f32 * std::f32::consts::TAU / 64.0_f32;
                points.push(PathNode {
                    x: 0.5_f32 + angle.cos() * 0.5_f32,
                    y: 0.5_f32 + angle.sin() * 0.5_f32,
                });
            }
            points
        }
        ShapeKind::Triangle => vec![
            PathNode {
                x: 0.5_f32,
                y: 0.0_f32,
            },
            PathNode {
                x: 1.0_f32,
                y: 1.0_f32,
            },
            PathNode {
                x: 0.0_f32,
                y: 1.0_f32,
            },
        ],
        ShapeKind::RightTriangle => vec![
            PathNode {
                x: 0.0_f32,
                y: 0.0_f32,
            },
            PathNode {
                x: 1.0_f32,
                y: 1.0_f32,
            },
            PathNode {
                x: 0.0_f32,
                y: 1.0_f32,
            },
        ],
        ShapeKind::Diamond => vec![
            PathNode {
                x: 0.5_f32,
                y: 0.0_f32,
            },
            PathNode {
                x: 1.0_f32,
                y: 0.5_f32,
            },
            PathNode {
                x: 0.5_f32,
                y: 1.0_f32,
            },
            PathNode {
                x: 0.0_f32,
                y: 0.5_f32,
            },
        ],
        ShapeKind::Star4 => star_nodes(4, 0.42_f32),
        ShapeKind::Star5 => star_nodes(5, 0.42_f32),
        ShapeKind::Star6 => star_nodes(6, 0.45_f32),
        ShapeKind::Hexagon => regular_polygon_nodes(6),
        ShapeKind::Octagon => regular_polygon_nodes(8),
        ShapeKind::Parallelogram => vec![
            PathNode {
                x: 0.2_f32,
                y: 0.0_f32,
            },
            PathNode {
                x: 1.0_f32,
                y: 0.0_f32,
            },
            PathNode {
                x: 0.8_f32,
                y: 1.0_f32,
            },
            PathNode {
                x: 0.0_f32,
                y: 1.0_f32,
            },
        ],
        ShapeKind::Trapezoid => vec![
            PathNode {
                x: 0.2_f32,
                y: 0.0_f32,
            },
            PathNode {
                x: 0.8_f32,
                y: 0.0_f32,
            },
            PathNode {
                x: 1.0_f32,
                y: 1.0_f32,
            },
            PathNode {
                x: 0.0_f32,
                y: 1.0_f32,
            },
        ],
        ShapeKind::Cross => vec![
            PathNode {
                x: 0.33_f32,
                y: 0.0_f32,
            },
            PathNode {
                x: 0.67_f32,
                y: 0.0_f32,
            },
            PathNode {
                x: 0.67_f32,
                y: 0.33_f32,
            },
            PathNode {
                x: 1.0_f32,
                y: 0.33_f32,
            },
            PathNode {
                x: 1.0_f32,
                y: 0.67_f32,
            },
            PathNode {
                x: 0.67_f32,
                y: 0.67_f32,
            },
            PathNode {
                x: 0.67_f32,
                y: 1.0_f32,
            },
            PathNode {
                x: 0.33_f32,
                y: 1.0_f32,
            },
            PathNode {
                x: 0.33_f32,
                y: 0.67_f32,
            },
            PathNode {
                x: 0.0_f32,
                y: 0.67_f32,
            },
            PathNode {
                x: 0.0_f32,
                y: 0.33_f32,
            },
            PathNode {
                x: 0.33_f32,
                y: 0.33_f32,
            },
        ],
        _ => return None,
    };
    Some(nodes)
}

/// Convert a supported geometric shape in place. The host element keeps its fill/stroke/shadow
/// and becomes an editable path.
pub fn convert_shape_to_path(elem: &mut LayoutElement) -> bool {
    if elem.vector_path.is_some() || elem.smart_connector.is_some() {
        return false;
    }
    let ElementPayload::Shape { kind, .. } = &elem.payload else {
        return false;
    };
    let Some(nodes) = shape_local_polygon(*kind) else {
        return false;
    };
    elem.vector_path = Some(VectorPath {
        nodes,
        closed: true,
    });
    true
}

fn rotate_local(elem: &LayoutElement, x: f32, y: f32) -> Pos2 {
    let rect = elem.rect();
    let center = rect.center();
    let rad = elem.rotation_deg.to_radians();
    let (sin, cos) = rad.sin_cos();
    let dx = x - center.x;
    let dy = y - center.y;
    pos2(
        center.x + dx * cos - dy * sin,
        center.y + dx * sin + dy * cos,
    )
}

/// Resolve an element's closed polygon in page coordinates.
pub fn element_page_polygon(elem: &LayoutElement) -> Option<Vec<Pos2>> {
    let nodes = if let Some(path) = &elem.vector_path {
        if !path.closed || path.nodes.len() < 3 {
            return None;
        }
        &path.nodes
    } else if let ElementPayload::Shape { kind, .. } = &elem.payload {
        &shape_local_polygon(*kind)?
    } else {
        return None;
    };
    let rect = elem.rect();
    Some(
        nodes
            .iter()
            .map(|node| {
                rotate_local(
                    elem,
                    rect.left() + node.x.clamp(0.0_f32, 1.0_f32) * rect.width(),
                    rect.top() + node.y.clamp(0.0_f32, 1.0_f32) * rect.height(),
                )
            })
            .collect(),
    )
}

fn polygon_from_points(points: &[Pos2]) -> Option<Polygon<f64>> {
    if points.len() < 3 {
        return None;
    }
    let mut coords: Vec<(f64, f64)> = points
        .iter()
        .map(|point| (point.x as f64, point.y as f64))
        .collect();
    if coords.first() != coords.last() {
        coords.push(coords[0]);
    }
    Some(Polygon::new(LineString::from(coords), vec![]))
}

fn ring_area(points: &[geo::Coord<f64>]) -> f64 {
    let mut area = 0.0_f64;
    for pair in points.windows(2) {
        area += pair[0].x * pair[1].y - pair[1].x * pair[0].y;
    }
    area.abs() * 0.5_f64
}

/// Combine two closed elements. The result keeps the largest outer contour; if the true result
/// has holes or multiple disjoint islands, `simplified` is true and the caller can report it.
pub fn boolean_elements(
    left: &LayoutElement,
    right: &LayoutElement,
    op: PathBooleanOp,
) -> Option<PathBooleanResult> {
    let left_polygon = element_page_polygon(left)?;
    let right_polygon = element_page_polygon(right)?;
    let a = polygon_from_points(&left_polygon)?;
    let b = polygon_from_points(&right_polygon)?;
    let result = match op {
        PathBooleanOp::Union => a.union(&b),
        PathBooleanOp::Intersect => a.intersection(&b),
        PathBooleanOp::Subtract => a.difference(&b),
    };
    let simplified = result.0.len() > 1
        || result
            .0
            .iter()
            .any(|polygon| !polygon.interiors().is_empty());
    let polygon = result.0.into_iter().max_by(|a, b| {
        ring_area(&a.exterior().0)
            .partial_cmp(&ring_area(&b.exterior().0))
            .unwrap_or(std::cmp::Ordering::Equal)
    })?;
    let coords = &polygon.exterior().0;
    if coords.len() < 4 {
        return None;
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for coord in coords.iter().take(coords.len() - 1) {
        min_x = min_x.min(coord.x);
        min_y = min_y.min(coord.y);
        max_x = max_x.max(coord.x);
        max_y = max_y.max(coord.y);
    }
    let width = (max_x - min_x).max(1.0_f32 as f64);
    let height = (max_y - min_y).max(1.0_f32 as f64);
    let mut nodes = Vec::with_capacity(coords.len() - 1);
    for coord in coords.iter().take(coords.len() - 1) {
        nodes.push(PathNode {
            x: ((coord.x - min_x) / width) as f32,
            y: ((coord.y - min_y) / height) as f32,
        });
    }
    Some(PathBooleanResult {
        nodes,
        bounds: Rect::from_min_size(
            pos2(min_x as f32, min_y as f32),
            eframe::egui::vec2(width as f32, height as f32),
        ),
        simplified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FillStyle, ShadowEffect, StrokeStyle};

    fn shape(kind: ShapeKind, x: f32) -> LayoutElement {
        LayoutElement {
            id: 1,
            name: "Shape".to_string(),
            x,
            y: 0.0_f32,
            width: 100.0_f32,
            height: 100.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            smart_connector: None,
            vector_path: None,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind,
                fill: FillStyle::None,
                stroke: StrokeStyle::default(),
                shadow: ShadowEffect::default(),
            },
        }
    }

    #[test]
    fn rectangle_converts_to_a_four_node_path() {
        let mut elem = shape(ShapeKind::Rectangle { corner_radius: 0.0 }, 0.0_f32);
        assert!(convert_shape_to_path(&mut elem));
        let path = elem.vector_path.expect("path");
        assert_eq!(path.nodes.len(), 4);
        assert!(path.closed);
    }

    #[test]
    fn union_and_intersection_produce_polygons() {
        let a = shape(ShapeKind::Rectangle { corner_radius: 0.0 }, 0.0_f32);
        let b = shape(ShapeKind::Rectangle { corner_radius: 0.0 }, 50.0_f32);
        let union = boolean_elements(&a, &b, PathBooleanOp::Union).expect("union");
        assert!(union.nodes.len() >= 4);
        assert!(union.bounds.width() >= 149.0_f32);
        let intersection =
            boolean_elements(&a, &b, PathBooleanOp::Intersect).expect("intersection");
        assert!(intersection.bounds.width() <= 50.1_f32);
    }

    #[test]
    fn unsupported_shapes_do_not_convert() {
        let mut elem = shape(ShapeKind::Heart, 0.0_f32);
        assert!(!convert_shape_to_path(&mut elem));
        assert!(elem.vector_path.is_none());
    }
}
