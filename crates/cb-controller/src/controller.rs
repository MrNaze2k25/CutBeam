//! Handle on the thread that drives the machine.

use crate::profiles::FirmwareKind;
use crate::protocol::{FirmwareInfo, clean_line};
use crate::transport::{SerialTransport, Transport};
use crate::worker::{Event, Request, Worker};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// Highest power of the aiming dot.
pub const MAX_AIM_PCT: f64 = 5.0;
const CONSOLE_LINES: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ControllerState {
    #[default]
    Disconnected,
    /// The port is open and the firmware has not answered yet.
    Connecting,
    Idle,
    Running,
    Paused,
    Jogging,
    Homing,
    /// The machine refuses to move until it is homed or unlocked.
    Alarm(String),
}

impl ControllerState {
    pub fn is_connected(&self) -> bool {
        !matches!(self, Self::Disconnected | Self::Connecting)
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Running | Self::Paused | Self::Jogging | Self::Homing
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ControllerError {
    #[error("the machine is not connected")]
    NotConnected,
    #[error("the machine is not ready for this")]
    NotReady,
    #[error("the port could not be opened: {0}")]
    Open(String),
    #[error("line {line} of the job cannot be sent: {text}")]
    BadLine { line: usize, text: String },
    #[error("the job is empty")]
    EmptyJob,
    #[error("{0} is not a valid value")]
    BadValue(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JogAxis {
    X,
    Y,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Sent,
    Received,
    /// Message from CutBeam itself.
    Note,
    Problem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleLine {
    pub direction: Direction,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JobProgress {
    /// Lines the machine has accepted.
    pub done: usize,
    pub total: usize,
}

impl JobProgress {
    pub fn fraction(self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            self.done as f32 / self.total as f32
        }
    }
}

/// What ties the numbers of the machine to a place of the bed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reference {
    /// The machine homed, and gives these numbers for the place of its
    /// switches. `None` when it does not tell its position.
    Homed(Option<[f64; 2]>),
    /// The user put the head on the origin corner by hand.
    Corner([f64; 2]),
}

/// Dropping the controller stops the machine and closes the port.
#[derive(Default)]
pub struct Controller {
    requests: Option<Sender<Request>>,
    events: Option<Receiver<Event>>,
    state: ControllerState,
    position: Option<[f64; 2]>,
    progress: JobProgress,
    firmware: Option<FirmwareInfo>,
    console: VecDeque<ConsoleLine>,
    simulated: bool,
    finished_jobs: usize,
    reference: Option<Reference>,
}

impl Controller {
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens a serial port. The state goes to `Connecting`, then `Idle`.
    pub fn connect(
        &mut self,
        port: &str,
        baud_rate: u32,
        firmware: FirmwareKind,
    ) -> Result<(), ControllerError> {
        let transport = SerialTransport::open(port, baud_rate)
            .map_err(|e| ControllerError::Open(format!("{port}: {e}")))?;
        self.attach(Box::new(transport), firmware);
        self.simulated = false;
        Ok(())
    }

    pub fn connect_simulator(&mut self, simulator: crate::Simulator) {
        self.attach(Box::new(simulator), FirmwareKind::Grbl);
        self.simulated = true;
        // The simulated head starts on the corner.
        self.reference = Some(Reference::Corner([0.0; 2]));
    }

    /// Uses any other link.
    pub fn attach(&mut self, transport: Box<dyn Transport>, firmware: FirmwareKind) {
        self.disconnect();
        let (request_tx, request_rx) = channel();
        let (event_tx, event_rx) = channel();
        self.requests = Some(request_tx);
        self.events = Some(event_rx);
        self.state = ControllerState::Connecting;
        self.position = None;
        self.firmware = None;
        self.progress = JobProgress::default();
        std::thread::spawn(move || {
            Worker::new(transport, firmware, request_rx, event_tx).run();
        });
    }

    /// A job in progress is stopped first.
    pub fn disconnect(&mut self) {
        // The thread notices the closed channel, stops the laser and leaves.
        self.requests = None;
        self.events = None;
        self.state = ControllerState::Disconnected;
        self.simulated = false;
        self.reference = None;
    }

    /// Takes the news from the thread. Call it on every frame.
    pub fn update(&mut self) {
        let Some(events) = &self.events else {
            return;
        };
        let mut lost = false;
        let news: Vec<Event> = events.try_iter().collect();
        for event in news {
            match event {
                Event::State(state) => {
                    lost = state == ControllerState::Disconnected;
                    self.state = state;
                }
                Event::Position(p) => self.position = Some(p),
                Event::Progress(p) => self.progress = p,
                Event::Firmware(info) => self.firmware = Some(info),
                Event::Console(line) => self.log(line),
                Event::JobFinished => self.finished_jobs += 1,
                Event::Homed(place) => self.reference = Some(Reference::Homed(place)),
                Event::PositionLost => self.reference = None,
            }
        }
        if lost {
            self.disconnect();
        }
    }

    /// Blocks until `ready` is true. For tests and command line use.
    pub fn wait_until(&mut self, limit: Duration, ready: impl Fn(&Self) -> bool) -> bool {
        let end = std::time::Instant::now() + limit;
        loop {
            self.update();
            if ready(self) {
                return true;
            }
            if std::time::Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn log(&mut self, line: ConsoleLine) {
        if self.console.len() >= CONSOLE_LINES {
            self.console.pop_front();
        }
        self.console.push_back(line);
    }

    pub fn note(&mut self, text: impl Into<String>) {
        self.log(ConsoleLine {
            direction: Direction::Note,
            text: text.into(),
        });
    }

    pub fn state(&self) -> &ControllerState {
        &self.state
    }

    /// Head position in machine coordinates.
    pub fn position(&self) -> Option<[f64; 2]> {
        self.position
    }

    /// `None` until the machine homes or the user shows the corner. Before
    /// that, nobody knows where the head is on the bed.
    pub fn reference(&self) -> Option<Reference> {
        self.reference
    }

    /// The head is on the origin corner of the bed, says the user.
    pub fn set_corner(&mut self) -> Result<(), ControllerError> {
        self.require(self.state == ControllerState::Idle)?;
        self.reference = Some(match self.position {
            Some(position) => Reference::Corner(position),
            None => return Err(ControllerError::NotReady),
        });
        Ok(())
    }

    pub fn progress(&self) -> JobProgress {
        self.progress
    }

    pub fn firmware(&self) -> Option<&FirmwareInfo> {
        self.firmware.as_ref()
    }

    pub fn console(&self) -> &VecDeque<ConsoleLine> {
        &self.console
    }

    pub fn clear_console(&mut self) {
        self.console.clear();
    }

    pub fn is_simulated(&self) -> bool {
        self.simulated
    }

    /// Jobs completed since the program started.
    pub fn finished_jobs(&self) -> usize {
        self.finished_jobs
    }

    fn send(&self, request: Request) -> Result<(), ControllerError> {
        self.requests
            .as_ref()
            .and_then(|r| r.send(request).ok())
            .ok_or(ControllerError::NotConnected)
    }

    fn require(&self, ready: bool) -> Result<(), ControllerError> {
        match self.state {
            ControllerState::Disconnected | ControllerState::Connecting => {
                Err(ControllerError::NotConnected)
            }
            _ if ready => Ok(()),
            _ => Err(ControllerError::NotReady),
        }
    }

    /// Checks the whole program, then starts sending it.
    pub fn start_job(&mut self, gcode: &str) -> Result<(), ControllerError> {
        self.require(self.state == ControllerState::Idle)?;
        let mut lines = Vec::new();
        for (index, line) in gcode.lines().enumerate() {
            match clean_line(line) {
                Ok(Some(text)) => lines.push(text),
                Ok(None) => {}
                Err(text) => {
                    return Err(ControllerError::BadLine {
                        line: index + 1,
                        text,
                    });
                }
            }
        }
        if lines.is_empty() {
            return Err(ControllerError::EmptyJob);
        }
        self.progress = JobProgress {
            done: 0,
            total: lines.len(),
        };
        self.send(Request::Job(lines))?;
        // Blocks a second start before the thread answers.
        self.state = ControllerState::Running;
        Ok(())
    }

    pub fn pause(&mut self) -> Result<(), ControllerError> {
        self.require(self.state == ControllerState::Running)?;
        self.send(Request::Pause)
    }

    pub fn resume(&mut self) -> Result<(), ControllerError> {
        self.require(self.state == ControllerState::Paused)?;
        self.send(Request::Resume)
    }

    /// Stops everything and turns the laser off. Always allowed.
    pub fn stop(&mut self) -> Result<(), ControllerError> {
        self.send(Request::Stop)
    }

    /// Moves by a distance in machine coordinates, with the laser off.
    pub fn jog(
        &mut self,
        axis: JogAxis,
        distance_mm: f64,
        speed_mm_min: f64,
    ) -> Result<(), ControllerError> {
        let (dx, dy) = match axis {
            JogAxis::X => (distance_mm, 0.0),
            JogAxis::Y => (0.0, distance_mm),
        };
        self.jog_by(dx, dy, speed_mm_min)
    }

    pub fn jog_by(&mut self, dx: f64, dy: f64, speed_mm_min: f64) -> Result<(), ControllerError> {
        self.require(matches!(
            self.state,
            ControllerState::Idle | ControllerState::Jogging
        ))?;
        if ![dx, dy].iter().all(|d| d.abs() <= 10_000.0) {
            return Err(ControllerError::BadValue("distance"));
        }
        if !(1.0..=1_000_000.0).contains(&speed_mm_min) {
            return Err(ControllerError::BadValue("speed"));
        }
        self.send(Request::Jog {
            dx,
            dy,
            speed: speed_mm_min,
        })
    }

    pub fn cancel_jog(&mut self) -> Result<(), ControllerError> {
        self.require(true)?;
        self.send(Request::CancelJog)
    }

    pub fn home(&mut self) -> Result<(), ControllerError> {
        self.require(matches!(
            self.state,
            ControllerState::Idle | ControllerState::Alarm(_)
        ))?;
        self.reference = None;
        self.send(Request::Home)
    }

    /// Clears an alarm without homing. The position may be wrong afterwards.
    pub fn unlock(&mut self) -> Result<(), ControllerError> {
        self.require(matches!(
            self.state,
            ControllerState::Idle | ControllerState::Alarm(_)
        ))?;
        self.send(Request::Unlock)
    }

    /// Weak dot to see where the beam falls. It turns off by itself.
    pub fn aim(&mut self, power_pct: f64, s_max: f64) -> Result<(), ControllerError> {
        self.require(self.state == ControllerState::Idle)?;
        if !((0.0..=MAX_AIM_PCT).contains(&power_pct) && s_max.is_finite() && s_max > 0.0) {
            return Err(ControllerError::BadValue("power"));
        }
        self.send(Request::Aim(power_pct / 100.0 * s_max))
    }

    /// Sends one line typed by the user.
    pub fn send_line(&mut self, line: &str) -> Result<(), ControllerError> {
        self.require(!matches!(
            self.state,
            ControllerState::Running | ControllerState::Paused
        ))?;
        match clean_line(line) {
            Ok(Some(text)) => self.send(Request::Line(text)),
            Ok(None) => Ok(()),
            Err(text) => Err(ControllerError::BadLine { line: 1, text }),
        }
    }
}
