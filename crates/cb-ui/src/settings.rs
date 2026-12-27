//! Preferences kept between sessions.

use crate::actions::CustomShortcuts;
use crate::i18n::Lang;
use crate::stock::Offcut;
use cb_cam::MaterialTest;
use cb_cam::price::{Rates, Sheet};
use cb_core::DitherMode;
use cb_core::units::{inch_to_mm, mm_to_inch};
use cb_mcp::{JobSettings, Permissions};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Address of the project page, set when the program is built for release.
pub const REPOSITORY: &str = match option_env!("CUTBEAM_REPOSITORY") {
    Some(url) => url,
    None => "",
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    #[default]
    Mm,
    Inch,
}

impl Unit {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mm => "mm",
            Self::Inch => "in",
        }
    }

    pub fn show(self, mm: f64) -> f64 {
        match self {
            Self::Mm => mm,
            Self::Inch => mm_to_inch(mm),
        }
    }

    pub fn read(self, value: f64) -> f64 {
        match self {
            Self::Mm => value,
            Self::Inch => inch_to_mm(value),
        }
    }

    pub fn decimals(self) -> usize {
        match self {
            Self::Mm => 2,
            Self::Inch => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    #[default]
    Http,
    /// The agent starts CutBeam itself with `--mcp`.
    Stdio,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpSettings {
    pub enabled: bool,
    pub transport: McpTransport,
    pub port: u16,
    pub token: String,
    pub permissions: Permissions,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            transport: McpTransport::Http,
            port: 8765,
            token: cb_mcp::new_token(),
            permissions: Permissions::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub lang: Lang,
    pub high_contrast: bool,
    pub text_size: f32,
    /// Zero turns the backup off.
    pub autosave_minutes: u32,
    pub projects_dir: Option<PathBuf>,

    pub unit: Unit,
    pub show_grid: bool,
    pub grid_mm: f64,
    pub snap_to_grid: bool,
    pub snap_to_shapes: bool,
    pub handle_px: f32,
    pub max_fps: u32,

    pub picture_dpi: f64,
    pub dither: DitherMode,

    /// Profile given to new projects.
    pub machine: Option<String>,
    pub job: JobSettings,
    pub port_name: String,
    pub jog_step_mm: f64,
    pub jog_speed_mm_min: f64,
    pub catalog_url: String,

    /// Material on the bed, for example `plywood`.
    pub material: Option<String>,
    /// Thickness of the sheet on the bed.
    pub sheet_mm: f64,
    /// Price and size of a sheet, by material.
    pub sheets: BTreeMap<String, Sheet>,
    pub rates: Rates,
    /// Leftover pieces of sheet.
    pub offcuts: Vec<Offcut>,
    /// Material test burnt last, to read its photo.
    pub last_test: Option<MaterialTest>,
    /// The preview shows the burnt material.
    pub burnt_view: bool,
    pub currency: String,
    /// Material settings saved by the user.
    pub materials: Vec<cb_controller::MaterialSetting>,
    /// Whole layers saved by the user, by name.
    pub presets: Vec<cb_core::CutLayer>,

    pub shortcuts: CustomShortcuts,
    pub mcp: McpSettings,
    pub repository_url: String,
    /// Look for a new version at each start.
    pub check_updates: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            lang: Lang::Fr,
            high_contrast: false,
            text_size: 13.0,
            autosave_minutes: 5,
            projects_dir: None,
            unit: Unit::Mm,
            show_grid: true,
            grid_mm: 10.0,
            snap_to_grid: false,
            snap_to_shapes: true,
            handle_px: 8.0,
            max_fps: 60,
            picture_dpi: 254.0,
            dither: DitherMode::FloydSteinberg,
            machine: None,
            job: JobSettings::default(),
            port_name: String::new(),
            jog_step_mm: 10.0,
            jog_speed_mm_min: 3000.0,
            catalog_url: String::new(),
            material: None,
            sheet_mm: 3.0,
            sheets: BTreeMap::new(),
            rates: Rates::default(),
            offcuts: Vec::new(),
            last_test: None,
            burnt_view: false,
            currency: "€".to_owned(),
            materials: Vec::new(),
            presets: Vec::new(),
            shortcuts: CustomShortcuts::new(),
            mcp: McpSettings::default(),
            repository_url: REPOSITORY.to_owned(),
            check_updates: true,
        }
    }
}

impl AppSettings {
    /// Unreadable settings are replaced by the defaults.
    pub fn load(folder: &Folder) -> Self {
        std::fs::read(folder.file("settings.json"))
            .ok()
            .and_then(|data| serde_json::from_slice::<Self>(&data).ok())
            .unwrap_or_default()
            .repaired()
    }

