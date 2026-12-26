//! The bed: drawing, picking, dragging and the drawing tools.

use crate::actions::{Action, Dialog, Tool};
use crate::nodes::{self, Node};
use crate::state::State;
use crate::theme;
use crate::view::{View, nice_step};
use cb_cam::StartMode;
use cb_core::kurbo::{Affine, BezPath, Point, Rect as BedRect};
use cb_core::shape::scale_around;
use cb_core::trim::Trimmer;
use cb_core::{AlignMode, Command, CutMode, LayerId, NewShape, ShapeId, ShapeKind, TextShape};
use cb_mcp::Workspace;
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Key, Mesh, Painter, PointerButton, Pos2, Rect,
    Response, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};

const RULER: f32 = 20.0;
const SNAP_PX: f32 = 7.0;
const PICK_PX: f32 = 6.0;
const ROTATE_GAP: f32 = 17.0;

#[derive(Debug, Clone, Default, PartialEq)]
enum Drag {
    #[default]
    None,
    Pan,
    Marquee(Point),
    Move(Point),
    /// Direction of the handle, -1 to 1 on each axis.
    Resize(i8, i8),
    Rotate {
        center: Point,
        from: f64,
    },
    Draw(Point),
    Node(Node),
}

#[derive(Default)]
pub struct CanvasState {
    drag: Drag,
    /// Change shown on the selection until the button is released.
    live: Option<Affine>,
    /// Points of the line being drawn.
    line: Vec<Point>,
    measure: Option<(Point, Point)>,
    /// Point selected with the node tool.
    pub node: Option<Node>,
    live_path: Option<BezPath>,
    /// Lines that explain a snap: a vertical and a horizontal one.
    guides: (Option<f64>, Option<f64>),
    pub cursor: Option<Point>,
    /// Shape under the scissors, with its crossings, for one revision.
    trimmer: Option<(u64, ShapeId, Trimmer)>,
    /// What the next cut removes.
    trimmed: Option<BezPath>,
}

impl CanvasState {
    pub fn cancel(&mut self) {
        let cursor = self.cursor;
        *self = Self {
            cursor,
            ..Self::default()
        };
    }

    pub fn is_dragging(&self) -> bool {
        self.drag != Drag::None
    }
}

pub fn show(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let full = ui.available_rect_before_wrap();
    let area = full.shrink(RULER);
    if area.width() < 20.0 || area.height() < 20.0 {
        return;
    }
    state.view.area = area;
    if state.zoom_to_fit {
        state.view.fit(w.project.bed.rect());
        state.zoom_to_fit = false;
    }
    state.scene.update(&w.project);
    let response = ui.allocate_rect(area, Sense::click_and_drag());
    navigate(ui, state, &response);
    interact(ui, state, w, &response);
    context_menu(state, w, &response);

    let painter = ui.painter().with_clip_rect(area);
    painter.rect_filled(area, 0.0, theme::OFF_BED);
    draw_bed(&painter, state, w);
    crate::retouch::draw_under(&painter, state);
    draw_shapes(ui, &painter, state, w);
    crate::retouch::draw(&painter, state);
    draw_job_box(&painter, state, w);
    crate::checks::draw(&painter, state);
    draw_selection(&painter, state, w);
    draw_tool(&painter, state, w);
    draw_head(&painter, state, w);
    draw_rulers(ui.painter(), full, state);
    tool_hint(ui, area, state);
}

fn navigate(ui: &Ui, state: &mut State, response: &Response) {
    let pointer = ui.input(|i| i.pointer.hover_pos());
    state.canvas.cursor = pointer
        .filter(|p| state.view.area.contains(*p) && response.contains_pointer())
        .map(|p| state.view.to_bed(p));
    if let Some(p) = pointer.filter(|_| response.contains_pointer()) {
        let (scroll, zoom, shift) =
            ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.modifiers.shift));
        if zoom != 1.0 {
            state.view.zoom_at(p, f64::from(zoom));
        } else if shift || scroll.x != 0.0 {
            state.view.pan(scroll);
        } else if scroll.y != 0.0 {
            state.view.zoom_at(p, f64::from(scroll.y / 240.0).exp2());
        }
    }
}

/// Sides and middles that shapes can line up with.
fn snap_lines(state: &State, w: &Workspace, skip: &[ShapeId]) -> (Vec<f64>, Vec<f64>) {
    let bed = &w.project.bed;
    let mut x = vec![0.0, bed.width_mm / 2.0, bed.width_mm];
    let mut y = vec![0.0, bed.height_mm / 2.0, bed.height_mm];
    let visible = state.view.visible();
    for shape in w.project.shapes().iter().filter(|s| !skip.contains(&s.id)) {
        let Some(b) = state.scene.get(shape.id).map(|d| d.bounds) else {
            continue;
        };
        if b.intersect(visible).area() > 0.0 {
            x.extend([b.x0, b.center().x, b.x1]);
            y.extend([b.y0, b.center().y, b.y1]);
        }
    }
    (x, y)
}

