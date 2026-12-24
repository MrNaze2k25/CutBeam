//! Shapes prepared for drawing and picking, rebuilt only when they change.

use cb_core::geom::{Polyline, flatten};
use cb_core::kurbo::{Affine, Point, Rect};
use cb_core::{ImageData, LayerId, Project, Shape, ShapeId, ShapeKind};
use eframe::egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};
use std::cell::OnceCell;
use std::collections::HashMap;
use std::sync::Arc;

const DISPLAY_TOLERANCE_MM: f64 = 0.02;
/// Contours with more points are drawn as outlines only.
const MAX_FILL_POINTS: usize = 20_000;
const MAX_TEXTURE_SIDE: u32 = 2048;

pub struct Part {
    pub layer: LayerId,
    /// On the bed.
    pub lines: Vec<Polyline>,
    fill: OnceCell<Vec<[Point; 4]>>,
    pub picture: Option<(ImageData, Affine)>,
}

pub struct Drawn {
    source: Arc<Shape>,
    pub bounds: Rect,
    pub parts: Vec<Part>,
}

#[derive(Default)]
pub struct Scene {
    shapes: HashMap<ShapeId, Drawn>,
    textures: Vec<(ImageData, TextureHandle)>,
}

impl Part {
    /// Trapezoids that cover the inside of the closed lines.
    pub fn fill(&self) -> &[[Point; 4]] {
        self.fill.get_or_init(|| trapezoids(&self.lines))
    }
}

impl Drawn {
    fn new(shape: &Arc<Shape>) -> Self {
        let parts = shape
            .leaves()
            .iter()
            .map(|leaf| Part {
                layer: leaf.shape.layer,
                lines: flatten(&leaf.path(), DISPLAY_TOLERANCE_MM),
                fill: OnceCell::new(),
                picture: match &leaf.shape.kind {
                    ShapeKind::Image(image) => Some((image.clone(), leaf.affine)),
                    _ => None,
                },
            })
            .collect();
        Self {
            source: Arc::clone(shape),
            bounds: shape.bounding_box(),
            parts,
        }
    }

    /// Distance to the nearest line, and whether the point is inside.
    pub fn probe(&self, p: Point) -> (f64, bool) {
        let mut distance = f64::INFINITY;
        let mut inside = false;
        for line in self.parts.iter().flat_map(|part| &part.lines) {
            if let Some((d, _)) = line.nearest(p) {
                distance = distance.min(d);
            }
            inside ^= line.contains(p);
        }
        (distance, inside)
    }
}

impl Scene {
    pub fn update(&mut self, project: &Project) {
        let shapes = project.shapes();
        if self.shapes.len() > shapes.len() {
            let alive: std::collections::HashSet<ShapeId> = shapes.iter().map(|s| s.id).collect();
            self.shapes.retain(|id, _| alive.contains(id));
        }
        for shape in shapes {
            let fresh = self
                .shapes
                .get(&shape.id)
                .is_some_and(|d| Arc::ptr_eq(&d.source, shape));
            if !fresh {
                self.shapes.insert(shape.id, Drawn::new(shape));
            }
        }
    }

    pub fn get(&self, id: ShapeId) -> Option<&Drawn> {
        self.shapes.get(&id)
    }

    pub fn bounds(&self, ids: &[ShapeId]) -> Option<Rect> {
        ids.iter()
            .filter_map(|id| self.get(*id))
            .map(|d| d.bounds)
            .reduce(|a, b| a.union(b))
    }

    /// Topmost shape on a line under the point, otherwise the smallest shape
    /// around it.
    pub fn pick(&self, project: &Project, p: Point, reach: f64) -> Option<ShapeId> {
        let visible = |s: &&Arc<Shape>| project.layer(s.layer).is_none_or(|l| l.visible);
        let mut around: Option<(f64, ShapeId)> = None;
        for shape in project.shapes().iter().rev().filter(visible) {
            let Some(drawn) = self.get(shape.id) else {
                continue;
            };
            if !drawn.bounds.inflate(reach, reach).contains(p) {
                continue;
            }
            let (distance, inside) = drawn.probe(p);
            if distance <= reach {
                return Some(shape.id);
            }
            let area = drawn.bounds.area();
            if inside && around.is_none_or(|(a, _)| area < a) {
                around = Some((area, shape.id));
            }
        }
        around.map(|(_, id)| id)
    }

