//! Leftover pieces of sheet, to use them before a new one.

use crate::actions::Dialog;
use crate::i18n::Lang;
use crate::jobs::Background;
use crate::machine_panels::note;
use crate::making::warn;
use crate::quick;
use crate::settings::Unit;
use crate::state::{State, Tone};
use crate::widgets::{form, length, row, strong_button};
use cb_core::kurbo::Rect;
use cb_core::nest::{NestOptions, Nesting, nest};
use cb_core::{Command, CommandError, LayerId, NewShape};
use cb_mcp::Workspace;
use eframe::egui::{self, ScrollArea, Ui};
use serde::{Deserialize, Serialize};

/// Narrower pieces are not worth keeping.
const SMALLEST_MM: f64 = 20.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offcut {
    pub material: String,
    pub thickness_mm: f64,
    pub width_mm: f64,
    pub height_mm: f64,
    #[serde(default)]
    pub date: String,
}

type Placed = (u64, usize, Result<Nesting, CommandError>);

pub struct StockForm {
    width_mm: f64,
    height_mm: f64,
    task: Background<Placed>,
}

impl Default for StockForm {
    fn default() -> Self {
        Self {
            width_mm: 200.0,
            height_mm: 100.0,
            task: Background::default(),
        }
    }
}

impl StockForm {
    pub fn is_busy(&self) -> bool {
        self.task.is_busy()
    }
}

/// Largest rectangle left on a sheet once `used` is cut out of it.
pub fn leftover(sheet: Rect, used: Rect, gap: f64) -> Option<(f64, f64)> {
    let used = used.inflate(gap, gap).intersect(sheet);
    [
        (used.x0 - sheet.x0, sheet.height()),
        (sheet.x1 - used.x1, sheet.height()),
        (sheet.width(), used.y0 - sheet.y0),
        (sheet.width(), sheet.y1 - used.y1),
    ]
    .into_iter()
    .filter(|(w, h)| w.min(*h) >= SMALLEST_MM)
    .max_by(|a, b| (a.0 * a.1).total_cmp(&(b.0 * b.1)))
}

/// The smallest piece that the drawing fits in, turned if needed.
fn best(list: &[Offcut], keep: impl Fn(&Offcut) -> bool, size: (f64, f64)) -> Option<usize> {
    let fits = |o: &Offcut| {
        let (w, h) = (o.width_mm, o.height_mm);
        (size.0 <= w && size.1 <= h) || (size.1 <= w && size.0 <= h)
    };
    (0..list.len())
        .filter(|i| keep(&list[*i]) && fits(&list[*i]))
        .min_by(|a, b| {
            let area = |i: &usize| list[*i].width_mm * list[*i].height_mm;
            area(a).total_cmp(&area(b))
        })
}

fn size_text(o: &Offcut, unit: Unit) -> String {
    let show = |v: f64| format!("{:.*}", unit.decimals().min(1), unit.show(v));
    format!(
        "{} × {} {}",
        show(o.width_mm),
        show(o.height_mm),
        unit.name()
    )
}

pub fn window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    ui.set_width(440.0);
    quick::material_menu(ui, state, w);
    let name = lang.t("Épaisseur de la plaque", "Sheet thickness");
    form("stock-sheet").show(ui, |ui| {
        row(ui, name, |ui| {
            length(ui, unit, &mut state.settings.sheet_mm, 0.1..=100.0, name);
            ui.weak(unit.name());
        });
    });
    let material = state.settings.material.clone().unwrap_or_default();
    let thickness = state.settings.sheet_mm;
    let same = |o: &Offcut| {
        o.material == material && (o.thickness_mm - thickness).abs() <= 0.1 * thickness.max(1.0)
    };
    let drawing = w.project.bounds(&state.selection);
    let advised = drawing.and_then(|b| {
        best(
            &state.settings.offcuts,
            same,
            (b.width() + 4.0, b.height() + 4.0),
        )
    });
    ui.separator();
    let count = state.settings.offcuts.iter().filter(|o| same(o)).count();
    if count == 0 {
        note(
            ui,
            lang.t(
                "Aucune chute de ce matériau et de cette épaisseur.",
                "No leftover of this material and thickness.",
            ),
        );
    }
    let busy = state.dialogs.stock.is_busy();
    let (mut remove, mut fill) = (None, None);
    ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
        for (index, o) in state.settings.offcuts.iter().enumerate() {
            if !same(o) {
                continue;
            }
            ui.push_id(index, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(size_text(o, unit));
                    ui.weak(&o.date);
                    if advised == Some(index) {
                        let text = lang.t("la plus juste", "the best fit");
                        ui.colored_label(crate::theme::GREEN, text);
                    }
                });
                ui.horizontal(|ui| {
                    let hint = lang.t(
                        "Range le dessin dans cette chute, posée dans le coin de l'origine",
                        "Packs the drawing in this piece, placed in the corner of the origin",
                    );
                    let button = egui::Button::new(lang.t("Ranger dedans", "Pack in it"));
                    let can = !busy && drawing.is_some();
                    if ui.add_enabled(can, button).on_hover_text(hint).clicked() {
                        fill = Some(index);
                    }
                    if ui.button(lang.t("Utilisée", "Used up")).clicked() {
                        remove = Some(index);
                    }
                });
            });
            ui.separator();
        }
    });
    if busy {
        ui.spinner();
    }
    if let Some(index) = remove {
        state.settings.offcuts.remove(index);
    }
    if let Some(index) = fill {
        pack(ui, state, w, index);
    }
    ui.strong(lang.t("Ajouter une chute", "Add a leftover"));
    let f = &mut state.dialogs.stock;
    ui.horizontal(|ui| {
        let (x, y) = (lang.t("Largeur", "Width"), lang.t("Hauteur", "Height"));
        length(ui, unit, &mut f.width_mm, 5.0..=5000.0, x);
        ui.label("×");
        length(ui, unit, &mut f.height_mm, 5.0..=5000.0, y);
        ui.weak(unit.name());
    });
    let left = drawing.and_then(|used| leftover(w.project.bed.rect(), used, 3.0));
    if let Some((width, height)) = left {
        let label = lang.t(
            "Mesurer ce qui restera après ce dessin",
            "Measure what this drawing leaves",
        );
        let hint = lang.t(
            "Pour une plaque aussi grande que le plateau",
            "For a sheet as large as the bed",
        );
        if ui.button(label).on_hover_text(hint).clicked() {
            (f.width_mm, f.height_mm) = (width.floor(), height.floor());
        }
    }
    let size = (f.width_mm, f.height_mm);
    let ready = !material.is_empty();
    if !ready {
        warn(
            ui,
            lang.t(
                "Choisissez d'abord le matériau.",
                "Choose the material first.",
            ),
        );
    }
    if strong_button(
        ui,
        ready,
        lang.t("Garder cette chute", "Keep this leftover"),
    )
    .clicked()
    {
        let (date, _) = crate::clock::date_and_time();
        state.settings.offcuts.push(Offcut {
            material,
            thickness_mm: thickness,
            width_mm: size.0,
            height_mm: size.1,
            date,
        });
        let text = lang.t("Chute enregistrée", "Leftover saved");
        state.toast(Tone::Good, text);
    }
}

