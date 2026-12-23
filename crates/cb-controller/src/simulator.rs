//! A GRBL machine made of code, for practice and for tests.

use crate::transport::Transport;
use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const PLANNER_BLOCKS: usize = 15;
/// Size of the receive buffer of a real board.
const RX_BYTES: usize = 128;

/// What happened inside the simulator.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SimulatorLog {
    pub lines: Vec<String>,
    /// Distance travelled with the laser on.
    pub burnt_mm: f64,
    /// Ends of the moves, from the real front left corner.
    pub places: Vec<[f64; 2]>,
    /// Moves that ran into the frame.
    pub crashes: usize,
    pub resets: usize,
    pub holds: usize,
    /// Bytes lost because the sender did not wait. Must stay at zero.
    pub overflow: usize,
}

#[derive(Debug, Clone, Copy)]
struct Motion {
    from: [f64; 2],
    to: [f64; 2],
    seconds: f64,
    burns: bool,
    jog: bool,
}

pub struct Simulator {
    /// How many times faster than reality.
    speed: f64,
    bed: [f64; 2],
    max_rate: f64,
    rx: VecDeque<u8>,
    tx: VecDeque<u8>,
    planner: VecDeque<Motion>,
    /// Seconds done in the first motion.
    elapsed: f64,
    last: Instant,
    position: [f64; 2],
    /// End of the last planned motion.
    planned: [f64; 2],
    offset: [f64; 2],
    relative: bool,
    feed: f64,
    power: f64,
    laser_on: bool,
    rapid: bool,
    hold: bool,
    alarm: bool,
    home: SimulatedHome,
    /// Front left corner of the bed, in the numbers of the machine.
    corner: [f64; 2],
    log: Arc<Mutex<SimulatorLog>>,
}

/// Where a machine goes when asked to home, and the numbers it gives there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimulatedHome {
    /// Front left corner, called zero.
    Zero,
    /// Front left corner, with negative coordinates as in stock GRBL.
    Negative,
    /// Rear right corner, called zero: every place of the bed is negative.
    Far,
    /// No switch: zero is where the head was when the power came on.
    Missing,
}

impl Simulator {
    pub fn new(width_mm: f64, height_mm: f64, max_rate_mm_min: f64) -> Self {
        let mut simulator = Self {
            speed: 1.0,
            bed: [width_mm, height_mm],
            max_rate: max_rate_mm_min.max(1.0),
            rx: VecDeque::new(),
            tx: VecDeque::new(),
            planner: VecDeque::new(),
            elapsed: 0.0,
            last: Instant::now(),
            position: [0.0; 2],
            planned: [0.0; 2],
            offset: [0.0; 2],
            relative: false,
            feed: 0.0,
            power: 0.0,
            laser_on: false,
            rapid: true,
            hold: false,
            alarm: false,
            home: SimulatedHome::Zero,
            corner: [0.0; 2],
            log: Arc::default(),
        };
        simulator.greet();
        simulator
    }

    pub fn with_speed(mut self, times: f64) -> Self {
        self.speed = times.max(0.01);
        self
    }

    /// A machine switched on with the head at `at`, from the front left corner.
    pub fn with_home(mut self, home: SimulatedHome, at: [f64; 2]) -> Self {
        self.home = home;
        // The numbers start at zero wherever the head is.
        self.corner = [-at[0], -at[1]];
        self
    }

    /// Place of the head on the real bed.
    fn check_place(&self, to: [f64; 2]) {
        let real = |i: usize| to[i] - self.corner[i];
        let inside = (0..2).all(|i| (-0.05..=self.bed[i] + 0.05).contains(&real(i)));
        self.note(|l| {
            l.places.push([real(0), real(1)]);
            l.crashes += usize::from(!inside);
        });
    }

    pub fn log(&self) -> Arc<Mutex<SimulatorLog>> {
        Arc::clone(&self.log)
    }

    fn note(&self, change: impl FnOnce(&mut SimulatorLog)) {
        change(&mut self.log.lock().unwrap_or_else(PoisonError::into_inner));
    }

    fn say(&mut self, line: &str) {
        self.tx.extend(line.bytes());
        self.tx.extend(b"\r\n");
    }

    fn greet(&mut self) {
        self.say("");
        self.say("Grbl 1.1h ['$' for help]");
    }

