use cb_controller::*;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(10);

fn connected(speed: f64) -> (Controller, Arc<Mutex<SimulatorLog>>) {
    let simulator = Simulator::new(400.0, 300.0, 6000.0).with_speed(speed);
    let log = simulator.log();
    let mut controller = Controller::new();
    assert_eq!(*controller.state(), ControllerState::Disconnected);
    controller.connect_simulator(simulator);
    assert_eq!(*controller.state(), ControllerState::Connecting);
    assert!(controller.wait_until(WAIT, |c| *c.state() == ControllerState::Idle));
    (controller, log)
}

/// 200 short cuts of 1 mm, more than the buffers can hold.
fn job() -> String {
    let mut text = String::from("; test\nG21\nG90\nM4 S0\nG0 X0 Y0\n");
    for i in 1..=200 {
        text += &format!("G1 X{} Y10.{:03} S500 F3000\n", i, i % 2);
    }
    text + "M5 S0\nM9\n"
}

#[test]
fn identification_reads_the_settings() {
    let (controller, _) = connected(1.0);
    let info = controller.firmware().unwrap();
    assert!(info.text.contains("Grbl 1.1h"));
    assert_eq!(info.setting(130), Some(400.0));
    assert_eq!(info.setting(32), Some(1.0));
}

#[test]
fn a_job_runs_to_the_end_without_losing_a_byte() {
    let (mut controller, log) = connected(200.0);
    controller.start_job(&job()).unwrap();
    assert_eq!(*controller.state(), ControllerState::Running);
    assert_eq!(
        controller.start_job("G0 X1"),
        Err(ControllerError::NotReady)
    );
    assert!(controller.wait_until(WAIT, |c| c.finished_jobs() == 1));
    assert_eq!(*controller.state(), ControllerState::Idle);
    assert_eq!(controller.progress().fraction(), 1.0);
    let log = log.lock().unwrap().clone();
    assert_eq!(log.overflow, 0);
    assert!(log.lines.iter().any(|l| l == "G1 X200 Y10.000 S500 F3000"));
    assert!(log.burnt_mm > 199.0);
}

#[test]
fn pause_resume_and_stop() {
    let (mut controller, log) = connected(1.0);
    assert_eq!(controller.pause(), Err(ControllerError::NotReady));
    controller.start_job(&job()).unwrap();
    assert!(controller.wait_until(WAIT, |c| c.position().is_some_and(|p| p[0] > 1.0)));
    controller.pause().unwrap();
    assert!(controller.wait_until(WAIT, |c| *c.state() == ControllerState::Paused));
    controller.wait_until(Duration::from_millis(500), |_| false);
    let still = controller.position();
    controller.wait_until(Duration::from_millis(500), |_| false);
    assert_eq!(controller.position(), still);
    controller.resume().unwrap();
    assert!(controller.wait_until(WAIT, |c| c.position() != still));
    assert_eq!(*controller.state(), ControllerState::Running);

    controller.stop().unwrap();
    assert!(controller.wait_until(WAIT, |c| *c.state() == ControllerState::Idle));
    assert_eq!(controller.finished_jobs(), 0);
    let count = log.lock().unwrap().lines.len();
    controller.wait_until(Duration::from_millis(300), |_| false);
    let log = log.lock().unwrap();
    assert_eq!(log.lines.len(), count, "nothing may be sent after a stop");
    // Slowing down first keeps the position, so there is no alarm.
    assert!(log.holds >= 2 && log.resets == 1);
}

#[test]
fn jog_moves_and_respects_the_state() {
    let (mut controller, _) = connected(20.0);
    controller.jog(JogAxis::X, 25.0, 3000.0).unwrap();
    controller.jog(JogAxis::Y, 10.0, 3000.0).unwrap();
    assert!(controller.wait_until(WAIT, |c| c.position() == Some([25.0, 10.0])));
    assert!(controller.wait_until(WAIT, |c| *c.state() == ControllerState::Idle));
    assert_eq!(
        controller.jog(JogAxis::X, f64::NAN, 3000.0),
        Err(ControllerError::BadValue("distance"))
    );
    assert_eq!(
        controller.jog(JogAxis::X, 1.0, 0.0),
        Err(ControllerError::BadValue("speed"))
    );
    // Outside the bed: the machine refuses and stays usable.
    controller.jog(JogAxis::X, -100.0, 3000.0).unwrap();
    assert!(controller.wait_until(WAIT, |c| {
        c.console().iter().any(|l| l.text == "error:15")
    }));
    assert_eq!(controller.position(), Some([25.0, 10.0]));
    controller.home().unwrap();
    assert!(controller.wait_until(WAIT, |c| c.position() == Some([0.0, 0.0])));
}

