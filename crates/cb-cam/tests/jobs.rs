use cb_cam::*;
use cb_core::kurbo::{Affine, Point, Rect};
use cb_core::*;

struct Job {
    project: Project,
    registry: CommandRegistry,
}

impl Job {
    fn new(mode: CutMode) -> Self {
        let mut job = Self {
            project: Project::default(),
            registry: CommandRegistry::default(),
        };
        job.layer(LayerId::DEFAULT, |l| l.mode = mode);
        job
    }

    fn run(&mut self, command: Command) -> Vec<ShapeId> {
        self.registry
            .execute(&mut self.project, command)
            .unwrap()
            .created
    }

    fn layer(&mut self, id: LayerId, change: impl Fn(&mut CutLayer)) {
        let mut layer = self.project.layer(id).unwrap().clone();
        change(&mut layer);
        self.run(Command::UpdateLayer { layer });
    }

    fn rect(&mut self, layer: LayerId, x: f64, y: f64, w: f64, h: f64) -> ShapeId {
        self.run(Command::add(NewShape::rect(layer, x, y, w, h)))[0]
    }

    fn options(&self) -> JobOptions {
        JobOptions::new(self.project.bed.clone())
    }

    fn toolpath(&self) -> Toolpath {
        generate_toolpath(&self.project, &self.options()).unwrap()
    }

    fn stats(&self) -> JobStats {
        JobStats::compute(&self.toolpath(), &self.options())
    }
}

/// Reads G-code back like a controller would, independently from the writer.
#[derive(Default)]
struct Reader {
    x: f64,
    y: f64,
    s: f64,
    f: f64,
    on: bool,
    rapid: bool,
    burnt: Vec<(Point, Point, f64)>,
    burnt_length: f64,
}

impl Reader {
    fn run(gcode: &str) -> Self {
        let mut r = Self::default();
        for line in gcode.lines() {
            let line = line.split(';').next().unwrap();
            let before = Point::new(r.x, r.y);
            let mut moved = false;
            for word in line.split_whitespace() {
                let (letter, value) = word.split_at(1);
                match letter {
                    "I" => continue,
                    "G" | "M" | "X" | "Y" | "S" | "F" => {}
                    _ => panic!("unknown word {word}"),
                }
                let v: f64 = value.parse().unwrap();
                assert!(v.is_finite());
                match (letter, value) {
                    ("G", "0") => r.rapid = true,
                    ("G", "1") => r.rapid = false,
                    ("G", "21" | "90" | "94" | "92" | "92.1") => {}
                    ("M", "3" | "4") => r.on = true,
                    ("M", "5") => r.on = false,
                    ("M", "8" | "9") => {}
                    ("X", _) => (r.x, moved) = (v, true),
                    ("Y", _) => (r.y, moved) = (v, true),
                    ("S", _) => r.s = v,
                    ("F", _) => r.f = v,
                    _ => panic!("unknown word {word}"),
                }
            }
            if moved && r.on && r.s > 0.0 {
                assert!(!r.rapid, "laser on during a rapid move: {line}");
                assert!(r.f > 0.0, "no speed: {line}");
                let after = Point::new(r.x, r.y);
                r.burnt_length += before.distance(after);
                r.burnt.push((before, after, r.s));
            }
        }
        assert!(
            !r.on && r.s == 0.0,
            "the program must end with the laser off"
        );
        r
    }

    fn bounds(&self) -> Rect {
        self.burnt
            .iter()
            .map(|b| Rect::from_points(b.0, b.1))
            .reduce(|a, b| a.union(b))
            .unwrap()
    }
}

fn close(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() < tolerance
}

fn same_box(a: Rect, b: Rect, tolerance: f64) -> bool {
    close(a.x0, b.x0, tolerance)
        && close(a.y0, b.y0, tolerance)
        && close(a.x1, b.x1, tolerance)
        && close(a.y1, b.y1, tolerance)
}

#[test]
fn square_of_20_mm_cuts_exactly_80_mm() {
    let mut job = Job::new(CutMode::Line);
    job.rect(LayerId::DEFAULT, 10.0, 10.0, 20.0, 20.0);
    let stats = job.stats();
    assert!(close(stats.cut_distance_mm, 80.0, 1e-9));
    assert_eq!(stats.total_segments, 5);
    let expected = Point::ZERO.distance(Point::new(10.0, 10.0));
    assert!(close(stats.rapid_distance_mm, expected, 1e-9));
    // 80 mm at 1000 mm/min take 4.8 s, plus a little for the corners.
    assert!((4.8..6.5).contains(&stats.estimated_duration_sec));
}