/// Smallest shift that brings one of `own` onto one of `lines`.
fn closest(own: &[f64], lines: &[f64], reach: f64) -> Option<(f64, f64)> {
    own.iter()
        .flat_map(|o| lines.iter().map(move |l| (l - o, *l)))
        .filter(|(d, _)| d.abs() <= reach)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

fn snap(
    state: &mut State,
    w: &Workspace,
    own_x: &[f64],
    own_y: &[f64],
    skip: &[ShapeId],
) -> (f64, f64) {
    let reach = state.view.mm(SNAP_PX);
    let mut shift = (0.0, 0.0);
    state.canvas.guides = (None, None);
    if state.settings.snap_to_shapes {
        let (x, y) = snap_lines(state, w, skip);
        if let Some((d, line)) = closest(own_x, &x, reach) {
            shift.0 = d;
            state.canvas.guides.0 = Some(line);
        }
        if let Some((d, line)) = closest(own_y, &y, reach) {
            shift.1 = d;
            state.canvas.guides.1 = Some(line);
        }
    }
    if state.settings.snap_to_grid {
        let grid = state.settings.grid_mm;
        let to_grid = |v: f64| (v / grid).round() * grid - v;
        if state.canvas.guides.0.is_none()
            && let Some(v) = own_x.first()
        {
            shift.0 = to_grid(*v);
        }
        if state.canvas.guides.1.is_none()
            && let Some(v) = own_y.first()
        {
            shift.1 = to_grid(*v);
        }
    }
    shift
}

fn snap_point(ui: &Ui, state: &mut State, w: &Workspace, p: Point) -> Point {
    if ui.input(|i| i.modifiers.alt) {
        state.canvas.guides = (None, None);
        return p;
    }
    let (dx, dy) = snap(state, w, &[p.x], &[p.y], &[]);
    Point::new(p.x + dx, p.y + dy)
}

/// Handles of the selection box: direction and place on screen.
fn resize_handles(r: Rect) -> [(i8, i8, Pos2); 8] {
    [
        (-1, -1, r.left_bottom()),
        (0, -1, r.center_bottom()),
        (1, -1, r.right_bottom()),
        (1, 0, r.right_center()),
        (1, 1, r.right_top()),
        (0, 1, r.center_top()),
        (-1, 1, r.left_top()),
        (-1, 0, r.left_center()),
    ]
}

fn rotate_handles(r: Rect) -> [Pos2; 4] {
    let g = ROTATE_GAP;
    [
        r.left_top() + vec2(-g, -g),
        r.right_top() + vec2(g, -g),
        r.right_bottom() + vec2(g, g),
        r.left_bottom() + vec2(-g, g),
    ]
}

fn selection_rect(state: &State, w: &Workspace) -> Option<Rect> {
    state
        .selection_bounds(w)
        .map(|b| state.view.rect_to_screen(b))
}

fn interact(ui: &Ui, state: &mut State, w: &mut Workspace, response: &Response) {
    let pointer = response.interact_pointer_pos().or(response.hover_pos());
    let space = ui.input(|i| i.key_down(Key::Space)) && !ui.ctx().egui_wants_keyboard_input();
    let pan = response.dragged_by(PointerButton::Middle)
        || (response.dragged_by(PointerButton::Primary) && space && !state.canvas.is_dragging())
        || state.canvas.drag == Drag::Pan;
    if pan {
        state.view.pan(response.drag_delta());
        state.canvas.drag = if response.dragged() {
            Drag::Pan
        } else {
            Drag::None
        };
        ui.set_cursor_icon(CursorIcon::Grabbing);
        return;
    }
    keyboard(ui, state, w);
    let Some(pointer) = pointer else {
        return;
    };
    let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pointer);
    match state.tool {
        Tool::Select => select_tool(ui, state, w, response, pointer, origin),
        Tool::Lines => line_tool(ui, state, w, response, pointer),
        Tool::Rectangle | Tool::Ellipse | Tool::Polygon => {
            shape_tool(ui, state, w, response, pointer, origin);
        }
        Tool::Nodes => node_tool(ui, state, w, response, pointer, origin),
        Tool::Tabs => tab_tool(ui, state, w, response, pointer),
        Tool::Trim => trim_tool(ui, state, w, response, pointer),
        Tool::Retouch => crate::retouch::tool(ui, state, response, pointer, origin),
        Tool::Text => text_tool(ui, state, w, response, pointer),
        Tool::Measure => measure_tool(ui, state, w, response, pointer, origin),
        Tool::MoveLaser => laser_tool(ui, state, w, response, pointer),
    }
}

fn keyboard(ui: &Ui, state: &mut State, w: &mut Workspace) {
    if ui.ctx().egui_wants_keyboard_input() || ui.ctx().any_popup_open() {
        return;
    }
    let (step, enter) = ui.input(|i| {
        let size = if i.modifiers.shift {
            10.0
        } else if i.modifiers.command {
            0.1
        } else {
            1.0
        };
        let axis = |plus, minus| {
            f64::from(u8::from(i.key_pressed(plus))) - f64::from(u8::from(i.key_pressed(minus)))
        };
        (
            (
                axis(Key::ArrowRight, Key::ArrowLeft) * size,
                axis(Key::ArrowUp, Key::ArrowDown) * size,
            ),
            i.key_pressed(Key::Enter),
        )
    });
    if step != (0.0, 0.0) && !state.selection.is_empty() && !state.canvas.is_dragging() {
        let ids = state.selection.clone();
        state.run(w, Command::translate(ids, step.0, step.1));
    }
    if enter && state.tool == Tool::Lines {
        finish_line(state, w, false);
    }
}

fn select_tool(
    ui: &Ui,
    state: &mut State,
    w: &mut Workspace,
    response: &Response,
    pointer: Pos2,
    origin: Pos2,
) {
    let handles = selection_rect(state, w);
    let middle = state.selection_bounds(w).map(|b| b.center());
    let reach = state.settings.handle_px;
    let grab = move |at: Pos2| -> Option<Drag> {
        let r = handles?;
        if let Some((x, y, _)) = resize_handles(r)
            .into_iter()
            .find(|(_, _, p)| p.distance(at) <= reach)
        {
            return Some(Drag::Resize(x, y));
        }
        if rotate_handles(r).iter().any(|p| p.distance(at) <= reach) {
            return Some(Drag::Rotate {
                center: middle?,
                from: 0.0,
            });
        }
        None
    };
    let shift = ui.input(|i| i.modifiers.shift);
    let here = state.view.to_bed(pointer);
    if response.double_clicked() {
        if state.selected_text(w).is_some() {
            state.ask(Action::Show(Dialog::TextEditor));
        } else if let [id] = state.selection[..]
            && matches!(
                w.project.shape(id).map(|s| &s.kind),
                Some(ShapeKind::Path { .. })
            )
        {
            state.ask(Action::Tool(Tool::Nodes));
        }
    } else if response.clicked() || response.secondary_clicked() {
        let hit = state.scene.pick(&w.project, here, state.view.mm(PICK_PX));
        click_select(state, hit, shift, response.secondary_clicked());
    }
    if response.drag_started_by(PointerButton::Primary) {
        let start = state.view.to_bed(origin);
        state.canvas.drag = match grab(origin) {
            Some(Drag::Rotate { center, .. }) => Drag::Rotate {
                center,
                from: (start - center).atan2(),
            },
            Some(drag) => drag,
            None => {
                let hit = state.scene.pick(&w.project, start, state.view.mm(PICK_PX));
                match hit {
                    Some(id) => {
                        if !state.selection.contains(&id) {
                            click_select(state, Some(id), shift, false);
                        }
                        Drag::Move(start)
                    }
                    None => Drag::Marquee(start),
                }
            }
        };
    }
    if response.dragged_by(PointerButton::Primary) {
        state.canvas.live = live_change(ui, state, w, here);
    }
    if response.drag_stopped() {
        let drag = std::mem::take(&mut state.canvas.drag);
        state.canvas.guides = (None, None);
        if let Drag::Marquee(from) = drag {
            marquee(state, w, from, here, shift);
        } else if let Some(change) = state.canvas.live.take() {
            let ids = state.selection.clone();
            state.run(w, Command::transform(ids, change));
        }
    }
    let icon = match grab(pointer) {
        _ if state.canvas.is_dragging() => None,
        Some(Drag::Resize(0, _)) => Some(CursorIcon::ResizeVertical),
        Some(Drag::Resize(_, 0)) => Some(CursorIcon::ResizeHorizontal),
        Some(Drag::Resize(x, y)) if x == y => Some(CursorIcon::ResizeNeSw),
        Some(Drag::Resize(..)) => Some(CursorIcon::ResizeNwSe),
        Some(_) => Some(CursorIcon::Alias),
        None => None,
    };
    if let Some(icon) = icon {
        ui.set_cursor_icon(icon);
    }
}

fn click_select(state: &mut State, hit: Option<ShapeId>, shift: bool, keep: bool) {
    match hit {
        Some(id) if shift => {
            if let Some(at) = state.selection.iter().position(|s| *s == id) {
                state.selection.remove(at);
            } else {
                state.selection.push(id);
            }
        }
        // A right click on the selection opens its menu.
        Some(id) if keep && state.selection.contains(&id) => {}
        Some(id) => state.selection = vec![id],
        None if !shift => state.selection.clear(),
        None => {}
    }
}

