//! Reads the photo of a burnt material test and keeps the best square.

use crate::actions::Dialog;
use crate::i18n::Lang;
use crate::jobs::Background;
use crate::machine_panels::{material_text, note};
use crate::making::warn;
use crate::quick;
use crate::state::{State, Tone};
use crate::theme;
use crate::widgets::{form, length, row, strong_button};
use cb_cam::MaterialTest;
use cb_cam::read_test::{Cell, Corners, Goal, START, choose, find, measure};
use cb_controller::{MaterialSetting, Operation};
use cb_core::kurbo::Point;
use cb_core::{Command, ImageData};
use cb_io::IoError;
use cb_mcp::{Workspace, workspace::layer_for_material};
use eframe::egui::{
    self, Color32, ColorImage, Pos2, Sense, Stroke, StrokeKind, TextureHandle, Ui, pos2, vec2,
};
use std::path::PathBuf;

/// Pixels kept from the photo of a phone.
const SIDE: u32 = 1800;

struct Loaded {
    photo: ImageData,
    corners: Option<Corners>,
    view: ColorImage,
}

struct Photo {
    photo: ImageData,
    texture: TextureHandle,
    corners: Corners,
    /// The squares were found without help.
    found: bool,
    cells: Vec<Cell>,
}

pub struct ReadForm {
    /// The application opens the file dialog.
    pub wants_file: bool,
    task: Background<Result<Loaded, IoError>>,
    photo: Option<Photo>,
    goal: Goal,
    chosen: Option<usize>,
    dragged: Option<usize>,
}

impl Default for ReadForm {
    fn default() -> Self {
        Self {
            wants_file: false,
            task: Background::default(),
            photo: None,
            goal: Goal::Fill,
            chosen: None,
            dragged: None,
        }
    }
}

impl ReadForm {
    pub fn is_ready(&self) -> bool {
        self.photo.is_some() && !self.task.is_busy()
    }
}

/// The test that was burnt last, or the one being prepared.
fn test(state: &State) -> MaterialTest {
    let last = state.settings.last_test.clone();
    last.unwrap_or_else(|| state.dialogs.test.clone())
}

/// Opens the photo without freezing the window.
pub fn load(ctx: &egui::Context, state: &mut State, path: PathBuf) {
    let test = test(state);
    state.dialogs.read.photo = None;
    state.dialogs.read.task.start(ctx, move || {
        let data = std::fs::read(&path).map_err(|source| IoError::File { path, source })?;
        let photo = cb_io::picture::decode(&data, 254.0)?.reduced(SIDE);
        let view = photo.reduced(900);
        let gray = view.pixels.iter().map(|p| Color32::from_gray(*p)).collect();
        Ok(Loaded {
            corners: find(&photo, &test),
            view: ColorImage::new([view.width_px as usize, view.height_px as usize], gray),
            photo,
        })
    });
}