#[test]
fn guides_and_disabled_layers_never_reach_the_laser() {
    let mut job = Job::new(CutMode::Line);
    job.rect(LayerId::Guide1, 0.0, 0.0, 50.0, 50.0);
    job.rect(LayerId::Guide2, 0.0, 0.0, 50.0, 50.0);
    // Even when a file claims that a guide has an output.
    job.layer(LayerId::Guide1, |l| l.output_enabled = true);
    job.rect(LayerId::Cut(4), 0.0, 0.0, 50.0, 50.0);
    job.layer(LayerId::Cut(4), |l| l.output_enabled = false);
    let result = generate_toolpath(&job.project, &job.options());
    assert_eq!(result, Err(CamError::NothingToBurn));
    job.rect(LayerId::DEFAULT, 0.0, 0.0, 10.0, 10.0);
    assert!(close(job.stats().cut_distance_mm, 40.0, 1e-9));
}

#[test]
fn kerf_grows_parts_and_shrinks_holes() {
    let mut job = Job::new(CutMode::Line);
    job.layer(LayerId::DEFAULT, |l| l.kerf_mm = 0.2);
    job.rect(LayerId::DEFAULT, 10.0, 10.0, 40.0, 40.0);
    job.rect(LayerId::DEFAULT, 20.0, 20.0, 10.0, 10.0);
    let toolpath = job.toolpath();
    let all = toolpath.burn_bounds().unwrap();
    assert!(same_box(all, Rect::new(9.9, 9.9, 50.1, 50.1), 0.01));
    // The hole goes first, at 9.8 mm instead of 10.
    let hole = toolpath
        .moves()
        .filter(|m| m.is_burning())
        .take(4)
        .map(|m| Rect::from_points(m.ends().0, m.ends().1))
        .reduce(|a, b| a.union(b))
        .unwrap();
    assert!(
        same_box(hole, Rect::new(20.1, 20.1, 29.9, 29.9), 0.01),
        "{hole:?}"
    );
}

#[test]
fn inner_contours_come_first() {
    let mut job = Job::new(CutMode::Line);
    for i in 0..4 {
        let d = f64::from(i) * 5.0;
        job.rect(LayerId::DEFAULT, d, d, 60.0 - 2.0 * d, 60.0 - 2.0 * d);
    }
    let sizes: Vec<f64> = job
        .toolpath()
        .moves()
        .filter(|m| m.is_burning())
        .map(Move::length)
        .step_by(4)
        .collect();
    assert_eq!(sizes, [30.0, 40.0, 50.0, 60.0]);
}

#[test]
fn tabs_leave_the_requested_length() {
    let mut job = Job::new(CutMode::Line);
    let id = job.rect(LayerId::DEFAULT, 0.0, 0.0, 20.0, 20.0);
    job.layer(LayerId::DEFAULT, |l| l.tab_width_mm = 1.0);
    job.run(Command::SetTabs {
        id,
        // Middle of a side, and a corner that is also the start point.
        tabs: vec![[0.0, 10.0], [-10.0, -10.0]],
    });
    assert!(close(job.stats().cut_distance_mm, 78.0, 1e-6));
    job.layer(LayerId::DEFAULT, |l| l.kerf_mm = 0.2);
    let kept = 80.0 + 0.2 * std::f64::consts::PI - job.stats().cut_distance_mm;
    assert!(close(kept, 2.4, 0.05), "{kept}");
}

#[test]
fn passes_repeat_the_cut() {
    let mut job = Job::new(CutMode::Line);
    job.layer(LayerId::DEFAULT, |l| l.passes = 3);
    job.rect(LayerId::DEFAULT, 0.0, 0.0, 10.0, 10.0);
    assert!(close(job.stats().cut_distance_mm, 120.0, 1e-9));
    assert_eq!(job.toolpath().blocks.len(), 3);
}

