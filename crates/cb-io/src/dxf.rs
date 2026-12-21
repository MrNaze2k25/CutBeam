//! DXF import and export, text form only.
//!
//! A DXF file is a list of pairs: a numeric code, then a value. This reader
//! takes the outlines (lines, arcs, circles, ellipses, polylines, splines and
//! block references) and counts what it leaves out.

use crate::IoError;
use crate::import::{Imported, LayerPicker};
use cb_core::geom::{DEFAULT_TOLERANCE_MM, Polyline, flatten};
use cb_core::kurbo::{Affine, Arc, BezPath, Point, Shape as _, Vec2};
use cb_core::{LayerId, NewShape, Project, ShapeKind};
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::fmt::Write;

const CURVE_ACCURACY: f64 = 1e-3;
/// Line ends closer than this are joined, in millimetres.
const JOIN_MM: f64 = 0.01;
const MAX_BLOCK_DEPTH: usize = 16;
/// Entities produced by block references, to stop runaway files.
const MAX_ENTITIES: usize = 500_000;

type Pair<'a> = (i32, &'a str);

#[derive(Debug, Clone)]
struct Entity<'a> {
    kind: &'a str,
    pairs: Vec<Pair<'a>>,
    /// Vertices of an old style POLYLINE.
    vertices: Vec<Entity<'a>>,
}

impl<'a> Entity<'a> {
    fn text(&self, code: i32) -> Option<&'a str> {
        self.pairs.iter().find(|p| p.0 == code).map(|p| p.1)
    }

    fn num(&self, code: i32) -> Option<f64> {
        self.text(code)?
            .parse()
            .ok()
            .filter(|v: &f64| v.is_finite())
    }

    fn num_or(&self, code: i32, default: f64) -> f64 {
        self.num(code).unwrap_or(default)
    }

    fn int(&self, code: i32) -> i64 {
        self.text(code).and_then(|t| t.parse().ok()).unwrap_or(0)
    }

    fn point(&self, code: i32) -> Option<Point> {
        Some(Point::new(self.num(code)?, self.num(code + 10)?))
    }

    fn all(&self, code: i32) -> impl Iterator<Item = f64> + '_ {
        self.pairs
            .iter()
            .filter(move |p| p.0 == code)
            .filter_map(|p| p.1.parse().ok())
            .filter(|v: &f64| v.is_finite())
    }
}

fn pairs(text: &str) -> Vec<Pair<'_>> {
    let mut lines = text.lines();
    let mut out = Vec::new();
    while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
        let Ok(code) = code.trim().parse() else {
            break;
        };
        out.push((code, value.trim()));
    }
    out
}

/// Groups the pairs that follow each `0` code.
fn entities<'a>(pairs: &[Pair<'a>]) -> Vec<Entity<'a>> {
    let mut out: Vec<Entity<'a>> = Vec::new();
    for pair in pairs {
        if pair.0 == 0 {
            out.push(Entity {
                kind: pair.1,
                pairs: Vec::new(),
                vertices: Vec::new(),
            });
        } else if let Some(entity) = out.last_mut() {
            entity.pairs.push(*pair);
        }
    }
    // Attach the vertices to their polyline.
    let mut joined: Vec<Entity<'a>> = Vec::with_capacity(out.len());
    let mut open = false;
    for entity in out {
        match (entity.kind, joined.last_mut()) {
            ("VERTEX", Some(polyline)) if open => polyline.vertices.push(entity),
            ("SEQEND", _) => open = false,
            _ => {
                open = entity.kind == "POLYLINE";
                joined.push(entity);
            }
        }
    }
    joined
}

#[derive(Default)]
struct Drawing<'a> {
    unit_mm: f64,
    layer_colors: HashMap<&'a str, i64>,
    blocks: HashMap<&'a str, (Point, Vec<Entity<'a>>)>,
    entities: Vec<Entity<'a>>,
}