pub fn window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    ui.set_width(560.0);
    let test = test(state);
    match state.dialogs.read.task.poll() {
        Some(Ok(loaded)) => {
            let options = egui::TextureOptions::LINEAR;
            let texture = ui.ctx().load_texture("test-photo", loaded.view, options);
            let corners = loaded.corners.unwrap_or(START);
            let cells = measure(&loaded.photo, &corners, &test);
            let f = &mut state.dialogs.read;
            f.chosen = (!test.cut).then(|| choose(&cells, f.goal)).flatten();
            f.photo = Some(Photo {
                found: loaded.corners.is_some(),
                photo: loaded.photo,
                texture,
                corners,
                cells,
            });
        }
        Some(Err(e)) => state.problem(&e),
        None => {}
    }
    quick::material_menu(ui, state, w);
    let what = if test.cut {
        lang.t("découpe", "cutting")
    } else {
        lang.t("gravure", "engraving")
    };
    ui.label(match lang {
        Lang::Fr => format!(
            "Test de {what} : {} × {} carrés, {:.0} à {:.0} %, {:.0} à {:.0} mm/min.",
            test.columns,
            test.rows,
            test.power_pct.0,
            test.power_pct.1,
            test.speed_mm_min.0,
            test.speed_mm_min.1
        ),
        Lang::En => format!(
            "Test of {what}: {} × {} squares, {:.0} to {:.0} %, {:.0} to {:.0} mm/min.",
            test.columns,
            test.rows,
            test.power_pct.0,
            test.power_pct.1,
            test.speed_mm_min.0,
            test.speed_mm_min.1
        ),
    });
    ui.horizontal(|ui| {
        let busy = state.dialogs.read.task.is_busy();
        let label = lang.t("Choisir la photo…", "Choose the photo…");
        if ui.add_enabled(!busy, egui::Button::new(label)).clicked() {
            state.dialogs.read.wants_file = true;
        }
        if busy {
            ui.spinner();
        }
    });
    let Some(mut photo) = state.dialogs.read.photo.take() else {
        note(
            ui,
            lang.t(
                "Gravez d'abord le test. Prenez-le en photo bien en face, chiffres en bas et à gauche, sans flash.",
                "Burn the test first. Take its photo from the front, numbers at the bottom and at the left, without flash.",
            ),
        );
        return;
    };
    if photo.found {
        note(
            ui,
            lang.t(
                "Carrés trouvés. Vérifiez : chaque coin bleu doit être au milieu d'un carré d'angle.",
                "Squares found. Check that each blue corner is in the middle of a corner square.",
            ),
        );
    } else {
        warn(
            ui,
            lang.t(
                "Je ne trouve pas les carrés. Glissez les 4 coins bleus au milieu des carrés d'angle.",
                "The squares were not found. Drag the 4 blue corners to the middle of the corner squares.",
            ),
        );
    }
    picture(ui, state, &mut photo, &test);
    let f = &mut state.dialogs.read;
    if test.cut {
        note(
            ui,
            lang.t(
                "Cliquez sur le carré qui se détache tout seul, le plus à gauche et le plus haut possible : c'est le moins brûlé.",
                "Click the square that falls by itself, as far left and up as possible: it is the least burnt.",
            ),
        );
    } else {
        ui.horizontal(|ui| {
            ui.label(lang.t("Pour graver :", "To engrave:"));
            let before = f.goal;
            let (text, photos) = (
                lang.t("Textes et formes", "Text and shapes"),
                lang.t("Photos", "Photos"),
            );
            ui.selectable_value(&mut f.goal, Goal::Fill, text);
            ui.selectable_value(&mut f.goal, Goal::Photo, photos);
            if f.goal != before {
                f.chosen = choose(&photo.cells, f.goal);
            }
        });
    }
    let chosen = f.chosen.and_then(|i| photo.cells.get(i)).copied();
    let goal = f.goal;
    state.dialogs.read.photo = Some(photo);
    if test.cut {
        form("read").show(ui, |ui| {
            let name = lang.t("Épaisseur de la plaque", "Sheet thickness");
            let unit = state.unit();
            row(ui, name, |ui| {
                length(ui, unit, &mut state.settings.sheet_mm, 0.1..=100.0, name);
                ui.weak(unit.name());
            });
        });
    }
    let Some(cell) = chosen else {
        if !test.cut {
            warn(
                ui,
                lang.t(
                    "Rien de lisible : placez les coins, ou cliquez sur le carré que vous préférez.",
                    "Nothing to read: place the corners, or click the square you prefer.",
                ),
            );
        }
        return;
    };
    let material = state.settings.material.clone();
    let setting = quick::own_setting(
        state,
        w,
        material.clone().unwrap_or_default(),
        MaterialSetting {
            material: String::new(),
            name_fr: String::new(),
            name_en: String::new(),
            operation: if test.cut {
                Operation::Cut
            } else {
                Operation::Engrave
            },
            thickness_mm: test.cut.then_some(state.settings.sheet_mm),
            speed_mm_min: cell.speed_mm_min.round(),
            power_pct: cell.power_pct.round(),
            passes: test.passes,
            interval_mm: test.interval_mm,
            air_assist: test.air_assist,
        },
        !test.cut && goal == Goal::Photo,
    );
    ui.horizontal(|ui| {
        ui.label(lang.t("Meilleur réglage :", "Best setting:"));
        ui.strong(material_text(&setting, lang));
    });
    if material.is_none() {
        warn(
            ui,
            lang.t(
                "Choisissez le matériau pour l'enregistrer.",
                "Choose the material to save it.",
            ),
        );
    }
    let name = match lang {
        Lang::Fr => format!("Enregistrer et régler {}", state.layer),
        Lang::En => format!("Save and set {}", state.layer),
    };
    if strong_button(ui, material.is_some(), &name).clicked() {
        keep(state, w, setting);
    }
}

