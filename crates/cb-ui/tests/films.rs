//! Films the real application for the web site, without opening a window.
//!
//! `CUTBEAM_FILMS=folder cargo test -p cb-ui --test films -- --ignored`
//! writes the pictures of each film, with the path of the mouse and the
//! moment of each step in `film.json`.

use cb_controller::ControllerState;
use cb_core::{Command, CutMode, ImageData, LayerId, NewShape, ShapeKind};
use cb_ui::actions::Action;
use cb_ui::i18n::Lang;
use cb_ui::settings::AppSettings;
use cb_ui::{App, Folder};
use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::path::PathBuf;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

/// Pictures per second of the film.
const RATE: f32 = 30.0;
const SIZE: (f32, f32) = (1440.0, 900.0);
const ZOOM: f32 = 1.25;

/// The test library prefers a slow drawing by the processor.
fn graphics_card() -> eframe::egui_wgpu::WgpuSetup {
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.native_adapter_selector = Some(std::sync::Arc::new(|adapters, _| {
        let card =
            |a: &&eframe::wgpu::Adapter| a.get_info().device_type != eframe::wgpu::DeviceType::Cpu;
        let found = adapters.iter().find(card).or(adapters.first());
        found.cloned().ok_or_else(|| "no graphics card".to_owned())
    }));
    eframe::egui_wgpu::WgpuSetup::CreateNew(setup)
}

/// A thread that saves pictures, since that is slower than drawing them.
type Writer = (SyncSender<(PathBuf, image::RgbaImage)>, JoinHandle<()>);

struct Film {
    harness: Harness<'static, App>,
    settings: PathBuf,
    folder: PathBuf,
    count: usize,
    mouse: Pos2,
    down: bool,
    path: Vec<serde_json::Value>,
    steps: Vec<serde_json::Value>,
    writers: Vec<Writer>,
}

impl Film {
    fn new(name: &str) -> Option<Self> {
        let folder = PathBuf::from(std::env::var_os("CUTBEAM_FILMS")?).join(name);
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let settings = std::env::temp_dir().join(format!("cutbeam-film-{name}"));
        let _ = std::fs::remove_dir_all(&settings);
        AppSettings {
            lang: Lang::Fr,
            check_updates: false,
            ..AppSettings::default()
        }
        .save(&Folder::at(&settings))
        .unwrap();
        let place = settings.clone();
        let harness = Harness::builder()
            .with_size(vec2(SIZE.0, SIZE.1))
            .with_pixels_per_point(ZOOM)
            .with_step_dt(1.0 / (RATE * 2.0))
            .with_accessibility_check(false)
            .with_render_cursor(false)
            .wgpu_setup(graphics_card())
            .build_eframe(move |cc| App::new(&cc.egui_ctx, Folder::at(&place), None));
        let writers = (0..6)
            .map(|_| {
                let (send, receive) = sync_channel::<(PathBuf, image::RgbaImage)>(4);
                let work = std::thread::spawn(move || {
                    for (path, picture) in receive {
                        picture.save(path).unwrap();
                    }
                });
                (send, work)
            })
            .collect();
        let mut film = Self {
            harness,
            settings,
            folder,
            count: 0,
            mouse: pos2(700.0, 460.0),
            down: false,
            path: Vec::new(),
            steps: Vec::new(),
            writers,
        };
        for _ in 0..6 {
            film.harness.step();
        }
        Some(film)
    }

    fn frame(&mut self) {
        self.harness.step();
        self.harness.step();
        let picture = self.harness.render().unwrap();
        let path = self.folder.join(format!("{:05}.png", self.count));
        let writer = self.count % self.writers.len();
        self.writers[writer].0.send((path, picture)).unwrap();
        let p = self.mouse;
        self.path
            .push(serde_json::json!([p.x * ZOOM, p.y * ZOOM, self.down]));
        self.count += 1;
    }

    fn hold(&mut self, seconds: f32) {
        for _ in 0..(seconds * RATE) as usize {
            self.frame();
        }
    }