/// Left to right takes what is fully inside, right to left what it touches.
fn marquee(state: &mut State, w: &Workspace, from: Point, to: Point, add: bool) {
    let area = BedRect::from_points(from, to);
    let touching = to.x < from.x;
    if !add {
        state.selection.clear();
    }
    for shape in w.project.shapes() {
        let visible = w.project.layer(shape.layer).is_none_or(|l| l.visible);
        let Some(b) = state.scene.get(shape.id).map(|d| d.bounds) else {
            continue;
        };
        let inside = area.x0 <= b.x0 && area.y0 <= b.y0 && area.x1 >= b.x1 && area.y1 >= b.y1;
        let touched = b.x0 <= area.x1 && b.x1 >= area.x0 && b.y0 <= area.y1 && b.y1 >= area.y0;
        let taken = inside || (touching && touched);
        if visible && taken && !state.selection.contains(&shape.id) {
            state.selection.push(shape.id);
        }
    }
}

fn live_change(ui: &Ui, state: &mut State, w: &Workspace, here: Point) -> Option<Affine> {
    let bounds = state.selection_bounds(w)?;
    let modifiers = ui.input(|i| i.modifiers);
    match state.canvas.drag.clone() {
        Drag::Move(from) => {
            let mut delta = here - from;
            if modifiers.shift {
                // Straight along one axis.
                if delta.x.abs() > delta.y.abs() {
                    delta.y = 0.0;
                } else {
                    delta.x = 0.0;
                }
            }
            if !modifiers.alt {
                let b = bounds + delta;
                let skip = state.selection.clone();
                let own = ([b.x0, b.center().x, b.x1], [b.y0, b.center().y, b.y1]);
                let (dx, dy) = snap(state, w, &own.0, &own.1, &skip);
                delta.x += dx;
                delta.y += dy;
            }
            Some(Affine::translate(delta))
        }
        Drag::Resize(x, y) => {
            let mut p = here;
            if !modifiers.alt {
                let skip = state.selection.clone();
                let (dx, dy) = snap(state, w, &[p.x], &[p.y], &skip);
                p += cb_core::kurbo::Vec2::new(dx, dy);
            }
            let centered = modifiers.command;
            let fixed = |dir: i8, low: f64, high: f64| match dir {
                _ if centered => f64::midpoint(low, high),
                1 => low,
                _ => high,
            };
            let fixed = Point::new(
                fixed(x, bounds.x0, bounds.x1),
                fixed(y, bounds.y0, bounds.y1),
            );
            let factor = |dir: i8, now: f64, fixed: f64, low: f64, high: f64| {
                let edge = if dir == 1 { high } else { low };
                if dir == 0 || (edge - fixed).abs() < 1e-9 {
                    return 1.0;
                }
                let f = (now - fixed) / (edge - fixed);
                // A flat shape could not be stretched again.
                if f.abs() < 1e-3 { 1e-3 } else { f }
            };
            let mut sx = factor(x, p.x, fixed.x, bounds.x0, bounds.x1);
            let mut sy = factor(y, p.y, fixed.y, bounds.y0, bounds.y1);
            if x != 0 && y != 0 && state.ratio_locked != modifiers.shift {
                let s = if sx.abs() > sy.abs() { sx } else { sy }.abs();
                (sx, sy) = (s * sx.signum(), s * sy.signum());
            }
            Some(scale_around(fixed, sx, sy))
        }
        Drag::Rotate { center, from } => {
            let mut angle = (here - center).atan2() - from;
            if modifiers.shift {
                let step = 15f64.to_radians();
                angle = (angle / step).round() * step;
            }
            Some(Affine::rotate_about(angle, center))
        }
        _ => None,
    }
}

fn line_tool(ui: &Ui, state: &mut State, w: &mut Workspace, response: &Response, pointer: Pos2) {
    ui.set_cursor_icon(CursorIcon::Crosshair);
    let mut p = state.view.to_bed(pointer);
    p = snap_point(ui, state, w, p);
    if let Some(last) = state.canvas.line.last()
        && ui.input(|i| i.modifiers.shift)
    {
        // Multiples of 45 degrees.
        let d = p - *last;
        let step = std::f64::consts::FRAC_PI_4;
        let angle = (d.atan2() / step).round() * step;
        p = *last + cb_core::kurbo::Vec2::from_angle(angle) * d.hypot();
    }
    state.canvas.cursor = Some(p);
    if response.secondary_clicked() || response.double_clicked() {
        return finish_line(state, w, false);
    }
    // Some hands move a little while clicking.
    if response.clicked() || response.drag_stopped() {
        let first = state.canvas.line.first().copied();
        let on_start = first.is_some_and(|f| {
            state.canvas.line.len() > 2
                && state.view.to_screen(f).distance(pointer) <= state.settings.handle_px
        });
        if on_start {
            finish_line(state, w, true);
        } else if state
            .canvas
            .line
            .last()
            .is_none_or(|l| l.distance(p) > 1e-6)
        {
            state.canvas.line.push(p);
        }
    }
}

fn finish_line(state: &mut State, w: &mut Workspace, close: bool) {
    let points = std::mem::take(&mut state.canvas.line);
    if points.len() < 2 {
        return;
    }
    let path = cb_core::geom::Polyline {
        points,
        closed: close,
    }
    .to_bezpath();
    let shape = NewShape::path(state.layer, path);
    state.run_and_select(w, Command::add(shape));
}

/// Shape drawn between the start of the drag and the cursor.
fn drawn_shape(state: &State, from: Point, to: Point, square: bool, centered: bool) -> NewShape {
    let mut d = to - from;
    if state.tool == Tool::Polygon {
        let kind = ShapeKind::Polygon {
            sides: state.polygon_sides,
            radius: d.hypot().max(1e-6),
            star_ratio: state.star.then_some(0.5),
        };
        return NewShape::new(state.layer, kind).at(from.x, from.y);
    }
    if square {
        let side = d.x.abs().max(d.y.abs());
        d.x = side.copysign(d.x);
        d.y = side.copysign(d.y);
    }
    let (center, w, h) = if centered {
        (from, d.x.abs() * 2.0, d.y.abs() * 2.0)
    } else {
        (from + d / 2.0, d.x.abs(), d.y.abs())
    };
    let kind = if state.tool == Tool::Ellipse {
        ShapeKind::Ellipse {
            rx: w / 2.0,
            ry: h / 2.0,
        }
    } else {
        ShapeKind::Rect {
            width: w,
            height: h,
            corner_radius: 0.0,
        }
    };
    NewShape::new(state.layer, kind).at(center.x, center.y)
}

