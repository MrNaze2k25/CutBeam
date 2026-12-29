//! The windows that go beyond the bed: a large drawing in several parts, and a
//! template to engrave blank pieces.

use crate::actions::Dialog;
use crate::i18n::{Explain, Lang};
use crate::jobs::Background;
use crate::making::{note, page, warn};
use crate::models::{is_used, known, layer_commands, layers};
use crate::state::{State, Tone};
use crate::theme;
use crate::widgets::{form, layer_combo, length, row, strong_button, whole};
use cb_controller::Operation;
use cb_core::geom::flatten;
use cb_core::jig::{self, Jig, JigError, JigOptions};
use cb_core::kurbo::Rect;
use cb_core::tiles::{Assembly, TileError, TileOptions, Tiling, cut_up, plan, tile_name};
use cb_core::{Command, CutLayer, CutMode, LayerId, ShapeId};
use cb_mcp::{Workspace, workspace::layer_for_material};
use eframe::egui::{self, Color32, FontId, Stroke, StrokeKind, Ui};

/// Room left around a part. A machine without limit switches needs some.
const MARGIN_MM: f64 = 2.0;
/// Points drawn in the small view.
const MAX_DRAWN: usize = 60_000;

type Parts = Result<(Command, Tiling), TileError>;

/// The plan in the window, with the drawing and the options it is about.
struct Shown {
    revision: u64,
    selection: Vec<ShapeId>,
    options: TileOptions,
    tiling: Result<Tiling, TileError>,
}

pub struct TileForm {
    pub assembly: Assembly,
    pub width_mm: f64,
    pub height_mm: f64,
    /// Project revision when the work began, then its result.
    task: Background<(u64, Assembly, Parts)>,
    shown: Option<Shown>,
}

impl Default for TileForm {
    fn default() -> Self {
        Self {
            assembly: Assembly::MoveSheet,
            width_mm: 100.0,
            height_mm: 100.0,
            task: Background::default(),
            shown: None,
        }
    }
}

impl TileForm {
    pub fn is_busy(&self) -> bool {
        self.task.is_busy()
    }
}

impl Explain for TileError {
    fn explain(&self, lang: Lang) -> String {
        match (lang, self) {
            (Lang::En, e) => e.to_string(),
            (Lang::Fr, Self::Nothing) => "Aucun dessin à découper en morceaux.".into(),
            (Lang::Fr, Self::AlreadyFits) => {
                "Le dessin tient déjà en un seul morceau : rien à faire.".into()
            }
            (Lang::Fr, Self::TooSmall) => "Les morceaux sont trop petits.".into(),
            (Lang::Fr, Self::TooMany) => "Trop de morceaux : agrandissez-les.".into(),
        }
    }
}

/// Parts as large as the bed allows.
pub fn prepare(state: &mut State, w: &Workspace) {
    let f = &mut state.dialogs.tiles;
    f.width_mm = (w.project.bed.width_mm - 2.0 * MARGIN_MM).max(10.0);
    f.height_mm = (w.project.bed.height_mm - 2.0 * MARGIN_MM).max(10.0);
    f.shown = None;
}

/// Free layer for thin marks, with a light engraving.
fn mark_layer(state: &State, w: &Workspace) -> Option<CutLayer> {
    let name = state.t("Repères", "Marks");
    let free = |l: &&CutLayer| !l.id.is_guide_layer() && (l.name == name || !is_used(w, l.id));
    let layer = w.project.layers.iter().find(free)?;
    let material = state.settings.material.as_deref();
    let mut new = match known(state, w, material, Operation::Engrave) {
        Some(m) => layer_for_material(layer, m),
        // Never enough to go through.
        None => CutLayer {
            max_power_pct: 20.0,
            ..layer.clone()
        },
    };
    new.name = name.into();
    new.mode = CutMode::Line;
    new.passes = 1;
    new.output_enabled = true;
    new.visible = true;
    Some(new)
}

