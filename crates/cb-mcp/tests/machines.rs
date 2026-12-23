//! Jobs on machines that count their coordinates in different ways. The
//! simulated frame tells where the head really goes, and when it is hit.

use cb_cam::StartMode;
use cb_controller::{
    Controller, ControllerState, FirmwareKind, SimulatedHome, Simulator, SimulatorLog,
};
use cb_core::{Command, CutLayer, CutMode, ImageData, LayerId, NewShape};
use cb_mcp::{StartError, Workspace};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct Machine {
    w: Workspace,
    log: Arc<Mutex<SimulatorLog>>,
}

impl Machine {
    /// A 130 mm machine, switched on with the head in the middle of nowhere.
    fn new(home: SimulatedHome, at: [f64; 2]) -> Self {
        let simulator = Simulator::new(130.0, 130.0, 10_000.0)
            .with_speed(60.0)
            .with_home(home, at);
        let log = simulator.log();
        let mut w = Workspace::default();
        w.project.bed.width_mm = 130.0;
        w.project.bed.height_mm = 130.0;
        // Attached like a real one: nothing is known about the head.
        w.controller.attach(Box::new(simulator), FirmwareKind::Grbl);
        let mut machine = Self { w, log };
        machine.wait(|c| *c.state() == ControllerState::Idle && c.position().is_some());
        machine
    }

    fn wait(&mut self, ready: impl Fn(&Controller) -> bool) {
        assert!(self.w.controller.wait_until(WAIT, ready));
    }

    /// A picture of 30 by 20 mm, lower left corner at (60, 40).
    fn picture(&mut self) {
        let mut layer = CutLayer::new(LayerId::Cut(1));
        layer.mode = CutMode::Image;
        layer.interval_mm = 1.0;
        layer.overscan_mm = 3.0;
        layer.speed_mm_per_min = 6000.0;
        let image = ImageData::new(30, 20, 1.0, vec![0; 600]).unwrap();
        let commands = vec![
            Command::UpdateLayer { layer },
            Command::add_image(LayerId::Cut(1), image, 75.0, 50.0),
        ];
        self.w.execute(Command::Batch { commands }).unwrap();
    }

    fn run(&mut self) -> Result<(), StartError> {
        self.log.lock().unwrap().places.clear();
        let gcode = self.w.gcode(None).unwrap();
        let before = self.w.controller.finished_jobs();
        self.w.start_job(&gcode)?;
        self.wait(|c| c.finished_jobs() > before);
        Ok(())
    }

    /// Box of the places reached on the real bed, without the way back.
    fn reached(&self) -> [f64; 4] {
        let log = self.log.lock().unwrap();
        assert_eq!(log.crashes, 0, "the head hit the frame");
        let places = &log.places[..log.places.len() - 1];
        let all = |i: usize| places.iter().map(move |p| p[i]);
        [
            all(0).fold(f64::MAX, f64::min),
            all(1).fold(f64::MAX, f64::min),
            all(0).fold(f64::MIN, f64::max),
            all(1).fold(f64::MIN, f64::max),
        ]
    }
}

fn close(a: [f64; 4], b: [f64; 4]) {
    let near = a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.6);
    assert!(near, "{a:?} instead of {b:?}");
}

/// The picture with its run-ups.
const PICTURE: [f64; 4] = [57.0, 40.0, 93.0, 60.0];

#[test]
fn a_machine_without_switches_waits_for_a_mark() {
    let mut m = Machine::new(SimulatedHome::Missing, [80.0, 70.0]);
    m.picture();
    // It used to start here, and go 57 mm to the right of an unknown place.
    assert_eq!(m.run(), Err(StartError::PositionUnknown));
    assert!(m.log.lock().unwrap().places.is_empty());
    assert!(!m.w.can_home() && m.w.head().is_none());

    // The user brings the head to the corner, then says so.
    m.w.jog(-80.0, -70.0, 3000.0).unwrap();
    m.wait(|c| c.position().is_some_and(|p| p[0] < -79.9 && p[1] < -69.9));
    m.wait(|c| *c.state() == ControllerState::Idle);
    m.w.controller.set_corner().unwrap();
    m.run().unwrap();
    close(m.reached(), PICTURE);
    assert!(m.w.head().unwrap().distance((0.0, 0.0).into()) < 0.1);
}