fn shape_tool(
    ui: &Ui,
    state: &mut State,
    w: &mut Workspace,
    response: &Response,
    pointer: Pos2,
    origin: Pos2,
) {
    ui.set_cursor_icon(CursorIcon::Crosshair);
    let p = state.view.to_bed(pointer);
    let here = snap_point(ui, state, w, p);
    state.canvas.cursor = Some(here);
    if response.drag_started_by(PointerButton::Primary) {
        let start = state.view.to_bed(origin);
        let start = snap_point(ui, state, w, start);
        state.canvas.drag = Drag::Draw(start);
    }
    let modifiers = ui.input(|i| i.modifiers);
    if let Drag::Draw(from) = state.canvas.drag {
        let shape = drawn_shape(state, from, here, modifiers.shift, modifiers.command);
        if response.drag_stopped() {
            state.canvas.cancel();
            // Ignore a click that was not a drag.
            if shape.validate().is_ok() && from.distance(here) > state.view.mm(3.0) {
                state.run_and_select(w, Command::add(shape));
            }
        } else {
            let path = Affine::new(shape.transform) * shape.kind.local_path();
            state.canvas.live_path = Some(path);
        }
    }
}

fn node_tool(
    ui: &Ui,
    state: &mut State,
    w: &mut Workspace,
    response: &Response,
    pointer: Pos2,
    origin: Pos2,
) {
    let editable = |state: &State, w: &Workspace| -> Option<(ShapeId, BezPath, Affine)> {
        let [id] = state.selection[..] else {
            return None;
        };
        let shape = w.project.shape(id)?;
        match &shape.kind {
            ShapeKind::Path { path } => Some((id, path.clone(), shape.affine())),
            _ => None,
        }
    };
    let Some((id, path, affine)) = editable(state, w) else {
        if response.clicked() {
            let here = state.view.to_bed(pointer);
            let hit = state.scene.pick(&w.project, here, state.view.mm(PICK_PX));
            state.selection = hit.into_iter().collect();
            state.canvas.node = None;
            // Other kinds become paths, which can be edited point by point.
            let convertible = hit.and_then(|id| w.project.shape(id)).is_some_and(|s| {
                !matches!(
                    s.kind,
                    ShapeKind::Path { .. } | ShapeKind::Image(_) | ShapeKind::Group { .. }
                )
            });
            if convertible {
                let ids = state.selection.clone();
                state.run(w, Command::ConvertToPath { ids });
            }
        }
        return;
    };
    let reach = state.settings.handle_px + 1.0;
    let find = |state: &State, at: Pos2| {
        nodes::nodes(&path)
            .into_iter()
            .filter(|n| state.view.to_screen(affine * n.at).distance(at) <= reach)
            // Ends first: a handle may lie on top of one.
            .min_by_key(|n| n.handle)
    };
    let hover = find(state, pointer);
    if hover.is_some() {
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    let local = |p: Pos2, view: &View| affine.inverse() * view.to_bed(p);
    if response.drag_started_by(PointerButton::Primary) {
        state.canvas.node = find(state, origin);
        state.canvas.drag = state.canvas.node.map_or(Drag::None, Drag::Node);
    }
    if let Drag::Node(node) = state.canvas.drag {
        let p = state.view.to_bed(pointer);
        let to = affine.inverse() * snap_point(ui, state, w, p);
        let moved = nodes::move_node(&path, &node, to);
        if response.drag_stopped() {
            state.canvas.cancel();
            state.run(
                w,
                Command::SetShapeKind {
                    id,
                    kind: ShapeKind::Path { path: moved },
                },
            );
            state.canvas.node = Some(Node { at: to, ..node });
        } else {
            state.canvas.live_path = Some(affine * moved);
        }
        return;
    }
    let near = nodes::nearest_segment(&path, local(pointer, &state.view))
        .map(|(at, t, _)| (at, t))
        .filter(|_| {
            let here = state.view.to_bed(pointer);
            state
                .scene
                .get(id)
                .is_some_and(|d| d.probe(here).0 <= state.view.mm(PICK_PX))
        });
    let alt = ui.input(|i| i.modifiers.alt);
    if response.double_clicked() && hover.is_none() {
        if let Some((at, t)) = near
            && let Some(more) = nodes::insert_node(&path, at, t)
        {
            state.run(
                w,
                Command::SetShapeKind {
                    id,
                    kind: ShapeKind::Path { path: more },
                },
            );
        }
    } else if response.clicked() {
        state.canvas.node = hover;
        match near {
            _ if hover.is_some() => {}
            Some((at, _)) if alt => {
                if let Some(path) = nodes::toggle_curve(&path, at) {
                    state.run(
                        w,
                        Command::SetShapeKind {
                            id,
                            kind: ShapeKind::Path { path },
                        },
                    );
                }
            }
            Some(_) => {}
            None => state.selection.clear(),
        }
    }
}

/// Deletes the point chosen with the node tool. False when there is none.
pub fn delete_selected_node(state: &mut State, w: &mut Workspace) -> bool {
    let (Some(node), [id]) = (state.canvas.node.take(), &state.selection[..]) else {
        return false;
    };
    let id = *id;
    let Some(ShapeKind::Path { path }) = w.project.shape(id).map(|s| &s.kind) else {
        return false;
    };
    match nodes::delete_node(path, &node) {
        Some(path) => {
            state.run(
                w,
                Command::SetShapeKind {
                    id,
                    kind: ShapeKind::Path { path },
                },
            );
        }
        None if node.handle > 0 => {}
        None => {
            state.run(w, Command::DeleteShapes { ids: vec![id] });
        }
    }
    true
}

fn tab_tool(ui: &Ui, state: &mut State, w: &mut Workspace, response: &Response, pointer: Pos2) {
    ui.set_cursor_icon(CursorIcon::Crosshair);
    if !response.clicked() {
        return;
    }
    let here = state.view.to_bed(pointer);
    let reach = state.view.mm(PICK_PX * 1.5);
    let Some(id) = state.scene.pick(&w.project, here, reach) else {
        return;
    };
    state.selection = vec![id];
    let Some(shape) = w.project.shape(id).cloned() else {
        return;
    };
    if matches!(shape.kind, ShapeKind::Group { .. } | ShapeKind::Image(_)) {
        let text = state.t(
            "Dégroupez d'abord : les attaches se posent sur un contour simple.",
            "Ungroup first: tabs go on a single outline.",
        );
        return state.toast(crate::state::Tone::Bad, text.to_owned());
    }
    let affine = shape.affine();
    let mut tabs = shape.tabs.clone();
    let old = tabs
        .iter()
        .position(|t| (affine * Point::new(t[0], t[1])).distance(here) <= reach);
    if let Some(index) = old {
        tabs.remove(index);
    } else {
        // Put it exactly on the line.
        let on_line = state
            .scene
            .get(id)
            .into_iter()
            .flat_map(|d| d.parts.iter().flat_map(|p| &p.lines))
            .flat_map(|l| l.segments())
            .map(|(a, b)| {
                let e = b - a;
                let t = ((here - a).dot(e) / e.hypot2().max(1e-12)).clamp(0.0, 1.0);
                a + e * t
            })
            .min_by(|a, b| a.distance(here).total_cmp(&b.distance(here)));
        let Some(p) = on_line.filter(|p| p.distance(here) <= reach) else {
            return;
        };
        let p = affine.inverse() * p;
        tabs.push([p.x, p.y]);
    }
    state.run(w, Command::SetTabs { id, tabs });
}

/// Shows in red what a click removes: the stretch of line between the two
/// nearest crossings.
fn trim_tool(ui: &Ui, state: &mut State, w: &mut Workspace, response: &Response, pointer: Pos2) {
    state.canvas.trimmed = None;
    if !response.contains_pointer() {
        return;
    }
    // The scissors are drawn instead.
    ui.set_cursor_icon(CursorIcon::None);
    let here = state.view.to_bed(pointer);
    let reach = state.view.mm(PICK_PX * 1.5);
    let Some(id) = state.scene.pick_line(&w.project, here, reach) else {
        return;
    };
    let grouped = w
        .project
        .shape(id)
        .is_some_and(|s| matches!(s.kind, ShapeKind::Group { .. }));
    if grouped {
        if response.clicked() {
            state.problem(&cb_core::CommandError::GroupedShape);
        }
        return;
    }
    let revision = w.registry.revision();
    let known = state
        .canvas
        .trimmer
        .as_ref()
        .is_some_and(|(r, shape, _)| (*r, *shape) == (revision, id));
    if !known {
        state.canvas.trimmer = Trimmer::new(&w.project, id).map(|t| (revision, id, t));
    }
    let section = state
        .canvas
        .trimmer
        .as_ref()
        .and_then(|(_, _, t)| t.section(here));
    let Some(section) = section.filter(|s| s.distance <= reach) else {
        return;
    };
    if response.clicked() {
        let join = !ui.input(|i| i.modifiers.command);
        state.selection.clear();
        let at = [here.x, here.y];
        state.run(w, Command::Trim { id, at, join });
    } else {
        state.canvas.trimmed = Some(section.path);
    }
}

fn text_tool(ui: &Ui, state: &mut State, w: &mut Workspace, response: &Response, pointer: Pos2) {
    ui.set_cursor_icon(CursorIcon::Text);
    if !response.clicked() {
        return;
    }
    let p = state.view.to_bed(pointer);
    let p = snap_point(ui, state, w, p);
    state.canvas.guides = (None, None);
    let mut spec = state.text.clone();
    if spec.text.is_empty() {
        spec.text = state.t("Texte", "Text").into();
    }
    let kind = ShapeKind::Text(TextShape {
        spec,
        outline: BezPath::new(),
    });
    let shape = NewShape::new(state.layer, kind).at(p.x, p.y);
    state.run_and_select(w, Command::add(shape));
    if !state.selection.is_empty() {
        state.tool = Tool::Select;
        state.ask(Action::Show(Dialog::TextEditor));
    }
}

fn measure_tool(
    ui: &Ui,
    state: &mut State,
    w: &Workspace,
    response: &Response,
    pointer: Pos2,
    origin: Pos2,
) {
    ui.set_cursor_icon(CursorIcon::Crosshair);
    if response.drag_started_by(PointerButton::Primary) {
        let p = state.view.to_bed(origin);
        let p = snap_point(ui, state, w, p);
        state.canvas.measure = Some((p, p));
    }
    if response.dragged_by(PointerButton::Primary)
        && let Some((from, _)) = state.canvas.measure
    {
        let p = state.view.to_bed(pointer);
        let p = snap_point(ui, state, w, p);
        state.canvas.measure = Some((from, p));
    }
    if response.clicked() {
        state.canvas.measure = None;
    }
    if response.drag_stopped() {
        state.canvas.guides = (None, None);
    }
}

fn laser_tool(ui: &Ui, state: &mut State, w: &mut Workspace, response: &Response, pointer: Pos2) {
    ui.set_cursor_icon(CursorIcon::Crosshair);
    if !response.clicked() {
        return;
    }
    let target = state.view.to_bed(pointer);
    move_head_to(state, w, target);
}

/// Moves the head, laser off, to a point of the bed.
pub fn move_head_to(state: &mut State, w: &mut Workspace, target: Point) {
    if w.settings.rotary.enabled {
        let text = state.t(
            "Avec le rotatif, placez la tête avec les flèches.",
            "With the rotary, move the head with the arrows.",
        );
        return state.toast(crate::state::Tone::Bad, text);
    }
    let speed = state
        .settings
        .jog_speed_mm_min
        .min(w.settings.max_speed_mm_min);
    if let Err(e) = w.go_to(target, speed) {
        state.refused(&e);
    }
}

fn context_menu(state: &mut State, w: &Workspace, response: &Response) {
    if state.tool != Tool::Select {
        return;
    }
    response.context_menu(|ui| {
        let some = !state.selection.is_empty();
        let lang = state.lang();
        if crate::making::selected_picture(state, w).is_some() {
            let action = Action::Show(Dialog::Trace);
            if ui.button(action.label(lang)).clicked() {
                state.ask(action);
                ui.close();
            }
            ui.separator();
        }
        for group in [
            &[Action::Cut, Action::Copy, Action::Duplicate, Action::Delete][..],
            &[Action::Group, Action::Ungroup, Action::ConvertToPath],
            &[
                Action::MirrorH,
                Action::MirrorV,
                Action::Align(AlignMode::BedCenter),
            ],
            &[Action::Show(Dialog::Nest), Action::ZoomSelection],
        ] {
            for action in group {
                if ui
                    .add_enabled(some, egui::Button::new(action.label(lang)))
                    .clicked()
                {
                    state.ask(*action);
                    ui.close();
                }
            }
            ui.separator();
        }
        if ui.button(Action::Paste.label(lang)).clicked() {
            state.ask(Action::Paste);
            ui.close();
        }
    });
}

fn draw_bed(painter: &Painter, state: &State, w: &Workspace) {
    let view = &state.view;
    let bed = w.project.bed.rect();
    let r = view.rect_to_screen(bed);
    painter.rect_filled(r, 0.0, Color32::WHITE);
    if state.settings.show_grid {
        draw_grid(
            &painter.with_clip_rect(r.intersect(painter.clip_rect())),
            state,
        );
    }
    painter.rect_stroke(
        r,
        0.0,
        Stroke::new(1.0, theme::BACKGROUND),
        StrokeKind::Outside,
    );
    let zero = view.to_screen(Point::ZERO);
    let red = Color32::from_rgb(0xD6, 0x3B, 0x3B);
    let green = Color32::from_rgb(0x2E, 0x9E, 0x5B);
    painter.line_segment([zero, pos2(r.right(), zero.y)], Stroke::new(1.6, red));
    painter.line_segment([zero, pos2(zero.x, r.top())], Stroke::new(1.6, green));
    // Machine origin, which can be another corner.
    let options = w.job_options(None);
    let origin = view.to_screen(options.zero_on_bed());
    painter.circle(
        origin,
        5.0,
        theme::CYAN_BRIGHT,
        Stroke::new(1.5, Color32::WHITE),
    );
}

fn draw_grid(painter: &Painter, state: &State) {
    let view = &state.view;
    let mut step = state.settings.grid_mm;
    while step * view.scale < 7.0 {
        step *= 10.0;
    }
    let visible = view.visible();
    let light = Stroke::new(1.0, Color32::from_rgb(0xE8, 0xEC, 0xF0));
    let strong = Stroke::new(1.0, Color32::from_rgb(0xC9, 0xD1, 0xD9));
    let area = painter.clip_rect();
    for (low, high, vertical) in [
        (visible.x0, visible.x1, true),
        (visible.y0, visible.y1, false),
    ] {
        let first = (low.max(0.0) / step).floor() as i64;
        let last = (high / step).ceil() as i64;
        for i in first..=last.min(first + 5000) {
            let v = i as f64 * step;
            let stroke = if i % 10 == 0 { strong } else { light };
            if vertical {
                let x = view.to_screen(Point::new(v, 0.0)).x;
                painter.vline(x, area.y_range(), stroke);
            } else {
                let y = view.to_screen(Point::new(0.0, v)).y;
                painter.hline(area.x_range(), y, stroke);
            }
        }
    }
}

fn draw_shapes(ui: &Ui, painter: &Painter, state: &mut State, w: &Workspace) {
    let visible = state.view.visible();
    let editing = state.tool == Tool::Nodes && state.canvas.live_path.is_some();
    for shape in w.project.shapes() {
        let selected = state.selection.contains(&shape.id);
        if selected && editing {
            continue;
        }
        let live = if selected { state.canvas.live } else { None };
        let Some(bounds) = state.scene.get(shape.id).map(|d| d.bounds) else {
            continue;
        };
        let hidden = bounds.x1 < visible.x0
            || bounds.x0 > visible.x1
            || bounds.y1 < visible.y0
            || bounds.y0 > visible.y1;
        if hidden && live.is_none() {
            continue;
        }
        draw_pictures(ui, painter, state, w, shape.id, live);
        let Some(drawn) = state.scene.get(shape.id) else {
            continue;
        };
        for part in &drawn.parts {
            let Some(layer) = w.project.layer(part.layer).filter(|l| l.visible) else {
                continue;
            };
            let place = |p: Point| state.view.to_screen(live.map_or(p, |a| a * p));
            let mut color = theme::rgb(layer.color);
            if !layer.is_burned() && !layer.is_guide_layer() {
                color = color.gamma_multiply(0.4);
            }
            if matches!(
                layer.mode,
                CutMode::Fill | CutMode::OffsetFill | CutMode::Image
            ) && part.picture.is_none()
            {
                let mut mesh = Mesh::default();
                let tint = color.gamma_multiply(0.55);
                for band in part.fill() {
                    let base = mesh.vertices.len() as u32;
                    for p in band {
                        mesh.colored_vertex(place(*p), tint);
                    }
                    mesh.add_triangle(base, base + 1, base + 2);
                    mesh.add_triangle(base, base + 2, base + 3);
                }
                painter.add(Shape::mesh(mesh));
            }
            let width = if selected { 2.0 } else { 1.3 };
            for line in &part.lines {
                let points: Vec<Pos2> = line.points.iter().map(|p| place(*p)).collect();
                if part.layer.is_guide_layer() {
                    let mut points = points;
                    if line.closed {
                        points.extend(points.first().copied());
                    }
                    painter.extend(Shape::dashed_line(&points, (width, color), 7.0, 4.0));
                } else if line.closed {
                    painter.add(Shape::closed_line(points, (width, color)));
                } else {
                    painter.add(Shape::line(points, (width, color)));
                }
            }
        }
        let affine = live.unwrap_or(Affine::IDENTITY) * shape.affine();
        for tab in &shape.tabs {
            let p = state.view.to_screen(affine * Point::new(tab[0], tab[1]));
            let mark = Rect::from_center_size(p, vec2(8.0, 8.0));
            painter.rect(
                mark,
                1.0,
                theme::AMBER,
                Stroke::new(1.0, Color32::BLACK),
                StrokeKind::Inside,
            );
        }
    }
}

fn draw_pictures(
    ui: &Ui,
    painter: &Painter,
    state: &mut State,
    w: &Workspace,
    id: ShapeId,
    live: Option<Affine>,
) {
    let pictures: Vec<_> = state
        .scene
        .get(id)
        .into_iter()
        .flat_map(|d| &d.parts)
        .filter(|p| w.project.layer(p.layer).is_none_or(|l| l.visible))
        .filter_map(|p| p.picture.clone())
        .collect();
    for (image, affine) in pictures {
        let affine = live.unwrap_or(Affine::IDENTITY) * affine;
        let texture = state.scene.texture(ui.ctx(), &image);
        let (x, y) = (image.width_mm / 2.0, image.height_mm / 2.0);
        let mut mesh = Mesh::with_texture(texture.id());
        for (px, py, u, v) in [
            (-x, y, 0.0, 0.0),
            (x, y, 1.0, 0.0),
            (x, -y, 1.0, 1.0),
            (-x, -y, 0.0, 1.0),
        ] {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: state.view.to_screen(affine * Point::new(px, py)),
                uv: pos2(u, v),
                color: Color32::WHITE,
            });
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(Shape::mesh(mesh));
    }
}

