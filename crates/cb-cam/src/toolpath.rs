//! Laser moves, in bed coordinates.

use crate::options::{JobOptions, LayerOrder, StartMode};
use crate::{CamError, MAX_MOVES, fill, line, raster, touch_up};
use cb_core::geom::{FillRule, Polyline, Region, flatten};
use cb_core::kurbo::{Point, Rect};
use cb_core::shape::Leaf;
use cb_core::{CutLayer, CutMode, LayerId, Project, ShapeKind};

/// Travel with the laser off, as fast as the machine allows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RapidMove {
    pub from: Point,
    pub to: Point,
}

/// Travel at the layer speed. Power 0 marks run-ups and gaps in a sweep.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CutSegment {
    pub from: Point,
    pub to: Point,
    pub power_pct: f32,
    pub speed_mm_min: f32,
}

/// Wait with the laser on, to go through thick material.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dwell {
    pub at: Point,
    pub power_pct: f32,
    pub speed_mm_min: f32,
    pub seconds: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Move {
    Rapid(RapidMove),
    Cut(CutSegment),
    Dwell(Dwell),
}

impl Move {
    pub fn ends(&self) -> (Point, Point) {
        match self {
            Self::Rapid(m) => (m.from, m.to),
            Self::Cut(m) => (m.from, m.to),
            Self::Dwell(d) => (d.at, d.at),
        }
    }

    pub fn length(&self) -> f64 {
        let (a, b) = self.ends();
        a.distance(b)
    }

    pub fn power_pct(&self) -> f32 {
        match self {
            Self::Rapid(_) => 0.0,
            Self::Cut(c) => c.power_pct,
            Self::Dwell(d) => d.power_pct,
        }
    }

    pub fn is_burning(&self) -> bool {
        self.power_pct() > 0.0
    }
}

/// One pass of one layer.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub layer: LayerId,
    /// Starts at 1.
    pub pass: u32,
    pub air_assist: bool,
    /// How far the head is below its first height.
    pub depth_mm: f64,
    pub moves: Vec<Move>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Warning {
    /// Part of the job lies outside the bed.
    OutsideBed,
    /// The layer has open lines that a fill cannot use.
    OpenLinesIgnored(LayerId),
    /// The drawing is longer than one turn of the rotary.
    LongerThanTurn,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Toolpath {
    pub blocks: Vec<Block>,
    pub warnings: Vec<Warning>,
    /// Box of the whole job, when only a part of it is burnt again.
    pub whole: Option<Rect>,
}

impl Toolpath {
    pub fn moves(&self) -> impl Iterator<Item = &Move> {
        self.blocks.iter().flat_map(|b| &b.moves)
    }

    pub fn move_count(&self) -> usize {
        self.blocks.iter().map(|b| b.moves.len()).sum()
    }

    fn bounds_where(&self, keep: impl Fn(&Move) -> bool) -> Option<Rect> {
        self.moves()
            .filter(|m| keep(m))
            .map(|m| {
                let (a, b) = m.ends();
                Rect::from_points(a, b)
            })
            .reduce(|a, b| a.union(b))
    }

    /// Box around the burnt parts.
    pub fn burn_bounds(&self) -> Option<Rect> {
        self.bounds_where(Move::is_burning)
    }

    /// Box that places the job under the head. It stays the same when a part
    /// is burnt again, so that it lands on the first one.
    pub fn placed_bounds(&self) -> Option<Rect> {
        self.whole.or_else(|| self.burn_bounds())
    }

    /// Box around everything done at working speed, run-ups included.
    pub fn work_bounds(&self) -> Option<Rect> {
        self.bounds_where(|m| matches!(m, Move::Cut(_)))
    }
}

/// Collects moves and links them.
pub(crate) struct Builder {
    pub moves: Vec<Move>,
    pub at: Point,
    speed: f32,
    layer: LayerId,
    /// Moves still allowed in this job.
    budget: usize,
}

impl Builder {
    pub fn new(layer: &CutLayer, at: Point, budget: usize) -> Self {
        Self {
            moves: Vec::new(),
            at,
            // Validated layer values fit comfortably.
            speed: layer.speed_mm_per_min as f32,
            layer: layer.id,
            budget,
        }
    }

    fn push(&mut self, m: Move, to: Point) -> Result<(), CamError> {
        if self.moves.len() >= self.budget {
            return Err(CamError::TooLarge(self.layer));
        }
        self.moves.push(m);
        self.at = to;
        Ok(())
    }

    pub fn rapid(&mut self, to: Point) -> Result<(), CamError> {
        if self.at.distance(to) < 1e-6 {
            return Ok(());
        }
        let from = self.at;
        self.push(Move::Rapid(RapidMove { from, to }), to)
    }

    pub fn cut(&mut self, to: Point, power_pct: f64) -> Result<(), CamError> {
        if self.at.distance(to) < 1e-6 {
            return Ok(());
        }
        let segment = CutSegment {
            from: self.at,
            to,
            power_pct: power_pct as f32,
            speed_mm_min: self.speed,
        };
        self.push(Move::Cut(segment), to)
    }

    pub fn dwell(&mut self, power_pct: f64, milliseconds: f64) -> Result<(), CamError> {
        let dwell = Dwell {
            at: self.at,
            power_pct: power_pct as f32,
            speed_mm_min: self.speed,
            seconds: (milliseconds / 1000.0) as f32,
        };
        self.push(Move::Dwell(dwell), self.at)
    }

    pub fn too_large(&self) -> CamError {
        CamError::TooLarge(self.layer)
    }
}

/// Everything a layer has to burn.
struct LayerWork<'a> {
    layer: &'a CutLayer,
    leaves: Vec<Leaf<'a>>,
}