#[test]
fn fill_covers_the_area_and_skips_holes() {
    for angle in [0.0, 30.0, 90.0, -45.0] {
        let mut job = Job::new(CutMode::Fill);
        job.layer(LayerId::DEFAULT, |l| {
            l.interval_mm = 0.1;
            l.fill_angle_deg = angle;
        });
        job.rect(LayerId::DEFAULT, 50.0, 50.0, 20.0, 20.0);
        job.rect(LayerId::DEFAULT, 55.0, 55.0, 10.0, 10.0);
        // Length times interval is the covered area: 400 - 100.
        let covered = job.stats().cut_distance_mm * 0.1;
        assert!(close(covered, 300.0, 1.5), "{angle}: {covered}");
        let burnt = job.toolpath().burn_bounds().unwrap();
        assert!(same_box(burnt, Rect::new(50.0, 50.0, 70.0, 70.0), 0.11));
    }
}

#[test]
fn run_ups_stay_on_the_bed() {
    let mut job = Job::new(CutMode::Fill);
    job.rect(LayerId::DEFAULT, 0.0, 0.0, 20.0, 5.0);
    let work = job.toolpath().work_bounds().unwrap();
    assert!(close(work.x0, 0.0, 1e-9) && close(work.x1, 22.5, 1e-9));
    assert!(job.toolpath().warnings.is_empty());
    job.rect(LayerId::DEFAULT, 290.0, 0.0, 20.0, 5.0);
    assert_eq!(job.toolpath().warnings, [Warning::OutsideBed]);
}

#[test]
fn offset_fill_makes_rings_and_stops() {
    let mut job = Job::new(CutMode::OffsetFill);
    job.layer(LayerId::DEFAULT, |l| l.interval_mm = 1.0);
    job.rect(LayerId::DEFAULT, 10.0, 10.0, 20.0, 20.0);
    // Rings of 19, 17, .. 1 mm: 4 * 100 mm.
    assert!(close(job.stats().cut_distance_mm, 400.0, 0.1));
}

#[test]
fn fills_survive_awkward_shapes() {
    for mode in CutMode::ALL {
        let mut job = Job::new(mode);
        job.layer(LayerId::DEFAULT, |l| l.interval_mm = 0.5);
        for d in [
            "M0 0L50 50",
            "M0 0L10 0L20 0Z",
            "M0 0L10 10L10 0L0 10Z",
            "M0 0C100 0 -50 40 50 40Z",
            "M5 5L5.0001 5L5 5.0001Z",
        ] {
            let path = cb_core::kurbo::BezPath::from_svg(d).unwrap();
            job.run(Command::add(NewShape::path(LayerId::DEFAULT, path)));
        }
        let toolpath = job.toolpath();
        assert!(toolpath.move_count() > 0 && toolpath.move_count() < 10_000);
        Reader::run(&to_gcode(&toolpath, &job.options()).unwrap());
    }
}

#[test]
fn absurd_settings_are_refused_instead_of_hanging() {
    let mut job = Job::new(CutMode::Image);
    job.layer(LayerId::DEFAULT, |l| l.interval_mm = 0.01);
    let image = ImageData::new(10, 10, 100.0, vec![0; 100]).unwrap();
    job.run(Command::add_image(LayerId::DEFAULT, image, 0.0, 0.0));
    assert_eq!(
        generate_toolpath(&job.project, &job.options()),
        Err(CamError::TooLarge(LayerId::DEFAULT))
    );
}

#[test]
fn picture_power_follows_the_gray_level() {
    let mut image = ImageData::new(4, 1, 5.0, vec![0, 128, 255, 0]).unwrap();
    image.dither = DitherMode::Grayscale;
    let mut job = Job::new(CutMode::Image);
    job.layer(LayerId::DEFAULT, |l| {
        l.interval_mm = 0.5;
        l.min_power_pct = 10.0;
        l.max_power_pct = 60.0;
    });
    job.run(Command::add_image(LayerId::DEFAULT, image, 50.0, 50.0));
    let gcode = to_gcode(&job.toolpath(), &job.options()).unwrap();
    let read = Reader::run(&gcode);
    // Black, mid gray, and nothing for white: 3 pixels of 5 mm on 10 rows.
    assert!(close(read.burnt_length, 150.0, 0.01));
    let mut levels: Vec<f64> = read.burnt.iter().map(|b| b.2).collect();
    levels.sort_by(f64::total_cmp);
    levels.dedup();
    assert_eq!(levels, [349.0, 600.0]);
    assert!(same_box(
        read.bounds(),
        Rect::new(40.0, 47.75, 60.0, 52.25),
        0.01
    ));
}