fn draw_selection(painter: &Painter, state: &State, w: &Workspace) {
    let cyan = Stroke::new(1.3, theme::CYAN_BRIGHT);
    for (value, vertical) in [
        (state.canvas.guides.0, true),
        (state.canvas.guides.1, false),
    ] {
        let Some(v) = value else {
            continue;
        };
        let p = state.view.to_screen(Point::new(v, v));
        let area = painter.clip_rect();
        let stroke = Stroke::new(1.0, theme::CYAN);
        if vertical {
            painter.vline(p.x, area.y_range(), stroke);
        } else {
            painter.hline(area.x_range(), p.y, stroke);
        }
    }
    if state.tool == Tool::Nodes {
        return draw_nodes(painter, state, w);
    }
    let Some(bounds) = state.selection_bounds(w) else {
        return;
    };
    if let Some(live) = state.canvas.live {
        let r = state.view.rect_to_screen(bounds);
        let corners = [
            r.left_bottom(),
            r.right_bottom(),
            r.right_top(),
            r.left_top(),
        ]
        .map(|c| state.view.to_screen(live * state.view.to_bed(c)));
        painter.add(Shape::closed_line(corners.to_vec(), cyan));
        return;
    }
    let r = state.view.rect_to_screen(bounds);
    painter.rect_stroke(r, 0.0, cyan, StrokeKind::Middle);
    if state.tool != Tool::Select {
        return;
    }
    let size = state.settings.handle_px;
    for (_, _, p) in resize_handles(r) {
        painter.rect(
            Rect::from_center_size(p, vec2(size, size)),
            1.0,
            Color32::WHITE,
            cyan,
            StrokeKind::Middle,
        );
    }
    for p in rotate_handles(r) {
        painter.circle(
            p,
            size * 0.55,
            theme::CYAN_BRIGHT,
            Stroke::new(1.3, Color32::WHITE),
        );
    }
}

