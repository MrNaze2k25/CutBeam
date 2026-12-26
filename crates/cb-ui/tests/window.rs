//! Drives the real application without opening a window.
//!
//! `CUTBEAM_SHOTS=folder cargo test -p cb-ui --test window` also writes
//! pictures of every screen, to look at them.

use cb_controller::ControllerState;
use cb_core::{Command, CutMode, ImageData, LayerId, NewShape, ShapeKind, TextShape, TextSpec};
use cb_ui::actions::{Action, Dialog, Tool};
use cb_ui::dialogs::SettingsTab;
use cb_ui::i18n::Lang;
use cb_ui::settings::AppSettings;
use cb_ui::tune::{Level, Page};
use cb_ui::update::{Release, Stage, Version};
use cb_ui::{App, Folder};
use eframe::egui::{Key, Modifiers, PointerButton, Pos2, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Desk {
    harness: Harness<'static, App>,
    folder: PathBuf,
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Desk {
    fn new(name: &str, size: Vec2, lang: Lang) -> Self {
        let folder = std::env::temp_dir().join(format!("cutbeam-ui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let settings = AppSettings {
            lang,
            ..AppSettings::default()
        };
        settings.save(&Folder::at(&folder)).unwrap();
        let place = folder.clone();
        let mut builder = Harness::builder()
            .with_size(size)
            .with_step_dt(1.0 / 60.0)
            // Fails on the splitters of the dock library; `named` checks ours.
            .with_accessibility_check(false);
        if std::env::var_os("CUTBEAM_SHOTS").is_some() {
            builder = builder.wgpu();
        }
        let harness =
            builder.build_eframe(move |cc| App::new(&cc.egui_ctx, Folder::at(&place), None));
        let mut desk = Self { harness, folder };
        desk.steps(4);
        desk
    }

    fn standard(name: &str) -> Self {
        Self::new(name, vec2(1360.0, 860.0), Lang::Fr)
    }

    fn steps(&mut self, count: usize) {
        for _ in 0..count {
            self.harness.step();
        }
    }

    fn ask(&mut self, action: Action) {
        self.harness.state_mut().state.ask(action);
        self.steps(4);
    }

    fn run(&mut self, command: Command) {
        let shared = self.harness.state().shared.clone();
        shared.lock().execute(command).unwrap();
        self.steps(2);
    }

    fn shapes(&self) -> usize {
        self.harness.state().shared.lock().project.shapes().len()
    }

    /// Screen position of a point of the bed.
    fn at(&self, x: f64, y: f64) -> Pos2 {
        self.harness.state().state.bed_to_screen(x, y)
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.harness.hover_at(from);
        self.steps(1);
        self.harness.drag_at(from);
        self.steps(1);
        for i in 1..=5 {
            self.harness.hover_at(from.lerp(to, i as f32 / 5.0));
            self.steps(1);
        }
        self.harness.drop_at(to);
        self.steps(2);
    }

    fn click(&mut self, at: Pos2) {
        self.harness.hover_at(at);
        self.steps(1);
        for pressed in [true, false] {
            self.harness.event(eframe::egui::Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            self.steps(1);
        }
        self.steps(1);
    }

    fn wait(&mut self, ready: impl Fn(&App) -> bool) {
        let end = Instant::now() + Duration::from_secs(15);
        while !ready(self.harness.state()) {
            assert!(Instant::now() < end, "timeout");
            std::thread::sleep(Duration::from_millis(5));
            self.steps(1);
        }
        self.steps(2);
    }

    /// Lists and text fields must have a name for screen readers.
    fn named(&self) {
        use eframe::egui::accesskit::Role;
        for role in [Role::ComboBox, Role::TextInput, Role::MultilineTextInput] {
            for node in self.harness.query_all_by_role(role) {
                let node = node.accesskit_node();
                assert!(
                    node.label().is_some_and(|l| !l.is_empty()),
                    "{role:?} without a name at {:?}",
                    node.raw_bounds()
                );
            }
        }
    }

    /// Nothing may be cut by the sides of the window.
    fn inside(&self, name: &str) {
        use eframe::egui::accesskit::Role;
        let width = f64::from(self.harness.ctx.content_rect().width());
        for role in [
            Role::ComboBox,
            Role::Button,
            Role::SpinButton,
            Role::CheckBox,
            Role::TextInput,
        ] {
            for node in self.harness.query_all_by_role(role) {
                let r = node.rect();
                assert!(
                    r.left() >= 0.0 && f64::from(r.right()) <= width + 0.5,
                    "{name}: {:?} at {r:?}",
                    node.accesskit_node().label()
                );
            }
        }
    }

    fn shot(&mut self, name: &str) {
        self.named();
        self.inside(name);
        let Some(folder) = std::env::var_os("CUTBEAM_SHOTS") else {
            return;
        };
        let picture = self.harness.render().unwrap();
        picture
            .save(PathBuf::from(folder).join(format!("{name}.png")))
            .unwrap();
    }

    /// Clicks a layer of the list, not the same colour at the bottom.
    fn click_layer(&mut self, name: &str) {
        use eframe::egui::accesskit::Role;
        let at = self
            .harness
            .get_all_by_role_and_label(Role::Button, name)
            .map(|n| n.rect().center())
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap();
        self.click(at);
        self.steps(3);
    }

    /// Clicks a switch, whose name is also written beside it.
    fn toggle(&mut self, name: &str) {
        use eframe::egui::accesskit::Role;
        self.harness
            .get_by_role_and_label(Role::CheckBox, name)
            .click();
        self.steps(3);
    }

    /// Connects the simulated machine.
    fn connect(&mut self) {
        self.harness.get_by_label("Simuler").click();
        self.wait(|app| *app.shared.lock().controller.state() == ControllerState::Idle);
    }

    /// A drawing that uses every kind of shape and layer.
    fn sample(&mut self) {
        let text = |text: &str| {
            ShapeKind::Text(TextShape {
                spec: TextSpec {
                    text: text.into(),
                    height_mm: 12.0,
                    bold: true,
                    ..TextSpec::default()
                },
                outline: Default::default(),
            })
        };
        let pixels = (0..80 * 60)
            .map(|i| ((i % 80) * 3) as u8)
            .collect::<Vec<u8>>();
        let mut fill = cb_core::CutLayer::new(LayerId::Cut(1));
        fill.mode = CutMode::Fill;
        fill.interval_mm = 0.2;
        fill.speed_mm_per_min = 6000.0;
        let mut picture = fill.clone();
        picture.id = LayerId::Cut(2);
        picture.color = LayerId::Cut(2).default_color();
        picture.name = "Photo".into();
        picture.mode = CutMode::Image;
        let star = ShapeKind::Polygon {
            sides: 5,
            radius: 22.0,
            star_ratio: Some(0.5),
        };
        self.run(Command::Batch {
            commands: vec![
                Command::UpdateLayer { layer: fill },
                Command::UpdateLayer { layer: picture },
                Command::add(NewShape::rect(LayerId::DEFAULT, 20.0, 20.0, 120.0, 90.0)),
                Command::add(NewShape::new(LayerId::Cut(1), text("CutBeam")).at(30.0, 80.0)),
                Command::add(NewShape::new(LayerId::Cut(3), star).at(200.0, 60.0)),
                Command::add_image(
                    LayerId::Cut(2),
                    ImageData::new(80, 60, 0.7, pixels).unwrap(),
                    65.0,
                    45.0,
                ),
                Command::add(NewShape::rect(LayerId::Guide1, 5.0, 5.0, 290.0, 190.0)),
            ],
        });
    }
}

/// Every screen draws at the smallest and usual sizes, in both languages.
#[test]
fn every_screen_draws() {
    for (name, size, lang) in [
        ("fr", vec2(1360.0, 860.0), Lang::Fr),
        ("en", vec2(1360.0, 860.0), Lang::En),
        ("small", vec2(980.0, 620.0), Lang::Fr),
        ("wide", vec2(1920.0, 1040.0), Lang::Fr),
    ] {
        let mut desk = Desk::new(name, size, lang);
        desk.sample();
        desk.shot(&format!("{name}-main"));
        desk.ask(Action::SelectAll);
        desk.shot(&format!("{name}-selection"));
        for dialog in [
            Dialog::Offset,
            Dialog::GridArray,
            Dialog::CircularArray,
            Dialog::QrCode,
            Dialog::BoxMaker,
            Dialog::Hinge,
            Dialog::Nest,
            Dialog::Price,
            Dialog::MaterialTest,
            Dialog::MachineAssistant,
            Dialog::Bug,
            Dialog::Review,
            Dialog::About,
        ] {
            desk.ask(Action::Show(dialog));
            assert!(
                desk.harness.state().state.dialogs.is_open(dialog)
                    || desk.harness.state().state.dialogs.is_open(Dialog::Bug)
            );
            desk.shot(&format!("{name}-{dialog:?}"));
            desk.harness.key_press(Key::Escape);
            desk.steps(3);
            assert!(!desk.harness.state().state.dialogs.is_open(dialog));
        }
        for tab in [
            SettingsTab::General,
            SettingsTab::Canvas,
            SettingsTab::Files,
            SettingsTab::Shortcuts,
            SettingsTab::Mcp,
        ] {
            desk.harness.state_mut().state.dialogs.settings_tab = tab;
            desk.ask(Action::Show(Dialog::Settings));
            desk.shot(&format!("{name}-settings-{tab:?}"));
            desk.harness.key_press(Key::Escape);
            desk.steps(2);
        }
        desk.ask(Action::Show(Dialog::Tune));
        desk.wait(|app| app.state.estimates.summary().is_some());
        for page in Page::ALL {
            desk.harness.state_mut().state.tune.page = page;
            desk.steps(3);
            desk.shot(&format!("{name}-tune-{page:?}"));
        }
        // Each kind of layer, with everything shown.
        desk.harness.state_mut().state.tune.page = Page::Layer;
        desk.harness.state_mut().state.tune.level = Level::All;
        for layer in [0, 1, 2] {
            desk.harness.state_mut().state.layer = LayerId::Cut(layer);
            desk.steps(3);
            desk.shot(&format!("{name}-tune-all-{layer}"));
        }
        desk.harness.key_press(Key::Escape);
        desk.steps(2);
        desk.ask(Action::Tool(Tool::Text));
        desk.shot(&format!("{name}-text"));
        desk.ask(Action::Show(Dialog::Preview));
        desk.wait(|app| !app.state.job_is_busy());
        desk.shot(&format!("{name}-preview"));
    }
}

#[test]
fn panels_open_from_their_tabs() {
    let mut desk = Desk::standard("panels");
    desk.sample();
    desk.harness
        .state()
        .shared
        .lock()
        .apply_profile("sculpfun-s30-ultra-22w")
        .unwrap();
    for (tab, inside) in [
        ("Texte variable", "Pièce suivante"),
        ("Pages", "Ajouter une page"),
        ("Tête", "Aller au dessin"),
        ("Préréglages", "Appliquer au calque"),
        ("Console", "Envoyer"),
        ("Laser", "Cadrer"),
    ] {
        desk.harness.get_all_by_label(tab).next().unwrap().click();
        desk.steps(3);
        assert!(desk.harness.query_all_by_label(inside).count() > 0, "{tab}");
        desk.shot(&format!("panel-{tab}"));
    }
}

#[test]
fn shapes_are_drawn_moved_and_undone_with_the_mouse() {
    let mut desk = Desk::standard("mouse");
    desk.harness.key_press(Key::R);
    desk.steps(2);
    let (a, b) = (desk.at(50.0, 50.0), desk.at(90.0, 80.0));
    desk.drag(a, b);
    assert_eq!(desk.shapes(), 1);
    let bounds = |desk: &Desk| {
        desk.harness
            .state()
            .shared
            .lock()
            .project
            .bounds(&[])
            .unwrap()
    };
    let drawn = bounds(&desk);
    assert!((drawn.width() - 40.0).abs() < 1.0 && (drawn.height() - 30.0).abs() < 1.0);

    desk.ask(Action::Tool(Tool::Select));
    let (a, b) = (desk.at(70.0, 65.0), desk.at(170.0, 125.0));
    desk.drag(a, b);
    let moved = bounds(&desk);
    assert!(
        (moved.center().x - drawn.center().x - 100.0).abs() < 4.0,
        "{moved:?}"
    );
    assert!((moved.width() - drawn.width()).abs() < 1e-6);

    // Handle of the top right corner, ratio kept.
    let corner = desk.at(moved.x1, moved.y1);
    let away = desk.at(moved.x1 + 40.0, moved.y1 + 30.0);
    desk.drag(corner, away);
    let bigger = bounds(&desk);
    assert!(bigger.width() > moved.width() + 20.0);
    let ratio = |r: cb_core::kurbo::Rect| r.width() / r.height();
    assert!((ratio(bigger) - ratio(moved)).abs() < 1e-6);

    for _ in 0..3 {
        desk.harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        desk.steps(2);
    }
    assert_eq!(desk.shapes(), 0);
    desk.harness.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    desk.steps(2);
    assert_eq!(bounds(&desk), drawn);
}

#[test]
fn lines_and_nodes() {
    let mut desk = Desk::standard("lines");
    desk.ask(Action::Tool(Tool::Lines));
    for (x, y) in [(40.0, 40.0), (100.0, 40.0), (100.0, 90.0)] {
        let p = desk.at(x, y);
        desk.click(p);
    }
    let start = desk.at(40.0, 40.0);
    desk.click(start);
    assert_eq!(desk.shapes(), 1);
    desk.ask(Action::Tool(Tool::Nodes));
    let (a, b) = (desk.at(100.0, 90.0), desk.at(130.0, 120.0));
    desk.drag(a, b);
    let area = {
        let w = desk.harness.state().shared.clone();
        let w = w.lock();
        w.project.shapes()[0].region().area()
    };
    // Triangle (40,40) (100,40) (130,120).
    assert!((area - 2400.0).abs() < 100.0, "{area}");
    desk.shot("nodes");
    desk.harness.key_press(Key::Delete);
    desk.steps(2);
    assert_eq!(desk.shapes(), 1, "only the point goes");
}

#[test]
fn copy_paste_group_and_text() {
    let mut desk = Desk::standard("edit");
    desk.ask(Action::Tool(Tool::Text));
    let p = desk.at(50.0, 100.0);
    desk.click(p);
    desk.steps(3);
    assert_eq!(desk.shapes(), 1);
    assert!(
        desk.harness
            .state()
            .state
            .dialogs
            .is_open(Dialog::TextEditor)
    );
    desk.shot("text-editor");
    desk.harness.get_by_label("Terminé").click();
    desk.steps(3);
    for (action, count) in [
        (Action::Copy, 1),
        (Action::Paste, 2),
        (Action::Duplicate, 3),
        (Action::SelectAll, 3),
        (Action::Group, 1),
        (Action::Ungroup, 3),
        (Action::Delete, 0),
        (Action::Undo, 3),
    ] {
        desk.ask(action);
        assert_eq!(desk.shapes(), count, "{action:?}");
    }
}

#[test]
fn a_job_runs_on_the_simulated_machine() {
    let mut desk = Desk::standard("job");
    desk.run(Command::add(NewShape::rect(
        LayerId::DEFAULT,
        2.0,
        2.0,
        4.0,
        4.0,
    )));
    desk.connect();
    desk.harness.get_by_label("Démarrer").click();
    desk.wait(|app| app.state.dialogs.ready.is_some());
    desk.shot("start");
    assert_eq!(
        *desk.harness.state().shared.lock().controller.state(),
        ControllerState::Idle
    );
    // The question has its own button, on top.
    desk.harness
        .get_all_by_label("Démarrer")
        .last()
        .unwrap()
        .click();
    desk.wait(|app| app.shared.lock().controller.finished_jobs() == 1);
    desk.shot("finished");
}

#[test]
fn unsaved_work_is_protected() {
    let mut desk = Desk::standard("unsaved");
    desk.sample();
    desk.ask(Action::New);
    assert_eq!(desk.shapes(), 5);
    desk.shot("unsaved");
    desk.harness.get_by_label("Annuler").click();
    desk.steps(3);
    assert_eq!(desk.shapes(), 5);
    desk.ask(Action::New);
    desk.harness.get_by_label("Ne pas enregistrer").click();
    desk.steps(4);
    assert_eq!(desk.shapes(), 0);
}

#[test]
fn an_update_never_loses_work_nor_stops_a_job() {
    let mut desk = Desk::new("update", vec2(980.0, 620.0), Lang::Fr);
    assert!(
        desk.harness
            .query_by_label_contains("Mettre à jour vers")
            .is_none()
    );
    let release = Release {
        version: Version::parse("0.2.0").unwrap(),
        sha256: String::new(),
    };
    desk.sample();
    for (name, stage) in [
        ("available", Stage::Available(release.clone())),
        ("downloading", Stage::Downloading(release.clone(), 0.45)),
        ("ready", Stage::Ready(release, PathBuf::from("missing.exe"))),
    ] {
        desk.harness.state_mut().state.updater.stage = stage;
        desk.steps(2);
        desk.shot(&format!("update-{name}"));
    }
    // This test has no address to download from: only the last step is real.
    desk.harness
        .state_mut()
        .state
        .updater
        .set_repository("https://example.org/me/cutbeam");
    let button = "Redémarrer et mettre à jour";
    desk.harness.get_by_label(button).click();
    desk.steps(3);
    assert!(desk.harness.query_by_label("Ne pas enregistrer").is_some());
    desk.harness.get_by_label("Annuler").click();
    desk.steps(3);
    assert!(!desk.harness.state().state.may_close);

    desk.connect();
    desk.harness.get_by_label("Démarrer").click();
    desk.wait(|app| app.state.dialogs.ready.is_some());
    desk.harness
        .get_all_by_label("Démarrer")
        .last()
        .unwrap()
        .click();
    desk.wait(|app| app.shared.lock().controller.state().is_busy());
    desk.harness.get_by_label(button).click();
    desk.steps(3);
    let app = desk.harness.state();
    assert!(app.state.after_save.is_none() && !app.state.may_close);
    assert!(app.shared.lock().controller.state().is_busy());
    assert!(app.state.toasts.iter().any(|t| t.text.contains("Attendez")));
}

#[test]
fn the_mcp_server_starts_a_protected_server() {
    let mut desk = Desk::standard("mcp");
    // A port that is free now.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    desk.harness.state_mut().state.settings.mcp.port = port;
    desk.ask(Action::ToggleMcp);
    assert!(
        desk.harness
            .query_by_label(&format!("MCP {port}"))
            .is_some()
    );
    let app = desk.harness.state();
    assert!(!app.state.settings.mcp.token.is_empty());
    assert!(!app.state.mcp.server.permissions().laser);
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
    desk.ask(Action::ToggleMcp);
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
}

#[test]
fn files_dropped_on_the_window_are_imported() {
    let mut desk = Desk::standard("import");
    let path = desk.folder.join("drawing.svg");
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm"><rect width="20" height="20" stroke="#f00" fill="none"/></svg>"##;
    std::fs::write(&path, svg).unwrap();
    desk.harness.state_mut().import_path(&path);
    desk.steps(3);
    assert_eq!(desk.shapes(), 1);
    assert_eq!(desk.harness.state().state.selection.len(), 1);
    desk.harness
        .state_mut()
        .import_path(&path.with_extension("pdf"));
    desk.steps(3);
    assert_eq!(desk.shapes(), 1);
    assert_eq!(desk.harness.state().state.toasts.len(), 1);
}

#[test]
fn the_first_start_keeps_its_mcp_token() {
    let mut desk = Desk::standard("token");
    let file = desk.folder.join("settings.json");
    std::fs::remove_file(&file).unwrap();
    let context = desk.harness.ctx.clone();
    let first = App::new(&context, Folder::at(&desk.folder), None);
    let second = App::new(&context, Folder::at(&desk.folder), None);
    assert_eq!(
        first.state.settings.mcp.token,
        second.state.settings.mcp.token
    );
    desk.steps(1);
}

/// Dark disc and letter on light paper.
fn logo() -> ImageData {
    let pixels = (0..240 * 160)
        .map(|i| {
            let (x, y) = (f64::from(i % 240), f64::from(i / 240));
            let ring = (x - 80.0).hypot(y - 80.0);
            let bar = (150.0..200.0).contains(&x) && (30.0..130.0).contains(&y);
            if (30.0..60.0).contains(&ring) || bar {
                25
            } else {
                235
            }
        })
        .collect();
    ImageData::new(240, 160, 0.25, pixels).unwrap()
}

#[test]
fn a_picture_becomes_an_outline() {
    let mut desk = Desk::standard("trace");
    desk.ask(Action::Show(Dialog::Trace));
    assert!(!desk.harness.state().state.dialogs.is_open(Dialog::Trace));
    desk.run(Command::add_image(LayerId::Cut(2), logo(), 150.0, 100.0));
    desk.ask(Action::SelectAll);
    desk.shot("trace-button");
    assert!(desk.harness.query_by_label("Convertir en tracé…").is_some());
    desk.ask(Action::Show(Dialog::Trace));
    desk.wait(|app| app.state.dialogs.trace.is_ready());
    desk.shot("trace");
    desk.harness.get_by_label("Supprimer l'image").click();
    desk.steps(2);
    desk.harness.get_by_label("Créer le tracé").click();
    desk.steps(3);
    assert_eq!(desk.shapes(), 1);
    let w = desk.harness.state().shared.clone();
    let area = w.lock().project.shapes()[0].region().area();
    // Ring of 30 to 60 px and bar of 50 by 100 px, at 0.25 mm per pixel.
    let exact = (std::f64::consts::PI * 2700.0 + 5000.0) / 16.0;
    assert!((area / exact - 1.0).abs() < 0.02, "{area} {exact}");
    desk.ask(Action::Undo);
    assert_eq!(desk.shapes(), 1, "the picture is back, in one step");
}

#[test]
fn a_box_is_made_then_packed() {
    let mut desk = Desk::standard("box");
    desk.ask(Action::Show(Dialog::BoxMaker));
    desk.shot("box");
    desk.harness.get_by_label("Créer").click();
    desk.steps(3);
    assert_eq!(desk.shapes(), 6);
    desk.ask(Action::Deselect);
    desk.ask(Action::Show(Dialog::Nest));
    desk.shot("nest");
    // The tool has the same name, and is drawn first.
    desk.harness
        .get_all_by_label("Ranger")
        .last()
        .unwrap()
        .click();
    desk.steps(1);
    desk.wait(|app| !app.state.dialogs.nest.is_busy());
    assert!(!desk.harness.state().state.dialogs.is_open(Dialog::Nest));
    desk.shot("nested");
    let app = desk.harness.state();
    assert!(app.state.toasts.iter().any(|t| t.text.contains('6')));
    let w = app.shared.lock();
    let bed = w.project.bed.rect();
    for shape in w.project.shapes() {
        assert!(bed.contains_rect(shape.bounding_box()), "{}", shape.name);
    }
}

#[test]
fn the_rotary_blocks_what_would_spin_forever() {
    let mut desk = Desk::standard("rotary");
    desk.sample();
    desk.ask(Action::Show(Dialog::Rotary));
    assert!(desk.harness.state().state.dialogs.is_open(Dialog::Tune));
    desk.toggle("Rotatif branché à la place de Y");
    desk.steps(2);
    desk.shot("rotary");
    desk.harness.key_press(Key::Escape);
    desk.steps(2);
    desk.connect();
    let home = desk.harness.get_by_label("Origine");
    assert!(home.accesskit_node().is_disabled());
    let app = desk.harness.state();
    let options = app.shared.lock().job_options(None);
    assert!(options.rotary.is_some() && options.validate().is_ok());
    desk.shot("rotary-on");
}

#[test]
fn an_interrupted_job_is_resumed_after_a_restart() {
    let mut desk = Desk::standard("resume");
    let shapes = (0..12)
        .map(|i| {
            NewShape::rect(
                LayerId::DEFAULT,
                10.0 + 20.0 * f64::from(i),
                10.0,
                12.0,
                60.0,
            )
        })
        .collect();
    desk.run(Command::AddShapes { shapes });
    desk.connect();
    desk.harness.get_by_label("Démarrer").click();
    desk.wait(|app| app.state.dialogs.ready.is_some());
    desk.harness
        .get_all_by_label("Démarrer")
        .last()
        .unwrap()
        .click();
    desk.wait(|app| {
        let w = app.shared.lock();
        w.controller.position().is_some_and(|p| p[0] > 40.0)
    });
    assert!(
        desk.harness
            .query_by_label("Reprendre le travail…")
            .is_none()
    );
    // The cable is pulled.
    desk.harness.state().shared.lock().controller.disconnect();
    desk.steps(3);
    assert!(
        desk.harness
            .query_by_label("Reprendre le travail…")
            .is_some()
    );
    desk.shot("interrupted");

    // The next start of the program finds it again.
    let folder = desk.folder.clone();
    let context = desk.harness.ctx.clone();
    *desk.harness.state_mut() = App::new(&context, Folder::at(&folder), None);
    desk.steps(3);
    desk.connect();
    desk.harness.get_by_label("Reprendre le travail…").click();
    desk.steps(3);
    desk.shot("resume");
    desk.harness.get_by_label("Reprendre maintenant").click();
    desk.steps(2);
    let app = desk.harness.state();
    assert!(app.shared.lock().controller.state().is_busy());
    assert!(
        app.state
            .unfinished
            .as_ref()
            .is_some_and(|job| job.is_active())
    );
    desk.wait(|app| app.shared.lock().controller.progress().done > 3);
    desk.harness.state().shared.lock().controller.disconnect();
    desk.steps(2);
    desk.harness.get_by_label("Oublier").click();
    desk.steps(2);
    assert!(desk.harness.state().state.unfinished.is_none());
    assert!(!folder.join("unfinished.gcode").exists());
}

#[test]
fn a_finished_job_leaves_nothing_behind() {
    let mut desk = Desk::standard("finished");
    desk.run(Command::add(NewShape::rect(
        LayerId::DEFAULT,
        2.0,
        2.0,
        3.0,
        3.0,
    )));
    desk.connect();
    desk.harness.get_by_label("Démarrer").click();
    desk.wait(|app| app.state.dialogs.ready.is_some());
    desk.harness
        .get_all_by_label("Démarrer")
        .last()
        .unwrap()
        .click();
    desk.wait(|app| app.shared.lock().controller.finished_jobs() == 1);
    assert!(desk.harness.state().state.unfinished.is_none());
    for name in ["unfinished.gcode", "unfinished.json"] {
        assert!(!desk.folder.join(name).exists(), "{name}");
    }
}

#[test]
fn every_setting_reaches_the_project() {
    let mut desk = Desk::standard("tune");
    desk.sample();
    desk.ask(Action::Show(Dialog::Tune));
    desk.harness.state_mut().state.tune.level = Level::All;
    desk.steps(3);
    desk.toggle("Pointillés");
    desk.steps(3);
    let layer = |desk: &Desk| {
        let w = desk.harness.state().shared.clone();
        let w = w.lock();
        w.project.layer(LayerId::DEFAULT).unwrap().clone()
    };
    assert!(layer(&desk).perforated);
    assert!(desk.harness.query_all_by_label("Longueur sautée").count() > 0);

    // A search shows settings of every page, whatever the level.
    desk.harness.state_mut().state.tune.level = Level::Simple;
    desk.harness.state_mut().state.tune.query = "TRAJET".into();
    desk.steps(3);
    desk.shot("tune-search");
    desk.toggle("Trajet le plus court");
    desk.steps(3);
    let shared = desk.harness.state().shared.clone();
    assert!(!shared.lock().settings.shortest_path);

    // Saved as a preset, then given to another layer.
    desk.harness.state_mut().state.tune.query.clear();
    desk.steps(2);
    let field = desk.harness.get_by_label("Nom du préréglage");
    field.focus();
    field.type_text("Pliage");
    desk.steps(2);
    desk.harness.get_by_label("Enregistrer").click();
    desk.steps(3);
    let presets = &desk.harness.state().state.settings.presets;
    assert!(presets.len() == 1 && presets[0].name == "Pliage" && presets[0].perforated);
}

#[test]
fn keys_do_not_touch_a_hidden_drawing() {
    let mut desk = Desk::standard("hidden");
    desk.sample();
    desk.ask(Action::SelectAll);
    desk.ask(Action::Show(Dialog::Tune));
    desk.harness.key_press(Key::Delete);
    desk.steps(3);
    assert_eq!(desk.shapes(), 5);
    desk.harness.key_press(Key::Escape);
    desk.steps(3);
    desk.harness.key_press(Key::Delete);
    desk.steps(3);
    assert_eq!(desk.shapes(), 0);
}

#[test]
fn the_head_goes_where_the_arrows_and_the_mouse_say() {
    let mut desk = Desk::standard("head");
    desk.sample();
    desk.connect();
    desk.ask(Action::Tool(Tool::MoveLaser));
    desk.harness.get_by_label("X+").click();
    let near = |app: &App, x: f64, y: f64| {
        let w = app.shared.lock();
        let idle = *w.controller.state() == ControllerState::Idle;
        idle && w
            .controller
            .position()
            .is_some_and(|p| (p[0] - x).abs() < 0.6 && (p[1] - y).abs() < 0.6)
    };
    desk.wait(|app| near(app, 10.0, 0.0));
    let p = desk.at(40.0, 30.0);
    desk.click(p);
    desk.wait(|app| near(app, 40.0, 30.0));
    desk.harness.get_by_label("Depuis la tête").click();
    desk.steps(3);
    desk.wait(|app| app.state.estimates.summary().is_some());
    // Centered on the head, near a corner, the drawing goes out of the bed.
    let warned = |desk: &Desk| {
        let label = "le travail sortira du plateau";
        desk.harness.query_by_label_contains(label).is_some()
    };
    assert!(warned(&desk));
    desk.shot("head");
    desk.harness.get_by_label("Comme dessiné").click();
    desk.steps(3);
    assert!(!warned(&desk));
}

/// Under the mouse, a setting shows its drawing at the right.
#[test]
fn settings_are_explained() {
    let mut desk = Desk::standard("explained");
    desk.sample();
    desk.ask(Action::Show(Dialog::Tune));
    desk.harness.state_mut().state.tune.level = Level::All;
    for (layer, page, names) in [
        (
            0,
            Page::Layer,
            &[
                "Descente par passe",
                "Trait de coupe (kerf)",
                "Dépasser le point de départ",
                "Entrée hors de la pièce",
                "Largeur des attaches",
                "Pointillés",
            ][..],
        ),
        (
            1,
            Page::Layer,
            &[
                "Intervalle",
                "Angle",
                "Croisé",
                "Contour après remplissage",
                "Aller-retour",
                "Décalage du retour",
                "Dépassement",
            ],
        ),
        (
            0,
            Page::Path,
            &["Trous avant le contour", "Trajet le plus court"],
        ),
    ] {
        desk.harness.state_mut().state.layer = LayerId::Cut(layer);
        desk.harness.state_mut().state.tune.page = page;
        desk.steps(4);
        for (i, name) in names.iter().enumerate() {
            let at = desk
                .harness
                .get_all_by_label(name)
                .next()
                .unwrap()
                .rect()
                .center();
            desk.harness.hover_at(at);
            desk.steps(3);
            // In the list, and as a title at the right.
            assert!(desk.harness.query_all_by_label(name).count() > 1, "{name}");
            desk.shot(&format!("explained-{page:?}-{layer}-{i}"));
        }
    }
}

/// A machine without switches, switched on with the head anywhere: nothing
/// starts before the user has shown the corner.
#[test]
fn the_place_of_the_head_is_asked_first() {
    use cb_controller::{FirmwareKind, SimulatedHome, Simulator};
    let mut desk = Desk::standard("locate");
    let simulator = Simulator::new(130.0, 130.0, 10_000.0)
        .with_speed(30.0)
        .with_home(SimulatedHome::Missing, [30.0, 20.0]);
    let log = simulator.log();
    {
        let shared = desk.harness.state().shared.clone();
        let mut w = shared.lock();
        w.apply_profile("sculpfun-icube-3w").unwrap();
        w.controller.attach(Box::new(simulator), FirmwareKind::Grbl);
    }
    desk.run(Command::add_image(LayerId::Cut(2), logo(), 70.0, 60.0));
    desk.wait(|app| *app.shared.lock().controller.state() == ControllerState::Idle);
    desk.shot("locate-lost");
    let start = |desk: &mut Desk| {
        desk.harness.get_by_label("Démarrer").click();
        desk.wait(|app| app.state.dialogs.ready.is_some());
        desk.harness
            .get_all_by_label("Démarrer")
            .last()
            .unwrap()
            .click();
        desk.steps(3);
    };
    start(&mut desk);
    assert!(desk.harness.state().state.dialogs.locate);
    assert!(log.lock().unwrap().places.is_empty());
    desk.shot("locate");

    // The arrows of the window lead to the corner: 30 mm, then 20 mm.
    for (key, times) in [("X-", 3), ("Y-", 2)] {
        for _ in 0..times {
            desk.harness.get_all_by_label(key).last().unwrap().click();
            desk.steps(2);
        }
    }
    let there = |app: &App| {
        let w = app.shared.lock();
        let p = w.controller.position().unwrap_or_default();
        *w.controller.state() == ControllerState::Idle && p[0] < -29.9 && p[1] < -19.9
    };
    desk.wait(there);
    desk.harness
        .get_by_label("C'est fait : la tête est dans le coin avant gauche")
        .click();
    desk.steps(3);
    assert!(!desk.harness.state().state.dialogs.locate);
    let head = desk.harness.state().shared.lock().head().unwrap();
    assert!(head.x.abs() < 0.1 && head.y.abs() < 0.1);
    start(&mut desk);
    assert!(
        desk.harness
            .state()
            .shared
            .lock()
            .controller
            .state()
            .is_busy()
    );
    desk.wait(|app| {
        let w = app.shared.lock();
        w.head().is_some_and(|p| p.x > 45.0 && p.y > 35.0)
    });
    desk.shot("locate-running");
    assert_eq!(log.lock().unwrap().crashes, 0);
}

#[test]
fn scissors_cut_between_two_crossings() {
    let mut desk = Desk::standard("scissors");
    let circle =
        |x| NewShape::new(LayerId::DEFAULT, ShapeKind::Ellipse { rx: 40.0, ry: 40.0 }).at(x, 100.0);
    desk.run(Command::AddShapes {
        shapes: vec![circle(120.0), circle(170.0)],
    });
    desk.ask(Action::Tool(Tool::Trim));
    // The left side of the second circle, inside the first one.
    let p = desk.at(130.0, 100.0);
    desk.harness.hover_at(p);
    desk.steps(2);
    desk.shot("scissors");
    assert_eq!(desk.shapes(), 2, "nothing happens before the click");
    desk.click(p);
    let q = desk.at(160.0, 100.0);
    desk.click(q);
    // Both arcs are one outline now.
    assert_eq!(desk.shapes(), 1);
    let w = desk.harness.state().shared.clone();
    let bounds = w.lock().project.bounds(&[]).unwrap();
    assert!((bounds.width() - 130.0).abs() < 0.1);
    let away = desk.at(250.0, 180.0);
    desk.harness.hover_at(away);
    desk.steps(2);
    desk.shot("scissors-done");
    desk.ask(Action::Undo);
    assert_eq!(desk.shapes(), 2);
}

#[test]
fn the_preview_plays_to_the_end() {
    let mut desk = Desk::standard("play");
    desk.run(Command::add(NewShape::rect(
        LayerId::DEFAULT,
        20.0,
        20.0,
        120.0,
        90.0,
    )));
    desk.ask(Action::Show(Dialog::Preview));
    desk.wait(|app| !app.state.job.is_busy());
    desk.harness.get_by_label("Lecture").click();
    desk.steps(60);
    assert!(desk.harness.state().state.preview.is_playing());
    // About 25 s of work, played ten times faster.
    desk.steps(240);
    assert!(!desk.harness.state().state.preview.is_playing());
    assert!(desk.harness.query_by_label_contains("0:00 /").is_none());
}

/// A small sign: its name is engraved, its holes and its edge are cut.
#[test]
fn a_click_on_a_layer_offers_to_engrave_or_cut() {
    let mut desk = Desk::standard("quick");
    let layer = |desk: &Desk, n: u8| {
        let shared = desk.harness.state().shared.clone();
        let w = shared.lock();
        w.project.layer(LayerId::Cut(n)).unwrap().clone()
    };
    let offered =
        |desk: &Desk, text: &str| desk.harness.query_all_by_label_contains(text).count() > 0;
    let circle =
        |x| NewShape::new(LayerId::DEFAULT, ShapeKind::Ellipse { rx: 3.0, ry: 3.0 }).at(x, 60.0);
    let word = ShapeKind::Text(TextShape {
        spec: TextSpec {
            text: "ATELIER".into(),
            height_mm: 12.0,
            ..TextSpec::default()
        },
        outline: Default::default(),
    });
    desk.run(Command::AddShapes {
        shapes: vec![
            NewShape::rect(LayerId::DEFAULT, 10.0, 40.0, 110.0, 40.0),
            circle(18.0),
            circle(112.0),
            NewShape::new(LayerId::Cut(1), word).at(28.0, 54.0),
            NewShape::rect(LayerId::Cut(2), 10.0, 90.0, 20.0, 20.0),
        ],
    });
    // Without a machine, there is nothing to offer yet.
    desk.click_layer("L01");
    assert!(offered(&desk, "Choisissez d'abord votre machine"));
    desk.shot("quick-no-machine");
    desk.harness.key_press(Key::Escape);
    desk.steps(3);
    assert!(!offered(&desk, "Choisissez d'abord votre machine"));

    {
        let shared = desk.harness.state().shared.clone();
        shared.lock().apply_profile("sculpfun-icube-3w").unwrap();
    }
    desk.steps(3);
    // The material is asked once, then kept.
    desk.click_layer("L01");
    assert!(offered(&desk, "Quel matériau ?"));
    desk.shot("quick-material");
    desk.harness.get_by_label("Contreplaqué").click();
    desk.steps(3);
    let settings = &desk.harness.state().state.settings;
    assert_eq!(settings.material.as_deref(), Some("plywood"));
    assert!(offered(&desk, "Couper 3 mm"));
    desk.shot("quick");
    let before = layer(&desk, 1);
    desk.harness.get_by_label_contains("Graver\n").click();
    desk.steps(3);
    let engraved = layer(&desk, 1);
    assert_eq!(engraved.mode, CutMode::Fill);
    assert_eq!(
        (
            engraved.speed_mm_per_min,
            engraved.max_power_pct,
            engraved.passes
        ),
        (1450.0, 80.0, 1)
    );
    assert!(!offered(&desk, "Couper 3 mm"), "the choice closes the menu");

    desk.click_layer("L00");
    assert_eq!(desk.harness.state().state.layer, LayerId::DEFAULT);
    desk.harness.get_by_label_contains("Couper 3 mm").click();
    desk.steps(3);
    let cut = layer(&desk, 0);
    assert_eq!(cut.mode, CutMode::Line);
    assert_eq!(
        (cut.speed_mm_per_min, cut.max_power_pct, cut.passes),
        (180.0, 100.0, 4)
    );
    desk.shot("quick-done");
    // Slate cannot be cut, and the menu says so.
    desk.harness.state_mut().state.settings.material = Some("slate".into());
    desk.click_layer("L02");
    assert!(offered(&desk, "Pas de réglage connu pour couper"));
    desk.harness.key_press(Key::Escape);
    desk.steps(3);
    desk.ask(Action::Undo);
    desk.ask(Action::Undo);
    assert_eq!(layer(&desk, 1), before, "one step each");
}

/// Engraving a photo must not fill its frame.
#[test]
fn a_picture_stays_a_picture_when_it_gets_a_material() {
    let mut desk = Desk::standard("quick-picture");
    {
        let shared = desk.harness.state().shared.clone();
        shared.lock().apply_profile("sculpfun-icube-3w").unwrap();
    }
    desk.harness.state_mut().state.settings.material = Some("slate".into());
    desk.run(Command::add_image(LayerId::Cut(2), logo(), 65.0, 65.0));
    desk.click_layer("L02");
    desk.harness.get_by_label_contains("Graver\n").click();
    desk.steps(3);
    let shared = desk.harness.state().shared.clone();
    let w = shared.lock();
    let layer = w.project.layer(LayerId::Cut(2)).unwrap();
    assert_eq!((layer.mode, layer.max_power_pct), (CutMode::Image, 80.0));
}

/// Paints over one side of a square: only that side is burnt again.
#[test]
fn the_brush_burns_a_place_again() {
    let mut desk = Desk::standard("retouch");
    desk.run(Command::add(NewShape::rect(
        LayerId::DEFAULT,
        50.0,
        50.0,
        100.0,
        80.0,
    )));
    let estimate = |app: &App| {
        let summary = app.state.estimates.summary()?;
        let stats = &summary.job.as_ref().ok()?.stats;
        (!app.state.estimates.is_late()).then_some(stats.cut_distance_mm)
    };
    desk.wait(|app| estimate(app).is_some());
    assert!((estimate(desk.harness.state()).unwrap() - 360.0).abs() < 0.1);
    desk.ask(Action::Tool(Tool::Retouch));
    desk.shot("retouch-0");
    let (from, to) = (desk.at(80.0, 50.0), desk.at(120.0, 50.0));
    desk.drag(from, to);
    assert_eq!(desk.shapes(), 1, "painting does not change the drawing");
    desk.wait(|app| estimate(app).is_some_and(|mm| mm < 100.0));
    // 40 mm of stroke, and the round ends of a brush of 8 mm.
    let mm = estimate(desk.harness.state()).unwrap();
    assert!((mm - 48.0).abs() < 1.0, "{mm}");
    desk.shot("retouch-1");
    desk.ask(Action::Show(Dialog::Preview));
    desk.wait(|app| !app.state.job_is_busy());
    desk.shot("retouch-preview");
    desk.ask(Action::Show(Dialog::Preview));
    desk.connect();
    desk.harness.state_mut().state.dialogs.locate = false;
    desk.steps(3);
    desk.harness.get_by_label("Démarrer").click();
    desk.wait(|app| app.state.dialogs.ready.is_some());
    desk.shot("retouch-start");
    assert!(
        desk.harness
            .query_by_label_contains("seule la zone peinte")
            .is_some()
    );
    desk.harness.key_press(Key::Escape);
    desk.steps(3);
    desk.harness
        .get_by_label("Revenir au travail entier")
        .click();
    desk.wait(|app| estimate(app).is_some_and(|mm| mm > 350.0));
    assert!(!desk.harness.state().state.job.brush.is_on());
}

#[test]
fn a_new_project_forgets_the_painted_places() {
    let mut desk = Desk::standard("retouch-new");
    desk.ask(Action::Tool(Tool::Retouch));
    let at = desk.at(80.0, 50.0);
    desk.click(at);
    assert!(desk.harness.state().state.job.brush.is_on());
    desk.ask(Action::New);
    assert!(!desk.harness.state().state.job.brush.is_on());
}

/// On the user's kind of machine: too few passes for the sheet.
#[test]
fn a_cut_that_would_not_go_through_is_told() {
    let mut desk = Desk::standard("weak");
    {
        let shared = desk.harness.state().shared.clone();
        let mut w = shared.lock();
        let id = w
            .catalog
            .profiles
            .iter()
            .find(|p| p.model.contains("iCube") && p.model.contains('3'))
            .map(|p| p.id.clone())
            .unwrap();
        w.apply_profile(&id).unwrap();
    }
    desk.harness.state_mut().state.settings.material = Some("plywood".into());
    let mut layer = cb_core::CutLayer::new(LayerId::DEFAULT);
    (layer.speed_mm_per_min, layer.max_power_pct) = (180.0, 100.0);
    desk.run(Command::UpdateLayer { layer });
    desk.run(Command::add(NewShape::rect(
        LayerId::DEFAULT,
        20.0,
        20.0,
        50.0,
        30.0,
    )));
    desk.ask(Action::Show(Dialog::Check));
    let ready = |app: &App| !app.state.checks.is_busy() && app.state.checks.issues().is_some();
    desk.wait(ready);
    desk.shot("check-weak");
    // One pass set, four in the table of this machine for 3 mm.
    desk.harness.get_by_label("Corriger").click();
    desk.steps(3);
    desk.wait(ready);
    let shared = desk.harness.state().shared.clone();
    let passes = shared
        .lock()
        .project
        .layer(LayerId::DEFAULT)
        .unwrap()
        .passes;
    assert_eq!(passes, 4);
    assert_eq!(desk.harness.state().state.checks.issues(), Some(&[][..]));
}

#[test]
fn problems_are_found_before_starting_and_fixed() {
    let mut desk = Desk::standard("checks");
    for _ in 0..2 {
        desk.run(Command::add(NewShape::rect(
            LayerId::DEFAULT,
            50.0,
            50.0,
            100.0,
            80.0,
        )));
    }
    let open = cb_core::kurbo::BezPath::from_svg("M200 50 h40 v40 h-40 v-39.7").unwrap();
    desk.run(Command::add(NewShape::path(LayerId::DEFAULT, open)));
    desk.connect();
    desk.harness.state_mut().state.dialogs.locate = false;
    desk.steps(3);
    desk.harness.get_by_label("Démarrer").click();
    desk.wait(|app| app.state.dialogs.ready.is_some());
    desk.shot("check-start");
    desk.harness.get_by_label("Voir et corriger…").click();
    desk.steps(3);
    assert!(desk.harness.state().state.dialogs.ready.is_none());
    let count = |app: &App| app.state.checks.issues().map(<[_]>::len);
    desk.wait(|app| count(app) == Some(2) && !app.state.checks.is_busy());
    desk.shot("check-1");
    desk.harness.get_by_label("Tout corriger").click();
    desk.wait(|app| count(app) == Some(0) && !app.state.checks.is_busy());
    assert_eq!(desk.shapes(), 2);
    desk.shot("check-2");
    assert!(desk.harness.query_by_label("Rien à signaler.").is_some());
}

#[test]
fn a_hinge_comes_with_its_plate() {
    let mut desk = Desk::standard("hinge");
    desk.ask(Action::Show(Dialog::Hinge));
    desk.harness
        .state_mut()
        .state
        .dialogs
        .hinge
        .options
        .radius_mm = 20.0;
    desk.steps(3);
    desk.shot("hinge");
    desk.harness.get_by_label("Prendre ce rayon").click();
    desk.steps(3);
    desk.harness.get_by_label("Créer").click();
    desk.steps(3);
    assert_eq!(desk.shapes(), 2);
    desk.shot("hinge-made");
    // The slits come before the outline, or the plate would fall first.
    desk.ask(Action::Show(Dialog::Check));
    desk.wait(|app| !app.state.checks.is_busy() && app.state.checks.issues().is_some());
    assert_eq!(desk.harness.state().state.checks.issues(), Some(&[][..]));
    // Inside a chosen shape, the slits take its size.
    desk.ask(Action::Show(Dialog::Hinge));
    let width = desk.harness.state().state.dialogs.hinge.options.width_mm;
    assert!((width - 80.0).abs() < 0.01, "{width}");
}

#[test]
fn the_price_follows_the_drawing() {
    let mut desk = Desk::standard("price");
    desk.run(Command::add(NewShape::rect(
        LayerId::DEFAULT,
        20.0,
        20.0,
        200.0,
        90.0,
    )));
    desk.harness.state_mut().state.settings.sheets.insert(
        String::new(),
        cb_cam::price::Sheet {
            price: 10.0,
            ..Default::default()
        },
    );
    desk.steps(2);
    desk.wait(|app| !app.state.estimates.is_late());
    desk.ask(Action::Show(Dialog::Price));
    desk.shot("price");
    // A tenth of a sheet at 10, with 10 % lost.
    assert!(desk.harness.query_by_label("1.10 €").is_some());
}