fn keep(state: &mut State, w: &mut Workspace, setting: MaterialSetting) {
    let same = |m: &MaterialSetting| {
        m.name_fr == setting.name_fr && m.thickness_mm == setting.thickness_mm
    };
    state.settings.materials.retain(|m| !same(m));
    state.settings.materials.insert(0, setting.clone());
    let layer = w.project.layer(state.layer).cloned();
    if let Some(layer) = layer.filter(|l| !l.is_guide_layer()) {
        let layer = layer_for_material(&layer, &setting);
        state.run(w, Command::UpdateLayer { layer });
    }
    let text = state.t(
        "Réglage enregistré. Il est proposé en premier pour ce matériau.",
        "Setting saved. It now comes first for this material.",
    );
    state.toast(Tone::Good, text);
    state.dialogs.close(Dialog::ReadTest);
}

/// The photo with its squares. The corners can be dragged, a square clicked.
fn picture(ui: &mut Ui, state: &mut State, photo: &mut Photo, test: &MaterialTest) {
    let size = photo.texture.resolution_vec2();
    let room = vec2(560.0, 340.0);
    let size = size * (room.x / size.x).min(room.y / size.y);
    let (area, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let painter = ui.painter_at(area);
    let whole = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter.image(photo.texture.id(), area, whole, Color32::WHITE);
    let to_screen = |p: Point| -> Pos2 {
        area.min + vec2(p.x as f32 * area.width(), p.y as f32 * area.height())
    };
    let f = &mut state.dialogs.read;
    if response.drag_started()
        && let Some(at) = ui.input(|i| i.pointer.press_origin())
    {
        let near = (0..4).min_by(|a, b| {
            let far = |i: &usize| to_screen(photo.corners[*i]).distance(at);
            far(a).total_cmp(&far(b))
        });
        f.dragged = near.filter(|i| to_screen(photo.corners[*i]).distance(at) < 40.0);
    }
    if let (Some(index), Some(at)) = (f.dragged, response.interact_pointer_pos()) {
        let p = (at - area.min) / area.size();
        photo.corners[index] = Point::new(
            f64::from(p.x.clamp(0.0, 1.0)),
            f64::from(p.y.clamp(0.0, 1.0)),
        );
        photo.found = true;
        photo.cells = measure(&photo.photo, &photo.corners, test);
        if !test.cut {
            f.chosen = choose(&photo.cells, f.goal);
        }
    }
    if response.drag_stopped() {
        f.dragged = None;
    }
    let centers: Vec<Pos2> = photo
        .cells
        .iter()
        .map(|c| to_screen(cb_cam::read_test::middle(&photo.corners, test, c)))
        .collect();
    let step = to_screen(photo.corners[0]).distance(to_screen(photo.corners[1]))
        / test.columns.saturating_sub(1).max(1) as f32;
    if response.clicked()
        && let Some(at) = response.interact_pointer_pos()
    {
        f.chosen = (0..centers.len())
            .min_by(|a, b| {
                centers[*a]
                    .distance(at)
                    .total_cmp(&centers[*b].distance(at))
            })
            .filter(|i| centers[*i].distance(at) < step);
    }
    let outline: Vec<Pos2> = photo.corners.iter().map(|c| to_screen(*c)).collect();
    painter.add(egui::Shape::closed_line(
        outline.clone(),
        Stroke::new(1.0, theme::CYAN_BRIGHT),
    ));
    for p in outline {
        painter.circle(p, 7.0, theme::CYAN_BRIGHT, Stroke::new(1.5, Color32::WHITE));
    }
    if let Some(center) = f.chosen.and_then(|i| centers.get(i)) {
        let side = step * (test.cell_mm / (test.cell_mm + test.gap_mm)) as f32 + 8.0;
        let r = egui::Rect::from_center_size(*center, vec2(side, side));
        painter.rect_stroke(r, 3.0, Stroke::new(3.0, theme::GREEN), StrokeKind::Middle);
    }
}