#[test]
fn turned_pictures_stay_in_place() {
    let image = ImageData::new(20, 10, 1.0, vec![0; 200]).unwrap();
    let mut job = Job::new(CutMode::Image);
    let id = job.run(Command::add_image(LayerId::DEFAULT, image, 100.0, 100.0))[0];
    let turn = Affine::rotate_about(std::f64::consts::FRAC_PI_2, Point::new(100.0, 100.0));
    job.run(Command::transform(vec![id], turn));
    let burnt = job.toolpath().burn_bounds().unwrap();
    assert!(
        same_box(burnt, Rect::new(95.0, 90.0, 105.0, 110.0), 0.15),
        "{burnt:?}"
    );
}

#[test]
fn gcode_matches_the_toolpath_in_every_dialect() {
    let mut job = Job::new(CutMode::Fill);
    job.rect(LayerId::DEFAULT, 30.0, 40.0, 20.0, 10.0);
    job.layer(LayerId::Cut(1), |l| {
        l.air_assist = true;
        l.max_power_pct = 100.0;
    });
    job.rect(LayerId::Cut(1), 25.0, 35.0, 30.0, 20.0);
    let toolpath = job.toolpath();
    for dialect in [GCodeDialect::Grbl, GCodeDialect::Marlin] {
        for power_mode in [PowerMode::Dynamic, PowerMode::Constant] {
            let options = JobOptions {
                dialect,
                power_mode,
                ..job.options()
            };
            let gcode = to_gcode(&toolpath, &options).unwrap();
            let read = Reader::run(&gcode);
            let stats = JobStats::compute(&toolpath, &options);
            assert!(close(read.burnt_length, stats.cut_distance_mm, 0.5));
            assert!(read.burnt.iter().all(|b| b.2 <= 1000.0));
            let word = match power_mode {
                PowerMode::Dynamic => "\nM4",
                PowerMode::Constant => "\nM3",
            };
            assert!(gcode.contains(word));
            // Engrave without air, then cut with it.
            assert!(gcode.find("; L00").unwrap() < gcode.find("\nM8").unwrap());
        }
    }
}

#[test]
fn every_origin_corner_maps_to_positive_coordinates() {
    let mut job = Job::new(CutMode::Line);
    job.rect(LayerId::DEFAULT, 10.0, 20.0, 30.0, 40.0);
    let toolpath = job.toolpath();
    for (origin, expected) in [
        (Origin::FrontLeft, Rect::new(10.0, 20.0, 40.0, 60.0)),
        (Origin::FrontRight, Rect::new(260.0, 20.0, 290.0, 60.0)),
        (Origin::RearLeft, Rect::new(10.0, 140.0, 40.0, 180.0)),
        (Origin::RearRight, Rect::new(260.0, 140.0, 290.0, 180.0)),
        (Origin::Center, Rect::new(-140.0, -80.0, -110.0, -40.0)),
    ] {
        let mut options = job.options();
        options.bed.origin = origin;
        let read = Reader::run(&to_gcode(&toolpath, &options).unwrap());
        assert!(same_box(read.bounds(), expected, 1e-6), "{origin:?}");
        let p = Point::new(12.0, 34.0);
        let there = options.to_machine(p, options.zero_on_bed());
        assert!(options.to_bed(there).distance(p) < 1e-9);
    }
}

#[test]
fn current_position_puts_the_anchor_at_zero() {
    let mut job = Job::new(CutMode::Line);
    job.rect(LayerId::DEFAULT, 100.0, 100.0, 20.0, 10.0);
    let options = JobOptions {
        start: StartMode::CurrentPosition,
        anchor: Anchor { x: 0, y: 2 },
        ..job.options()
    };
    let toolpath = generate_toolpath(&job.project, &options).unwrap();
    let gcode = to_gcode(&toolpath, &options).unwrap();
    assert!(gcode.contains("G92 X0 Y0") && gcode.trim_end().ends_with("G92.1"));
    assert!(same_box(
        Reader::run(&gcode).bounds(),
        Rect::new(0.0, -10.0, 20.0, 0.0),
        1e-6
    ));
}

#[test]
fn framing_never_burns() {
    let job = Job::new(CutMode::Line);
    let frame = frame_gcode(Rect::new(1.0, 2.0, 30.0, 40.0), 3000.0, &job.options()).unwrap();
    assert!(!frame.contains("M3") && !frame.contains("M4"));
    assert_eq!(Reader::run(&frame).burnt.len(), 0);
}

