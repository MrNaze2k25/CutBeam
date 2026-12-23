//! State shared by the interface and the server.

use cb_cam::{
    AirOutput, Anchor, CamError, GCodeDialect, JobOptions, LayerOrder, PowerMode, Rotary,
    StartMode, Toolpath, generate_toolpath, to_gcode,
};
use cb_controller::{
    Catalog, Controller, FirmwareKind, MachineProfile, MaterialSetting, Operation,
};
use cb_core::{
    Command, CommandError, CommandRegistry, CutLayer, CutMode, Outcome, Project, ShapeId,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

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
        }
    }
}

impl JobSettings {
    /// Takes the values of a profile and keeps the user's job preferences.
    pub fn use_profile(&mut self, profile: &MachineProfile) {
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