/// Turns the active page into moves. Guide layers and layers without output
/// are left out.
pub fn generate_toolpath(project: &Project, options: &JobOptions) -> Result<Toolpath, CamError> {
    options.validate()?;
    let shapes = project
        .shapes()
        .iter()
        .filter(|s| options.only.as_ref().is_none_or(|ids| ids.contains(&s.id)));
    let mut works: Vec<LayerWork<'_>> = project
        .layers
        .iter()
        .filter(|l| l.is_burned())
        .map(|layer| LayerWork {
            layer,
            leaves: Vec::new(),
        })
        .collect();
    for leaf in shapes.flat_map(|s| s.leaves()) {
        if let Some(work) = works.iter_mut().find(|w| w.layer.id == leaf.shape.layer) {
            work.leaves.push(leaf);
        }
    }
    works.retain(|w| !w.leaves.is_empty());
    if options.order == LayerOrder::EngraveFirst {
        works.sort_by_key(|w| match w.layer.mode {
            CutMode::Image => 0,
            CutMode::Fill => 1,
            CutMode::OffsetFill => 2,
            CutMode::Line => 3,
        });
    }
    let mut toolpath = Toolpath::default();
    let mut at = options.zero_on_bed();
    for work in &works {
        work.layer.validate()?;
        add_layer(&mut toolpath, work, options, &mut at)?;
    }
    if let Some(touch) = &options.touch_up {
        toolpath.whole = toolpath.burn_bounds();
        if toolpath.whole.is_none() {
            return Err(CamError::NothingToBurn);
        }
        let start = options.zero_on_bed();
        touch_up::keep_painted(&mut toolpath, touch, project, start)?;
    }
    finish(toolpath, options)
}

pub(crate) fn finish(mut toolpath: Toolpath, options: &JobOptions) -> Result<Toolpath, CamError> {
    let Some(work) = toolpath.work_bounds() else {
        return Err(CamError::NothingToBurn);
    };
    let bed = options.bed.rect().inflate(1e-3, 1e-3);
    let outside = work.x0 < bed.x0 || work.y0 < bed.y0 || work.x1 > bed.x1 || work.y1 > bed.y1;
    if outside && options.start == StartMode::Absolute {
        toolpath.warnings.push(Warning::OutsideBed);
    }
    if let (Some(rotary), Some(burnt)) = (&options.rotary, toolpath.burn_bounds())
        && burnt.height() > rotary.circumference_mm() + 0.01
    {
        toolpath.warnings.push(Warning::LongerThanTurn);
    }
    Ok(toolpath)
}

fn add_layer(
    toolpath: &mut Toolpath,
    work: &LayerWork<'_>,
    options: &JobOptions,
    at: &mut Point,
) -> Result<(), CamError> {
    let layer = work.layer;
    let lines: Vec<(Vec<Polyline>, &Leaf<'_>)> = work
        .leaves
        .iter()
        .filter(|l| !matches!(l.shape.kind, ShapeKind::Image(_)))
        .map(|l| (flatten(&l.path(), options.tolerance_mm), l))
        .collect();
    // Run-ups stay on the bed when its position is known.
    let limits = (options.start == StartMode::Absolute).then(|| options.bed.rect());
    let area = match layer.mode {
        CutMode::Line => Region::default(),
        _ => layer_area(&lines),
    };
    if layer.mode != CutMode::Line && lines.iter().any(|(l, _)| l.iter().any(|p| !p.closed)) {
        toolpath.warnings.push(Warning::OpenLinesIgnored(layer.id));
    }
    // The outline of a fill is plain: the cutting settings are not for it.
    let plain = CutLayer {
        kerf_mm: 0.0,
        tab_width_mm: 0.0,
        overcut_mm: 0.0,
        lead_in_mm: 0.0,
        pierce_ms: 0.0,
        perforated: false,
        ..layer.clone()
    };
    let contours = match layer.mode {
        CutMode::Line => line::prepare(&lines, layer),
        CutMode::Fill | CutMode::OffsetFill if layer.outline => line::prepare(&lines, &plain),
        _ => Vec::new(),
    };
    for pass in 1..=touch_up::passes(layer.passes, options.touch_up.as_ref()) {
        let budget = MAX_MOVES.saturating_sub(toolpath.move_count());
        let mut builder = Builder::new(layer, *at, budget);
        for leaf in &work.leaves {
            if let ShapeKind::Image(image) = &leaf.shape.kind {
                raster::engrave(&mut builder, image, leaf.affine, layer, limits)?;
            }
        }
        match layer.mode {
            CutMode::Line => line::cut(&mut builder, &contours, layer, options)?,
            CutMode::Fill | CutMode::Image => fill::sweep(&mut builder, &area, layer, limits)?,
            CutMode::OffsetFill => fill::rings(&mut builder, &area, layer)?,
        }
        if layer.mode != CutMode::Line {
            line::cut(&mut builder, &contours, &plain, options)?;
        }
        if !builder.moves.is_empty() {
            *at = builder.at;
            toolpath.blocks.push(Block {
                layer: layer.id,
                pass,
                air_assist: layer.air_assist,
                depth_mm: layer.z_step_mm * f64::from(pass - 1),
                moves: builder.moves,
            });
        }
    }
    Ok(())
}

/// Area to fill. A shape inside another one makes a hole.
fn layer_area(lines: &[(Vec<Polyline>, &Leaf<'_>)]) -> Region {
    let contours: Vec<Polyline> = lines
        .iter()
        .flat_map(|(l, leaf)| {
            Region::from_polylines(l, leaf.fill_rule())
                .contours()
                .collect::<Vec<_>>()
        })
        .collect();
    Region::from_polylines(&contours, FillRule::EvenOdd)
}