fn draw_nodes(painter: &Painter, state: &State, w: &Workspace) {
    let [id] = state.selection[..] else {
        return;
    };
    let Some(shape) = w.project.shape(id) else {
        return;
    };
    let ShapeKind::Path { path } = &shape.kind else {
        return;
    };
    let path = state
        .canvas
        .live_path
        .clone()
        .unwrap_or_else(|| shape.affine() * path.clone());
    let color = w
        .project
        .layer(shape.layer)
        .map_or(Color32::BLACK, |l| theme::rgb(l.color));
    if state.canvas.live_path.is_some() {
        draw_path(painter, &state.view, &path, Stroke::new(1.6, color));
    }
    let size = state.settings.handle_px;
    for node in nodes::nodes(&path) {
        let p = state.view.to_screen(node.at);
        let chosen = state
            .canvas
            .node
            .is_some_and(|n| (n.element, n.handle) == (node.element, node.handle));
        let fill = if chosen {
            theme::CYAN_BRIGHT
        } else {
            Color32::WHITE
        };
        let edge = Stroke::new(1.3, theme::CYAN);
        if let Some(owner) = node.owner {
            painter.line_segment(
                [p, state.view.to_screen(owner)],
                Stroke::new(1.0, theme::CYAN),
            );
            painter.circle(p, size * 0.4, fill, edge);
        } else {
            let r = Rect::from_center_size(p, vec2(size, size));
            painter.rect(r, 0.0, fill, edge, StrokeKind::Middle);
        }
    }
}