fn parse(text: &str) -> Drawing<'_> {
    let all = entities(&pairs(text));
    let mut drawing = Drawing {
        unit_mm: 1.0,
        ..Drawing::default()
    };
    let mut section = "";
    let mut block: Option<(&str, Point, Vec<Entity<'_>>)> = None;
    for entity in all {
        match entity.kind {
            "SECTION" => {
                section = entity.text(2).unwrap_or("");
                if section == "HEADER" {
                    drawing.unit_mm = header_unit(&entity);
                }
            }
            "ENDSEC" => section = "",
            "LAYER" if section == "TABLES" => {
                if let Some(name) = entity.text(2) {
                    // Negative means the layer is switched off.
                    drawing.layer_colors.insert(name, entity.int(62).abs());
                }
            }
            "BLOCK" if section == "BLOCKS" => {
                let base = entity.point(10).unwrap_or_default();
                block = Some((entity.text(2).unwrap_or(""), base, Vec::new()));
            }
            "ENDBLK" => {
                if let Some((name, base, content)) = block.take() {
                    drawing.blocks.insert(name, (base, content));
                }
            }
            _ if section == "BLOCKS" => {
                if let Some((_, _, content)) = &mut block {
                    content.push(entity);
                }
            }
            _ if section == "ENTITIES" => drawing.entities.push(entity),
            _ => {}
        }
    }
    drawing
}

fn header_unit(header: &Entity<'_>) -> f64 {
    let mut pairs = header.pairs.iter();
    let unit = pairs
        .find(|p| p.0 == 9 && p.1 == "$INSUNITS")
        .and_then(|_| pairs.next())
        .map(|p| p.1);
    match unit {
        Some("1") => 25.4,
        Some("2") => 304.8,
        Some("5") => 10.0,
        Some("6") => 1000.0,
        Some("8") => 25.4e-6,
        Some("9") => 25.4e-3,
        Some("13") => 1e-3,
        // Millimetres, or not specified.
        _ => 1.0,
    }
}

/// Reads the outlines. Separate lines and arcs that touch become one path, so
/// that they can be filled and offset.
pub fn import(data: &[u8]) -> Result<Imported, IoError> {
    // The binary form says so in its first line.
    let start = &data[..data.len().min(22)];
    if start.windows(10).any(|w| w == b"Binary DXF") {
        return Err(IoError::Dxf(
            "binary files are not supported, save it as text (ASCII)".into(),
        ));
    }
    let text = String::from_utf8_lossy(data);
    let drawing = parse(&text);
    let mut reader = Reader {
        drawing: &drawing,
        paths: Vec::new(),
        out: Imported::default(),
        layers: LayerPicker::default(),
    };
    let scale = Affine::scale(drawing.unit_mm);
    reader.read(&drawing.entities, scale, 256, 0);
    let mut out = reader.out;
    for (layer, path) in join_paths(reader.paths) {
        let shape = NewShape::path(layer, path);
        if shape.validate().is_ok() {
            out.shapes.push(shape);
        }
    }
    if out.shapes.is_empty() {
        return Err(IoError::Empty);
    }
    Ok(out)
}

struct Reader<'a> {
    drawing: &'a Drawing<'a>,
    paths: Vec<(LayerId, BezPath)>,
    out: Imported,
    layers: LayerPicker,
}

impl Reader<'_> {
    fn read(&mut self, entities: &[Entity<'_>], place: Affine, by_block: i64, depth: usize) {
        for entity in entities {
            if self.paths.len() >= MAX_ENTITIES {
                self.out.skip("entity over the limit");
                return;
            }
            let color = match entity.text(62).and_then(|c| c.parse::<i64>().ok()) {
                Some(0) => by_block,
                Some(c) if c != 256 => c.abs(),
                _ => {
                    let layer = entity.text(8).unwrap_or("0");
                    let color = self.drawing.layer_colors.get(layer);
                    color.copied().unwrap_or(7)
                }
            };
            if entity.kind == "INSERT" {
                self.insert(entity, place, color, depth);
                continue;
            }
            match outline(entity) {
                Some(path) if !path.elements().is_empty() => {
                    let layer = self.layers.pick(aci_color(color));
                    self.paths.push((layer, place * path));
                }
                _ => self.out.skip(entity.kind),
            }
        }
    }

    fn insert(&mut self, entity: &Entity<'_>, place: Affine, color: i64, depth: usize) {
        let drawing = self.drawing;
        let block = entity.text(2).and_then(|name| drawing.blocks.get(name));
        let (Some((base, content)), true) = (block, depth < MAX_BLOCK_DEPTH) else {
            return self.out.skip("INSERT");
        };
        let at = entity.point(10).unwrap_or_default();
        let columns = entity.int(70).clamp(1, 1000);
        let rows = entity.int(71).clamp(1, 1000);
        for row in 0..rows {
            for column in 0..columns {
                let shift = Vec2::new(
                    column as f64 * entity.num_or(44, 0.0),
                    row as f64 * entity.num_or(45, 0.0),
                );
                let local = mirror(entity)
                    * Affine::translate(at.to_vec2())
                    * Affine::rotate(entity.num_or(50, 0.0).to_radians())
                    * Affine::translate(shift)
                    * Affine::scale_non_uniform(entity.num_or(41, 1.0), entity.num_or(42, 1.0))
                    * Affine::translate(-base.to_vec2());
                self.read(content, place * local, color, depth + 1);
            }
        }
    }
}