#[test]
fn every_way_of_homing_burns_at_the_same_place() {
    for home in [
        SimulatedHome::Zero,
        SimulatedHome::Negative,
        SimulatedHome::Far,
    ] {
        let mut m = Machine::new(home, [40.0, 90.0]);
        m.picture();
        assert_eq!(m.run(), Err(StartError::PositionUnknown), "{home:?}");
        m.w.controller.home().unwrap();
        m.wait(|c| c.reference().is_some());
        let corner = if home == SimulatedHome::Far {
            130.0
        } else {
            0.0
        };
        let head = m.w.head().unwrap();
        assert!(
            head.distance((corner, corner).into()) < 0.1,
            "{home:?} {head:?}"
        );
        m.run().unwrap();
        close(m.reached(), PICTURE);
    }
}

#[test]
fn nothing_starts_outside_the_bed() {
    let mut m = Machine::new(SimulatedHome::Negative, [0.0, 0.0]);
    m.picture();
    m.w.controller.home().unwrap();
    m.wait(|c| c.reference().is_some());
    // From the head, centered on it, in the corner: half would be outside.
    m.w.settings.start = StartMode::CurrentPosition;
    assert!(matches!(m.run(), Err(StartError::LeavesBed(mm)) if mm > 15.0));
    // The arrows stop at the sides.
    m.w.jog(-50.0, 20.0, 6000.0).unwrap();
    m.w.jog(45.0, 45.0, 6000.0).unwrap();
    m.wait(|c| c.position().is_some_and(|p| (p[0] + 85.0).abs() < 0.1));
    m.wait(|c| *c.state() == ControllerState::Idle);
    m.run().unwrap();
    close(m.reached(), [27.0, 55.0, 63.0, 75.0]);

    // A drawing that sticks out does not start either.
    m.w.settings.start = StartMode::Absolute;
    let shape = NewShape::rect(LayerId::DEFAULT, 120.0, 10.0, 25.0, 10.0);
    m.w.execute(Command::add(shape)).unwrap();
    assert!(matches!(m.run(), Err(StartError::LeavesBed(mm)) if (mm - 15.0).abs() < 0.1));
    assert_eq!(m.log.lock().unwrap().crashes, 0);
}

#[test]
fn the_mark_is_lost_with_the_position() {
    let mut m = Machine::new(SimulatedHome::Zero, [0.0, 0.0]);
    m.picture();
    m.w.controller.home().unwrap();
    m.wait(|c| c.reference().is_some());
    // A normal stop slows down first and keeps the count.
    let gcode = m.w.gcode(None).unwrap();
    m.w.start_job(&gcode).unwrap();
    m.wait(|c| c.progress().done > 5);
    m.w.controller.stop().unwrap();
    m.wait(|c| *c.state() == ControllerState::Idle);
    assert!(m.w.controller.reference().is_some());
    m.run().unwrap();
    close(m.reached(), PICTURE);
    m.w.controller.disconnect();
    assert!(m.w.controller.reference().is_none());
}

/// Without the checks, the same job runs into the frame: this is what a real
/// machine did.
#[test]
fn the_checks_are_needed() {
    let mut m = Machine::new(SimulatedHome::Missing, [80.0, 70.0]);
    m.picture();
    let gcode = m.w.gcode(None).unwrap();
    m.w.controller.start_job(&gcode).unwrap();
    m.wait(|c| c.finished_jobs() == 1);
    assert!(m.log.lock().unwrap().crashes > 10);
}