#[test]
fn selection_only() {
    let mut job = Job::new(CutMode::Line);
    let a = job.rect(LayerId::DEFAULT, 0.0, 0.0, 10.0, 10.0);
    job.rect(LayerId::DEFAULT, 50.0, 0.0, 10.0, 10.0);
    let options = JobOptions {
        only: Some(vec![a]),
        ..job.options()
    };
    let toolpath = generate_toolpath(&job.project, &options).unwrap();
    assert!(close(
        JobStats::compute(&toolpath, &options).cut_distance_mm,
        40.0,
        1e-9
    ));
}

#[test]
fn timeline_is_monotonic() {
    let mut job = Job::new(CutMode::Fill);
    job.rect(LayerId::DEFAULT, 0.0, 0.0, 10.0, 10.0);
    let toolpath = job.toolpath();
    let timeline = Timeline::new(&toolpath, &job.options());
    let mut last = 0;
    for i in 0..=100 {
        let (index, part) = timeline
            .at(timeline.duration() * f64::from(i) / 100.0)
            .unwrap();
        assert!(index >= last && (0.0..=1.0).contains(&part));
        last = index;
    }
    assert_eq!(last, toolpath.move_count() - 1);
    assert_eq!(Timeline::default().at(1.0), None);
}

#[test]
fn material_test_uses_every_setting() {
    let test = MaterialTest {
        labels: false,
        cut: true,
        ..MaterialTest::default()
    };
    let options = JobOptions::new(BedConfig::default());
    let toolpath = test.toolpath(10.0, 10.0, &options).unwrap();
    assert_eq!(toolpath.blocks.len(), 25);
    let read = Reader::run(&to_gcode(&toolpath, &options).unwrap());
    assert!(close(read.burnt_length, 25.0 * 32.0, 1e-3));
    let (w, h) = test.size();
    assert!(same_box(
        read.bounds(),
        Rect::new(10.0, 10.0, 10.0 + w, 10.0 + h),
        1e-3
    ));
    let bad = MaterialTest { columns: 0, ..test };
    assert!(bad.toolpath(0.0, 0.0, &options).is_err());
}

#[test]
fn a_rotary_turns_the_drawing_around_the_object() {
    let mut job = Job::new(CutMode::Line);
    job.rect(LayerId::DEFAULT, 50.0, 20.0, 30.0, 40.0);
    let mut options = job.options();
    options.start = StartMode::CurrentPosition;
    options.anchor = Anchor { x: 0, y: 0 };
    let rotary = Rotary {
        enabled: true,
        object_diameter_mm: 80.0,
        travel_per_turn_mm: 360.0,
        ..Rotary::default()
    };
    // 40 mm of a turn of 251.3 mm is 57.3 degrees.
    let turn = 40.0 / (std::f64::consts::PI * 80.0) * 360.0;
    options.rotary = Some(rotary.clone());
    let toolpath = generate_toolpath(&job.project, &options).unwrap();
    assert!(toolpath.warnings.is_empty());
    let gcode = to_gcode(&toolpath, &options).unwrap();
    let burnt = Reader::run(&gcode).bounds();
    assert!(same_box(burnt, Rect::new(0.0, 0.0, 30.0, turn), 2e-3));
    // Same speed on the surface: the Y motor goes faster, X does not.
    let speed = job
        .project
        .layer(LayerId::DEFAULT)
        .unwrap()
        .speed_mm_per_min;
    let feed = |start: &str| -> f64 {
        let line = gcode.lines().find(|l| l.starts_with(start)).unwrap();
        line.split('F').nth(1).unwrap().parse().unwrap()
    };
    assert!(close(feed("G1 X30 "), speed, 0.01));
    assert!(close(feed("G1 Y"), speed * turn / 40.0, 0.01));

    // Rollers drive the surface: the size of the object does not matter.
    options.rotary = Some(Rotary {
        kind: RotaryKind::Rollers,
        roller_diameter_mm: 20.0,
        travel_per_turn_mm: 20.0 * std::f64::consts::PI,
        object_diameter_mm: 10.0,
        reversed: true,
        ..rotary
    });
    let toolpath = generate_toolpath(&job.project, &options).unwrap();
    assert_eq!(toolpath.warnings, [Warning::LongerThanTurn]);
    let burnt = Reader::run(&to_gcode(&toolpath, &options).unwrap()).bounds();
    assert!(same_box(burnt, Rect::new(0.0, -40.0, 30.0, 0.0), 2e-3));

    // There is no origin on a turning object.
    options.start = StartMode::Absolute;
    assert!(generate_toolpath(&job.project, &options).is_err());
}