#[test]
fn a_refused_line_stops_the_job() {
    let (mut controller, log) = connected(50.0);
    let text = format!("G0 X1\nG7 X5\n{}", job());
    controller.start_job(&text).unwrap();
    assert!(controller.wait_until(WAIT, |c| {
        c.console()
            .iter()
            .any(|l| l.direction == Direction::Problem)
    }));
    assert!(controller.wait_until(WAIT, |c| {
        !c.state().is_busy() && c.state().is_connected()
    }));
    assert_eq!(controller.finished_jobs(), 0);
    assert!(log.lock().unwrap().lines.len() < 100);
}

#[test]
fn jobs_are_checked_before_they_start() {
    let (mut controller, log) = connected(1.0);
    let before = log.lock().unwrap().lines.len();
    assert!(matches!(
        controller.start_job("G0 X1\nG1 X2!\n"),
        Err(ControllerError::BadLine { line: 2, .. })
    ));
    assert_eq!(
        controller.start_job("; nothing\n"),
        Err(ControllerError::EmptyJob)
    );
    assert_eq!(log.lock().unwrap().lines.len(), before);
}

#[test]
fn closing_during_a_job_stops_the_machine() {
    let (mut controller, log) = connected(1.0);
    controller.start_job(&job()).unwrap();
    assert!(controller.wait_until(WAIT, |c| c.progress().done > 3));
    controller.disconnect();
    assert_eq!(*controller.state(), ControllerState::Disconnected);
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(log.lock().unwrap().resets, 1);
    assert_eq!(
        controller.start_job("G0"),
        Err(ControllerError::NotConnected)
    );
}

#[test]
fn aiming_is_weak_and_ends_with_the_next_move() {
    let (mut controller, log) = connected(20.0);
    assert_eq!(
        controller.aim(50.0, 1000.0),
        Err(ControllerError::BadValue("power"))
    );
    controller.aim(1.0, 1000.0).unwrap();
    controller.jog(JogAxis::X, 5.0, 3000.0).unwrap();
    assert!(controller.wait_until(WAIT, |c| c.position() == Some([5.0, 0.0])));
    let log = log.lock().unwrap();
    let at = |text: &str| log.lines.iter().position(|l| l.starts_with(text)).unwrap();
    assert!(at("M3 S10") < at("M5 S0") && at("M5 S0") < at("$J="));
}

/// A link that breaks after a while, like a pulled cable.
struct Broken(Simulator, usize);

impl Transport for Broken {
    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        self.0.write_all(data)
    }
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.1 = self.1.saturating_sub(1);
        if self.1 == 0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.0.read(buffer)
    }
}

#[test]
fn a_pulled_cable_is_reported() {
    let mut controller = Controller::new();
    let link = Broken(Simulator::new(100.0, 100.0, 1000.0), 100);
    controller.attach(Box::new(link), FirmwareKind::Grbl);
    assert!(controller.wait_until(WAIT, |c| {
        c.console()
            .iter()
            .any(|l| l.direction == Direction::Problem)
    }));
    assert!(controller.wait_until(WAIT, |c| *c.state() == ControllerState::Disconnected));
}

/// Answers like Marlin: `ok` after each line, nothing else.
#[derive(Default)]
struct Marlin {
    out: Vec<u8>,
    lines: Arc<Mutex<Vec<String>>>,
}

impl Transport for Marlin {
    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        for line in String::from_utf8_lossy(data).lines() {
            if line == "M115" {
                self.out.extend(b"FIRMWARE_NAME:Marlin 2.1.2\n");
            }
            self.lines.lock().unwrap().push(line.to_owned());
            self.out.extend(b"ok\n");
        }
        Ok(())
    }
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        std::thread::sleep(Duration::from_millis(1));
        let count = self.out.len().min(buffer.len());
        for (slot, byte) in buffer.iter_mut().zip(self.out.drain(..count)) {
            *slot = byte;
        }
        Ok(count)
    }
}

#[test]
fn marlin_jobs_end_with_a_wait() {
    let link = Marlin::default();
    let lines = Arc::clone(&link.lines);
    let mut controller = Controller::new();
    controller.attach(Box::new(link), FirmwareKind::Marlin);
    assert!(controller.wait_until(WAIT, |c| *c.state() == ControllerState::Idle));
    assert_eq!(controller.firmware().unwrap().kind, FirmwareKind::Marlin);
    controller
        .start_job("G21\nM4 I S0\nG1 X5 S100 F1000\nM5 S0")
        .unwrap();
    assert!(controller.wait_until(WAIT, |c| c.finished_jobs() == 1));
    assert_eq!(lines.lock().unwrap().last().unwrap(), "M400");
    // GRBL real-time bytes would be read as text by Marlin.
    assert!(lines.lock().unwrap().iter().all(|l| !l.contains('?')));
}
