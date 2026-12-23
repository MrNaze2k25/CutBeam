//! The thread that owns the port.

use crate::controller::{ConsoleLine, ControllerState, Direction, JobProgress};
use crate::profiles::FirmwareKind;
use crate::protocol::{FirmwareInfo, MachineState, Response, Status};
use crate::transport::Transport;
use std::collections::VecDeque;
use std::io;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

/// Bytes kept in the controller's buffer. GRBL has 128 and needs one spare.
const RX_LIMIT: usize = 127;
const STATUS_EVERY: Duration = Duration::from_millis(200);
/// Boards restart when the port opens; wait for them before asking.
const BOOT_WAIT: Duration = Duration::from_millis(2500);
const ANSWER_LIMIT: Duration = Duration::from_secs(4);
/// Silence after which the machine is considered gone.
const SILENCE_LIMIT: Duration = Duration::from_secs(6);
const HOMING_LIMIT: Duration = Duration::from_secs(120);
/// Time given to the head to slow down before a reset.
const STOP_LIMIT: Duration = Duration::from_millis(1000);
const AIM_LIMIT: Duration = Duration::from_secs(30);

const HOLD: u8 = b'!';
const RESUME: u8 = b'~';
const RESET: u8 = 0x18;
const JOG_CANCEL: u8 = 0x85;

#[derive(Debug)]
pub(crate) enum Request {
    Job(Vec<String>),
    Line(String),
    Jog {
        dx: f64,
        dy: f64,
        speed: f64,
    },
    CancelJog,
    Home,
    Unlock,
    /// `S` value of the aiming dot.
    Aim(f64),
    Pause,
    Resume,
    Stop,
}

#[derive(Debug)]
pub(crate) enum Event {
    State(ControllerState),
    Position([f64; 2]),
    Progress(JobProgress),
    Firmware(FirmwareInfo),
    Console(ConsoleLine),
    JobFinished,
    /// Homing worked. The head is at this place, when the machine tells it.
    Homed(Option<[f64; 2]>),
    /// The numbers of the machine may not match the head any more.
    PositionLost,
}

#[derive(Debug, Clone)]
struct Outgoing {
    text: String,
    job: bool,
    /// Do not show it in the console.
    quiet: bool,
}

enum Phase {
    /// Waiting for the board to start.
    Boot {
        since: Instant,
    },
    /// `$I` or `M115` was sent.
    Asking {
        since: Instant,
        tried_marlin: bool,
    },
    Ready,
}

pub(crate) struct Worker {
    link: Box<dyn Transport>,
    requests: Receiver<Request>,
    events: Sender<Event>,
    firmware: FirmwareInfo,
    phase: Phase,
    state: ControllerState,
    input: Vec<u8>,
    queue: VecDeque<Outgoing>,
    in_flight: VecDeque<Outgoing>,
    progress: JobProgress,
    job_active: bool,
    last_status: Instant,
    last_heard: Instant,
    /// A stop is waiting for the head to slow down.
    stopping: Option<Instant>,
    aiming: Option<Instant>,
    offset: [f64; 2],
    /// Homing has just ended: the next status says where the head is.
    homed: bool,
    /// The next greeting answers a reset asked by CutBeam.
    reset_asked: bool,
    /// Laser state of the running job, to restore it after a Marlin pause.
    laser_word: String,
    laser_power: String,
}

impl Worker {
    pub fn new(
        link: Box<dyn Transport>,
        kind: FirmwareKind,
        requests: Receiver<Request>,
        events: Sender<Event>,
    ) -> Self {
        let now = Instant::now();
        Self {
            link,
            requests,
            events,
            firmware: FirmwareInfo {
                kind,
                ..FirmwareInfo::default()
            },
            phase: Phase::Boot { since: now },
            state: ControllerState::Connecting,
            input: Vec::new(),
            queue: VecDeque::new(),
            in_flight: VecDeque::new(),
            progress: JobProgress::default(),
            job_active: false,
            last_status: now,
            last_heard: now,
            stopping: None,
            aiming: None,
            offset: [0.0; 2],
            homed: false,
            reset_asked: false,
            laser_word: "M5".into(),
            laser_power: "S0".into(),
        }
    }

    pub fn run(mut self) {
        let result = self.serve();
        if let Err(problem) = result {
            self.say(Direction::Problem, problem.to_string());
        }
        self.set_state(ControllerState::Disconnected);
    }

    fn serve(&mut self) -> io::Result<()> {
        loop {
            loop {
                match self.requests.try_recv() {
                    Ok(request) => self.handle(request)?,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return self.leave(),
                }
            }
            self.listen()?;
            self.check_phase()?;
            self.check_stop()?;
            self.pump()?;
            self.keep_watch()?;
        }
    }