fn pack(ui: &Ui, state: &mut State, w: &Workspace, index: usize) {
    let Some(o) = state.settings.offcuts.get(index) else {
        return;
    };
    let mut project = w.project.clone();
    // The piece lies in the corner of the bed.
    project.bed.width_mm = o.width_mm;
    project.bed.height_mm = o.height_mm;
    let revision = w.registry.revision();
    let ids = state.selection.clone();
    state.dialogs.stock.task.start(ui.ctx(), move || {
        let options = NestOptions {
            margin_mm: 2.0,
            ..NestOptions::default()
        };
        (revision, index, nest(&project, &ids, &options))
    });
}

/// Takes the arrangement, if it is ready.
pub fn receive(state: &mut State, w: &mut Workspace) {
    let Some((revision, index, result)) = state.dialogs.stock.task.poll() else {
        return;
    };
    let nesting = match result {
        Ok(nesting) => nesting,
        Err(e) => return state.problem(&e),
    };
    let Some(o) = state.settings.offcuts.get(index).cloned() else {
        return;
    };
    if revision != w.registry.revision() {
        let text = state.t(
            "Le projet a changé pendant le calcul. Recommencez.",
            "The project changed meanwhile. Start again.",
        );
        return state.toast(Tone::Bad, text);
    }
    if nesting.outside > 0 {
        let (out, parts) = (nesting.outside, nesting.parts);
        let text = match state.lang() {
            Lang::Fr => {
                format!("Cette chute est trop petite : {out} pièces sur {parts} dépassent.")
            }
            Lang::En => format!("This piece is too small: {out} of {parts} parts do not fit."),
        };
        return state.toast(Tone::Bad, text);
    }
    // Its outline shows on a guide layer, which is never burnt.
    let mut outline = NewShape::rect(LayerId::Guide1, 0.0, 0.0, o.width_mm, o.height_mm);
    outline.name = state.t("Chute", "Leftover").into();
    let command = Command::Batch {
        commands: vec![nesting.command, Command::add(outline)],
    };
    if state.run(w, command).is_some() {
        state.dialogs.close(Dialog::Stock);
        let text = state.t(
            "Rangé. Posez la chute dans le coin de l'origine, sur le cadre en pointillés.",
            "Packed. Put the piece in the corner of the origin, on the dashed frame.",
        );
        state.toast(Tone::Good, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_leftover_is_found() {
        let sheet = Rect::new(0.0, 0.0, 300.0, 200.0);
        let used = Rect::new(0.0, 0.0, 100.0, 180.0);
        assert_eq!(leftover(sheet, used, 0.0), Some((200.0, 200.0)));
        assert_eq!(leftover(sheet, sheet, 3.0), None);
        let low = Rect::new(10.0, 0.0, 290.0, 60.0);
        assert_eq!(leftover(sheet, low, 0.0), Some((300.0, 140.0)));
    }

    #[test]
    fn the_smallest_piece_that_fits_is_advised() {
        let piece = |width_mm, height_mm| Offcut {
            material: "plywood".into(),
            thickness_mm: 3.0,
            width_mm,
            height_mm,
            date: String::new(),
        };
        let list = [piece(300.0, 200.0), piece(60.0, 120.0), piece(90.0, 40.0)];
        assert_eq!(best(&list, |_| true, (100.0, 50.0)), Some(1));
        assert_eq!(best(&list, |_| true, (250.0, 250.0)), None);
    }
}