fn draw_path(painter: &Painter, view: &View, path: &BezPath, stroke: Stroke) {
    for line in cb_core::geom::flatten(path, 0.02) {
        let points: Vec<Pos2> = line.points.iter().map(|p| view.to_screen(*p)).collect();
        if line.closed {
            painter.add(Shape::closed_line(points, stroke));
        } else {
            painter.add(Shape::line(points, stroke));
        }
    }
}

fn bubble(painter: &Painter, at: Pos2, text: &str) {
    let font = FontId::proportional(12.0);
    let galley = painter.layout_no_wrap(text.to_owned(), font, Color32::WHITE);
    let area = painter.clip_rect();
    let size = galley.size() + vec2(12.0, 8.0);
    let mut r = Rect::from_min_size(at + vec2(14.0, 14.0), size);
    // Stay in view near the edges.
    if r.right() > area.right() {
        r = r.translate(vec2(-size.x - 28.0, 0.0));
    }
    if r.bottom() > area.bottom() {
        r = r.translate(vec2(0.0, -size.y - 28.0));
    }
    painter.rect_filled(r, 3.0, theme::BACKGROUND);
    painter.galley(r.min + vec2(6.0, 4.0), galley, Color32::WHITE);
}

fn draw_tool(painter: &Painter, state: &State, w: &Workspace) {
    let view = &state.view;
    let unit = state.unit();
    let size = |v: f64| format!("{:.*}", unit.decimals(), unit.show(v));
    let ink = Stroke::new(
        1.6,
        theme::rgb(w.project.layer(state.layer).map_or([0; 3], |l| l.color)),
    );
    if state.tool == Tool::Trim {
        if let Some(path) = &state.canvas.trimmed {
            draw_path(painter, view, path, Stroke::new(3.5, theme::RED));
        }
        if let Some(p) = state.canvas.cursor {
            // The blades cross on the pointer.
            let p = view.to_screen(p);
            let place = Rect::from_center_size(p - vec2(3.0, 0.0), vec2(26.0, 26.0));
            let active = state.canvas.trimmed.is_some();
            let ink = if active {
                theme::RED
            } else {
                theme::BACKGROUND
            };
            painter.circle_filled(place.center(), 15.0, Color32::from_white_alpha(200));
            crate::icons::paint(painter, place, crate::icons::Icon::Scissors, ink, ink);
        }
    }
    if let Drag::Marquee(from) = state.canvas.drag
        && let Some(to) = state.canvas.cursor
    {
        let r = Rect::from_two_pos(view.to_screen(from), view.to_screen(to));
        painter.rect(
            r,
            0.0,
            theme::CYAN.gamma_multiply(0.15),
            Stroke::new(1.0, theme::CYAN),
            StrokeKind::Middle,
        );
    }
    if let (Drag::Draw(_), Some(path)) = (&state.canvas.drag, &state.canvas.live_path) {
        draw_path(painter, view, path, ink);
        let b = cb_core::kurbo::Shape::bounding_box(path);
        if let Some(p) = state.canvas.cursor {
            let text = format!("{} × {} {}", size(b.width()), size(b.height()), unit.name());
            bubble(painter, view.to_screen(p), &text);
        }
    }
    if let (Some(first), Some(cursor)) = (state.canvas.line.first(), state.canvas.cursor) {
        let points = state.canvas.line.iter().chain([&cursor]);
        let points: Vec<Pos2> = points.map(|p| view.to_screen(*p)).collect();
        painter.add(Shape::line(points, ink));
        let start = view.to_screen(*first);
        painter.circle(start, 4.5, Color32::WHITE, Stroke::new(1.5, theme::CYAN));
        if let Some(last) = state.canvas.line.last() {
            let text = format!("{} {}", size(last.distance(cursor)), unit.name());
            bubble(painter, view.to_screen(cursor), &text);
        }
    }
    if let Some((a, b)) = state.canvas.measure {
        let (pa, pb) = (view.to_screen(a), view.to_screen(b));
        painter.line_segment([pa, pb], Stroke::new(1.8, theme::CYAN));
        for p in [pa, pb] {
            painter.circle(p, 3.5, Color32::WHITE, Stroke::new(1.5, theme::CYAN));
        }
        let d = b - a;
        let text = format!(
            "{} {}   ΔX {}   ΔY {}   {:.1}°",
            size(d.hypot()),
            unit.name(),
            size(d.x),
            size(d.y),
            d.atan2().to_degrees()
        );
        bubble(painter, pb, &text);
    }
}

/// Where the job will be burnt when it starts from the head, which can be far
/// from the drawing.
pub fn job_box(state: &State, w: &Workspace) -> Option<BedRect> {
    let estimate = state.estimates.summary()?.job.as_ref().ok()?;
    let options = w.job_options(None);
    if options.start != StartMode::CurrentPosition || options.rotary.is_some() {
        return None;
    }
    let head = w.head()?;
    Some(estimate.area + (head - options.anchor.point(estimate.placed)))
}

fn draw_job_box(painter: &Painter, state: &State, w: &Workspace) {
    let Some(area) = job_box(state, w) else {
        return;
    };
    let r = state.view.rect_to_screen(area);
    let corners = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    let stroke = Stroke::new(1.6, theme::AMBER);
    painter.extend(Shape::dashed_line(&corners, stroke, 7.0, 5.0));
}

fn draw_head(painter: &Painter, state: &State, w: &Workspace) {
    let Some(p) = w.head() else {
        return;
    };
    let p = state.view.to_screen(p);
    let stroke = Stroke::new(1.8, theme::RED);
    painter.circle_stroke(p, 6.0, stroke);
    for d in [
        vec2(1.0, 0.0),
        vec2(-1.0, 0.0),
        vec2(0.0, 1.0),
        vec2(0.0, -1.0),
    ] {
        painter.line_segment([p + d * 3.0, p + d * 11.0], stroke);
    }
    let name = state.t("Tête", "Head");
    bubble(painter, p + vec2(16.0, -16.0), name);
}