    /// The program closed the link: nothing may keep moving or burning.
    fn leave(&mut self) -> io::Result<()> {
        if self.is_grbl() {
            if self.job_active || self.aiming.is_some() || self.state.is_busy() {
                self.link.write_all(&[HOLD])?;
                std::thread::sleep(Duration::from_millis(300));
                self.link.write_all(&[RESET])?;
            }
        } else if self.state.is_connected() {
            self.link.write_all(b"M410\nM5 I\nM5 S0\n")?;
        }
        Ok(())
    }

    fn is_grbl(&self) -> bool {
        self.firmware.kind.speaks_grbl()
    }

    fn emit(&self, event: Event) {
        // A closed channel is noticed by the main loop.
        let _ = self.events.send(event);
    }

    fn say(&self, direction: Direction, text: impl Into<String>) {
        self.emit(Event::Console(ConsoleLine {
            direction,
            text: text.into(),
        }));
    }

    fn set_state(&mut self, state: ControllerState) {
        if self.state != state {
            self.state = state.clone();
            self.emit(Event::State(state));
        }
    }

    fn enqueue(&mut self, text: impl Into<String>) {
        self.queue.push_back(Outgoing {
            text: text.into(),
            job: false,
            quiet: false,
        });
    }

    fn handle(&mut self, request: Request) -> io::Result<()> {
        match request {
            Request::Stop => return self.stop(),
            _ if self.stopping.is_some() => return Ok(()),
            Request::Job(lines) => {
                self.aim_off();
                self.progress = JobProgress {
                    done: 0,
                    total: lines.len(),
                };
                self.queue.extend(lines.into_iter().map(|text| Outgoing {
                    text,
                    job: true,
                    quiet: true,
                }));
                if !self.is_grbl() {
                    // Answered once every move is done.
                    self.enqueue("M400");
                }
                self.job_active = true;
                self.set_state(ControllerState::Running);
            }
            Request::Line(text) => self.enqueue(text),
            Request::Jog { dx, dy, speed } => {
                self.aim_off();
                if self.is_grbl() {
                    self.enqueue(format!("$J=G91 G21 X{dx:.3} Y{dy:.3} F{speed:.0}"));
                } else {
                    self.enqueue("G91");
                    self.enqueue(format!("G0 X{dx:.3} Y{dy:.3} F{speed:.0}"));
                    self.enqueue("G90");
                }
            }
            Request::CancelJog => {
                self.queue.retain(|o| !o.text.starts_with("$J="));
                if self.is_grbl() {
                    self.link.write_all(&[JOG_CANCEL])?;
                }
            }
            Request::Home => {
                self.aim_off();
                self.set_state(ControllerState::Homing);
                self.enqueue(if self.is_grbl() { "$H" } else { "G28 X Y" });
            }
            Request::Unlock => {
                if self.is_grbl() {
                    self.enqueue("$X");
                }
            }
            Request::Aim(power) => {
                if power > 0.0 {
                    // GRBL needs a G1 before it lights a still beam.
                    self.enqueue("G1 F1000");
                    self.enqueue(format!("M3 S{power:.0}"));
                    self.aiming = Some(Instant::now());
                } else {
                    self.aim_off();
                }
            }
            Request::Pause => {
                if self.job_active {
                    if self.is_grbl() {
                        self.link.write_all(&[HOLD])?;
                    } else {
                        self.queue.push_front(Outgoing {
                            text: format!("{} S0", self.laser_word),
                            job: false,
                            quiet: false,
                        });
                    }
                    self.set_state(ControllerState::Paused);
                }
            }
            Request::Resume => {
                if self.is_grbl() {
                    self.link.write_all(&[RESUME])?;
                } else {
                    let restore = format!("{} {}", self.laser_word, self.laser_power);
                    self.queue.push_front(Outgoing {
                        text: restore,
                        job: false,
                        quiet: false,
                    });
                }
                if self.job_active {
                    self.set_state(ControllerState::Running);
                }
            }
        }
        Ok(())
    }

    fn aim_off(&mut self) {
        if self.aiming.take().is_some() {
            self.enqueue("M5 S0");
        }
    }

    fn stop(&mut self) -> io::Result<()> {
        self.queue.clear();
        self.aiming = None;
        if self.job_active {
            self.say(Direction::Note, "Stop");
        }
        self.job_active = false;
        if self.is_grbl() {
            self.link.write_all(&[HOLD])?;
            self.stopping.get_or_insert_with(Instant::now);
        } else {
            // Written directly: the queue may be waiting for an answer.
            self.link.write_all(b"M410\nM5 I\nM5 S0\n")?;
            for _ in 0..3 {
                self.in_flight.push_back(Outgoing {
                    text: "M5 S0".into(),
                    job: false,
                    quiet: true,
                });
            }
            self.set_state(ControllerState::Idle);
        }
        Ok(())
    }

