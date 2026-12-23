//! The 24 cut layers `L00`..`L23` and the two guide layers `G1` and `G2`.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

pub const CUT_LAYER_COUNT: u8 = 24;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LayerError {
    #[error("unknown layer '{0}', expected L00 to L23, G1 or G2")]
    UnknownId(String),
    #[error("layer {layer}: {field} = {value} is outside {min}..={max}")]
    OutOfRange {
        layer: LayerId,
        field: &'static str,
        value: f64,
        min: f64,
        max: f64,
    },
    #[error("layer {0}: minimum power is above maximum power")]
    PowerOrder(LayerId),
}

/// Identifies a layer. Serialized as its label, for example `"L03"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum LayerId {
    /// Always below [`CUT_LAYER_COUNT`]; build it with [`LayerId::cut`].
    Cut(u8),
    Guide1,
    Guide2,
}

impl LayerId {
    pub const DEFAULT: LayerId = LayerId::Cut(0);

    pub fn cut(index: u8) -> Option<Self> {
        (index < CUT_LAYER_COUNT).then_some(Self::Cut(index))
    }

    /// Cut layers in order, then the guides.
    pub fn all() -> impl Iterator<Item = LayerId> {
        (0..CUT_LAYER_COUNT)
            .map(LayerId::Cut)
            .chain([LayerId::Guide1, LayerId::Guide2])
    }

    /// Position in [`LayerId::all`].
    pub fn index(self) -> usize {
        match self {
            Self::Cut(i) => usize::from(i),
            Self::Guide1 => usize::from(CUT_LAYER_COUNT),
            Self::Guide2 => usize::from(CUT_LAYER_COUNT) + 1,
        }
    }

    /// Guide layers help with drawing and are never sent to the laser.
    pub fn is_guide_layer(self) -> bool {
        matches!(self, Self::Guide1 | Self::Guide2)
    }

    pub fn default_color(self) -> [u8; 3] {
        PALETTE[self.index().min(PALETTE.len() - 1)]
    }
}

impl fmt::Display for LayerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cut(i) => write!(f, "L{i:02}"),
            Self::Guide1 => f.write_str("G1"),
            Self::Guide2 => f.write_str("G2"),
        }
    }
}

impl FromStr for LayerId {
    type Err = LayerError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let unknown = || LayerError::UnknownId(s.to_owned());
        match s {
            "G1" => Ok(Self::Guide1),
            "G2" => Ok(Self::Guide2),
            _ => s
                .strip_prefix('L')
                .and_then(|n| n.parse::<u8>().ok())
                .and_then(Self::cut)
                .ok_or_else(unknown),
        }
    }
}

