//! Clipping masks for picture frames.
//!
//! The mask is rendered as an antialiased SVG path, then converted to an alpha-only
//! coverage mask in the displayed image's pixel space. Shapes that do not enclose an area
//! (lines, arrows, dimension lines, connectors) are rejected by [`closed_shape_outline`].

use crate::model::{rounded_rect_points, ShapeKind};
use eframe::egui;
use std::fmt::Write as _;

type Point = (f32, f32);
type CubicSegment = ((f32, f32), (f32, f32), (f32, f32), (f32, f32));

fn star_points(points: usize, inner_ratio: f32, w: f32, h: f32) -> Vec<Point> {
    let rx_out = w * 0.5_f32;
    let ry_out = h * 0.5_f32;
    let total = points * 2;
    (0..total)
        .map(|i| {
            let angle =
                i as f32 * (std::f32::consts::TAU / total as f32) - std::f32::consts::FRAC_PI_2;
            let m = if i % 2 == 0 { 1.0_f32 } else { inner_ratio };
            (angle.cos() * rx_out * m, angle.sin() * ry_out * m)
        })
        .collect()
}

fn ellipse_points(w: f32, h: f32) -> Vec<Point> {
    (0..32)
        .map(|i| {
            let angle = i as f32 * (std::f32::consts::TAU / 32.0_f32);
            (angle.cos() * w * 0.5_f32, angle.sin() * h * 0.5_f32)
        })
        .collect()
}