    fn advance(&mut self) {
        let now = Instant::now();
        let mut time = (now - self.last).as_secs_f64() * self.speed;
        self.last = now;
        if self.hold {
            return;
        }
        while let Some(motion) = self.planner.front().copied() {
            if self.elapsed + time < motion.seconds {
                self.elapsed += time;
                let part = self.elapsed / motion.seconds;
                for i in 0..2 {
                    self.position[i] = motion.from[i] + (motion.to[i] - motion.from[i]) * part;
                }
                break;
            }
            time -= motion.seconds - self.elapsed;
            self.elapsed = 0.0;
            self.position = motion.to;
            self.planner.pop_front();
            if motion.burns {
                let d = (motion.to[0] - motion.from[0]).hypot(motion.to[1] - motion.from[1]);
                self.note(|l| l.burnt_mm += d);
            }
        }
        self.work();
    }

    /// Reads lines while the planner has room, like the main loop of GRBL.
    fn work(&mut self) {
        while self.planner.len() < PLANNER_BLOCKS && !self.hold {
            let Some(end) = self.rx.iter().position(|b| *b == b'\n') else {
                return;
            };
            let bytes: Vec<u8> = self.rx.drain(..=end).collect();
            let line = String::from_utf8_lossy(&bytes).trim().to_owned();
            self.note(|l| l.lines.push(line.clone()));
            let answer = match self.run(&line) {
                Ok(()) => "ok".to_owned(),
                Err(code) => format!("error:{code}"),
            };
            self.say(&answer);
        }
    }

    fn run(&mut self, line: &str) -> Result<(), u32> {
        match line {
            "" => return Ok(()),
            "$I" => {
                self.say("[VER:1.1h.20190825:CutBeam simulator]");
                self.say("[OPT:VM,15,128]");
                return Ok(());
            }
            "$$" => {
                let settings = [
                    (22, f64::from(u8::from(self.home != SimulatedHome::Missing))),
                    (
                        23,
                        if self.home == SimulatedHome::Far {
                            0.0
                        } else {
                            3.0
                        },
                    ),
                    (30, 1000.0),
                    (31, 0.0),
                    (32, 1.0),
                    (110, self.max_rate),
                    (111, self.max_rate),
                    (120, 500.0),
                    (121, 500.0),
                    (130, self.bed[0]),
                    (131, self.bed[1]),
                ];
                for (number, value) in settings {
                    self.say(&format!("${number}={value:.3}"));
                }
                return Ok(());
            }
            "$X" => {
                self.alarm = false;
                return Ok(());
            }
            "$H" => {
                let far = [-self.bed[0], -self.bed[1]];
                let (corner, head) = match self.home {
                    SimulatedHome::Zero => ([0.0; 2], [0.0; 2]),
                    SimulatedHome::Negative => (far, far),
                    SimulatedHome::Far => (far, [0.0; 2]),
                    SimulatedHome::Missing => return Err(5),
                };
                self.alarm = false;
                self.corner = corner;
                self.position = head;
                self.planned = head;
                return Ok(());
            }
            _ => {}
        }
        if self.alarm {
            return Err(9);
        }
        if let Some(jog) = line.strip_prefix("$J=") {
            return self.jog(jog);
        }
        if line.starts_with('$') {
            return Err(3);
        }
        self.gcode(line)
    }

    fn words(line: &str) -> Result<Vec<(char, f64)>, u32> {
        let mut words = Vec::new();
        let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        let mut rest = compact.as_str();
        while let Some(letter) = rest.chars().next() {
            if !letter.is_ascii_uppercase() {
                return Err(1);
            }
            let tail = &rest[1..];
            let end = tail
                .find(|c: char| c.is_ascii_uppercase())
                .unwrap_or(tail.len());
            let value: f64 = tail[..end].parse().map_err(|_| 2u32)?;
            words.push((letter, value));
            rest = &tail[end..];
        }
        Ok(words)
    }

    fn jog(&mut self, line: &str) -> Result<(), u32> {
        let mut target = self.planned;
        let mut relative = false;
        let mut feed = 0.0;
        for (letter, value) in Self::words(line)? {
            match (letter, value) {
                ('G', 91.0) => relative = true,
                ('G', 90.0 | 21.0) => {}
                ('X', v) => target[0] = if relative { target[0] + v } else { v },
                ('Y', v) => target[1] = if relative { target[1] + v } else { v },
                ('F', v) => feed = v,
                _ => return Err(16),
            }
        }
        if feed <= 0.0 {
            return Err(22);
        }
        let inside = (0..2).all(|i| (-0.001..=self.bed[i] + 0.001).contains(&target[i]));
        if !inside && self.home == SimulatedHome::Zero {
            return Err(15);
        }
        self.plan(target, feed, false, true);
        Ok(())
    }