/// Entities drawn on the back of the sheet have their X axis reversed.
fn mirror(entity: &Entity<'_>) -> Affine {
    if entity.num_or(230, 1.0) < 0.0 {
        Affine::FLIP_X
    } else {
        Affine::IDENTITY
    }
}

fn outline(entity: &Entity<'_>) -> Option<BezPath> {
    let path = match entity.kind {
        "LINE" => {
            let mut path = BezPath::new();
            path.move_to(entity.point(10)?);
            path.line_to(entity.point(11)?);
            // Lines are always stored in world coordinates.
            return Some(path);
        }
        "CIRCLE" => arc(entity.point(10)?, entity.num(40)?, 0.0, TAU, true),
        "ARC" => {
            let start = entity.num(50)?.to_radians();
            let sweep = (entity.num(51)?.to_radians() - start).rem_euclid(TAU);
            let sweep = if sweep < 1e-9 { TAU } else { sweep };
            arc(entity.point(10)?, entity.num(40)?, start, sweep, false)
        }
        "ELLIPSE" => return ellipse(entity),
        "LWPOLYLINE" => polyline(&light_vertices(entity), entity.int(70) & 1 == 1),
        "POLYLINE" => {
            // Meshes use the same entity and are not outlines.
            if entity.int(70) & (16 | 64) != 0 {
                return None;
            }
            let vertices: Vec<(Point, f64)> = entity
                .vertices
                .iter()
                // Skip the control points of smoothed curves.
                .filter(|v| v.int(70) & 16 == 0)
                .filter_map(|v| Some((v.point(10)?, v.num_or(42, 0.0))))
                .collect();
            polyline(&vertices, entity.int(70) & 1 == 1)
        }
        "SPLINE" => return spline(entity),
        _ => return None,
    };
    Some(mirror(entity) * path)
}

fn arc(center: Point, radius: f64, start: f64, sweep: f64, close: bool) -> BezPath {
    let mut path = Arc::new(center, (radius, radius), start, sweep, 0.0).to_path(CURVE_ACCURACY);
    if close {
        path.close_path();
    }
    path
}

fn ellipse(entity: &Entity<'_>) -> Option<BezPath> {
    let center = entity.point(10)?;
    let major = entity.point(11)?.to_vec2();
    let ratio = entity.num(40)?;
    let back = entity.num_or(230, 1.0) < 0.0;
    let start = entity.num_or(41, 0.0);
    let sweep = (entity.num_or(42, TAU) - start).rem_euclid(TAU);
    let full = !(1e-9..TAU - 1e-9).contains(&sweep);
    let sweep = if full { TAU } else { sweep };
    let sign = if back { -1.0 } else { 1.0 };
    let radii = Vec2::new(major.hypot(), major.hypot() * ratio);
    let shape = Arc::new(center, radii, start * sign, sweep * sign, major.atan2());
    let mut path = shape.to_path(CURVE_ACCURACY);
    if full {
        path.close_path();
    }
    Some(path)
}

fn light_vertices(entity: &Entity<'_>) -> Vec<(Point, f64)> {
    let mut out: Vec<(Point, f64)> = Vec::new();
    let mut x = 0.0;
    for (code, value) in &entity.pairs {
        let Ok(value) = value.parse::<f64>() else {
            continue;
        };
        match code {
            10 => x = value,
            20 => out.push((Point::new(x, value), 0.0)),
            42 => {
                if let Some(last) = out.last_mut() {
                    last.1 = value;
                }
            }
            _ => {}
        }
    }
    out
}