pub fn tiles_window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    ui.set_width(480.0);
    let bed = &w.project.bed;
    let (most_x, most_y) = (bed.width_mm.max(10.0), bed.height_mm.max(10.0));
    let f = &mut state.dialogs.tiles;
    for (assembly, fr, en) in [
        (
            Assembly::MoveSheet,
            "Une seule planche, que je décale",
            "A single sheet, that I move",
        ),
        (
            Assembly::Straight,
            "Plusieurs plaques, collées bord à bord",
            "Several plates, glued edge to edge",
        ),
        (
            Assembly::Puzzle,
            "Plusieurs plaques, emboîtées comme un puzzle",
            "Several plates, locked like a puzzle",
        ),
    ] {
        ui.radio_value(&mut f.assembly, assembly, lang.t(fr, en));
    }
    form("tiles").show(ui, |ui| {
        let name = lang.t("Taille maximale d'un morceau", "Largest part");
        row(ui, name, |ui| {
            let (x, y) = (lang.t("Largeur", "Width"), lang.t("Hauteur", "Height"));
            length(ui, unit, &mut f.width_mm, 10.0..=most_x, x);
            ui.label("×");
            length(ui, unit, &mut f.height_mm, 10.0..=most_y, y);
            ui.weak(unit.name());
        });
    });
    let (assembly, size) = (f.assembly, (f.width_mm, f.height_mm));
    let marks = mark_layer(state, w);
    let (cut, _) = layers(w);
    let layer = match assembly {
        Assembly::MoveSheet => marks.as_ref().map_or(LayerId::DEFAULT, |l| l.id),
        _ => cut,
    };
    let options = TileOptions {
        assembly,
        width_mm: size.0,
        height_mm: size.1,
        layer,
        page_name: lang.t("Morceau", "Part").into(),
    };
    let revision = w.registry.revision();
    let selection = state.selection.clone();
    let f = &mut state.dialogs.tiles;
    let fresh = f.shown.as_ref().is_some_and(|s| {
        s.revision == revision && s.selection == selection && s.options == options
    });
    if !fresh {
        let tiling = plan(&w.project, &selection, &options);
        f.shown = Some(Shown {
            revision,
            selection: selection.clone(),
            options: options.clone(),
            tiling,
        });
    }
    let tiling = match f.shown.as_ref().map(|s| &s.tiling) {
        Some(Ok(tiling)) => tiling.clone(),
        Some(Err(e)) => {
            warn(ui, &e.explain(lang));
            strong_button(ui, false, lang.t("Créer les pages", "Create the pages"));
            return;
        }
        None => return,
    };
    view(ui, state, w, &tiling, assembly);
    let show = |mm: f64| {
        format!(
            "{:.*} {}",
            unit.decimals().min(1),
            unit.show(mm),
            unit.name()
        )
    };
    let count = tiling.cells.len();
    ui.label(match lang {
        Lang::Fr => format!(
            "{count} morceaux ({} × {}) de {} × {}. Une page par morceau.",
            tiling.columns,
            tiling.rows,
            show(tiling.step.x),
            show(tiling.step.y)
        ),
        Lang::En => format!(
            "{count} parts ({} × {}) of {} × {}. One page each.",
            tiling.columns,
            tiling.rows,
            show(tiling.step.x),
            show(tiling.step.y)
        ),
    });
    if assembly == Assembly::MoveSheet {
        note(
            ui,
            lang.t(
                "Chaque page grave de petites croix. Sur la page suivante, les mêmes croix sont en pointillés : décalez la planche, puis amenez la tête dessus avec « Placer la tête laser » pour vérifier. Ne coupez pas le courant entre deux pages.",
                "Each page engraves small crosses. The next page shows the same crosses dashed: move the sheet, then bring the head over them with “Move the laser head here” to check. Keep the machine on between two pages.",
            ),
        );
    } else {
        note(
            ui,
            lang.t(
                "Une plaque neuve par page. Les bords à assembler sont ajoutés à la découpe.",
                "A new plate for each page. The edges to join are added to the cut.",
            ),
        );
    }
    if tiling.inner_crosses > 0 {
        let n = tiling.inner_crosses;
        warn(
            ui,
            &match lang {
                Lang::Fr => format!(
                    "{n} croix tombent sur le dessin et se verront. Avec une seule rangée, elles restent à côté."
                ),
                Lang::En => format!(
                    "{n} crosses fall on the drawing and will show. With a single row, they stay beside it."
                ),
            },
        );
    }
    if tiling.loose_joints > 0 {
        let n = tiling.loose_joints;
        warn(
            ui,
            &match lang {
                Lang::Fr => format!("{n} joints sans tenon : pas assez de bois à cet endroit."),
                Lang::En => format!("{n} joints without a tab: not enough wood there."),
            },
        );
    }
    let tabs = w.project.shapes().iter().any(|s| {
        (selection.is_empty() || selection.contains(&s.id))
            && s.leaves().iter().any(|l| !l.shape.tabs.is_empty())
    });
    if tabs {
        let text = lang.t(
            "Les attaches ne sont pas reprises : remettez-les sur les nouvelles pages.",
            "Tabs are not kept: put them again on the new pages.",
        );
        warn(ui, text);
    }
    let busy = state.dialogs.tiles.is_busy();
    let mut go = false;
    ui.horizontal(|ui| {
        go = strong_button(ui, !busy, lang.t("Créer les pages", "Create the pages")).clicked();
        if busy {
            ui.spinner();
        }
    });
    if !go {
        return;
    }
    // Only the layer that is added; the others keep their settings.
    let set = match assembly {
        Assembly::MoveSheet => marks.map(|layer| vec![Command::UpdateLayer { layer }]),
        _ => Some(layer_commands(state, w, cut, cut)),
    };
    let project = w.project.clone();
    state.dialogs.tiles.task.start(ui.ctx(), move || {
        let made = cut_up(&project, &selection, &options).map(|(command, tiling)| {
            let mut commands = set.unwrap_or_default();
            commands.push(command);
            (Command::Batch { commands }, tiling)
        });
        (revision, assembly, made)
    });
}