    /// A step of the film, told beside it on the site.
    fn step(&mut self, title: &str) {
        let at = self.count as f32 / RATE;
        self.steps
            .push(serde_json::json!({ "at": at, "title": title }));
    }

    fn glide(&mut self, to: Pos2) {
        let from = self.mouse;
        let seconds = (from.distance(to) / 900.0).clamp(0.25, 0.8);
        let count = (seconds * RATE) as usize;
        for i in 1..=count {
            let t = i as f32 / count as f32;
            let eased = t * t * (3.0 - 2.0 * t);
            self.mouse = from.lerp(to, eased);
            self.harness.hover_at(self.mouse);
            self.frame();
        }
    }

    fn button(&mut self, pressed: bool) {
        self.down = pressed;
        self.harness.event(Event::PointerButton {
            pos: self.mouse,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }

    fn click_at(&mut self, at: Pos2) {
        self.glide(at);
        self.hold(0.1);
        self.button(true);
        self.hold(0.1);
        self.button(false);
        self.hold(0.3);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.glide(from);
        self.hold(0.1);
        self.button(true);
        self.hold(0.1);
        self.glide(to);
        self.hold(0.1);
        self.button(false);
        self.hold(0.3);
    }

    fn bed(&self, x: f64, y: f64) -> Pos2 {
        self.harness.state().state.bed_to_screen(x, y)
    }

    /// Middle of the first or last thing with this name.
    fn place(&self, name: &str, last: bool) -> Pos2 {
        let mut all: Vec<_> = self
            .harness
            .query_all_by_label(name)
            .map(|n| n.rect())
            .collect();
        assert!(!all.is_empty(), "nothing is called {name}");
        if last { all.pop().unwrap() } else { all[0] }.center()
    }

    fn click(&mut self, name: &str) {
        let at = self.place(name, false);
        self.click_at(at);
    }

    fn click_last(&mut self, name: &str) {
        let at = self.place(name, true);
        self.click_at(at);
    }

    fn click_role(&mut self, role: Role, name: &str) {
        let at = self
            .harness
            .get_all_by_role_and_label(role, name)
            .last()
            .unwrap()
            .rect()
            .center();
        self.click_at(at);
    }

    fn write(&mut self, text: &str) {
        for letter in text.chars() {
            self.harness.event(Event::Text(letter.to_string()));
            self.hold(0.1);
        }
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.harness.key_press_modifiers(modifiers, key);
        self.hold(0.1);
    }

    /// Replaces the number of a field.
    fn number(&mut self, name: &str, value: &str) {
        self.click_role(Role::SpinButton, name);
        self.key(Key::A, Modifiers::COMMAND);
        self.write(value);
        self.key(Key::Enter, Modifiers::NONE);
        self.hold(0.3);
    }

    fn film_until(&mut self, longest: f32, ready: impl Fn(&App) -> bool) {
        for _ in 0..(longest * RATE) as usize {
            if ready(self.harness.state()) {
                return;
            }
            self.frame();
        }
    }

    /// Plays the preview to its end.
    fn play(&mut self, longest: f32) {
        self.click("Lecture");
        self.film_until(longest, |app| !app.state.preview.is_playing());
        self.hold(1.6);
    }

    /// Moves the speed of the preview to its fastest.
    fn faster(&mut self) {
        let slider = self
            .harness
            .query_all_by_role(Role::Slider)
            .last()
            .unwrap()
            .rect();
        let y = slider.center().y;
        let from = pos2(slider.left() + slider.width() * 0.23, y);
        self.drag(from, pos2(slider.right() + 4.0, y));
    }

    /// Lets a computation end, off camera.
    fn wait(&mut self, ready: impl Fn(&App) -> bool) {
        for _ in 0..4000 {
            if ready(self.harness.state()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
            self.harness.step();
        }
        panic!("timeout");
    }

    fn run(&mut self, command: Command) {
        let shared = self.harness.state().shared.clone();
        shared.lock().execute(command).unwrap();
        self.harness.step();
        self.harness.step();
    }

    fn act(&mut self, action: Action) {
        self.harness.state_mut().state.ask(action);
        self.harness.step();
        self.harness.step();
    }

    fn save_gcode(&self) {
        let shared = self.harness.state().shared.clone();
        let gcode = shared.lock().gcode(None).unwrap();
        std::fs::write(self.folder.join("job.gcode"), gcode).unwrap();
    }

    fn end(mut self) {
        let film = serde_json::json!({
            "rate": RATE, "count": self.count,
            "width": SIZE.0 * ZOOM, "height": SIZE.1 * ZOOM,
            "steps": self.steps, "mouse": self.path,
        });
        std::fs::write(self.folder.join("film.json"), film.to_string()).unwrap();
        for (send, work) in self.writers.drain(..) {
            drop(send);
            work.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&self.settings);
    }
}

/// Fills on layer 1, so that the film does not start from nothing.
fn fill(film: &mut Film) {
    let mut layer = cb_core::CutLayer::new(LayerId::Cut(1));
    layer.mode = CutMode::Fill;
    layer.interval_mm = 0.2;
    layer.speed_mm_per_min = 6000.0;
    film.run(Command::UpdateLayer { layer });
}

#[test]
#[ignore = "writes films"]
fn first_piece() {
    let Some(mut film) = Film::new("premiere-piece") else {
        return;
    };
    fill(&mut film);
    film.hold(0.6);
    film.step("Dessiner la plaque");
    film.click("Rectangle");
    let (a, b) = (film.bed(60.0, 60.0), film.bed(240.0, 140.0));
    film.drag(a, b);
    film.step("Percer deux trous");
    film.click("Ellipse");
    for x in [72.0, 220.0] {
        let (a, b) = (film.bed(x, 96.0), film.bed(x + 8.0, 104.0));
        film.drag(a, b);
    }
    film.step("Écrire le texte");
    film.click("Texte");
    let p = film.bed(100.0, 92.0);
    film.click_at(p);
    film.hold(0.4);
    film.key(Key::A, Modifiers::COMMAND);
    film.write("ATELIER");
    film.click("Terminé");
    film.number("Hauteur", "18");
    film.step("Graver le texte, couper le reste");
    film.click_last("L01");
    film.hold(0.8);
    film.click("Sélection");
    let p = film.bed(150.0, 170.0);
    film.click_at(p);
    film.step("Voir le résultat avant de brûler");
    film.save_gcode();
    film.click("Aperçu");
    film.wait(|app| !app.state.job.is_busy());
    film.hold(0.8);
    film.play(16.0);
    film.end();
}

#[test]
#[ignore = "writes films"]
fn box_to_measure() {
    let Some(mut film) = Film::new("boite") else {
        return;
    };
    film.hold(0.6);
    film.step("Ouvrir l'outil Boîte");
    film.click("Boîte");
    film.hold(1.0);
    film.step("Donner les mesures et l'épaisseur");
    film.number("Largeur", "90");
    film.number("Profondeur", "60");
    film.number("Épaisseur", "4");
    film.hold(0.8);
    film.step("Créer les six panneaux");
    film.click("Créer");
    film.hold(1.2);
    film.act(Action::Deselect);
    film.step("Ranger pour perdre moins de bois");
    film.click("Ranger");
    film.hold(1.0);
    film.click_last("Ranger");
    film.wait(|app| !app.state.dialogs.nest.is_busy());
    film.hold(2.0);
    film.step("Vérifier la découpe");
    film.click("Aperçu");
    film.wait(|app| !app.state.job.is_busy());
    film.hold(0.6);
    film.play(16.0);
    film.end();
}

#[test]
#[ignore = "writes films"]
fn scissors() {
    let Some(mut film) = Film::new("ciseaux") else {
        return;
    };
    let circle = |(x, y)| {
        NewShape::new(LayerId::DEFAULT, ShapeKind::Ellipse { rx: 34.0, ry: 34.0 }).at(x, y)
    };
    let centers = [(150.0, 124.0), (126.0, 84.0), (174.0, 84.0)];
    film.run(Command::AddShapes {
        shapes: centers.map(circle).to_vec(),
    });
    film.hold(0.8);
    film.step("Prendre les ciseaux");
    film.click("Ciseaux");
    film.step("Cliquer sur les morceaux en trop");
    for ((x, y), angles) in centers.into_iter().zip([
        [-137.0, -90.0, -43.0],
        [-16.0, 28.0, 75.0],
        [104.0, 151.0, 196.0],
    ]) {
        for angle in angles {
            let (sin, cos) = f64::to_radians(angle).sin_cos();
            let p = film.bed(x + 34.0 * cos, y + 34.0 * sin);
            film.click_at(p);
        }
    }
    film.step("Il reste un seul contour, prêt à couper");
    film.click("Sélection");
    let p = film.bed(150.0, 158.0);
    film.click_at(p);
    film.hold(2.0);
    film.end();
}

#[test]
#[ignore = "writes films"]
fn picture_to_outline() {
    let Some(mut film) = Film::new("image") else {
        return;
    };
    let path = std::env::var_os("CUTBEAM_FILM_PICTURE").unwrap();
    let picture = image::open(path).unwrap().to_luma8();
    let (w, h) = picture.dimensions();
    let data = ImageData::new(w, h, 0.2, picture.into_raw()).unwrap();
    fill(&mut film);
    let mut layer = cb_core::CutLayer::new(LayerId::Cut(2));
    layer.mode = CutMode::Image;
    layer.interval_mm = 0.2;
    layer.speed_mm_per_min = 6000.0;
    film.run(Command::UpdateLayer { layer });
    film.run(Command::add_image(LayerId::Cut(2), data, 150.0, 100.0));
    film.hold(0.8);
    film.step("Choisir l'image");
    let p = film.bed(150.0, 100.0);
    film.click_at(p);
    film.step("Ouvrir Image en tracé");
    film.click("Image en tracé");
    film.wait(|app| app.state.dialogs.trace.is_ready());
    film.hold(2.0);
    film.step("Remplacer l'image par ses contours");
    film.click_role(Role::CheckBox, "Supprimer l'image");
    film.click("Créer le tracé");
    film.hold(1.0);
    film.step("Remplir et regarder la gravure");
    film.click_last("L01");
    film.hold(0.6);
    film.click("Aperçu");
    film.wait(|app| !app.state.job.is_busy());
    film.hold(0.6);
    film.click_role(Role::CheckBox, "Voir les déplacements");
    film.faster();
    film.play(18.0);
    film.end();
}

#[test]
#[ignore = "writes films"]
fn job_on_the_machine() {
    let Some(mut film) = Film::new("machine") else {
        return;
    };
    let star = ShapeKind::Polygon {
        sides: 6,
        radius: 16.0,
        star_ratio: Some(0.55),
    };
    film.run(Command::AddShapes {
        shapes: vec![
            NewShape::rect(LayerId::DEFAULT, 25.0, 25.0, 85.0, 65.0),
            NewShape::new(LayerId::DEFAULT, star).at(67.0, 57.0),
        ],
    });
    film.hold(0.6);
    film.step("Connecter la machine, ici le simulateur");
    film.click("Simuler");
    film.wait(|app| *app.shared.lock().controller.state() == ControllerState::Idle);
    film.hold(0.8);
    film.step("Cadrer : le contour, laser éteint");
    film.click("Cadrer");
    film.film_until(20.0, |app| {
        *app.shared.lock().controller.state() == ControllerState::Idle
    });
    film.hold(0.4);
    film.step("Démarrer, puis confirmer");
    film.click("Démarrer");
    film.wait(|app| app.state.dialogs.ready.is_some());
    film.hold(1.6);
    film.click_last("Démarrer");
    film.step("Suivre le travail en direct");
    // The tour of the frame was the first job.
    film.film_until(30.0, |app| {
        app.shared.lock().controller.finished_jobs() == 2
    });
    film.hold(1.6);
    film.end();
}