fn draw_rulers(painter: &Painter, full: Rect, state: &State) {
    let view = &state.view;
    let area = view.area;
    let unit = state.unit();
    let font = FontId::proportional(9.5);
    for r in [
        Rect::from_min_max(full.min, pos2(full.right(), area.top())),
        Rect::from_min_max(pos2(full.left(), area.bottom()), full.max),
        Rect::from_min_max(full.min, pos2(area.left(), full.bottom())),
        Rect::from_min_max(pos2(area.right(), full.top()), full.max),
    ] {
        painter.rect_filled(r, 0.0, theme::BACKGROUND);
    }
    let step = nice_step(unit.show(view.mm(55.0)));
    let small = step / 5.0;
    let decimals = if step >= 1.0 {
        0
    } else {
        (-step.log10().floor()).clamp(0.0, 6.0) as usize
    };
    let visible = view.visible();
    let stroke = Stroke::new(1.0, theme::MUTED);
    for horizontal in [true, false] {
        let (low, high) = if horizontal {
            (visible.x0, visible.x1)
        } else {
            (visible.y0, visible.y1)
        };
        let first = (unit.show(low) / small).ceil() as i64;
        let last = (unit.show(high) / small).floor() as i64;
        for i in first..=last.min(first + 2000) {
            let value = i as f64 * small;
            let mm = unit.read(value);
            let major = i % 5 == 0;
            let length = if major { 7.0 } else { 3.5 };
            let p = view.to_screen(Point::new(mm, mm));
            let label = format!("{:.*}", decimals, value + 0.0);
            if horizontal {
                let (t, b) = (area.top(), area.bottom());
                painter.vline(p.x, t - length..=t, stroke);
                painter.vline(p.x, b..=b + length, stroke);
                // Keep the numbers out of the corners.
                if major && area.shrink(8.0).x_range().contains(p.x) {
                    let color = theme::MUTED;
                    painter.text(
                        pos2(p.x, t - 7.0),
                        Align2::CENTER_BOTTOM,
                        &label,
                        font.clone(),
                        color,
                    );
                    painter.text(
                        pos2(p.x, b + 7.0),
                        Align2::CENTER_TOP,
                        &label,
                        font.clone(),
                        color,
                    );
                }
            } else {
                let (l, r) = (area.left(), area.right());
                painter.hline(l - length..=l, p.y, stroke);
                painter.hline(r..=r + length, p.y, stroke);
                if major && area.shrink(12.0).y_range().contains(p.y) {
                    for (x, turn) in [(l - 7.0, -1.0), (r + 7.0, 1.0)] {
                        vertical_text(painter, pos2(x, p.y), &label, &font, turn);
                    }
                }
            }
        }
    }
    if let Some(cursor) = state.canvas.cursor {
        let p = view.to_screen(cursor);
        if area.contains(p) {
            let mark = Stroke::new(1.0, theme::CYAN_BRIGHT);
            painter.vline(p.x, full.top()..=area.top(), mark);
            painter.vline(p.x, area.bottom()..=full.bottom(), mark);
            painter.hline(full.left()..=area.left(), p.y, mark);
            painter.hline(area.right()..=full.right(), p.y, mark);
        }
    }
}

/// Text turned by a quarter, centered on `at` and growing away from the bed.
fn vertical_text(painter: &Painter, at: Pos2, text: &str, font: &FontId, turn: f32) {
    let galley = painter.layout_no_wrap(text.to_owned(), font.clone(), theme::MUTED);
    let size = galley.size();
    let pos = at + vec2(turn * size.y, turn * -size.x / 2.0);
    let mut shape = egui::epaint::TextShape::new(pos, galley, theme::MUTED);
    shape.angle = turn * std::f32::consts::FRAC_PI_2;
    painter.add(shape);
}

/// One line that tells how the current tool works.
fn tool_hint(ui: &mut Ui, area: Rect, state: &mut State) {
    let text = match state.tool {
        Tool::Select => return,
        Tool::Lines => state.t(
            "Cliquez pour poser les points. Entrée termine, un clic sur le premier point ferme.",
            "Click to place points. Enter ends the line, a click on the first point closes it.",
        ),
        Tool::Rectangle | Tool::Ellipse => state.t(
            "Glissez pour dessiner. Maj : côtés égaux. Ctrl : depuis le centre.",
            "Drag to draw. Shift: equal sides. Ctrl: from the center.",
        ),
        Tool::Polygon => state.t("Glissez depuis le centre.", "Drag from the center."),
        Tool::Nodes => state.t(
            "Glissez un point. Double-clic : ajouter. Suppr : enlever. Alt + clic : droite ou courbe.",
            "Drag a point. Double-click: add. Delete: remove. Alt + click: straight or curved.",
        ),
        Tool::Tabs => state.t(
            "Cliquez sur un contour pour poser ou enlever une attache.",
            "Click an outline to add or remove a tab.",
        ),
        Tool::Trim => state.t(
            "Cliquez sur un trait : la partie en rouge, entre deux croisements, disparaît. Ctrl : ne pas relier le reste.",
            "Click a line: the red part, between two crossings, goes away. Ctrl: do not join the rest.",
        ),
        Tool::Retouch => state.t(
            "Peignez ce que le laser doit refaire. Ctrl : enlever un trait.",
            "Paint what the laser must do again. Ctrl: remove a stroke.",
        ),
        Tool::Text => state.t("Cliquez pour placer le texte.", "Click to place the text."),
        Tool::Measure => state.t("Glissez entre deux points.", "Drag between two points."),
        Tool::MoveLaser => state.t(
            "Cliquez sur le plateau pour y amener la tête, laser éteint.",
            "Click the bed to move the head there, laser off.",
        ),
    };
    let text = text.to_owned();
    let options = state.tool == Tool::Polygon;
    let (sides, star) = (state.t("côtés", "sides"), state.t("étoile", "star"));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area.shrink(8.0))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    egui::Frame::new()
        .fill(theme::BACKGROUND.gamma_multiply(0.92))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(9, 5))
        .show(&mut child, |ui| {
            ui.horizontal(|ui| {
                ui.label(text);
                if options {
                    ui.add(
                        egui::DragValue::new(&mut state.polygon_sides)
                            .range(3..=60)
                            .suffix(format!(" {sides}")),
                    );
                    ui.checkbox(&mut state.star, star);
                }
            });
            if state.tool == Tool::Retouch {
                ui.horizontal(|ui| crate::retouch::options(ui, state));
            }
        });
}

/// Layer given to the selection, or to the next shapes.
pub fn choose_layer(state: &mut State, w: &mut Workspace, layer: LayerId) {
    state.layer = layer;
    if !state.selection.is_empty() {
        let ids = state.selection.clone();
        state.run(w, Command::SetShapeLayer { ids, layer });
    }
}