impl TryFrom<String> for LayerId {
    type Error = LayerError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<LayerId> for String {
    fn from(value: LayerId) -> Self {
        value.to_string()
    }
}

/// Hues walk around the wheel in large steps so that neighbours stay easy to
/// tell apart on the white bed.
const PALETTE: [[u8; 3]; 26] = [
    [26, 32, 44],
    [8, 145, 178],
    [217, 72, 15],
    [47, 133, 90],
    [128, 61, 186],
    [201, 42, 87],
    [178, 128, 6],
    [37, 99, 206],
    [102, 132, 24],
    [190, 58, 158],
    [15, 118, 110],
    [148, 78, 36],
    [84, 84, 196],
    [220, 104, 104],
    [70, 158, 62],
    [92, 107, 128],
    [230, 140, 30],
    [36, 158, 214],
    [150, 32, 52],
    [160, 112, 214],
    [20, 92, 60],
    [214, 92, 140],
    [116, 104, 76],
    [48, 62, 120],
    [148, 163, 184],
    [240, 150, 170],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CutMode {
    /// Follow the outline.
    #[default]
    Line,
    /// Sweep parallel lines over the inside.
    Fill,
    /// Follow the outline again and again towards the middle.
    OffsetFill,
    /// Engrave a picture.
    Image,
}

impl CutMode {
    pub const ALL: [CutMode; 4] = [Self::Line, Self::Fill, Self::OffsetFill, Self::Image];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CutLayer {
    pub id: LayerId,
    pub name: String,
    pub color: [u8; 3],
    pub mode: CutMode,
    pub speed_mm_per_min: f64,
    pub max_power_pct: f64,
    pub min_power_pct: f64,
    pub passes: u32,
    pub interval_mm: f64,
    /// Width of the burnt line. Closed outlines are shifted by half of it.
    pub kerf_mm: f64,
    /// Extra travel with the laser off at each end of a sweep.
    pub overscan_mm: f64,
    pub output_enabled: bool,
    pub visible: bool,
    pub air_assist: bool,
    /// Direction of the sweep, counterclockwise from X+.
    #[serde(default)]
    pub fill_angle_deg: f64,
    /// Add a second sweep at 90 degrees.
    #[serde(default)]
    pub cross_hatch: bool,
    #[serde(default = "default_true")]
    pub bidirectional: bool,
    /// Length left uncut at each tab.
    #[serde(default = "default_tab_width")]
    pub tab_width_mm: f64,
    /// The head goes down by this much before each new pass.
    #[serde(default)]
    pub z_step_mm: f64,
    /// Goes on past the start of a closed outline, to be sure it is cut.
    #[serde(default)]
    pub overcut_mm: f64,
    /// Starts this far in the waste, to keep the first mark off the part.
    #[serde(default)]
    pub lead_in_mm: f64,
    /// Waits with the laser on at the start of each outline.
    #[serde(default)]
    pub pierce_ms: f64,
    /// Cuts and skips by turns.
    #[serde(default)]
    pub perforated: bool,
    #[serde(default = "default_dash")]
    pub dash_mm: f64,
    #[serde(default = "default_skip")]
    pub skip_mm: f64,
    /// Follows the outline after filling it.
    #[serde(default)]
    pub outline: bool,
    /// Moves the sweeps that go backwards, when the two ways do not line up.
    #[serde(default)]
    pub scan_offset_mm: f64,
}

fn default_dash() -> f64 {
    3.0
}

fn default_skip() -> f64 {
    1.0
}

fn default_true() -> bool {
    true
}

fn default_tab_width() -> f64 {
    0.5
}

impl CutLayer {
    pub fn new(id: LayerId) -> Self {
        Self {
            id,
            name: id.to_string(),
            color: id.default_color(),
            mode: CutMode::Line,
            speed_mm_per_min: 1000.0,
            max_power_pct: 50.0,
            min_power_pct: 0.0,
            passes: 1,
            interval_mm: 0.1,
            kerf_mm: 0.0,
            overscan_mm: 2.5,
            output_enabled: !id.is_guide_layer(),
            visible: true,
            air_assist: false,
            fill_angle_deg: 0.0,
            cross_hatch: false,
            bidirectional: true,
            tab_width_mm: default_tab_width(),
            z_step_mm: 0.0,
            overcut_mm: 0.0,
            lead_in_mm: 0.0,
            pierce_ms: 0.0,
            perforated: false,
            dash_mm: default_dash(),
            skip_mm: default_skip(),
            outline: false,
            scan_offset_mm: 0.0,
        }
    }

    pub fn is_guide_layer(&self) -> bool {
        self.id.is_guide_layer()
    }

    /// True when the layer may reach the laser.
    pub fn is_burned(&self) -> bool {
        self.output_enabled && !self.is_guide_layer()
    }

    pub fn validate(&self) -> Result<(), LayerError> {
        let limits = [
            ("speed_mm_per_min", self.speed_mm_per_min, 1.0, 1_000_000.0),
            ("max_power_pct", self.max_power_pct, 0.0, 100.0),
            ("min_power_pct", self.min_power_pct, 0.0, 100.0),
            ("passes", f64::from(self.passes), 1.0, 100.0),
            ("interval_mm", self.interval_mm, 0.01, 50.0),
            ("kerf_mm", self.kerf_mm, 0.0, 5.0),
            ("overscan_mm", self.overscan_mm, 0.0, 50.0),
            ("fill_angle_deg", self.fill_angle_deg, -360.0, 360.0),
            ("tab_width_mm", self.tab_width_mm, 0.0, 50.0),
            ("z_step_mm", self.z_step_mm, 0.0, 20.0),
            ("overcut_mm", self.overcut_mm, 0.0, 20.0),
            ("lead_in_mm", self.lead_in_mm, 0.0, 20.0),
            // A still beam sets things on fire: never for long.
            ("pierce_ms", self.pierce_ms, 0.0, 3000.0),
            ("dash_mm", self.dash_mm, 0.1, 100.0),
            ("skip_mm", self.skip_mm, 0.1, 100.0),
            ("scan_offset_mm", self.scan_offset_mm, -2.0, 2.0),
        ];
        for (field, value, min, max) in limits {
            // The negated test also rejects NaN.
            if !(min..=max).contains(&value) {
                return Err(LayerError::OutOfRange {
                    layer: self.id,
                    field,
                    value,
                    min,
                    max,
                });
            }
        }
        if self.min_power_pct > self.max_power_pct {
            return Err(LayerError::PowerOrder(self.id));
        }
        Ok(())
    }
}

pub fn default_layers() -> Vec<CutLayer> {
    LayerId::all().map(CutLayer::new).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn there_are_24_cut_layers_and_2_guides() {
        let layers = default_layers();
        assert_eq!(layers.len(), 26);
        assert_eq!(layers[0].id.to_string(), "L00");
        assert_eq!(layers[23].id.to_string(), "L23");
        assert_eq!(layers[24].id.to_string(), "G1");
        assert_eq!(layers[25].id.to_string(), "G2");
        assert_eq!(layers.iter().filter(|l| l.is_guide_layer()).count(), 2);
        assert!(layers.iter().all(|l| l.is_burned() != l.is_guide_layer()));
        let colors: HashSet<_> = layers.iter().map(|l| l.color).collect();
        assert_eq!(colors.len(), 26);
    }

    #[test]
    fn labels_parse_back_and_reject_garbage() {
        for id in LayerId::all() {
            assert_eq!(id.to_string().parse(), Ok(id));
            assert_eq!(LayerId::all().nth(id.index()), Some(id));
        }
        for bad in ["L24", "L", "", "G3", "l01", "L-1"] {
            assert!(bad.parse::<LayerId>().is_err(), "{bad}");
        }
        assert_eq!(LayerId::cut(24), None);
    }

    #[test]
    fn validation_rejects_bad_numbers() {
        let ok = CutLayer::new(LayerId::Cut(1));
        assert_eq!(ok.validate(), Ok(()));
        let edits: [fn(&mut CutLayer); 8] = [
            |l| l.speed_mm_per_min = f64::NAN,
            |l| l.speed_mm_per_min = 0.0,
            |l| l.max_power_pct = 101.0,
            |l| l.passes = 0,
            |l| l.interval_mm = 0.0,
            |l| l.min_power_pct = 90.0,
            |l| l.pierce_ms = 60_000.0,
            |l| l.skip_mm = 0.0,
        ];
        for edit in edits {
            let mut layer = ok.clone();
            edit(&mut layer);
            assert!(layer.validate().is_err(), "{layer:?}");
        }
    }
}