    pub fn save(&self, folder: &Folder) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        cb_io::write_atomically(&folder.file("settings.json"), text.as_bytes())
            .map_err(|e| e.to_string())
    }

    /// Brings edited or damaged values back into their range.
    fn repaired(mut self) -> Self {
        let keep = |v: f64, low: f64, high: f64, default: f64| {
            if (low..=high).contains(&v) {
                v
            } else {
                default
            }
        };
        let base = Self::default();
        self.text_size = keep(
            f64::from(self.text_size),
            10.0,
            20.0,
            f64::from(base.text_size),
        ) as f32;
        self.handle_px = keep(
            f64::from(self.handle_px),
            5.0,
            20.0,
            f64::from(base.handle_px),
        ) as f32;
        self.sheet_mm = keep(self.sheet_mm, 0.1, 100.0, base.sheet_mm);
        self.grid_mm = keep(self.grid_mm, 0.1, 1000.0, base.grid_mm);
        self.job.tolerance_mm = keep(self.job.tolerance_mm, 0.001, 1.0, base.job.tolerance_mm);
        self.picture_dpi = keep(self.picture_dpi, 10.0, 5000.0, base.picture_dpi);
        self.jog_step_mm = keep(self.jog_step_mm, 0.01, 1000.0, base.jog_step_mm);
        self.jog_speed_mm_min = keep(self.jog_speed_mm_min, 1.0, 1e6, base.jog_speed_mm_min);
        self.job.s_max = keep(self.job.s_max, 1.0, 1e6, base.job.s_max);
        self.job.max_speed_mm_min = keep(
            self.job.max_speed_mm_min,
            1.0,
            1e6,
            base.job.max_speed_mm_min,
        );
        self.job.acceleration_mm_s2 = keep(
            self.job.acceleration_mm_s2,
            1.0,
            1e6,
            base.job.acceleration_mm_s2,
        );
        self.max_fps = self.max_fps.clamp(10, 240);
        self.offcuts.retain(|o| {
            [o.thickness_mm, o.width_mm, o.height_mm]
                .iter()
                .all(|v| (0.05..=10_000.0).contains(v))
        });
        self.presets.retain(|p| p.validate().is_ok());
        if self.repository_url.trim().is_empty() {
            // Settings written before the project had a page.
            self.repository_url = REPOSITORY.to_owned();
        }
        self.mcp.port = self.mcp.port.max(1024);
        self
    }
}

/// Where CutBeam keeps its own files.
#[derive(Debug, Clone)]
pub struct Folder(PathBuf);

/// File next to the program that makes it keep its data there.
pub const PORTABLE_MARK: &str = "portable.txt";

impl Folder {
    /// The user's settings folder, or `data` beside a portable program.
    pub fn standard() -> Self {
        let beside = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_owned));
        if let Some(folder) = beside.and_then(|dir| Self::portable(&dir)) {
            return folder;
        }
        let from = |name: &str| std::env::var_os(name).map(PathBuf::from);
        let base = if cfg!(windows) {
            from("APPDATA")
        } else if cfg!(target_os = "macos") {
            from("HOME").map(|h| h.join("Library/Application Support"))
        } else {
            from("XDG_CONFIG_HOME").or_else(|| from("HOME").map(|h| h.join(".config")))
        };
        Self::at(&base.unwrap_or_else(std::env::temp_dir).join("CutBeam"))
    }

    fn portable(program_dir: &Path) -> Option<Self> {
        program_dir
            .join(PORTABLE_MARK)
            .exists()
            .then(|| Self::at(&program_dir.join("data")))
    }

    pub fn at(path: &Path) -> Self {
        // A failure shows up when a file is written.
        let _ = std::fs::create_dir_all(path);
        Self(path.to_owned())
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_survive_damage() {
        let folder = std::env::temp_dir().join(format!("cutbeam-set-{}", std::process::id()));
        let folder = Folder::at(&folder);
        assert!(!AppSettings::load(&folder).mcp.permissions.laser);
        let mut settings = AppSettings {
            lang: Lang::En,
            grid_mm: 5.0,
            ..AppSettings::default()
        };
        settings.save(&folder).unwrap();
        assert_eq!(AppSettings::load(&folder), settings);
        settings.grid_mm = -4.0;
        settings.job.s_max = 0.0;
        settings.save(&folder).unwrap();
        let repaired = AppSettings::load(&folder);
        assert_eq!((repaired.grid_mm, repaired.job.s_max), (10.0, 1000.0));
        std::fs::write(folder.file("settings.json"), "{broken").unwrap();
        assert_eq!(AppSettings::load(&folder).lang, Lang::Fr);
        std::fs::remove_dir_all(folder.path()).unwrap();
    }

    #[test]
    fn a_portable_program_keeps_its_data_beside_it() {
        let dir = std::env::temp_dir().join(format!("cutbeam-port-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(Folder::portable(&dir).is_none());
        std::fs::write(dir.join(PORTABLE_MARK), "").unwrap();
        assert_eq!(Folder::portable(&dir).unwrap().path(), dir.join("data"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn units_do_not_drift() {
        let mut mm = 12.7;
        for _ in 0..1000 {
            mm = Unit::Inch.read(Unit::Inch.show(mm));
        }
        assert!((mm - 12.7).abs() < 1e-9);
    }
}