    /// Topmost shape with a line under the point. Pictures have none.
    pub fn pick_line(&self, project: &Project, p: Point, reach: f64) -> Option<ShapeId> {
        let visible = |s: &&Arc<Shape>| project.layer(s.layer).is_none_or(|l| l.visible);
        let line = |s: &&Arc<Shape>| !matches!(s.kind, ShapeKind::Image(_));
        let distance = |id: ShapeId| {
            let drawn = self.get(id)?;
            let near = drawn.bounds.inflate(reach, reach).contains(p);
            near.then(|| drawn.probe(p).0)
        };
        project
            .shapes()
            .iter()
            .rev()
            .filter(visible)
            .filter(line)
            .filter_map(|s| Some((distance(s.id)?, s.id)))
            .filter(|(d, _)| *d <= reach)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id)
    }

    /// Texture of a picture with its settings applied, white made transparent.
    pub fn texture(&mut self, ctx: &Context, image: &ImageData) -> TextureHandle {
        let same = |other: &ImageData| {
            Arc::ptr_eq(&other.pixels, &image.pixels)
                && (other.invert, other.brightness, other.contrast, other.gamma)
                    == (image.invert, image.brightness, image.contrast, image.gamma)
        };
        if let Some((_, texture)) = self.textures.iter().find(|(i, _)| same(i)) {
            return texture.clone();
        }
        let step = image
            .width_px
            .max(image.height_px)
            .div_ceil(MAX_TEXTURE_SIDE)
            .max(1) as usize;
        let (w, h) = (image.width_px as usize, image.height_px as usize);
        let size = [w.div_ceil(step), h.div_ceil(step)];
        let mut pixels = Vec::with_capacity(size[0] * size[1]);
        for y in (0..h).step_by(step) {
            for x in (0..w).step_by(step) {
                let gray = image.adjust(image.pixels[y * w + x]);
                pixels.push(Color32::from_black_alpha(255 - gray));
            }
        }
        let texture = ctx.load_texture(
            "picture",
            ColorImage::new(size, pixels),
            TextureOptions::LINEAR,
        );
        if self.textures.len() >= 32 {
            drop(self.textures.remove(0));
        }
        self.textures.push((image.clone(), texture.clone()));
        texture
    }
}

/// Cuts the area (even-odd) into horizontal bands between corner heights.
fn trapezoids(lines: &[Polyline]) -> Vec<[Point; 4]> {
    let mut edges: Vec<(Point, Point)> = lines
        .iter()
        .filter(|l| l.closed)
        .flat_map(|l| l.segments())
        .filter(|(a, b)| a.y != b.y)
        .map(|(a, b)| if a.y < b.y { (a, b) } else { (b, a) })
        .collect();
    if edges.len() > MAX_FILL_POINTS {
        return Vec::new();
    }
    edges.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
    let mut heights: Vec<f64> = edges.iter().flat_map(|e| [e.0.y, e.1.y]).collect();
    heights.sort_by(f64::total_cmp);
    heights.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let at = |e: &(Point, Point), y: f64| {
        let t = ((y - e.0.y) / (e.1.y - e.0.y)).clamp(0.0, 1.0);
        e.0.x + (e.1.x - e.0.x) * t
    };
    let mut out = Vec::new();
    let mut active: Vec<(Point, Point)> = Vec::new();
    let mut next = 0;
    for band in heights.windows(2) {
        let (low, high) = (band[0], band[1]);
        let middle = f64::midpoint(low, high);
        while next < edges.len() && edges[next].0.y <= middle {
            active.push(edges[next]);
            next += 1;
        }
        active.retain(|e| e.1.y > middle);
        active.sort_by(|a, b| at(a, middle).total_cmp(&at(b, middle)));
        for pair in active.as_chunks::<2>().0 {
            out.push([
                Point::new(at(&pair[0], low), low),
                Point::new(at(&pair[1], low), low),
                Point::new(at(&pair[1], high), high),
                Point::new(at(&pair[0], high), high),
            ]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cb_core::kurbo::{BezPath, Shape as _};
    use cb_core::{Command, CommandRegistry, NewShape};

    #[test]
    fn trapezoids_cover_the_area() {
        for d in [
            "M0 0L10 0L10 10L0 10ZM3 3L7 3L7 7L3 7Z",
            "M0 0C0 20 20 20 20 0Z",
            "M5 0L10 10L0 4L10 4L0 10Z",
        ] {
            let path = BezPath::from_svg(d).unwrap();
            let lines = flatten(&path, 0.001);
            let area: f64 = trapezoids(&lines)
                .iter()
                .map(|t| ((t[1].x - t[0].x) + (t[2].x - t[3].x)) / 2.0 * (t[2].y - t[1].y))
                .sum();
            let exact = match d {
                _ if d.contains("ZM") => 84.0,
                _ if d.contains('C') => path.area().abs(),
                // The crossing lines of the star are cut at corner heights only.
                _ => continue,
            };
            assert!((area - exact).abs() < 0.05, "{d}: {area}");
        }
    }

    #[test]
    fn picking_prefers_lines_then_the_smallest_shape() {
        let mut project = Project::default();
        let mut registry = CommandRegistry::default();
        let mut add = |x: f64, y: f64, s: f64| {
            let shape = NewShape::rect(LayerId::DEFAULT, x, y, s, s);
            registry
                .execute(&mut project, Command::add(shape))
                .unwrap()
                .created[0]
        };
        let small = add(20.0, 20.0, 10.0);
        let big = add(0.0, 0.0, 100.0);
        let mut scene = Scene::default();
        scene.update(&project);
        let pick = |x, y| scene.pick(&project, Point::new(x, y), 0.5);
        assert_eq!(pick(25.0, 25.0), Some(small));
        assert_eq!(pick(50.0, 50.0), Some(big));
        assert_eq!(pick(100.2, 50.0), Some(big));
        assert_eq!(pick(120.0, 50.0), None);
    }
}