/// Outlines of the drawing, thinned out when there are too many points.
fn drawing(
    painter: &egui::Painter,
    state: &State,
    w: &Workspace,
    place: &dyn Fn(f64, f64) -> egui::Pos2,
) {
    let mut left = MAX_DRAWN;
    for shape in w.project.shapes() {
        let chosen = state.selection.is_empty() || state.selection.contains(&shape.id);
        let Some(drawn) = state.scene.get(shape.id).filter(|_| chosen) else {
            continue;
        };
        for part in &drawn.parts {
            let color = w
                .project
                .layer(part.layer)
                .map_or(Color32::DARK_GRAY, |l| theme::rgb(l.color));
            for line in &part.lines {
                let step = (line.points.len() / 400).max(1);
                left = left.saturating_sub(line.points.len() / step);
                if left == 0 {
                    return;
                }
                let points = line.points.iter().step_by(step);
                let points: Vec<egui::Pos2> = points.map(|p| place(p.x, p.y)).collect();
                let stroke = Stroke::new(1.0, color);
                painter.add(if line.closed {
                    egui::Shape::closed_line(points, stroke)
                } else {
                    egui::Shape::line(points, stroke)
                });
            }
        }
    }
}

fn view(ui: &mut Ui, state: &State, w: &Workspace, tiling: &Tiling, assembly: Assembly) {
    let Some(all) = tiling.cells.iter().copied().reduce(|a, b| a.union(b)) else {
        return;
    };
    let height = (ui.ctx().content_rect().height() - 480.0).clamp(120.0, 230.0);
    let (painter, _, place) = page(ui, height, all.inflate(4.0, 4.0));
    drawing(&painter, state, w, &place);
    let on_screen = |r: &Rect| egui::Rect::from_two_pos(place(r.x0, r.y0), place(r.x1, r.y1));
    let line = Stroke::new(1.4, theme::RED);
    for (i, cell) in tiling.cells.iter().enumerate() {
        let area = on_screen(cell);
        if assembly == Assembly::MoveSheet {
            painter.rect_stroke(area, 0.0, line, StrokeKind::Middle);
        }
        let name = tile_name(i % tiling.columns, i / tiling.columns);
        let size = (area.height() * 0.3).clamp(9.0, 22.0);
        painter.text(
            area.center(),
            egui::Align2::CENTER_CENTER,
            name,
            FontId::proportional(size),
            theme::RED.gamma_multiply(0.8),
        );
    }
    for joint in flatten(&tiling.joints, 0.05) {
        let points = joint.points.iter().map(|p| place(p.x, p.y)).collect();
        painter.add(egui::Shape::line(points, line));
    }
}