/// Closed outline in shape-local coordinates centered on the shape's bounding box.
pub fn closed_shape_outline(kind: ShapeKind, width: f32, height: f32) -> Option<Vec<Point>> {
    if kind.is_line_like()
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.0_f32
        || height <= 0.0_f32
    {
        return None;
    }
    let (w, h) = (width, height);
    let (hw, hh) = (w * 0.5_f32, h * 0.5_f32);
    let points = match kind {
        ShapeKind::Rectangle { corner_radius } | ShapeKind::RoundedRect { corner_radius } => {
            let radius = corner_radius.min(hw).min(hh).max(0.0_f32);
            if radius <= 0.5_f32 {
                vec![(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)]
            } else {
                let rect = egui::Rect::from_min_size(egui::pos2(-hw, -hh), egui::vec2(w, h));
                rounded_rect_points(rect, radius, &|p| p)
                    .into_iter()
                    .map(|p| (p.x, p.y))
                    .collect()
            }
        }
        ShapeKind::Ellipse | ShapeKind::Circle => ellipse_points(w, h),
        ShapeKind::Triangle => vec![(0.0, -hh), (hw, hh), (-hw, hh)],
        ShapeKind::RightTriangle => vec![(-hw, -hh), (hw, hh), (-hw, hh)],
        ShapeKind::Diamond => vec![(0.0, -hh), (hw, 0.0), (0.0, hh), (-hw, 0.0)],
        ShapeKind::Star5 => star_points(5, 0.381966_f32, w, h),
        ShapeKind::Star4 => star_points(4, 0.38_f32, w, h),
        ShapeKind::Star6 => star_points(6, 0.55_f32, w, h),
        ShapeKind::Hexagon => (0..6)
            .map(|i| {
                let angle = std::f32::consts::PI / 3.0_f32 * i as f32;
                (angle.cos() * hw, angle.sin() * hh)
            })
            .collect(),
        ShapeKind::Octagon => {
            let k = 0.29289_f32;
            vec![
                (-hw + w * k, -hh),
                (hw - w * k, -hh),
                (hw, -hh + h * k),
                (hw, hh - h * k),
                (hw - w * k, hh),
                (-hw + w * k, hh),
                (-hw, hh - h * k),
                (-hw, -hh + h * k),
            ]
        }
        ShapeKind::Heart => (0..36)
            .map(|i| {
                let t = i as f32 * (std::f32::consts::TAU / 36.0_f32);
                let raw_x = 16.0_f32 * t.sin().powi(3);
                let raw_y = -(13.0_f32 * t.cos()
                    - 5.0_f32 * (2.0_f32 * t).cos()
                    - 2.0_f32 * (3.0_f32 * t).cos()
                    - (4.0_f32 * t).cos());
                (
                    -hw + ((raw_x + 16.0_f32) / 32.0_f32) * w,
                    -hh + ((raw_y + 17.0_f32) / 29.0_f32) * h,
                )
            })
            .collect(),
        ShapeKind::Cloud => {
            let beziers: &[CubicSegment] = &[
                ((0.18, 0.82), (0.35, 0.88), (0.65, 0.88), (0.82, 0.82)),
                ((0.82, 0.82), (1.00, 0.82), (1.00, 0.52), (0.86, 0.44)),
                ((0.86, 0.44), (0.92, 0.22), (0.70, 0.16), (0.60, 0.24)),
                ((0.60, 0.24), (0.58, 0.04), (0.32, 0.04), (0.30, 0.25)),
                ((0.30, 0.25), (0.18, 0.16), (0.06, 0.32), (0.12, 0.48)),
                ((0.12, 0.48), (-0.02, 0.54), (-0.02, 0.78), (0.18, 0.82)),
            ];
            let mut pts = Vec::with_capacity(36);
            for &(p0, p1, p2, p3) in beziers {
                for s in 0..6 {
                    let t = s as f32 / 6.0_f32;
                    let omt = 1.0_f32 - t;
                    let bx = omt * omt * omt * p0.0
                        + 3.0 * omt * omt * t * p1.0
                        + 3.0 * omt * t * t * p2.0
                        + t * t * t * p3.0;
                    let by = omt * omt * omt * p0.1
                        + 3.0 * omt * omt * t * p1.1
                        + 3.0 * omt * t * t * p2.1
                        + t * t * t * p3.1;
                    pts.push((-hw + bx * w, -hh + by * h));
                }
            }
            pts
        }
        ShapeKind::Callout => {
            let by = -hh + h * 0.78_f32;
            let cr = 8.0_f32.min(h * 0.15_f32);
            vec![
                (-hw + cr, -hh),
                (hw - cr, -hh),
                (hw, -hh + cr),
                (hw, by - cr),
                (hw - cr, by),
                (-hw + w * 0.45_f32, by),
                (-hw + w * 0.18_f32, hh),
                (-hw + w * 0.28_f32, by),
                (-hw + cr, by),
                (-hw, by - cr),
                (-hw, -hh + cr),
            ]
        }
        ShapeKind::RibbonBanner => vec![
            (-hw, -hh),
            (hw, -hh),
            (hw - w * 0.08_f32, 0.0),
            (hw, hh),
            (-hw, hh),
            (-hw + w * 0.08_f32, 0.0),
        ],
        ShapeKind::Trapezoid => vec![
            (-hw + w * 0.2_f32, -hh),
            (hw - w * 0.2_f32, -hh),
            (hw, hh),
            (-hw, hh),
        ],
        ShapeKind::Parallelogram => vec![
            (-hw + w * 0.25_f32, -hh),
            (hw, -hh),
            (hw - w * 0.25_f32, hh),
            (-hw, hh),
        ],
        ShapeKind::Cross => vec![
            (-w / 6.0_f32, -hh),
            (w / 6.0_f32, -hh),
            (w / 6.0_f32, -h / 6.0_f32),
            (hw, -h / 6.0_f32),
            (hw, h / 6.0_f32),
            (w / 6.0_f32, h / 6.0_f32),
            (w / 6.0_f32, hh),
            (-w / 6.0_f32, hh),
            (-w / 6.0_f32, h / 6.0_f32),
            (-hw, h / 6.0_f32),
            (-hw, -h / 6.0_f32),
            (-w / 6.0_f32, -h / 6.0_f32),
        ],
        ShapeKind::Cylinder => {
            let rx = hw;
            let ry = (h * 0.18_f32).min(w * 0.35_f32).max(2.0_f32);
            let cy_top = -hh + ry;
            let cy_bot = hh - ry;
            let mut pts = Vec::with_capacity(34);
            pts.push((-hw, cy_top));
            pts.push((-hw, cy_bot));
            for i in 1..=15 {
                let a = i as f32 * (std::f32::consts::PI / 16.0_f32);
                pts.push((-a.cos() * rx, cy_bot + a.sin() * ry));
            }
            pts.push((hw, cy_bot));
            pts.push((hw, cy_top));
            for i in 1..=15 {
                let a = i as f32 * (std::f32::consts::PI / 16.0_f32);
                pts.push((a.cos() * rx, cy_top - a.sin() * ry));
            }
            pts
        }
        ShapeKind::Line
        | ShapeKind::Arrow
        | ShapeKind::ArrowLeft
        | ShapeKind::DoubleArrow
        | ShapeKind::DimensionLine
        | ShapeKind::OrthogonalConnector => return None,
    };
    Some(points)
}