/// Vertices with their bulge: the tangent of a quarter of the arc angle.
fn polyline(vertices: &[(Point, f64)], closed: bool) -> BezPath {
    let mut path = BezPath::new();
    let Some((first, _)) = vertices.first() else {
        return path;
    };
    path.move_to(*first);
    let count = vertices.len();
    let edges = if closed { count } else { count - 1 };
    for i in 0..edges {
        let (from, bulge) = vertices[i];
        let (to, _) = vertices[(i + 1) % count];
        let chord = to - from;
        if bulge.abs() < 1e-9 || chord.hypot() < 1e-12 {
            path.line_to(to);
            continue;
        }
        let sweep = 4.0 * bulge.atan();
        let middle = from.midpoint(to);
        let height = chord.hypot() / 2.0 * (1.0 - bulge * bulge) / (2.0 * bulge);
        let center = middle + Vec2::new(-chord.y, chord.x) / chord.hypot() * height;
        let radius = center.distance(from);
        let start = (from - center).atan2();
        let arc = Arc::new(center, (radius, radius), start, sweep, 0.0);
        path.extend(arc.append_iter(CURVE_ACCURACY));
    }
    if closed {
        path.close_path();
    }
    path
}

fn spline(entity: &Entity<'_>) -> Option<BezPath> {
    let degree = usize::try_from(entity.int(71)).ok()?;
    let knots: Vec<f64> = entity.all(40).collect();
    let control: Vec<Point> = entity
        .all(10)
        .zip(entity.all(20))
        .map(|(x, y)| Point::new(x, y))
        .collect();
    let weights: Vec<f64> = entity.all(41).collect();
    let valid = (1..=10).contains(&degree)
        && control.len() > degree
        && control.len() < 100_000
        && knots.len() == control.len() + degree + 1
        && knots.windows(2).all(|w| w[0] <= w[1]);
    if !valid {
        // Some programs only store the points the curve goes through.
        let through: Vec<Point> = entity
            .all(11)
            .zip(entity.all(21))
            .map(|(x, y)| Point::new(x, y))
            .collect();
        return (through.len() > 1).then(|| {
            Polyline {
                points: through,
                closed: entity.int(70) & 1 == 1,
            }
            .to_bezpath()
        });
    }
    let weight = |i: usize| weights.get(i).copied().filter(|w| *w > 0.0).unwrap_or(1.0);
    let mut path = BezPath::new();
    path.move_to(spline_point(
        degree,
        &knots,
        &control,
        &weight,
        degree,
        knots[degree],
    ));
    for span in degree..control.len() {
        let (a, b) = (knots[span], knots[span + 1]);
        if b - a < 1e-12 {
            continue;
        }
        const STEPS: u32 = 24;
        for i in 1..=STEPS {
            let u = a + (b - a) * f64::from(i) / f64::from(STEPS);
            path.line_to(spline_point(degree, &knots, &control, &weight, span, u));
        }
    }
    if entity.int(70) & 1 == 1 {
        path.close_path();
    }
    Some(path)
}

/// De Boor's algorithm on weighted points. `span` satisfies
/// `knots[span] <= u <= knots[span + 1]`.
fn spline_point(
    degree: usize,
    knots: &[f64],
    control: &[Point],
    weight: &impl Fn(usize) -> f64,
    span: usize,
    u: f64,
) -> Point {
    let mut d: Vec<(Vec2, f64)> = (span - degree..=span)
        .map(|i| (control[i].to_vec2() * weight(i), weight(i)))
        .collect();
    for level in 1..=degree {
        for j in (level..=degree).rev() {
            let i = j + span - degree;
            let width = knots[i + degree + 1 - level] - knots[i];
            let t = if width > 0.0 {
                (u - knots[i]) / width
            } else {
                0.0
            };
            d[j].0 = d[j - 1].0 * (1.0 - t) + d[j].0 * t;
            d[j].1 = d[j - 1].1 * (1.0 - t) + d[j].1 * t;
        }
    }
    let (sum, w) = d[degree];
    (sum / w).to_point()
}

/// Colours of the first standard indices; the others follow the hue wheel.
fn aci_color(index: i64) -> [u8; 3] {
    match index {
        1 => [255, 0, 0],
        2 => [255, 255, 0],
        3 => [0, 255, 0],
        4 => [0, 255, 255],
        5 => [0, 0, 255],
        6 => [255, 0, 255],
        10..=249 => {
            let hue = (index / 10 - 1) as f64 * 15.0;
            let level = [1.0, 0.75, 0.6, 0.45, 0.3][(index % 10 / 2) as usize];
            let channel = |shift: f64| {
                let k = (shift + hue / 60.0).rem_euclid(6.0);
                let v = 1.0 - k.min(4.0 - k).clamp(0.0, 1.0);
                (v * level * 255.0) as u8
            };
            [channel(5.0), channel(3.0), channel(1.0)]
        }
        // 0, 7 and the grays: the default pen.
        _ => [0; 3],
    }
}