/// Takes the parts, if they are ready.
pub fn receive(state: &mut State, w: &mut Workspace) {
    let Some((revision, assembly, made)) = state.dialogs.tiles.task.poll() else {
        return;
    };
    let (command, tiling) = match made {
        Ok(made) => made,
        Err(e) => return state.problem(&e),
    };
    if revision != w.registry.revision() {
        let text = state.t(
            "Le projet a changé pendant le calcul. Recommencez.",
            "The project changed meanwhile. Start again.",
        );
        return state.toast(Tone::Bad, text);
    }
    if state.run(w, command).is_none() {
        return;
    }
    state.dialogs.close(Dialog::Tiles);
    state.selection.clear();
    state.zoom_to_fit = true;
    let count = tiling.cells.len();
    let (fr, en) = if assembly == Assembly::MoveSheet {
        (
            "Gravez chaque page, en décalant la planche vers la gauche après chacune.",
            "Burn each page, and move the sheet to the left after each one.",
        )
    } else {
        (
            "Changez de plaque à chaque page.",
            "Change the plate for each page.",
        )
    };
    let text = match state.lang() {
        Lang::Fr => format!("{count} morceaux, voir les pages. {fr}"),
        Lang::En => format!("{count} parts, see the pages. {en}"),
    };
    state.toast(Tone::Good, text);
}

pub struct JigForm {
    pub options: JigOptions,
    /// Layer chosen by the user. `None` lets CutBeam choose.
    cut: Option<LayerId>,
}

impl Default for JigForm {
    fn default() -> Self {
        Self {
            options: JigOptions {
                columns: 10,
                rows: 10,
                gap_mm: 10.0,
                margin_mm: 5.0,
                play_mm: 0.3,
                notch: true,
                cut: LayerId::DEFAULT,
                hole_page: String::new(),
                piece_page: String::new(),
            },
            cut: None,
        }
    }
}

impl Explain for JigError {
    fn explain(&self, lang: Lang) -> String {
        match (lang, self) {
            (Lang::En, e) => e.to_string(),
            (Lang::Fr, Self::NothingSelected) => {
                "Sélectionnez une pièce : son contour et sa gravure.".into()
            }
            (Lang::Fr, Self::NoOutline) => {
                "Dessinez d'abord le contour de la pièce, autour de sa gravure, puis sélectionnez tout."
                    .into()
            }
            (Lang::Fr, Self::TooLarge) => "Cette pièce est plus grande que le plateau.".into(),
            (Lang::Fr, Self::BadValue(name)) => format!("Valeur invalide : {name}."),
        }
    }
}

/// Free layer that cuts cardboard, when the machine has values for it.
fn card_layer(state: &State, w: &Workspace) -> Option<CutLayer> {
    let layer = w
        .project
        .layers
        .iter()
        .find(|l| !l.id.is_guide_layer() && !is_used(w, l.id))?;
    let card = known(state, w, Some("cardboard"), Operation::Cut);
    let mut new = card.map_or(layer.clone(), |m| layer_for_material(layer, m));
    new.mode = CutMode::Line;
    new.name = state.t("Gabarit", "Template").into();
    new.output_enabled = true;
    new.visible = true;
    Some(new)
}