    fn gcode(&mut self, line: &str) -> Result<(), u32> {
        let mut target: [Option<f64>; 2] = [None; 2];
        let mut set_offset = false;
        for (letter, value) in Self::words(line)? {
            match (letter, value) {
                ('G', 0.0) => self.rapid = true,
                ('G', 1.0) => self.rapid = false,
                ('G', 90.0) => self.relative = false,
                ('G', 91.0) => self.relative = true,
                ('G', 92.0) => set_offset = true,
                ('G', 92.1) => self.offset = [0.0; 2],
                ('G', 21.0 | 94.0 | 4.0) | ('M', 7.0..=9.0) | ('Z' | 'P', _) => {}
                ('M', 3.0 | 4.0) => self.laser_on = true,
                ('M', 5.0) => self.laser_on = false,
                ('X', v) => target[0] = Some(v),
                ('Y', v) => target[1] = Some(v),
                ('S', v) => self.power = v,
                ('F', v) => self.feed = v,
                _ => return Err(20),
            }
        }
        if set_offset {
            for (i, wanted) in target.iter().enumerate() {
                if let Some(v) = wanted {
                    self.offset[i] = self.planned[i] - v;
                }
            }
            return Ok(());
        }
        if target == [None; 2] {
            return Ok(());
        }
        let mut to = self.planned;
        for i in 0..2 {
            if let Some(v) = target[i] {
                to[i] = if self.relative {
                    self.planned[i] + v
                } else {
                    v + self.offset[i]
                };
            }
        }
        if !self.rapid && self.feed <= 0.0 {
            return Err(22);
        }
        let feed = if self.rapid { self.max_rate } else { self.feed };
        let burns = self.laser_on && !self.rapid && self.power > 0.0;
        self.plan(to, feed, burns, false);
        Ok(())
    }

    fn plan(&mut self, to: [f64; 2], feed: f64, burns: bool, jog: bool) {
        self.check_place(to);
        let from = self.planned;
        let distance = (to[0] - from[0]).hypot(to[1] - from[1]);
        self.planned = to;
        self.planner.push_back(Motion {
            from,
            to,
            seconds: distance / feed.min(self.max_rate) * 60.0,
            burns,
            jog,
        });
    }

    fn reset(&mut self) {
        // Losing steps while moving makes a real machine ask for homing.
        let was_moving = !self.planner.is_empty() && !self.hold;
        self.planner.clear();
        self.rx.clear();
        self.tx.clear();
        self.elapsed = 0.0;
        self.planned = self.position;
        self.offset = [0.0; 2];
        self.relative = false;
        self.laser_on = false;
        self.power = 0.0;
        self.feed = 0.0;
        self.rapid = true;
        self.hold = false;
        self.note(|l| l.resets += 1);
        if was_moving {
            self.alarm = true;
            self.say("ALARM:3");
        }
        self.greet();
    }

    fn status(&mut self) {
        let state = if self.alarm {
            "Alarm"
        } else if self.hold {
            "Hold:0"
        } else {
            match self.planner.front() {
                Some(m) if m.jog => "Jog",
                Some(_) => "Run",
                None => "Idle",
            }
        };
        let [x, y] = self.position;
        let [ox, oy] = self.offset;
        self.say(&format!(
            "<{state}|MPos:{x:.3},{y:.3},0.000|FS:0,0|WCO:{ox:.3},{oy:.3},0.000>"
        ));
    }
}

impl Transport for Simulator {
    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        self.advance();
        for byte in data {
            match byte {
                b'?' => self.status(),
                b'!' => {
                    self.hold = !self.planner.is_empty();
                    self.note(|l| l.holds += 1);
                }
                b'~' => self.hold = false,
                0x18 => self.reset(),
                0x85 => {
                    if self.planner.iter().any(|m| m.jog) {
                        self.planner.clear();
                        self.elapsed = 0.0;
                        self.planned = self.position;
                    }
                }
                _ if self.rx.len() < RX_BYTES => self.rx.push_back(*byte),
                _ => self.note(|l| l.overflow += 1),
            }
        }
        self.advance();
        Ok(())
    }

    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.advance();
        if self.tx.is_empty() {
            std::thread::sleep(Duration::from_millis(2));
            self.advance();
        }
        let count = self.tx.len().min(buffer.len());
        for (slot, byte) in buffer.iter_mut().zip(self.tx.drain(..count)) {
            *slot = byte;
        }
        Ok(count)
    }
}
