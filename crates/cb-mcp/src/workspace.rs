//! State shared by the interface and the server.

use cb_cam::{
    AirOutput, Anchor, CamError, GCodeDialect, JobOptions, LayerOrder, PowerMode, Program, Rotary,
    StartMode, Toolpath, generate_toolpath, to_gcode,
};
use cb_controller::{
    Catalog, Controller, ControllerError, ControllerState, FirmwareKind, MachineProfile,
    MaterialSetting, Operation, Reference,
};
use cb_core::kurbo::{Point, Rect, Vec2};
use cb_core::{
    Command, CommandError, CommandRegistry, CutLayer, CutMode, Outcome, Project, ShapeId,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Machine and job settings kept between sessions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobSettings {
    pub firmware: FirmwareKind,
    pub power_mode: PowerMode,
    pub s_max: f64,
    pub max_speed_mm_min: f64,
    pub acceleration_mm_s2: f64,
    pub baud_rate: u32,
    pub start: StartMode,
    pub anchor: Anchor,
    pub order: LayerOrder,
    pub return_home: bool,
    pub park: Option<[f64; 2]>,
    pub inner_first: bool,
    pub shortest_path: bool,
    pub air: AirOutput,
    pub start_gcode: String,
    pub end_gcode: String,
    pub tolerance_mm: f64,
    pub rotary: Rotary,
    /// The machine has switches to find its origin. `None`: as its profile
    /// says.
    pub homing: Option<bool>,
}

impl Default for JobSettings {
    fn default() -> Self {
        Self {
            firmware: FirmwareKind::Grbl,
            power_mode: PowerMode::Dynamic,
            s_max: 1000.0,
            max_speed_mm_min: 6000.0,
            acceleration_mm_s2: 500.0,
            baud_rate: 115_200,
            start: StartMode::Absolute,
            anchor: Anchor::default(),
            order: LayerOrder::EngraveFirst,
            return_home: true,
            park: None,
            inner_first: true,
            shortest_path: true,
            air: AirOutput::default(),
            start_gcode: String::new(),
            end_gcode: String::new(),
            tolerance_mm: 0.01,
            rotary: Rotary::default(),
            homing: None,
        }
    }
}

impl JobSettings {
    /// Takes the values of a profile and keeps the user's job preferences.
    pub fn use_profile(&mut self, profile: &MachineProfile) {
        self.homing = None;
        self.firmware = profile.firmware;
        self.power_mode = if profile.dynamic_power_m4 {
            PowerMode::Dynamic
        } else {
            PowerMode::Constant
        };
        self.s_max = profile.s_max;
        self.max_speed_mm_min = profile.max_speed_mm_min;
        self.acceleration_mm_s2 = profile.acceleration_mm_s2;
        self.baud_rate = profile.baud_rate;
    }
}

/// Layer with the values of a material setting.
pub fn layer_for_material(layer: &CutLayer, setting: &MaterialSetting) -> CutLayer {
    CutLayer {
        mode: match setting.operation {
            Operation::Cut => CutMode::Line,
            Operation::Engrave => CutMode::Fill,
        },
        speed_mm_per_min: setting.speed_mm_min,
        max_power_pct: setting.power_pct,
        min_power_pct: layer.min_power_pct.min(setting.power_pct),
        passes: setting.passes,
        interval_mm: setting.interval_mm,
        air_assist: setting.air_assist,
        ..layer.clone()
    }
}

/// Why a job does not start.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum StartError {
    #[error(
        "nobody knows where the head is on the bed: home the machine, or put the head on the origin corner and say so"
    )]
    PositionUnknown,
    #[error("the head would leave the bed by {0:.0} mm and hit the frame")]
    LeavesBed(f64),
    #[error(transparent)]
    Cam(#[from] CamError),
    #[error(transparent)]
    Controller(#[from] ControllerError),
}

#[derive(Default)]
pub struct Workspace {
    pub project: Project,
    pub registry: CommandRegistry,
    pub settings: JobSettings,
    pub catalog: Catalog,
    pub controller: Controller,
    pub path: Option<PathBuf>,
    /// Revision of the registry when the project was last saved.
    pub saved_revision: u64,
    /// Where the last manual move ends, and when it was asked.
    jog: Option<(Point, Instant)>,
}

impl Workspace {
    pub fn new(project: Project, settings: JobSettings, catalog: Catalog) -> Self {
        Self {
            project,
            settings,
            catalog,
            ..Self::default()
        }
    }

    pub fn execute(&mut self, command: Command) -> Result<Outcome, CommandError> {
        self.registry.execute(&mut self.project, command)
    }

    pub fn undo(&mut self) -> bool {
        self.registry.undo(&mut self.project)
    }

    pub fn redo(&mut self) -> bool {
        self.registry.redo(&mut self.project)
    }

    pub fn is_modified(&self) -> bool {
        self.registry.revision() != self.saved_revision
    }

    pub fn replace_project(&mut self, project: Project, path: Option<PathBuf>) {
        self.project = project;
        self.path = path;
        self.registry.clear();
        self.saved_revision = self.registry.revision();
    }

    pub fn save_to(&mut self, path: PathBuf) -> Result<(), cb_io::IoError> {
        cb_io::save_project_to_file(&self.project, &path)?;
        self.path = Some(path);
        self.saved_revision = self.registry.revision();
        Ok(())
    }

    pub fn job_options(&self, only: Option<Vec<ShapeId>>) -> JobOptions {
        let s = &self.settings;
        JobOptions {
            dialect: if s.firmware.speaks_grbl() {
                GCodeDialect::Grbl
            } else {
                GCodeDialect::Marlin
            },
            power_mode: s.power_mode,
            s_max: s.s_max,
            // Turning has no origin to come back to.
            start: if s.rotary.enabled {
                StartMode::CurrentPosition
            } else {
                s.start
            },
            rotary: s.rotary.enabled.then(|| s.rotary.clone()),
            anchor: s.anchor,
            order: s.order,
            rapid_speed_mm_min: s.max_speed_mm_min,
            acceleration_mm_s2: s.acceleration_mm_s2,
            return_home: s.return_home,
            park: s.park,
            inner_first: s.inner_first,
            shortest_path: s.shortest_path,
            air: s.air,
            start_gcode: s.start_gcode.clone(),
            end_gcode: s.end_gcode.clone(),
            tolerance_mm: s.tolerance_mm,
            only,
            ..JobOptions::new(self.project.bed.clone())
        }
    }

    pub fn toolpath(&self, only: Option<Vec<ShapeId>>) -> Result<(Toolpath, JobOptions), CamError> {
        let options = self.job_options(only);
        Ok((generate_toolpath(&self.project, &options)?, options))
    }

    pub fn gcode(&self, only: Option<Vec<ShapeId>>) -> Result<String, CamError> {
        let (toolpath, options) = self.toolpath(only)?;
        to_gcode(&toolpath, &options)
    }

    /// Bed and controller settings of a profile. The bed change can be undone.
    pub fn apply_profile(&mut self, id: &str) -> Result<(), String> {
        let profile = self
            .catalog
            .get(id)
            .cloned()
            .ok_or_else(|| format!("unknown machine profile '{id}'"))?;
        self.execute(Command::SetBed {
            bed: profile.bed(),
            machine: Some(profile.id.clone()),
        })
        .map_err(|e| e.to_string())?;
        self.settings.use_profile(&profile);
        Ok(())
    }

    /// True when the machine can find its origin by itself.
    pub fn can_home(&self) -> bool {
        let says = self.controller.firmware().and_then(|i| i.setting(22));
        let known = self.settings.homing;
        let known = known.or(self.profile().map(|p| p.has_homing));
        // Without switches, homing pushes the head against the frame.
        known.unwrap_or(true) && says != Some(0.0) && !self.settings.rotary.enabled
    }

    /// Bed in program coordinates, for a job placed as drawn.
    fn reach(&self) -> Rect {
        let options = self.job_options(None);
        let zero = options.zero_on_bed();
        let bed = self.project.bed.rect();
        Rect::from_points(
            options.to_machine(bed.origin(), zero),
            options.to_machine(Point::new(bed.x1, bed.y1), zero),
        )
    }

    /// Numbers that the machine gives for the origin of the bed.
    fn zero(&self) -> Option<Vec2> {
        let at = match self.controller.reference()? {
            Reference::Corner(at) => return Some(Vec2::new(at[0], at[1])),
            // It cannot tell, so its own zero is all there is.
            Reference::Homed(None) => return Some(Vec2::ZERO),
            Reference::Homed(Some(at)) => at,
        };
        let info = self.controller.firmware();
        let setting = |n| info.and_then(|i| i.setting(n));
        let reach = self.reach();
        // The switches are at the low end of an axis when its bit of $23 is
        // set. Without $23, large negative numbers also mean the low end.
        let home = |axis: usize, low: f64, high: f64| {
            let far = match setting(23) {
                Some(mask) => (mask as u32) >> axis & 1 == 0,
                None => at[axis] > (high - low) / 2.0,
            };
            at[axis] - if far { high } else { low }
        };
        Some(Vec2::new(
            home(0, reach.x0, reach.x1),
            home(1, reach.y0, reach.y1),
        ))
    }

    /// Head in program coordinates.
    fn head_in_program(&self) -> Option<Point> {
        let [x, y] = self.controller.position()?;
        Some(Point::new(x, y) - self.zero()?)
    }

    /// Place of the head on the bed, when it is known.
    pub fn head(&self) -> Option<Point> {
        if self.settings.rotary.enabled {
            return None;
        }
        let options = self.job_options(None);
        Some(options.to_bed(self.head_in_program()?))
    }

    /// Numbers of the machine that match the zero of a program: the head
    /// itself, or the origin of the bed.
    pub fn program_zero(&self, from_head: bool) -> Option<[f64; 2]> {
        if from_head {
            return self.controller.position();
        }
        self.zero().map(|v| [v.x, v.y])
    }

    /// Starts a program after checking that the head stays on the bed. Every
    /// job must go through here.
    pub fn start_job(&mut self, gcode: &str) -> Result<(), StartError> {
        let program = Program::new(gcode);
        if self.settings.rotary.enabled {
            return Ok(self.controller.start_job(gcode)?);
        }
        let head = self.head_in_program();
        let relative = program.starts_at_head();
        let shift = match (relative, head) {
            (true, Some(head)) => head.to_vec2(),
            // Allowed: the start window says how much room it takes.
            (true, None) => return Ok(self.controller.start_job(gcode)?),
            (false, _) if self.zero().is_none() => return Err(StartError::PositionUnknown),
            (false, _) => Vec2::ZERO,
        };
        if let Some(moves) = program.bounds() {
            let (moves, bed) = (moves + shift, self.reach());
            let over = [
                bed.x0 - moves.x0,
                moves.x1 - bed.x1,
                bed.y0 - moves.y0,
                moves.y1 - bed.y1,
            ];
            let over = over.into_iter().fold(0.0, f64::max);
            if over > 0.05 {
                return Err(StartError::LeavesBed(over));
            }
        }
        match head.filter(|_| !relative) {
            // The zero of the machine can be anywhere: say where the head is.
            Some(p) => {
                let text = format!("G21\nG92 X{:.3} Y{:.3}\n{gcode}\nG92.1\n", p.x, p.y);
                Ok(self.controller.start_job(&text)?)
            }
            None => Ok(self.controller.start_job(gcode)?),
        }
    }

    /// Moves the head along the bed, laser off. Stops at the sides when the
    /// place of the head is known.
    pub fn jog(&mut self, dx: f64, dy: f64, speed: f64) -> Result<(), StartError> {
        let options = self.job_options(None);
        let (sx, sy) = options.axis_signs();
        let mut step = Vec2::new(dx, dy);
        // The position comes a little late: start from the end of the last move.
        let last = self.jog.filter(|(_, asked)| {
            asked.elapsed() < Duration::from_millis(500)
                || *self.controller.state() == ControllerState::Jogging
        });
        let from = self.head().map(|head| last.map_or(head, |(goal, _)| goal));
        if let Some(from) = from {
            let bed = self.project.bed.rect();
            let goal = from + step;
            let goal = Point::new(goal.x.clamp(bed.x0, bed.x1), goal.y.clamp(bed.y0, bed.y1));
            step = goal - from;
            if step.hypot() < 0.005 {
                return Ok(());
            }
            self.jog = Some((goal, Instant::now()));
        }
        let (x, y) = (step.x * sx, step.y * sy * options.y_scale());
        Ok(self.controller.jog_by(x, y, speed)?)
    }

    /// Moves the head to a place of the bed.
    pub fn go_to(&mut self, target: Point, speed: f64) -> Result<(), StartError> {
        let head = self.head().ok_or(StartError::PositionUnknown)?;
        self.jog = None;
        self.jog(target.x - head.x, target.y - head.y, speed)
    }

    pub fn profile(&self) -> Option<&MachineProfile> {
        self.catalog.get(self.project.machine.as_deref()?)
    }
}

#[derive(Clone)]
pub struct SharedWorkspace(Arc<Mutex<Workspace>>);

impl SharedWorkspace {
    pub fn new(workspace: Workspace) -> Self {
        Self(Arc::new(Mutex::new(workspace)))
    }

    pub fn lock(&self) -> MutexGuard<'_, Workspace> {
        // Commands replace the project in one go, so it is whole even after a
        // panic elsewhere.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
