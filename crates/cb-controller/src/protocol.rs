//! What controllers answer, and what may be sent to them.

use crate::profiles::FirmwareKind;
use std::collections::BTreeMap;

/// Longest line GRBL accepts.
pub const MAX_LINE: usize = 80;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FirmwareInfo {
    pub kind: FirmwareKind,
    /// Everything the firmware said about itself.
    pub text: String,
    /// `$` settings by number.
    pub settings: BTreeMap<u32, f64>,
}

impl FirmwareInfo {
    pub fn setting(&self, number: u32) -> Option<f64> {
        self.settings.get(&number).copied()
    }

    pub(crate) fn learn(&mut self, line: &str) {
        let lower = line.to_lowercase();
        if lower.contains("fluidnc") {
            self.kind = FirmwareKind::FluidNc;
        } else if lower.contains("grblhal") {
            self.kind = FirmwareKind::GrblHal;
        } else if lower.contains("marlin") {
            self.kind = FirmwareKind::Marlin;
        }
        if self.text.len() < 4000 {
            if !self.text.is_empty() {
                self.text.push('\n');
            }
            self.text.push_str(line);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineState {
    Idle,
    Run,
    Hold,
    Jog,
    Alarm,
    Door,
    Check,
    Home,
    Sleep,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Status {
    pub state: MachineState,
    /// True once the head has stopped, when the machine is on hold.
    pub hold_complete: bool,
    pub machine_position: Option<[f64; 2]>,
    pub work_position: Option<[f64; 2]>,
    /// Work zero in machine coordinates. Sent from time to time only.
    pub work_offset: Option<[f64; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    Ok,
    Error(String),
    Alarm(String),
    Status(Status),
    Setting(u32, f64),
    /// Greeting after a reset.
    Welcome(String),
    /// Any other line that describes the firmware or the machine.
    Info(String),
}

impl Response {
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let lower = line.to_ascii_lowercase();
        if lower == "ok" || lower.starts_with("ok ") {
            return Some(Self::Ok);
        }
        if lower.starts_with("error") {
            let detail = line["error".len()..].trim_start_matches(':').trim();
            return Some(Self::Error(detail.to_owned()));
        }
        if lower.starts_with("alarm:") {
            return Some(Self::Alarm(line["alarm:".len()..].trim().to_owned()));
        }
        if let Some(body) = line.strip_prefix('<').and_then(|l| l.strip_suffix('>')) {
            return Status::parse(body).map(Self::Status);
        }
        if let Some((number, value)) = line.strip_prefix('$').and_then(|l| l.split_once('=')) {
            // Some boards add a comment after the value.
            let value = value.split_whitespace().next().unwrap_or("");
            if let (Ok(number), Ok(value)) = (number.parse(), value.parse::<f64>())
                && value.is_finite()
            {
                return Some(Self::Setting(number, value));
            }
        }
        if (lower.starts_with("grbl") && lower.contains("help")) || lower.ends_with("ready!") {
            return Some(Self::Welcome(line.to_owned()));
        }
        Some(Self::Info(line.to_owned()))
    }
}

impl Status {
    fn parse(body: &str) -> Option<Self> {
        let mut fields = body.split('|');
        let word = fields.next()?;
        let (name, detail) = word.split_once(':').unwrap_or((word, ""));
        let state = match name {
            "Idle" => MachineState::Idle,
            "Run" => MachineState::Run,
            "Hold" => MachineState::Hold,
            "Jog" => MachineState::Jog,
            "Alarm" => MachineState::Alarm,
            "Door" => MachineState::Door,
            "Check" => MachineState::Check,
            "Home" => MachineState::Home,
            "Sleep" => MachineState::Sleep,
            _ => return None,
        };
        let mut status = Self {
            state,
            hold_complete: detail == "0",
            machine_position: None,
            work_position: None,
            work_offset: None,
        };
        for field in fields {
            let Some((key, value)) = field.split_once(':') else {
                continue;
            };
            match key {
                "MPos" => status.machine_position = pair(value),
                "WPos" => status.work_position = pair(value),
                "WCO" => status.work_offset = pair(value),
                _ => {}
            }
        }
        Some(status)
    }
}

fn pair(text: &str) -> Option<[f64; 2]> {
    let mut numbers = text.split(',').map(|n| n.trim().parse::<f64>());
    match (numbers.next(), numbers.next()) {
        (Some(Ok(x)), Some(Ok(y))) if x.is_finite() && y.is_finite() => Some([x, y]),
        _ => None,
    }
}

/// Removes comments and spaces. Returns `None` for lines without content, and
/// an error for lines that could confuse the controller.
pub fn clean_line(line: &str) -> Result<Option<String>, String> {
    let mut out = String::with_capacity(line.len());
    let mut in_comment = false;
    for c in line.split(';').next().unwrap_or("").chars() {
        match c {
            '(' => in_comment = true,
            ')' => in_comment = false,
            _ if in_comment => {}
            _ => out.push(c),
        }
    }
    let out = out.trim();
    if out.is_empty() {
        return Ok(None);
    }
    // These bytes act at once instead of being read as text.
    let safe = out
        .bytes()
        .all(|b| (b' '..=b'~').contains(&b) && !b"!~?".contains(&b));
    if !safe || out.len() > MAX_LINE {
        return Err(out.chars().take(MAX_LINE).collect());
    }
    Ok(Some(out.to_owned()))
}

/// Meaning of the common GRBL 1.1 alarm codes.
pub fn alarm_text(code: &str) -> Option<(&'static str, &'static str)> {
    Some(match code {
        "1" => (
            "Fin de course touchée pendant un mouvement. Refaites la prise d'origine.",
            "A limit switch was hit while moving. Home the machine again.",
        ),
        "2" => (
            "Mouvement hors de la zone de travail.",
            "The move goes outside the work area.",
        ),
        "3" => (
            "Arrêt pendant un mouvement : la position n'est plus sûre.",
            "Stopped while moving: the position is no longer reliable.",
        ),
        "8" | "9" => (
            "La prise d'origine a échoué. Vérifiez les fins de course.",
            "Homing failed. Check the limit switches.",
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_understood() {
        assert_eq!(Response::parse("ok\r"), Some(Response::Ok));
        assert_eq!(Response::parse("  "), None);
        assert_eq!(
            Response::parse("error:22"),
            Some(Response::Error("22".into()))
        );
        assert_eq!(
            Response::parse("ALARM:1"),
            Some(Response::Alarm("1".into()))
        );
        assert_eq!(
            Response::parse("$130=410.000 (x max travel, mm)"),
            Some(Response::Setting(130, 410.0))
        );
        assert!(matches!(
            Response::parse("Grbl 1.1f ['$' for help]"),
            Some(Response::Welcome(_))
        ));
        let Some(Response::Status(s)) =
            Response::parse("<Hold:0|MPos:1.000,-2.5,0.000|FS:0,0|WCO:5,6,0>")
        else {
            panic!()
        };
        assert_eq!(s.state, MachineState::Hold);
        assert!(s.hold_complete);
        assert_eq!(s.machine_position, Some([1.0, -2.5]));
        assert_eq!(s.work_offset, Some([5.0, 6.0]));
    }

    #[test]
    fn noise_never_panics() {
        for junk in [
            "<",
            ">",
            "<>",
            "<Idle|MPos:a,b>",
            "$=",
            "$130=",
            "é",
            "error",
            "<Idle|MPos:1>",
        ] {
            let _ = Response::parse(junk);
        }
    }

    #[test]
    fn lines_are_cleaned() {
        assert_eq!(clean_line("G1 X1 ; note!"), Ok(Some("G1 X1".into())));
        assert_eq!(clean_line("(all) "), Ok(None));
        for bad in ["G1 X1!", "G0?", "G1 X\u{18}1", "G1 é", &"X1".repeat(50)] {
            assert!(clean_line(bad).is_err(), "{bad}");
        }
    }
}