    fn check_stop(&mut self) -> io::Result<()> {
        if self.stopping.is_some_and(|t| t.elapsed() > STOP_LIMIT) {
            self.reset()?;
        }
        Ok(())
    }

    fn reset(&mut self) -> io::Result<()> {
        self.stopping = None;
        self.queue.clear();
        self.in_flight.clear();
        self.input.clear();
        self.reset_asked = true;
        self.link.write_all(&[RESET])
    }

    fn listen(&mut self) -> io::Result<()> {
        let mut buffer = [0u8; 512];
        let count = self.link.read(&mut buffer)?;
        if count == 0 {
            return Ok(());
        }
        self.last_heard = Instant::now();
        for byte in &buffer[..count] {
            if *byte == b'\n' || *byte == b'\r' {
                let line = String::from_utf8_lossy(&std::mem::take(&mut self.input)).into_owned();
                if let Some(response) = Response::parse(&line) {
                    self.answer(response, line.trim())?;
                }
            } else if self.input.len() < 1024 {
                self.input.push(*byte);
            }
        }
        Ok(())
    }

    fn answer(&mut self, response: Response, line: &str) -> io::Result<()> {
        match response {
            Response::Ok => self.acknowledge(None)?,
            Response::Error(detail) => {
                self.say(Direction::Problem, line);
                self.acknowledge(Some(detail))?;
            }
            Response::Alarm(code) => {
                self.say(Direction::Problem, line);
                self.queue.clear();
                self.in_flight.clear();
                self.job_active = false;
                self.stopping = None;
                self.emit(Event::PositionLost);
                self.set_state(ControllerState::Alarm(code));
            }
            Response::Status(status) => self.follow(status)?,
            Response::Setting(number, value) => {
                self.firmware.settings.insert(number, value);
            }
            Response::Welcome(text) => {
                self.say(Direction::Received, line);
                self.firmware.learn(&text);
                self.in_flight.clear();
                if !std::mem::take(&mut self.reset_asked) && matches!(self.phase, Phase::Ready) {
                    self.emit(Event::PositionLost);
                }
                if self.job_active {
                    self.queue.clear();
                    self.job_active = false;
                    self.say(
                        Direction::Problem,
                        "The machine restarted during the job. / La machine a redémarré pendant le travail.",
                    );
                }
                match self.phase {
                    Phase::Boot { .. } => self.ask()?,
                    Phase::Asking { .. } => {}
                    Phase::Ready => {
                        // An alarm that remains shows up in the next status.
                        if !matches!(self.state, ControllerState::Alarm(_)) {
                            self.set_state(ControllerState::Idle);
                        }
                    }
                }
            }
            Response::Info(text) => {
                self.say(Direction::Received, line);
                if !matches!(self.phase, Phase::Ready) {
                    self.firmware.learn(&text);
                }
            }
        }
        Ok(())
    }

    fn acknowledge(&mut self, error: Option<String>) -> io::Result<()> {
        let Some(sent) = self.in_flight.pop_front() else {
            return Ok(());
        };
        if sent.job && self.job_active {
            self.progress.done += 1;
            self.emit(Event::Progress(self.progress));
            if let Some(code) = &error {
                self.say(
                    Direction::Problem,
                    format!("error {code}: line {} ({})", self.progress.done, sent.text),
                );
                return self.stop();
            }
        }
        if error.is_none() {
            if sent.text == "$H" {
                self.homed = true;
            } else if sent.text.starts_with("G28") {
                self.emit(Event::Homed(None));
            }
        }
        if sent.text == "$H" || sent.text.starts_with("G28") {
            self.set_state(ControllerState::Idle);
        }
        if sent.text == "$X" && matches!(self.state, ControllerState::Alarm(_)) {
            self.set_state(ControllerState::Idle);
        }
        if sent.text == "M400" && self.job_active {
            self.finish_job();
        }
        if matches!(self.phase, Phase::Asking { .. }) && self.in_flight.is_empty() {
            self.phase = Phase::Ready;
            self.emit(Event::Firmware(self.firmware.clone()));
            self.set_state(ControllerState::Idle);
        }
        Ok(())
    }

    fn finish_job(&mut self) {
        self.job_active = false;
        self.emit(Event::JobFinished);
        self.set_state(ControllerState::Idle);
    }

