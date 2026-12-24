//! Every change to a project is a [`Command`] run by a [`CommandRegistry`].
//!
//! Undo keeps the project as it was before each command. Shapes are shared
//! through `Arc`, so a saved state costs one pointer per shape and undoing
//! brings back the exact numbers.

use crate::geom::{Join, Region, RegionOp};
use crate::image::ImageData;
use crate::layer::{CutLayer, LayerError, LayerId};
use crate::project::{BedConfig, Page, Project, VariableData};
use crate::shape::{NewShape, Shape, ShapeError, ShapeId, ShapeKind, bounds_of};
use crate::text::{FontBook, TextError, TextShape};
use kurbo::{Affine, Point, Rect};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

/// Copies one array command may create.
pub const MAX_COPIES: u32 = 10_000;
const MAX_BATCH_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CommandError {
    #[error("shape {0} does not exist on this page")]
    UnknownShape(ShapeId),
    #[error("no shape is selected")]
    NothingSelected,
    #[error("this operation needs at least {0} shapes")]
    NotEnoughShapes(usize),
    #[error("the shapes have no closed outline to work with")]
    NoClosedArea,
    #[error("the result is empty")]
    EmptyResult,
    #[error("{0} is not a valid value")]
    BadValue(&'static str),
    #[error("page {0} does not exist")]
    UnknownPage(usize),
    #[error("ungroup the shapes first")]
    GroupedShape,
    #[error("a project keeps at least one page")]
    LastPage,
    #[error("batches are nested too deeply")]
    NestedBatch,
    #[error(transparent)]
    Shape(#[from] ShapeError),
    #[error(transparent)]
    Layer(#[from] LayerError),
    #[error(transparent)]
    Text(#[from] TextError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BooleanOp {
    /// Merge everything selected, overlapping letters included.
    Weld,
    Union,
    /// Remove the later shapes from the first one.
    Difference,
    Intersection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OffsetCorner {
    #[default]
    Round,
    Miter,
    Bevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignMode {
    Left,
    CenterX,
    Right,
    Top,
    CenterY,
    Bottom,
    /// Center the selection as a whole on the bed.
    BedCenter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    X,
    Y,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StackOrder {
    Front,
    Back,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    AddShapes {
        shapes: Vec<NewShape>,
    },
    DeleteShapes {
        ids: Vec<ShapeId>,
    },
    /// Applies `[a, b, c, d, e, f]` on top of each shape's own transform.
    TransformShapes {
        ids: Vec<ShapeId>,
        matrix: [f64; 6],
    },
    /// Replaces the geometry of a shape and keeps its place.
    SetShapeKind {
        id: ShapeId,
        kind: ShapeKind,
    },
    RenameShape {
        id: ShapeId,
        name: String,
    },
    SetShapeLayer {
        ids: Vec<ShapeId>,
        layer: LayerId,
    },
    UpdateLayer {
        layer: CutLayer,
    },
    Group {
        ids: Vec<ShapeId>,
    },
    Ungroup {
        ids: Vec<ShapeId>,
    },
    ConvertToPath {
        ids: Vec<ShapeId>,
    },
    Boolean {
        op: BooleanOp,
        ids: Vec<ShapeId>,
    },
    /// Removes the stretch of an outline nearest to `at`, between the lines
    /// that cross it.
    Trim {
        id: ShapeId,
        at: [f64; 2],
        /// Join what is left to open lines that end at the same place.
        #[serde(default = "yes")]
        join: bool,
    },
    /// Adds outlines at `distance_mm`, inside when negative.
    OffsetShapes {
        ids: Vec<ShapeId>,
        distance_mm: f64,
        #[serde(default)]
        corner: OffsetCorner,
        #[serde(default)]
        delete_originals: bool,
    },
    GridArray {
        ids: Vec<ShapeId>,
        columns: u32,
        rows: u32,
        /// Space between copies, added to the selection size.
        gap_x_mm: f64,
        gap_y_mm: f64,
    },
    CircularArray {
        ids: Vec<ShapeId>,
        count: u32,
        center: [f64; 2],
        total_angle_deg: f64,
        rotate_copies: bool,
    },
    Align {
        ids: Vec<ShapeId>,
        mode: AlignMode,
    },
    /// Same gap between neighbours.
    Distribute {
        ids: Vec<ShapeId>,
        axis: Axis,
    },
    Reorder {
        ids: Vec<ShapeId>,
        order: StackOrder,
    },
    SetTabs {
        id: ShapeId,
        tabs: Vec<[f64; 2]>,
    },
    SetBed {
        bed: BedConfig,
        machine: Option<String>,
    },
    AddPage {
        name: String,
    },
    RemovePage {
        index: usize,
    },
    RenamePage {
        index: usize,
        name: String,
    },
    SelectPage {
        index: usize,
    },
    /// Stores the values and redraws the texts that use them.
    SetVariables {
        variables: VariableData,
    },
    SetProjectInfo {
        name: String,
        notes: String,
    },
    /// Runs all the commands or none, as a single undo step.
    Batch {
        commands: Vec<Command>,
    },
}

fn yes() -> bool {
    true
}

/// What a command produced.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Outcome {
    pub created: Vec<ShapeId>,
}

struct Entry {
    command: Command,
    before: Project,
    /// Gesture that produced the entry, to merge the steps of one drag.
    gesture: Option<u64>,
}

/// Runs commands and remembers how to undo them.
pub struct CommandRegistry {
    undo: VecDeque<Entry>,
    redo: Vec<Entry>,
    limit: usize,
    revision: u64,
}

impl Default for CommandRegistry {
    fn default() -> Self {
        Self::new(200)
    }
}

impl CommandRegistry {
    pub fn new(limit: usize) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            limit: limit.max(1),
            revision: 0,
        }
    }

    /// Runs a command. On error the project is left untouched.
    pub fn execute(
        &mut self,
        project: &mut Project,
        command: Command,
    ) -> Result<Outcome, CommandError> {
        self.run(project, command, None)
    }

    /// Like [`Self::execute`], but consecutive calls with the same `gesture`
    /// become one undo step.
    pub fn execute_in_gesture(
        &mut self,
        project: &mut Project,
        command: Command,
        gesture: u64,
    ) -> Result<Outcome, CommandError> {
        self.run(project, command, Some(gesture))
    }

    fn run(
        &mut self,
        project: &mut Project,
        command: Command,
        gesture: Option<u64>,
    ) -> Result<Outcome, CommandError> {
        let mut next = project.clone();
        let outcome = apply(&mut next, &command, 0)?;
        let before = std::mem::replace(project, next);
        self.redo.clear();
        self.revision += 1;
        if gesture.is_some()
            && let Some(last) = self.undo.back_mut()
            && last.gesture == gesture
        {
            last.command = command;
            return Ok(outcome);
        }
        self.undo.push_back(Entry {
            command,
            before,
            gesture,
        });
        if self.undo.len() > self.limit {
            self.undo.pop_front();
        }
        Ok(outcome)
    }

    /// Returns `false` when there is nothing to undo.
    pub fn undo(&mut self, project: &mut Project) -> bool {
        let Some(mut entry) = self.undo.pop_back() else {
            return false;
        };
        std::mem::swap(project, &mut entry.before);
        self.redo.push(entry);
        self.revision += 1;
        true
    }

    /// Returns `false` when there is nothing to redo.
    pub fn redo(&mut self, project: &mut Project) -> bool {
        let Some(mut entry) = self.redo.pop() else {
            return false;
        };
        std::mem::swap(project, &mut entry.before);
        // A later drag must not merge into a step that was undone.
        entry.gesture = None;
        self.undo.push_back(entry);
        self.revision += 1;
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn last_command(&self) -> Option<&Command> {
        self.undo.back().map(|e| &e.command)
    }

    /// Changes with every edit, undo and redo. Used to refresh caches.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Forgets the history, for example after opening another project.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.revision += 1;
    }
}

fn apply(project: &mut Project, command: &Command, depth: usize) -> Result<Outcome, CommandError> {
    let created = match command {
        Command::AddShapes { shapes } => add_shapes(project, shapes)?,
        Command::DeleteShapes { ids } => {
            take(project, ids)?;
            vec![]
        }
        Command::TransformShapes { ids, matrix } => {
            let affine = Affine::new(*matrix);
            edit(project, ids, |shape| {
                shape.set_affine(affine * shape.affine());
            })?
        }
        Command::SetShapeKind { id, kind } => {
            let kind = prepare_kind(kind.clone(), &project.variables)?;
            edit(project, &[*id], |shape| shape.kind = kind.clone())?
        }
        Command::RenameShape { id, name } => {
            edit(project, &[*id], |shape| shape.name.clone_from(name))?
        }
        Command::SetShapeLayer { ids, layer } => {
            edit(project, ids, |shape| shape.set_layer(*layer))?
        }
        Command::UpdateLayer { layer } => {
            layer.validate()?;
            if let Some(slot) = project.layers.get_mut(layer.id.index()) {
                *slot = layer.clone();
            }
            vec![]
        }
        Command::Group { ids } => group(project, ids)?,
        Command::Ungroup { ids } => ungroup(project, ids)?,
        Command::ConvertToPath { ids } => edit(project, ids, |shape| {
            if !matches!(shape.kind, ShapeKind::Image(_) | ShapeKind::Group { .. }) {
                shape.kind = ShapeKind::Path {
                    path: shape.kind.local_path(),
                };
            }
        })?,
        Command::Boolean { op, ids } => boolean(project, *op, ids)?,
        Command::Trim { id, at, join } => trim(project, *id, Point::new(at[0], at[1]), *join)?,
        Command::OffsetShapes {
            ids,
            distance_mm,
            corner,
            delete_originals,
        } => offset(project, ids, *distance_mm, *corner, *delete_originals)?,
        Command::GridArray {
            ids,
            columns,
            rows,
            gap_x_mm,
            gap_y_mm,
        } => grid_array(project, ids, (*columns, *rows), (*gap_x_mm, *gap_y_mm))?,
        Command::CircularArray {
            ids,
            count,
            center,
            total_angle_deg,
            rotate_copies,
        } => circular_array(
            project,
            ids,
            *count,
            Point::new(center[0], center[1]),
            *total_angle_deg,
            *rotate_copies,
        )?,
        Command::Align { ids, mode } => align(project, ids, *mode)?,
        Command::Distribute { ids, axis } => distribute(project, ids, *axis)?,
        Command::Reorder { ids, order } => {
            let moved = take(project, ids)?;
            let shapes = page_mut(project)?;
            let at = match order {
                StackOrder::Front => shapes.len(),
                StackOrder::Back => 0,
            };
            shapes.splice(at..at, moved);
            vec![]
        }
        Command::SetTabs { id, tabs } => {
            if tabs.iter().flatten().any(|v| !v.is_finite()) {
                return Err(CommandError::BadValue("tabs"));
            }
            edit(project, &[*id], |shape| shape.tabs.clone_from(tabs))?
        }
        Command::SetBed { bed, machine } => {
            if !bed.is_valid() {
                return Err(CommandError::BadValue("bed size"));
            }
            project.bed = bed.clone();
            project.machine.clone_from(machine);
            vec![]
        }
        Command::AddPage { name } => {
            project.pages.push(Page::new(name.clone()));
            project.active_page = project.pages.len() - 1;
            vec![]
        }
        Command::RemovePage { index } => {
            check_page(project, *index)?;
            if project.pages.len() == 1 {
                return Err(CommandError::LastPage);
            }
            project.pages.remove(*index);
            if project.active_page > *index || project.active_page == project.pages.len() {
                project.active_page -= 1;
            }
            vec![]
        }
        Command::RenamePage { index, name } => {
            check_page(project, *index)?;
            project.pages[*index].name.clone_from(name);
            vec![]
        }
        Command::SelectPage { index } => {
            check_page(project, *index)?;
            project.active_page = *index;
            vec![]
        }
        Command::SetVariables { variables } => {
            set_variables(project, variables)?;
            vec![]
        }
        Command::SetProjectInfo { name, notes } => {
            project.name.clone_from(name);
            project.notes.clone_from(notes);
            vec![]
        }
        Command::Batch { commands } => {
            if depth >= MAX_BATCH_DEPTH {
                return Err(CommandError::NestedBatch);
            }
            let mut created = Vec::new();
            for command in commands {
                created.extend(apply(project, command, depth + 1)?.created);
            }
            created
        }
    };
    Ok(Outcome { created })
}

fn check_page(project: &Project, index: usize) -> Result<(), CommandError> {
    if index < project.pages.len() {
        Ok(())
    } else {
        Err(CommandError::UnknownPage(index))
    }
}

fn page_mut(project: &mut Project) -> Result<&mut Vec<Arc<Shape>>, CommandError> {
    let index = project.active_page;
    project
        .pages
        .get_mut(index)
        .map(|p| &mut p.shapes)
        .ok_or(CommandError::UnknownPage(index))
}

fn next_id(project: &mut Project) -> ShapeId {
    let id = ShapeId(project.next_id.max(1));
    project.next_id = id.0 + 1;
    id
}

/// Checks that all the shapes exist, and returns them in drawing order.
fn find(project: &Project, ids: &[ShapeId]) -> Result<Vec<Arc<Shape>>, CommandError> {
    if ids.is_empty() {
        return Err(CommandError::NothingSelected);
    }
    let wanted: HashSet<ShapeId> = ids.iter().copied().collect();
    let found: Vec<Arc<Shape>> = project
        .shapes()
        .iter()
        .filter(|s| wanted.contains(&s.id))
        .cloned()
        .collect();
    if found.len() == wanted.len() {
        return Ok(found);
    }
    let known: HashSet<ShapeId> = found.iter().map(|s| s.id).collect();
    let missing = ids.iter().find(|id| !known.contains(id));
    Err(missing.map_or(CommandError::NothingSelected, |id| {
        CommandError::UnknownShape(*id)
    }))
}

/// Removes shapes from the page and returns them in drawing order.
fn take(project: &mut Project, ids: &[ShapeId]) -> Result<Vec<Arc<Shape>>, CommandError> {
    let found = find(project, ids)?;
    let gone: HashSet<ShapeId> = ids.iter().copied().collect();
    page_mut(project)?.retain(|s| !gone.contains(&s.id));
    Ok(found)
}

fn edit(
    project: &mut Project,
    ids: &[ShapeId],
    change: impl Fn(&mut Shape),
) -> Result<Vec<ShapeId>, CommandError> {
    find(project, ids)?;
    let wanted: HashSet<ShapeId> = ids.iter().copied().collect();
    for shape in page_mut(project)? {
        if wanted.contains(&shape.id) {
            let shape = Arc::make_mut(shape);
            change(shape);
            shape.validate()?;
        }
    }
    Ok(vec![])
}

/// Draws the outline of texts and checks everything else.
fn prepare_kind(kind: ShapeKind, variables: &VariableData) -> Result<ShapeKind, CommandError> {
    let kind = match kind {
        ShapeKind::Text(text) => {
            let resolved = variables.resolve(&text.spec.text);
            let outline = FontBook::system().outline(&text.spec, &resolved)?;
            ShapeKind::Text(TextShape {
                spec: text.spec,
                outline,
            })
        }
        other => other,
    };
    kind.validate()?;
    Ok(kind)
}

fn insert(
    project: &mut Project,
    name: String,
    layer: LayerId,
    affine: Affine,
    kind: ShapeKind,
) -> Result<ShapeId, CommandError> {
    let id = next_id(project);
    let shape = Shape {
        id,
        name,
        layer,
        transform: affine.as_coeffs(),
        kind,
        tabs: vec![],
    };
    shape.validate()?;
    page_mut(project)?.push(Arc::new(shape));
    Ok(id)
}

fn add_shapes(project: &mut Project, shapes: &[NewShape]) -> Result<Vec<ShapeId>, CommandError> {
    shapes
        .iter()
        .map(|new| {
            new.validate()?;
            let kind = prepare_kind(new.kind.clone(), &project.variables)?;
            let affine = Affine::new(new.transform);
            insert(project, new.name.clone(), new.layer, affine, kind)
        })
        .collect()
}

fn group(project: &mut Project, ids: &[ShapeId]) -> Result<Vec<ShapeId>, CommandError> {
    let children = take(project, ids)?;
    if children.len() < 2 {
        return Err(CommandError::NotEnoughShapes(2));
    }
    let layer = children[0].layer;
    let kind = ShapeKind::Group { children };
    Ok(vec![insert(
        project,
        String::new(),
        layer,
        Affine::IDENTITY,
        kind,
    )?])
}

fn ungroup(project: &mut Project, ids: &[ShapeId]) -> Result<Vec<ShapeId>, CommandError> {
    find(project, ids)?;
    let wanted: HashSet<ShapeId> = ids.iter().copied().collect();
    let mut created = Vec::new();
    let shapes = std::mem::take(page_mut(project)?);
    let mut kept = Vec::with_capacity(shapes.len());
    for shape in shapes {
        let ShapeKind::Group { children } = &shape.kind else {
            kept.push(shape);
            continue;
        };
        if !wanted.contains(&shape.id) {
            kept.push(shape);
            continue;
        }
        for child in children {
            let mut child = Shape::clone(child);
            child.set_affine(shape.affine() * child.affine());
            child.id = next_id(project);
            created.push(child.id);
            kept.push(Arc::new(child));
        }
    }
    *page_mut(project)? = kept;
    if created.is_empty() {
        return Err(CommandError::BadValue("group"));
    }
    Ok(created)
}

fn boolean(
    project: &mut Project,
    op: BooleanOp,
    ids: &[ShapeId],
) -> Result<Vec<ShapeId>, CommandError> {
    let shapes = find(project, ids)?;
    let needed = if op == BooleanOp::Weld { 1 } else { 2 };
    if shapes.len() < needed {
        return Err(CommandError::NotEnoughShapes(needed));
    }
    // The first selected shape is the one that gets cut.
    let base = shapes
        .iter()
        .find(|s| Some(&s.id) == ids.first())
        .unwrap_or(&shapes[0]);
    let mut result = base.region();
    if result.is_empty() {
        return Err(CommandError::NoClosedArea);
    }
    let region_op = match op {
        BooleanOp::Weld | BooleanOp::Union => RegionOp::Union,
        BooleanOp::Difference => RegionOp::Difference,
        BooleanOp::Intersection => RegionOp::Intersection,
    };
    for shape in shapes.iter().filter(|s| s.id != base.id) {
        let region = shape.region();
        if region.is_empty() {
            return Err(CommandError::NoClosedArea);
        }
        result = result.combine(&region, region_op);
    }
    if result.is_empty() {
        return Err(CommandError::EmptyResult);
    }
    let (name, layer) = (base.name.clone(), base.layer);
    take(project, ids)?;
    let path = result.to_bezpath();
    Ok(vec![insert(
        project,
        name,
        layer,
        Affine::IDENTITY,
        ShapeKind::Path { path },
    )?])
}

fn trim(
    project: &mut Project,
    id: ShapeId,
    at: Point,
    join: bool,
) -> Result<Vec<ShapeId>, CommandError> {
    if !at.is_finite() {
        return Err(CommandError::BadValue("point"));
    }
    let shape = project.shape(id).ok_or(CommandError::UnknownShape(id))?;
    if matches!(shape.kind, ShapeKind::Group { .. }) {
        return Err(CommandError::GroupedShape);
    }
    let result =
        crate::trim::trim(project, id, at, join).ok_or(CommandError::BadValue("outline"))?;
    if !result.joined.is_empty() {
        take(project, &result.joined)?;
    }
    if result.path.elements().is_empty() {
        take(project, &[id])?;
        return Ok(vec![]);
    }
    edit(project, &[id], |shape| {
        shape.kind = ShapeKind::Path {
            path: result.path.clone(),
        };
        shape.set_affine(Affine::IDENTITY);
        // Their places were measured on the old outline.
        shape.tabs.clear();
    })
}

fn offset(
    project: &mut Project,
    ids: &[ShapeId],
    distance: f64,
    corner: OffsetCorner,
    delete_originals: bool,
) -> Result<Vec<ShapeId>, CommandError> {
    if !(distance.is_finite() && distance != 0.0 && distance.abs() <= 1000.0) {
        return Err(CommandError::BadValue("offset distance"));
    }
    let shapes = find(project, ids)?;
    let area = shapes
        .iter()
        .map(|s| s.region())
        .fold(Region::default(), |a, b| a.combine(&b, RegionOp::Union));
    if area.is_empty() {
        return Err(CommandError::NoClosedArea);
    }
    let join = match corner {
        OffsetCorner::Round => Join::Round,
        OffsetCorner::Miter => Join::Miter,
        OffsetCorner::Bevel => Join::Bevel,
    };
    let result = area.offset(distance, join);
    if result.is_empty() {
        return Err(CommandError::EmptyResult);
    }
    let layer = shapes[0].layer;
    if delete_originals {
        take(project, ids)?;
    }
    let path = result.to_bezpath();
    Ok(vec![insert(
        project,
        String::new(),
        layer,
        Affine::IDENTITY,
        ShapeKind::Path { path },
    )?])
}

fn selection_box(shapes: &[Arc<Shape>]) -> Result<Rect, CommandError> {
    bounds_of(shapes.iter().map(AsRef::as_ref)).ok_or(CommandError::NothingSelected)
}

fn copy_with(
    project: &mut Project,
    shapes: &[Arc<Shape>],
    affine: Affine,
) -> Result<Vec<ShapeId>, CommandError> {
    let mut created = Vec::with_capacity(shapes.len());
    for shape in shapes {
        let mut copy = Shape::clone(shape);
        copy.id = next_id(project);
        copy.set_affine(affine * copy.affine());
        copy.validate()?;
        created.push(copy.id);
        page_mut(project)?.push(Arc::new(copy));
    }
    Ok(created)
}

fn check_copies(copies: Option<u32>, shapes: usize) -> Result<(), CommandError> {
    let total = copies.and_then(|c| c.checked_mul(u32::try_from(shapes).ok()?));
    match total {
        Some(1..=MAX_COPIES) => Ok(()),
        _ => Err(CommandError::BadValue("number of copies")),
    }
}

fn grid_array(
    project: &mut Project,
    ids: &[ShapeId],
    (columns, rows): (u32, u32),
    gap: (f64, f64),
) -> Result<Vec<ShapeId>, CommandError> {
    let shapes = find(project, ids)?;
    check_copies(columns.checked_mul(rows), shapes.len())?;
    if !(gap.0.is_finite() && gap.1.is_finite()) {
        return Err(CommandError::BadValue("gap"));
    }
    let bounds = selection_box(&shapes)?;
    let step = (bounds.width() + gap.0, bounds.height() + gap.1);
    let mut created = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            if (row, column) == (0, 0) {
                continue;
            }
            let shift = (f64::from(column) * step.0, f64::from(row) * step.1);
            created.extend(copy_with(project, &shapes, Affine::translate(shift))?);
        }
    }
    Ok(created)
}

fn circular_array(
    project: &mut Project,
    ids: &[ShapeId],
    count: u32,
    center: Point,
    total_angle_deg: f64,
    rotate_copies: bool,
) -> Result<Vec<ShapeId>, CommandError> {
    let shapes = find(project, ids)?;
    check_copies(Some(count), shapes.len())?;
    if !(center.is_finite() && total_angle_deg.is_finite() && total_angle_deg.abs() <= 360.0) {
        return Err(CommandError::BadValue("angle"));
    }
    // A full turn would put the last copy on the first shape.
    let full_turn = (total_angle_deg.abs() - 360.0).abs() < 1e-9;
    let gaps = if full_turn { count } else { count - 1 }.max(1);
    let step = total_angle_deg.to_radians() / f64::from(gaps);
    let middle = selection_box(&shapes)?.center();
    let mut created = Vec::new();
    for i in 1..count {
        let turn = Affine::rotate_about(step * f64::from(i), center);
        let affine = if rotate_copies {
            turn
        } else {
            Affine::translate(turn * middle - middle)
        };
        created.extend(copy_with(project, &shapes, affine)?);
    }
    Ok(created)
}

fn align(
    project: &mut Project,
    ids: &[ShapeId],
    mode: AlignMode,
) -> Result<Vec<ShapeId>, CommandError> {
    let shapes = find(project, ids)?;
    let all = selection_box(&shapes)?;
    let bed_shift = project.bed.rect().center() - all.center();
    edit(project, ids, |shape| {
        let own = shape.bounding_box();
        let shift = match mode {
            AlignMode::Left => (all.x0 - own.x0, 0.0),
            AlignMode::CenterX => (all.center().x - own.center().x, 0.0),
            AlignMode::Right => (all.x1 - own.x1, 0.0),
            AlignMode::Top => (0.0, all.y1 - own.y1),
            AlignMode::CenterY => (0.0, all.center().y - own.center().y),
            AlignMode::Bottom => (0.0, all.y0 - own.y0),
            AlignMode::BedCenter => (bed_shift.x, bed_shift.y),
        };
        shape.translate(shift.into());
    })
}

fn distribute(
    project: &mut Project,
    ids: &[ShapeId],
    axis: Axis,
) -> Result<Vec<ShapeId>, CommandError> {
    let shapes = find(project, ids)?;
    if shapes.len() < 3 {
        return Err(CommandError::NotEnoughShapes(3));
    }
    let span = |r: Rect| match axis {
        Axis::X => (r.x0, r.x1),
        Axis::Y => (r.y0, r.y1),
    };
    let mut spans: Vec<(ShapeId, f64, f64)> = shapes
        .iter()
        .map(|s| {
            let (low, high) = span(s.bounding_box());
            (s.id, low, high)
        })
        .collect();
    spans.sort_by(|a, b| (a.1 + a.2).total_cmp(&(b.1 + b.2)));
    let (low, high) = span(selection_box(&shapes)?);
    let used: f64 = spans.iter().map(|s| s.2 - s.1).sum();
    let gap = (high - low - used) / (spans.len() - 1) as f64;
    let mut cursor = low;
    for (id, start, end) in spans {
        let shift = cursor - start;
        edit(project, &[id], |shape| {
            shape.translate(match axis {
                Axis::X => (shift, 0.0).into(),
                Axis::Y => (0.0, shift).into(),
            });
        })?;
        cursor += end - start + gap;
    }
    Ok(vec![])
}

fn set_variables(project: &mut Project, variables: &VariableData) -> Result<(), CommandError> {
    project.variables = variables.clone();
    for shape in project.pages.iter_mut().flat_map(|p| &mut p.shapes) {
        redraw_variables(shape, variables)?;
    }
    Ok(())
}

fn redraw_variables(shape: &mut Arc<Shape>, variables: &VariableData) -> Result<(), CommandError> {
    let uses_variables = shape
        .leaves()
        .iter()
        .any(|l| matches!(&l.shape.kind, ShapeKind::Text(t) if t.spec.has_variables()));
    if !uses_variables {
        return Ok(());
    }
    match &mut Arc::make_mut(shape).kind {
        ShapeKind::Text(text) => {
            let resolved = variables.resolve(&text.spec.text);
            text.outline = FontBook::system().outline(&text.spec, &resolved)?;
        }
        ShapeKind::Group { children } => {
            for child in children {
                redraw_variables(child, variables)?;
            }
        }
        _ => {}
    }
    Ok(())
}

impl Command {
    pub fn add(shape: NewShape) -> Self {
        Self::AddShapes {
            shapes: vec![shape],
        }
    }

    pub fn add_image(layer: LayerId, image: ImageData, x: f64, y: f64) -> Self {
        Self::add(NewShape::new(layer, ShapeKind::Image(image)).at(x, y))
    }

    /// Adds the outline drawn from a picture, and removes the picture if asked.
    pub fn traced(picture: ShapeId, outline: NewShape, delete_picture: bool) -> Self {
        let mut commands = vec![Self::add(outline)];
        if delete_picture {
            commands.push(Self::DeleteShapes { ids: vec![picture] });
        }
        Self::Batch { commands }
    }

    pub fn translate(ids: Vec<ShapeId>, dx: f64, dy: f64) -> Self {
        Self::transform(ids, Affine::translate((dx, dy)))
    }

    pub fn transform(ids: Vec<ShapeId>, affine: Affine) -> Self {
        Self::TransformShapes {
            ids,
            matrix: affine.as_coeffs(),
        }
    }
}