pub fn jig_window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    ui.set_width(460.0);
    note(
        ui,
        lang.t(
            "Pour graver des pièces déjà faites, toujours au bon endroit : un carton découpé les tient en place.",
            "To engrave ready-made pieces, always at the right place: a cut cardboard holds them.",
        ),
    );
    let free = card_layer(state, w);
    let has_values = known(state, w, Some("cardboard"), Operation::Cut).is_some();
    let f = &mut state.dialogs.jig;
    let automatic = free.as_ref().map_or(LayerId::DEFAULT, |l| l.id);
    let mut cut = f.cut.unwrap_or(automatic);
    let o = &mut f.options;
    form("jig").show(ui, |ui| {
        row(ui, lang.t("Pièces au plus", "Pieces at most"), |ui| {
            whole(ui, &mut o.columns, 1..=100, lang.t("Colonnes", "Columns"));
            ui.label("×");
            whole(ui, &mut o.rows, 1..=100, lang.t("Lignes", "Rows"));
        });
        for (value, range, fr, en) in [
            (
                &mut o.play_mm,
                0.0..=5.0,
                "Jeu autour d'une pièce",
                "Play around a piece",
            ),
            (
                &mut o.gap_mm,
                0.0..=100.0,
                "Espace entre les trous",
                "Gap between the holes",
            ),
            (
                &mut o.margin_mm,
                0.0..=100.0,
                "Marge du plateau",
                "Bed margin",
            ),
        ] {
            let name = lang.t(fr, en);
            row(ui, name, |ui| {
                length(ui, unit, value, range, name);
                ui.weak(unit.name());
            });
        }
        row(ui, lang.t("Calque des trous", "Layer of the holes"), |ui| {
            if layer_combo(ui, "jig-layer", &mut cut) {
                f.cut = Some(cut);
            }
        });
    });
    let label = lang.t(
        "Encoche pour sortir la pièce avec le doigt",
        "Notch to take the piece out with a finger",
    );
    ui.checkbox(&mut o.notch, label);
    o.cut = cut;
    o.hole_page = lang.t("Gabarit", "Template").into();
    o.piece_page = lang.t("Pièces", "Pieces").into();
    let made = match jig::make(&w.project, &state.selection, o) {
        Ok(made) => made,
        Err(e) => {
            warn(ui, &e.explain(lang));
            strong_button(ui, false, lang.t("Créer", "Create"));
            return;
        }
    };
    jig_view(ui, w, &made);
    let count = made.columns * made.rows;
    ui.label(match lang {
        Lang::Fr => format!(
            "{count} pièces à la fois ({} × {}).",
            made.columns, made.rows
        ),
        Lang::En => format!("{count} pieces at once ({} × {}).", made.columns, made.rows),
    });
    if made.engravings == 0 {
        let text = lang.t(
            "Rien à graver dans la pièce : sélectionnez aussi son texte ou son image, sur un autre calque que le contour.",
            "Nothing to engrave in the piece: select its text or its picture too, on another layer than the outline.",
        );
        warn(ui, text);
    }
    if !has_values {
        let text = lang.t(
            "Pas de réglage connu pour couper le carton : réglez le calque des trous avant de lancer.",
            "No known values to cut cardboard: set the layer of the holes before you start.",
        );
        warn(ui, text);
    }
    note(
        ui,
        lang.t(
            "1. Fixez un carton sur le plateau et lancez la page Gabarit. 2. Sortez les morceaux, ne bougez plus le carton. 3. Posez les pièces et lancez la page Pièces, autant de fois que vous voulez.",
            "1. Fix a cardboard on the bed and run the Template page. 2. Take the cut parts out and leave the cardboard there. 3. Put the pieces in and run the Pieces page, as many times as you like.",
        ),
    );
    if !strong_button(ui, true, lang.t("Créer", "Create")).clicked() {
        return;
    }
    let mut commands = Vec::new();
    if let Some(layer) = free.filter(|l| l.id == cut) {
        commands.push(Command::UpdateLayer { layer });
    }
    commands.push(made.command);
    if state.run(w, Command::Batch { commands }).is_some() {
        state.selection.clear();
        state.zoom_to_fit = true;
        state.dialogs.close(Dialog::Jig);
    }
}

fn jig_view(ui: &mut Ui, w: &Workspace, made: &Jig) {
    let height = (ui.ctx().content_rect().height() - 520.0).clamp(110.0, 210.0);
    let (painter, _, place) = page(ui, height, w.project.bed.rect());
    let line = Stroke::new(1.3, theme::RED);
    for hole in made.holes.contours() {
        let points = hole.points.iter().map(|p| place(p.x, p.y)).collect();
        painter.add(egui::Shape::closed_line(points, line));
    }
    let Command::Batch { commands } = &made.command else {
        return;
    };
    let pieces = commands.iter().rev().find_map(|c| match c {
        Command::AddShapes { shapes } => Some(shapes),
        _ => None,
    });
    let mut left = MAX_DRAWN;
    for shape in pieces.into_iter().flatten() {
        let path = cb_core::kurbo::Affine::new(shape.transform) * shape.kind.local_path();
        let color = if shape.layer.is_guide_layer() {
            Color32::from_gray(170)
        } else {
            theme::CYAN
        };
        for l in flatten(&path, 0.1) {
            left = left.saturating_sub(l.points.len());
            if left == 0 {
                return;
            }
            let points = l.points.iter().map(|p| place(p.x, p.y)).collect();
            painter.add(if l.closed {
                egui::Shape::closed_line(points, Stroke::new(1.0, color))
            } else {
                egui::Shape::line(points, Stroke::new(1.0, color))
            });
        }
    }
}