/// Joins open paths of a layer whose ends touch.
fn join_paths(paths: Vec<(LayerId, BezPath)>) -> Vec<(LayerId, BezPath)> {
    let mut out = Vec::new();
    let mut open: HashMap<LayerId, Vec<Option<BezPath>>> = HashMap::new();
    let mut order = Vec::new();
    for (layer, path) in paths {
        let is_open = !path
            .elements()
            .iter()
            .any(|e| matches!(e, cb_core::kurbo::PathEl::ClosePath));
        if is_open {
            if !order.contains(&layer) {
                order.push(layer);
            }
            open.entry(layer).or_default().push(Some(path));
        } else {
            out.push((layer, path));
        }
    }
    for layer in order {
        let pieces = open.remove(&layer).unwrap_or_default();
        out.extend(chain(pieces).into_iter().map(|p| (layer, p)));
    }
    out
}

fn ends(path: &BezPath) -> Option<(Point, Point)> {
    let first = path.elements().first()?.end_point()?;
    let last = path.elements().last()?.end_point()?;
    Some((first, last))
}

fn cell(p: Point) -> (i64, i64) {
    // Saturating conversion: far away points only make a poor hash.
    (
        (p.x / JOIN_MM).round() as i64,
        (p.y / JOIN_MM).round() as i64,
    )
}

fn chain(mut pieces: Vec<Option<BezPath>>) -> Vec<BezPath> {
    let mut at: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, piece) in pieces.iter().enumerate() {
        if let Some((a, b)) = piece.as_ref().and_then(ends) {
            at.entry(cell(a)).or_default().push(i);
            at.entry(cell(b)).or_default().push(i);
        }
    }
    let mut out = Vec::new();
    for start in 0..pieces.len() {
        let Some(mut path) = pieces[start].take() else {
            continue;
        };
        // Extend forwards, then backwards by reversing once.
        for _ in 0..2 {
            while let Some((first, last)) = ends(&path) {
                if path.elements().len() > 2 && first.distance(last) <= JOIN_MM {
                    break;
                }
                let Some(next) = take_touching(&mut pieces, &at, last) else {
                    break;
                };
                path.extend(next.elements().iter().skip(1).copied());
            }
            path = path.reverse_subpaths();
        }
        if let Some((first, last)) = ends(&path)
            && path.elements().len() > 2
            && first.distance(last) <= JOIN_MM
        {
            path.close_path();
        }
        out.push(path);
    }
    out
}

/// Takes the piece that starts or ends at `point`, turned to start there.
fn take_touching(
    pieces: &mut [Option<BezPath>],
    at: &HashMap<(i64, i64), Vec<usize>>,
    point: Point,
) -> Option<BezPath> {
    let (cx, cy) = cell(point);
    for dx in -1..=1 {
        for dy in -1..=1 {
            let key = (cx.saturating_add(dx), cy.saturating_add(dy));
            for index in at.get(&key).into_iter().flatten() {
                let Some((a, b)) = pieces[*index].as_ref().and_then(ends) else {
                    continue;
                };
                if a.distance(point) <= JOIN_MM {
                    return pieces[*index].take();
                }
                if b.distance(point) <= JOIN_MM {
                    return pieces[*index].take().map(|p| p.reverse_subpaths());
                }
            }
        }
    }
    None
}