    fn follow(&mut self, status: Status) -> io::Result<()> {
        if let Some(offset) = status.work_offset {
            self.offset = offset;
        }
        let position = status.machine_position.or_else(|| {
            let w = status.work_position?;
            Some([w[0] + self.offset[0], w[1] + self.offset[1]])
        });
        if let Some(position) = position {
            self.emit(Event::Position(position));
            if self.homed && status.state == MachineState::Idle {
                self.homed = false;
                self.emit(Event::Homed(Some(position)));
            }
        }
        if !matches!(self.phase, Phase::Ready) {
            return Ok(());
        }
        let quiet = self.queue.is_empty() && self.in_flight.is_empty();
        if self.stopping.is_some() {
            let still = status.hold_complete || status.state == MachineState::Idle;
            return if still { self.reset() } else { Ok(()) };
        }
        match status.state {
            MachineState::Alarm => {
                if !matches!(
                    self.state,
                    ControllerState::Alarm(_) | ControllerState::Homing
                ) {
                    self.queue.clear();
                    self.job_active = false;
                    self.set_state(ControllerState::Alarm(String::new()));
                }
            }
            MachineState::Hold | MachineState::Door if self.job_active => {
                self.set_state(ControllerState::Paused);
            }
            MachineState::Jog => self.set_state(ControllerState::Jogging),
            MachineState::Idle if self.job_active => {
                if quiet {
                    self.finish_job();
                }
            }
            MachineState::Idle if quiet => {
                if self.state != ControllerState::Homing {
                    self.set_state(ControllerState::Idle);
                }
            }
            MachineState::Run if self.job_active => self.set_state(ControllerState::Running),
            _ => {}
        }
        Ok(())
    }

    fn ask(&mut self) -> io::Result<()> {
        let grbl = self.is_grbl();
        self.phase = Phase::Asking {
            since: Instant::now(),
            tried_marlin: !grbl,
        };
        if grbl {
            self.enqueue("$I");
            self.enqueue("$$");
        } else {
            self.enqueue("M115");
        }
        self.pump()
    }

    fn check_phase(&mut self) -> io::Result<()> {
        match self.phase {
            Phase::Boot { since } if since.elapsed() > BOOT_WAIT => self.ask(),
            Phase::Asking {
                since,
                tried_marlin,
            } if since.elapsed() > ANSWER_LIMIT => {
                if tried_marlin {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "no answer: check the port, the cable and the baud rate / pas de réponse : vérifiez le port, le câble et la vitesse",
                    ));
                }
                self.in_flight.clear();
                self.queue.clear();
                self.firmware.kind = FirmwareKind::Marlin;
                self.ask()
            }
            _ => Ok(()),
        }
    }

    /// Sends what fits in the controller's buffer.
    fn pump(&mut self) -> io::Result<()> {
        if self.stopping.is_some() || matches!(self.phase, Phase::Boot { .. }) {
            return Ok(());
        }
        let grbl = self.is_grbl();
        while let Some(next) = self.queue.front() {
            let paused = self.state == ControllerState::Paused;
            if paused && next.job {
                break;
            }
            let used: usize = self.in_flight.iter().map(|o| o.text.len() + 1).sum();
            let fits = if grbl {
                used + next.text.len() < RX_LIMIT
            } else {
                self.in_flight.is_empty()
            };
            if !fits {
                break;
            }
            let Some(next) = self.queue.pop_front() else {
                break;
            };
            if next.job {
                self.remember_laser(&next.text);
            }
            if !next.quiet {
                self.say(Direction::Sent, next.text.as_str());
            }
            self.link.write_all(format!("{}\n", next.text).as_bytes())?;
            self.in_flight.push_back(next);
        }
        Ok(())
    }

    fn remember_laser(&mut self, line: &str) {
        for word in line.split_whitespace() {
            match word {
                "M3" | "M4" if line.contains(" I") => self.laser_word = format!("{word} I"),
                "M3" | "M4" | "M5" => self.laser_word = word.to_owned(),
                _ if word.starts_with('S') => self.laser_power = word.to_owned(),
                _ => {}
            }
        }
    }

    fn keep_watch(&mut self) -> io::Result<()> {
        if self.aiming.is_some_and(|t| t.elapsed() > AIM_LIMIT) {
            self.aim_off();
        }
        if !matches!(self.phase, Phase::Ready) {
            return Ok(());
        }
        if self.is_grbl() && self.last_status.elapsed() >= STATUS_EVERY {
            self.last_status = Instant::now();
            self.link.write_all(b"?")?;
        }
        // GRBL does not answer while it looks for its origin. Marlin is only
        // expected to talk when a line is waiting.
        let limit = match self.state {
            ControllerState::Homing => HOMING_LIMIT,
            _ if self.is_grbl() => SILENCE_LIMIT,
            _ if self.in_flight.is_empty() => return Ok(()),
            _ => HOMING_LIMIT,
        };
        if self.last_heard.elapsed() > limit {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the machine stopped answering / la machine ne répond plus",
            ));
        }
        Ok(())
    }
}