fn rotate(x: f32, y: f32, degrees: f32) -> Point {
    let rad = degrees.to_radians();
    let (sin, cos) = rad.sin_cos();
    (x * cos - y * sin, x * sin + y * cos)
}

/// Render an antialiased coverage mask (one alpha byte per pixel) for the shape over the image.
///
/// All coordinates are in document points; the image's displayed pixels are the post-crop,
/// post-color-mode, post-flip pixels returned by [`crate::win32_media::displayed_image_rgba`].
pub fn clip_mask_alpha(
    kind: ShapeKind,
    shape_rect: [f32; 4],
    shape_rotation_deg: f32,
    image_rect: [f32; 4],
    image_rotation_deg: f32,
    image_dimensions: (usize, usize),
) -> Option<Vec<u8>> {
    let [shape_x, shape_y, shape_width, shape_height] = shape_rect;
    let [image_x, image_y, image_width, image_height] = image_rect;
    let (image_pixel_width, image_pixel_height) = image_dimensions;
    if image_width <= 0.0_f32
        || image_height <= 0.0_f32
        || image_pixel_width == 0
        || image_pixel_height == 0
    {
        return None;
    }
    let outline = closed_shape_outline(kind, shape_width, shape_height)?;
    let image_center = (
        image_x + image_width * 0.5_f32,
        image_y + image_height * 0.5_f32,
    );
    let shape_center = (
        shape_x + shape_width * 0.5_f32,
        shape_y + shape_height * 0.5_f32,
    );
    let mut path = String::new();
    for (index, (lx, ly)) in outline.iter().enumerate() {
        let (rx, ry) = rotate(*lx, *ly, shape_rotation_deg);
        let (dx, dy) = (
            shape_center.0 + rx - image_center.0,
            shape_center.1 + ry - image_center.1,
        );
        let (ix, iy) = rotate(dx, dy, -image_rotation_deg);
        let px = (ix / image_width + 0.5_f32) * image_pixel_width as f32;
        let py = (iy / image_height + 0.5_f32) * image_pixel_height as f32;
        if index == 0 {
            let _ = write!(path, "M {:.3} {:.3}", px, py);
        } else {
            let _ = write!(path, " L {:.3} {:.3}", px, py);
        }
    }
    path.push_str(" Z");
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><path d="{path}" fill="#ffffff"/></svg>"##,
        w = image_pixel_width,
        h = image_pixel_height
    );
    let (mask_w, mask_h, mask_rgba) = crate::win32_media::render_svg_to_rgba(svg.as_bytes())?;
    let mask_rgba = if mask_w == image_pixel_width && mask_h == image_pixel_height {
        mask_rgba
    } else {
        let source = image::RgbaImage::from_raw(mask_w as u32, mask_h as u32, mask_rgba)?;
        image::imageops::resize(
            &source,
            image_pixel_width as u32,
            image_pixel_height as u32,
            image::imageops::FilterType::Triangle,
        )
        .into_raw()
    };
    let alpha: Vec<u8> = mask_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[3])
        .collect();
    if alpha.iter().all(|&a| a == 0) {
        return None;
    }
    Some(alpha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_shapes_have_outlines_and_lines_do_not() {
        let closed = [
            ShapeKind::Rectangle { corner_radius: 0.0 },
            ShapeKind::RoundedRect { corner_radius: 8.0 },
            ShapeKind::Ellipse,
            ShapeKind::Circle,
            ShapeKind::Triangle,
            ShapeKind::RightTriangle,
            ShapeKind::Diamond,
            ShapeKind::Star5,
            ShapeKind::Cross,
            ShapeKind::Cylinder,
            ShapeKind::Hexagon,
            ShapeKind::Star4,
            ShapeKind::Star6,
            ShapeKind::Octagon,
            ShapeKind::Callout,
            ShapeKind::Heart,
            ShapeKind::Cloud,
            ShapeKind::RibbonBanner,
            ShapeKind::Parallelogram,
            ShapeKind::Trapezoid,
        ];
        for kind in closed {
            assert!(
                closed_shape_outline(kind, 100.0, 60.0).is_some(),
                "{kind:?}"
            );
        }
        for kind in [
            ShapeKind::Line,
            ShapeKind::Arrow,
            ShapeKind::ArrowLeft,
            ShapeKind::DoubleArrow,
            ShapeKind::DimensionLine,
            ShapeKind::OrthogonalConnector,
        ] {
            assert!(
                closed_shape_outline(kind, 100.0, 60.0).is_none(),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn mask_matches_a_centered_ellipse() {
        let mask = clip_mask_alpha(
            ShapeKind::Ellipse,
            [25.0, 25.0, 50.0, 50.0],
            0.0,
            [0.0, 0.0, 100.0, 100.0],
            0.0,
            (100, 100),
        )
        .expect("mask");
        assert_eq!(mask.len(), 100 * 100);
        assert!(mask[50 * 100 + 50] > 240);
        assert_eq!(mask[0], 0);
        assert_eq!(mask[99 * 100 + 99], 0);
    }

    #[test]
    fn mask_returns_none_when_shape_misses_image() {
        assert!(clip_mask_alpha(
            ShapeKind::Rectangle { corner_radius: 0.0 },
            [500.0, 500.0, 20.0, 20.0],
            0.0,
            [0.0, 0.0, 100.0, 100.0],
            0.0,
            (100, 100),
        )
        .is_none());
    }

    #[test]
    fn every_closed_shape_produces_a_nonempty_mask() {
        for kind in [
            ShapeKind::Rectangle { corner_radius: 0.0 },
            ShapeKind::RoundedRect {
                corner_radius: 12.0,
            },
            ShapeKind::Ellipse,
            ShapeKind::Circle,
            ShapeKind::Triangle,
            ShapeKind::RightTriangle,
            ShapeKind::Diamond,
            ShapeKind::Star5,
            ShapeKind::Cross,
            ShapeKind::Cylinder,
            ShapeKind::Hexagon,
            ShapeKind::Star4,
            ShapeKind::Star6,
            ShapeKind::Octagon,
            ShapeKind::Callout,
            ShapeKind::Heart,
            ShapeKind::Cloud,
            ShapeKind::RibbonBanner,
            ShapeKind::Parallelogram,
            ShapeKind::Trapezoid,
        ] {
            let mask = clip_mask_alpha(
                kind,
                [10.0, 10.0, 80.0, 80.0],
                0.0,
                [0.0, 0.0, 100.0, 100.0],
                0.0,
                (100, 100),
            )
            .unwrap_or_else(|| panic!("{kind:?} should produce a mask"));
            assert!(mask.iter().any(|&a| a > 0), "{kind:?}");
        }
    }
}