/// Writes the active page as polylines, in millimetres. Pictures are left out.
pub fn export(project: &Project) -> String {
    let mut out = String::from(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n",
    );
    for leaf in project.shapes().iter().flat_map(|s| s.leaves()) {
        if matches!(leaf.shape.kind, ShapeKind::Image(_)) {
            continue;
        }
        let layer = leaf.shape.layer;
        let color = layer.index() % 6 + 1;
        for line in flatten(&leaf.path(), DEFAULT_TOLERANCE_MM) {
            let closed = u8::from(line.closed);
            // Writing to a String cannot fail.
            let _ = write!(
                out,
                "0\nPOLYLINE\n8\n{layer}\n62\n{color}\n66\n1\n70\n{closed}\n10\n0.0\n20\n0.0\n30\n0.0\n"
            );
            for p in &line.points {
                let _ = write!(
                    out,
                    "0\nVERTEX\n8\n{layer}\n10\n{:.6}\n20\n{:.6}\n30\n0.0\n",
                    p.x, p.y
                );
            }
            let _ = write!(out, "0\nSEQEND\n8\n{layer}\n");
        }
    }
    out.push_str("0\nENDSEC\n0\nEOF\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn file(entities: &str) -> Vec<u8> {
        format!("0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n").into_bytes()
    }

    fn lengths(imported: &Imported) -> Vec<f64> {
        imported
            .shapes
            .iter()
            .map(|s| {
                let ShapeKind::Path { path } = &s.kind else {
                    panic!()
                };
                flatten(path, 0.001).iter().map(Polyline::length).sum()
            })
            .collect()
    }

    #[test]
    fn four_lines_become_one_closed_square() {
        let line = |a: [i32; 2], b: [i32; 2]| {
            format!(
                "0\nLINE\n8\n0\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n",
                a[0], a[1], b[0], b[1]
            )
        };
        // Out of order and with one side reversed.
        let text = line([0, 0], [10, 0])
            + &line([10, 10], [0, 10])
            + &line([10, 10], [10, 0])
            + &line([0, 10], [0, 0]);
        let out = import(&file(&text)).unwrap();
        assert_eq!(out.shapes.len(), 1);
        assert!((lengths(&out)[0] - 40.0).abs() < 1e-6);
        let ShapeKind::Path { path } = &out.shapes[0].kind else {
            panic!()
        };
        assert!(flatten(path, 0.01)[0].closed);
    }

    #[test]
    fn curves_have_the_right_length() {
        let circle = "0\nCIRCLE\n10\n0\n20\n0\n40\n10\n";
        let bulge = "0\nLWPOLYLINE\n90\n2\n70\n1\n10\n0\n20\n0\n42\n1\n10\n20\n20\n0\n42\n1\n";
        for text in [circle, bulge] {
            let out = import(&file(text)).unwrap();
            assert!((lengths(&out)[0] - 20.0 * PI).abs() < 0.02, "{text}");
        }
        let arc = "0\nARC\n10\n0\n20\n0\n40\n10\n50\n350\n51\n10\n";
        let out = import(&file(arc)).unwrap();
        assert!((lengths(&out)[0] - 10.0 * 20f64.to_radians()).abs() < 0.01);
        // A cubic spline with 4 points is a Bezier curve.
        let spline = "0\nSPLINE\n70\n8\n71\n3\n40\n0\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n40\n1\n10\n0\n20\n0\n10\n0\n20\n10\n10\n10\n20\n10\n10\n10\n20\n0\n";
        let out = import(&file(spline)).unwrap();
        assert!(
            (lengths(&out)[0] - 20.0).abs() < 0.05,
            "{:?}",
            lengths(&out)
        );
    }

    #[test]
    fn units_blocks_and_skipped_entities() {
        let text = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n1\n0\nENDSEC\n\
            0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nA\n10\n0\n20\n0\n0\nLINE\n10\n0\n20\n0\n11\n1\n21\n0\n0\nENDBLK\n0\nENDSEC\n\
            0\nSECTION\n2\nENTITIES\n0\nINSERT\n2\nA\n10\n5\n20\n0\n41\n2\n0\nTEXT\n1\nhi\n0\nENDSEC\n0\nEOF\n";
        let out = import(text.as_bytes()).unwrap();
        let b = out.bounds().unwrap();
        assert!((b.x0 - 127.0).abs() < 1e-6 && (b.width() - 50.8).abs() < 1e-6);
        assert_eq!(out.skipped, [("TEXT".to_owned(), 1)]);
    }

    #[test]
    fn broken_files_are_errors() {
        for bad in [&b""[..], b"hello", b"Some Binary DXF\r\n", b"0\nSECTION\n2"] {
            assert!(import(bad).is_err());
        }
        // A block that contains itself.
        let text = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nA\n0\nINSERT\n2\nA\n0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nINSERT\n2\nA\n0\nENDSEC\n";
        assert!(matches!(import(text.as_bytes()), Err(IoError::Empty)));
    }
}
