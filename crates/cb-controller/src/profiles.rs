//! Machine profiles with their starting material settings.

use crate::protocol::FirmwareInfo;
use crate::transport::PortInfo;
use cb_core::{BedConfig, Origin};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const BUILT_IN: &str = include_str!("../../../assets/profiles/machines_presets.json");
const FORMAT: &str = "cutbeam-machines";
const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ProfileError {
    #[error("this is not a CutBeam machine list: {0}")]
    Format(String),
    #[error("this machine list needs a newer CutBeam")]
    NewerVersion,
    #[error("profile '{id}': {problem}")]
    Invalid { id: String, problem: &'static str },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareKind {
    #[default]
    Grbl,
    GrblHal,
    FluidNc,
    Marlin,
}

impl FirmwareKind {
    pub const ALL: [Self; 4] = [Self::Grbl, Self::GrblHal, Self::FluidNc, Self::Marlin];

    pub fn label(self) -> &'static str {
        match self {
            Self::Grbl => "GRBL",
            Self::GrblHal => "grblHAL",
            Self::FluidNc => "FluidNC",
            Self::Marlin => "Marlin",
        }
    }

    pub fn speaks_grbl(self) -> bool {
        self != Self::Marlin
    }
}

/// How sure the numbers of a profile are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// Published by the maker.
    Vendor,
    /// From a review, a shop or a user.
    Reported,
    /// Cautious guess to check on the machine.
    Estimated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Connection {
    Serial,
    /// The maker's own protocol: CutBeam may not be able to drive it.
    Vendor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Cut,
    Engrave,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterialSetting {
    /// For example `plywood`.
    pub material: String,
    pub name_fr: String,
    pub name_en: String,
    pub operation: Operation,
    #[serde(default)]
    pub thickness_mm: Option<f64>,
    pub speed_mm_min: f64,
    pub power_pct: f64,
    pub passes: u32,
    pub interval_mm: f64,
    pub air_assist: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineProfile {
    /// For example `sculpfun-s30-ultra-11w`.
    pub id: String,
    pub brand: String,
    pub model: String,
    pub optical_power_w: f64,
    pub wavelength_nm: f64,
    pub bed_width_mm: f64,
    pub bed_height_mm: f64,
    pub origin: Origin,
    pub max_speed_mm_min: f64,
    pub acceleration_mm_s2: f64,
    pub s_max: f64,
    pub firmware: FirmwareKind,
    pub dynamic_power_m4: bool,
    pub has_homing: bool,
    pub has_air_assist: bool,
    pub baud_rate: u32,
    /// Texts the firmware may show for this machine.
    pub grbl_id_hints: Vec<String>,
    pub connection: Connection,
    pub confidence: Confidence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_fr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_en: Option<String>,
    pub materials: Vec<MaterialSetting>,
}

impl MachineProfile {
    pub fn name(&self) -> String {
        format!("{} {}", self.brand, self.model)
    }

    pub fn bed(&self) -> BedConfig {
        BedConfig {
            width_mm: self.bed_width_mm,
            height_mm: self.bed_height_mm,
            origin: self.origin,
        }
    }

    pub fn validate(&self) -> Result<(), ProfileError> {
        let fail = |problem| {
            Err(ProfileError::Invalid {
                id: self.id.clone(),
                problem,
            })
        };
        let positive = |v: f64| v.is_finite() && v > 0.0;
        if self.id.trim().is_empty() || self.model.trim().is_empty() {
            return fail("the name is missing");
        }
        if !self.bed().is_valid() {
            return fail("the bed size is not valid");
        }
        let numbers = [
            self.optical_power_w,
            self.wavelength_nm,
            self.max_speed_mm_min,
            self.acceleration_mm_s2,
            self.s_max,
            f64::from(self.baud_rate),
        ];
        if !numbers.into_iter().all(positive) {
            return fail("a number is not positive");
        }
        if self.materials.is_empty() {
            return fail("there is no material setting");
        }
        for m in &self.materials {
            let valid = positive(m.speed_mm_min)
                && m.speed_mm_min <= self.max_speed_mm_min
                && positive(m.power_pct)
                && m.power_pct <= 100.0
                && (1..=100).contains(&m.passes)
                && (0.01..=50.0).contains(&m.interval_mm)
                && m.thickness_mm.is_none_or(positive);
            if !valid {
                return fail("a material setting is not valid");
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    format: String,
    schema_version: u32,
    /// Date of the list, as `YYYY-MM-DD`.
    pub updated: String,
    pub profiles: Vec<MachineProfile>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileMatch<'a> {
    pub profile: &'a MachineProfile,
    /// From 1 to 100. Below 50, several machines are likely.
    pub score: u32,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            format: FORMAT.into(),
            schema_version: SCHEMA_VERSION,
            updated: String::new(),
            profiles: Vec::new(),
        }
    }
}

impl Catalog {
    /// List shipped with this version. A test checks that it always loads.
    pub fn built_in() -> Self {
        Self::from_json(BUILT_IN).unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Result<Self, ProfileError> {
        let catalog: Self =
            serde_json::from_str(text).map_err(|e| ProfileError::Format(e.to_string()))?;
        if catalog.format != FORMAT {
            return Err(ProfileError::Format(catalog.format));
        }
        if catalog.schema_version > SCHEMA_VERSION {
            return Err(ProfileError::NewerVersion);
        }
        let mut seen = HashSet::new();
        for profile in &catalog.profiles {
            profile.validate()?;
            if !seen.insert(&profile.id) {
                return Err(ProfileError::Invalid {
                    id: profile.id.clone(),
                    problem: "the identifier is used twice",
                });
            }
        }
        Ok(catalog)
    }

    pub fn to_json(&self) -> Result<String, ProfileError> {
        serde_json::to_string_pretty(self).map_err(|e| ProfileError::Format(e.to_string()))
    }

    pub fn get(&self, id: &str) -> Option<&MachineProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Brands in the order of the list.
    pub fn brands(&self) -> Vec<&str> {
        let mut brands: Vec<&str> = Vec::new();
        for profile in &self.profiles {
            if !brands.contains(&profile.brand.as_str()) {
                brands.push(&profile.brand);
            }
        }
        brands
    }

    /// Replaces the profiles that `other` also has, adds the new ones, and
    /// returns how many changed.
    pub fn merge(&mut self, other: Catalog) -> usize {
        let mut changed = 0;
        for profile in other.profiles {
            match self.profiles.iter_mut().find(|p| p.id == profile.id) {
                Some(own) if *own == profile => {}
                Some(own) => {
                    *own = profile;
                    changed += 1;
                }
                None => {
                    self.profiles.push(profile);
                    changed += 1;
                }
            }
        }
        if other.updated > self.updated {
            self.updated = other.updated;
        }
        changed
    }

    /// Profiles that look like the connected machine, best first. Most boards
    /// only say that they run GRBL, so the bed size and speeds count too.
    pub fn matches(&self, info: &FirmwareInfo, port: Option<&PortInfo>) -> Vec<ProfileMatch<'_>> {
        let said = info.text.to_lowercase();
        let usb = port.map(PortInfo::description).unwrap_or_default();
        let usb = usb.to_lowercase();
        let near = |a: Option<f64>, b: f64, part: f64| a.is_some_and(|a| (a - b).abs() <= b * part);
        let mut found: Vec<ProfileMatch<'_>> = self
            .profiles
            .iter()
            .filter(|p| p.firmware.speaks_grbl() == info.kind.speaks_grbl())
            .map(|profile| {
                let mut score = 0;
                let named = profile
                    .grbl_id_hints
                    .iter()
                    .any(|h| h.len() > 7 && said.contains(&h.to_lowercase()));
                let brand = profile.brand.to_lowercase();
                if named {
                    score += 60;
                } else if said.contains(&brand) || usb.contains(&brand) {
                    score += 25;
                }
                if near(info.setting(130), profile.bed_width_mm, 0.03)
                    && near(info.setting(131), profile.bed_height_mm, 0.03)
                {
                    score += 30;
                }
                if near(info.setting(110), profile.max_speed_mm_min, 0.05) {
                    score += 10;
                }
                ProfileMatch {
                    profile,
                    score: score.min(100),
                }
            })
            .filter(|m| m.score > 0)
            .collect();
        found.sort_by_key(|m| std::cmp::Reverse(m.score));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_list_is_complete_and_valid() {
        let catalog = Catalog::from_json(BUILT_IN).unwrap();
        let expected = [
            (
                "Sculpfun",
                &[
                    "S6",
                    "S6 Pro",
                    "S9",
                    "S10",
                    "S30",
                    "S30 Pro",
                    "S30 Pro Max",
                    "S30 Ultra 11W",
                    "S30 Ultra 22W",
                    "S30 Ultra 33W",
                    "SF-A9 20W",
                    "SF-A9 40W",
                    "iCube 3W",
                    "iCube 5W",
                    "iCube 10W",
                    "IR-2",
                    "G9 Diode 10W",
                    "G9 IR 2W",
                ][..],
            ),
            (
                "xTool",
                &[
                    "D1",
                    "D1 Pro 10W",
                    "D1 Pro 20W",
                    "S1 20W",
                    "S1 40W",
                    "F1 Diode 10W",
                ],
            ),
            (
                "Atomstack",
                &[
                    "A5 Pro", "A10 Pro", "A20 Pro", "S20 Pro", "X20 Pro", "X30 Pro", "A40 Pro",
                ],
            ),
            (
                "Ortur",
                &[
                    "Laser Master 2",
                    "Laser Master 2 Pro S2",
                    "Laser Master 3 10W",
                    "Laser Master 3 20W",
                ],
            ),
            (
                "Creality",
                &["Falcon 10W", "Falcon2 12W", "Falcon2 22W", "Falcon2 40W"],
            ),
            ("TwoTrees", &["TTS-55", "TS2"]),
            ("Longer", &["Ray5 5W", "Ray5 10W", "Ray5 20W"]),
            ("Elegoo", &["Phecda 10W", "Phecda 20W"]),
            ("Générique", &["Diode GRBL 10W", "CO2 GRBL 40W"]),
        ];
        for (brand, models) in expected {
            for model in models {
                assert!(
                    catalog
                        .profiles
                        .iter()
                        .any(|p| p.brand == brand && p.model == *model),
                    "{brand} {model}"
                );
            }
        }
        for id in ["11w", "22w", "33w"] {
            let p = catalog.get(&format!("sculpfun-s30-ultra-{id}")).unwrap();
            assert_eq!((p.bed_width_mm, p.bed_height_mm), (600.0, 600.0));
        }
        // An infrared source marks metal, it does not cut wood.
        for p in catalog
            .profiles
            .iter()
            .filter(|p| p.wavelength_nm == 1064.0)
        {
            assert!(
                p.materials
                    .iter()
                    .all(|m| m.operation == Operation::Engrave)
            );
        }
    }

    /// Published tables and tests agree on the energy that goes through 3 mm of
    /// plywood, or that makes an engraving easy to see.
    #[test]
    fn blue_diodes_get_enough_energy() {
        let catalog = Catalog::built_in();
        for p in &catalog.profiles {
            if !(440.0..=460.0).contains(&p.wavelength_nm) {
                continue;
            }
            let find = |material: &str, operation, thickness| {
                p.materials
                    .iter()
                    .find(|m| {
                        m.material == material
                            && m.operation == operation
                            && m.thickness_mm == thickness
                    })
                    .unwrap_or_else(|| panic!("{}: no {material}", p.id))
            };
            let watts = |m: &MaterialSetting| p.optical_power_w * m.power_pct / 100.0;
            let cut = find("plywood", Operation::Cut, Some(3.0));
            let per_mm = watts(cut) * f64::from(cut.passes) / (cut.speed_mm_min / 60.0);
            assert!((2.7..=4.5).contains(&per_mm), "{}: {per_mm} J/mm", p.id);
            for material in ["plywood", "mdf", "leather", "cardboard", "slate"] {
                let m = find(material, Operation::Engrave, None);
                let per_mm2 = watts(m) / (m.speed_mm_min / 60.0 * m.interval_mm);
                assert!(
                    (0.35..=1.4).contains(&per_mm2),
                    "{} {material}: {per_mm2}",
                    p.id
                );
            }
        }
    }

    #[test]
    fn bad_lists_are_refused() {
        let good = Catalog::built_in();
        let mut bad = good.clone();
        bad.profiles[0].bed_width_mm = -1.0;
        assert!(Catalog::from_json(&bad.to_json().unwrap()).is_err());
        let mut bad = good.clone();
        bad.profiles[0].materials[0].power_pct = 150.0;
        assert!(Catalog::from_json(&bad.to_json().unwrap()).is_err());
        let mut bad = good.clone();
        bad.profiles[1].id = bad.profiles[0].id.clone();
        assert!(Catalog::from_json(&bad.to_json().unwrap()).is_err());
        assert!(Catalog::from_json("[]").is_err());
        let mut newer = good;
        newer.schema_version = 9;
        assert_eq!(
            Catalog::from_json(&newer.to_json().unwrap()),
            Err(ProfileError::NewerVersion)
        );
    }

    #[test]
    fn merge_counts_changes() {
        let mut catalog = Catalog::built_in();
        let mut other = catalog.clone();
        assert_eq!(catalog.merge(other.clone()), 0);
        other.profiles.truncate(2);
        other.profiles[0].max_speed_mm_min += 1000.0;
        other.profiles[1].id = "new-machine".into();
        assert_eq!(catalog.merge(other), 2);
        assert!(catalog.get("new-machine").is_some());
    }

    #[test]
    fn machines_are_recognised() {
        let catalog = Catalog::built_in();
        let mut info = FirmwareInfo {
            text: "Ortur Laser Master 3 Ready!".into(),
            ..FirmwareInfo::default()
        };
        assert!(
            catalog.matches(&info, None)[0]
                .profile
                .model
                .contains("Master 3")
        );
        // Plain GRBL: only the bed size speaks.
        info.text = "Grbl 1.1f ['$' for help]".into();
        info.settings = [(130, 600.0), (131, 600.0), (110, 24000.0)].into();
        let best = &catalog.matches(&info, None)[0];
        assert!(best.profile.model.starts_with("S30 Ultra") && best.score < 50);
        info.settings.clear();
        assert!(catalog.matches(&info, None).is_empty());
    }
}
