//! Objects ready to make, and the same object made many times.

use crate::actions::Dialog;
use crate::dialogs::finish;
use crate::i18n::{Explain, Lang};
use crate::jobs::Background;
use crate::machine_panels::note;
use crate::making::{page, warn};
use crate::photo::PhotoForm;
use crate::quick;
use crate::state::{State, Tone};
use crate::surface::Surface;
use crate::theme;
use crate::widgets::{call_it, combo, form, length, row, strong_button, whole};
use cb_controller::{MaterialSetting, Operation};
use cb_core::geom::flatten;
use cb_core::kurbo::{Affine, Rect};
use cb_core::shape::Shape;
use cb_core::template::{Model, TemplateError, TemplateOptions, build, thicken_borders};
use cb_core::{Command, CutMode, FontBook, LayerId, NewShape, ShapeKind, TextShape};
use cb_io::series::{self, Series, SeriesError, SeriesOptions};
use cb_mcp::{Workspace, workspace::layer_for_material};
use eframe::egui::{self, Stroke, TextEdit, Ui};
use std::path::PathBuf;

pub struct ModelForm {
    pub options: TemplateOptions,
}

impl Default for ModelForm {
    fn default() -> Self {
        Self {
            options: TemplateOptions::new(Model::Sign, LayerId::DEFAULT, LayerId::Cut(1)),
        }
    }
}

fn model_name(model: Model, lang: Lang) -> &'static str {
    match model {
        Model::Sign => lang.t("Pancarte", "Sign"),
        Model::KeyRing => lang.t("Porte-clés", "Key ring"),
        Model::Coaster => lang.t("Dessous de verre", "Coaster"),
        Model::GiftTag => lang.t("Étiquette cadeau", "Gift tag"),
        Model::Medal => lang.t("Médaille", "Medal"),
        Model::Bookmark => lang.t("Marque-page", "Bookmark"),
        Model::HouseNumber => lang.t("Numéro de maison", "House number"),
        Model::PetTag => lang.t("Médaille d'animal", "Pet tag"),
    }
}

/// Texts shown until the user writes others.
fn sample(model: Model, lang: Lang) -> (&'static str, &'static str) {
    match model {
        Model::Sign => (
            lang.t("Bienvenue", "Welcome"),
            lang.t("chez nous", "to our home"),
        ),
        Model::KeyRing => ("Maison", ""),
        Model::Coaster => (lang.t("Santé !", "Cheers!"), "2026"),
        Model::GiftTag => (
            lang.t("Pour toi", "For you"),
            lang.t("avec amour", "with love"),
        ),
        Model::Medal => (
            lang.t("CHAMPION", "CHAMPION"),
            lang.t("PREMIÈRE PLACE", "FIRST PLACE"),
        ),
        Model::Bookmark => (lang.t("Encore une page", "One more page"), ""),
        Model::HouseNumber => ("12", lang.t("rue des Lilas", "Lilac Street")),
        Model::PetTag => ("Rex", "06 00 00 00 00"),
    }
}

impl Explain for TemplateError {
    fn explain(&self, lang: Lang) -> String {
        match (lang, self) {
            (_, Self::Text(e)) => e.explain(lang),
            (Lang::En, e) => e.to_string(),
            (Lang::Fr, Self::TooSmall) => "L'objet est trop petit.".into(),
            (Lang::Fr, Self::BadValue(name)) => format!("Valeur invalide : {name}."),
        }
    }
}

/// True when something is drawn on the layer.
pub fn is_used(w: &Workspace, id: LayerId) -> bool {
    let pages = w.project.pages.iter().flat_map(|p| &p.shapes);
    let mut leaves = pages.flat_map(|s| s.leaves());
    leaves.any(|l| l.shape.layer == id)
}

/// Values of the machine for a material, the nearest to the sheet in use.
pub fn known<'a>(
    state: &'a State,
    w: &'a Workspace,
    material: Option<&str>,
    operation: Operation,
) -> Option<&'a MaterialSetting> {
    let sheet = state.settings.sheet_mm;
    quick::settings(state, w)
        .filter(|m| Some(m.material.as_str()) == material)
        .filter(|m| m.operation == operation && !quick::is_for_photos(m))
        .min_by(|a, b| {
            let far = |t: Option<f64>| t.map_or(0.0, |t| (t - sheet).abs());
            far(a.thickness_mm).total_cmp(&far(b.thickness_mm))
        })
}

/// Layers for the cut and for the engraving: the ones in use when they have
/// the right mode, free ones otherwise.
pub fn layers(w: &Workspace) -> (LayerId, LayerId) {
    let used = |id: LayerId| is_used(w, id);
    // A picture there would be engraved with the power of a cut.
    let has_picture = |id: LayerId| {
        let pages = w.project.pages.iter().flat_map(|p| &p.shapes);
        let mut leaves = pages.flat_map(|s| s.leaves());
        leaves.any(|l| l.shape.layer == id && matches!(l.shape.kind, ShapeKind::Image(_)))
    };
    let pick = |mode: CutMode, not: Option<LayerId>| {
        let mut list = w
            .project
            .layers
            .iter()
            .filter(|l| !l.id.is_guide_layer() && Some(l.id) != not);
        list.find(|l| !used(l.id) || (l.mode == mode && l.is_burned() && !has_picture(l.id)))
            .map(|l| l.id)
    };
    let cut = pick(CutMode::Line, None).unwrap_or(LayerId::DEFAULT);
    let engrave = pick(CutMode::Fill, Some(cut)).unwrap_or(LayerId::Cut(1));
    (cut, engrave)
}

/// Modes of the two layers, with the values known for the material. A layer
/// that is already used keeps its own.
pub fn layer_commands(
    state: &State,
    w: &Workspace,
    cut: LayerId,
    engrave: LayerId,
) -> Vec<Command> {
    let material = state.settings.material.as_deref();
    let known = |operation| known(state, w, material, operation);
    let mut list = vec![(cut, CutMode::Line, Operation::Cut)];
    if engrave != cut {
        list.push((engrave, CutMode::Fill, Operation::Engrave));
    }
    list.into_iter()
        .filter(|(id, ..)| !is_used(w, *id))
        .filter_map(|(id, mode, operation)| {
            let layer = w.project.layer(id)?;
            let mut layer =
                known(operation).map_or(layer.clone(), |m| layer_for_material(layer, m));
            layer.mode = mode;
            layer.output_enabled = true;
            layer.visible = true;
            Some(Command::UpdateLayer { layer })
        })
        .collect()
}

/// Outlines of a text are only made once it is in a project.
fn with_outline(shape: &NewShape) -> Option<Shape> {
    let kind = match &shape.kind {
        ShapeKind::Text(t) => ShapeKind::Text(TextShape {
            outline: FontBook::system().outline(&t.spec, &t.spec.text).ok()?,
            spec: t.spec.clone(),
        }),
        other => other.clone(),
    };
    Some(Shape {
        id: cb_core::ShapeId(0),
        name: String::new(),
        layer: shape.layer,
        transform: shape.transform,
        kind,
        tabs: vec![],
    })
}

/// A small machine gets a small object.
fn fit_bed(o: &mut TemplateOptions, w: &Workspace) {
    let bed = &w.project.bed;
    let room = |size: f64| (size - 10.0).max(12.0);
    let scale = (room(bed.width_mm) / o.width_mm).min(room(bed.height_mm) / o.height_mm);
    if scale < 1.0 {
        (o.width_mm, o.height_mm) = (o.width_mm * scale, o.height_mm * scale);
    }
}

/// The first model must fit too.
pub fn prepare(state: &mut State, w: &Workspace) {
    fit_bed(&mut state.dialogs.models.options, w);
}

pub fn models_window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    ui.set_width(460.0);
    quick::material_menu(ui, state, w);
    let f = &mut state.dialogs.models;
    let o = &mut f.options;
    let mut model = o.model;
    ui.horizontal_wrapped(|ui| {
        for choice in Model::ALL {
            ui.selectable_value(&mut model, choice, model_name(choice, lang));
        }
    });
    if model != o.model {
        // The texts are kept, the sizes are the usual ones.
        let texts = (std::mem::take(&mut o.first), std::mem::take(&mut o.second));
        let font = std::mem::take(&mut o.font_family);
        *o = TemplateOptions::new(model, o.cut, o.engrave);
        (o.first, o.second, o.font_family) = (texts.0, texts.1, font);
        fit_bed(o, w);
    }
    let (first, second) = sample(o.model, lang);
    form("model").show(ui, |ui| {
        let name = lang.t("Texte", "Text");
        row(ui, name, |ui| {
            let field = TextEdit::singleline(&mut o.first)
                .hint_text(first)
                .char_limit(200)
                .desired_width(260.0);
            call_it(&ui.add(field), name);
        });
        if o.model.has_second_line() {
            let name = lang.t("Deuxième ligne", "Second line");
            row(ui, name, |ui| {
                let field = TextEdit::singleline(&mut o.second)
                    .hint_text(second)
                    .char_limit(200)
                    .desired_width(260.0);
                call_it(&ui.add(field), name);
            });
        }
        let name = lang.t("Police", "Font");
        row(ui, name, |ui| {
            combo(ui, "model-font", name, 180.0, o.font_family.clone(), |ui| {
                for family in FontBook::system().families() {
                    ui.selectable_value(&mut o.font_family, family.clone(), family);
                }
            });
            ui.checkbox(&mut o.bold, lang.t("Gras", "Bold"));
        });
        let name = lang.t("Taille", "Size");
        row(ui, name, |ui| {
            let (x, y) = (lang.t("Largeur", "Width"), lang.t("Hauteur", "Height"));
            length(ui, unit, &mut o.width_mm, 10.0..=5000.0, x);
            if !o.model.is_round() {
                ui.label("×");
                length(ui, unit, &mut o.height_mm, 10.0..=5000.0, y);
            }
            ui.weak(unit.name());
        });
        let name = lang.t("Trou", "Hole");
        row(ui, name, |ui| {
            length(ui, unit, &mut o.hole_mm, 0.0..=50.0, name);
            ui.weak(unit.name());
        });
    });
    ui.checkbox(&mut o.border, lang.t("Filet autour", "Line around"));
    (o.cut, o.engrave) = layers(w);
    let mut shown = o.clone();
    let blank = |text: &str| text.trim().is_empty();
    if blank(&shown.first) && blank(&shown.second) {
        (shown.first, shown.second) = (first.into(), second.into());
    }
    let shapes = match build(&shown) {
        Ok(shapes) => thicken_borders(shapes, &shown, 0.6),
        Err(e) => {
            warn(ui, &e.explain(lang));
            strong_button(ui, false, lang.t("Créer", "Create"));
            return;
        }
    };
    let surface = Surface::of(state.settings.material.as_deref());
    let (width, height) = (shown.width_mm, shown.height_mm);
    let height = if shown.model.is_round() {
        width
    } else {
        height
    };
    let view = Rect::from_center_size((0.0, 0.0), (width + 6.0, height + 6.0));
    let (painter, _, place) = page(ui, 190.0, view);
    let mut wood = Some(surface.color(0.0, 0.0, 0.0));
    let burnt = surface.color(0.0, 0.0, 1.0);
    for shape in shapes.iter().filter_map(with_outline) {
        let lines = flatten(&shape.to_bezpath(), 0.05);
        let cut = shape.layer == shown.cut;
        if !cut {
            let mut mesh = egui::Mesh::default();
            for band in crate::scene::trapezoids(&lines) {
                let base = mesh.vertices.len() as u32;
                for p in band {
                    mesh.colored_vertex(place(p.x, p.y), burnt);
                }
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base, base + 2, base + 3);
            }
            painter.add(egui::Shape::mesh(mesh));
            continue;
        }
        for line in &lines {
            let points: Vec<egui::Pos2> = line.points.iter().map(|p| place(p.x, p.y)).collect();
            // The sheet itself, under everything.
            if let Some(wood) = wood.take() {
                let sheet = egui::Shape::convex_polygon(points.clone(), wood, Stroke::NONE);
                painter.add(sheet);
            }
            let stroke = Stroke::new(1.3, theme::RED);
            painter.add(egui::Shape::closed_line(points, stroke));
        }
    }
    let bed = w.project.bed.rect();
    if width > bed.width() || height > bed.height() {
        let text = lang.t("Plus grand que le plateau.", "Larger than the bed.");
        warn(ui, text);
    }
    note(
        ui,
        lang.t(
            "En rouge : découpe. Le reste est gravé. Chaque élément reste modifiable après.",
            "In red: cut. The rest is engraved. Everything can still be changed afterwards.",
        ),
    );
    if strong_button(ui, true, lang.t("Créer", "Create")).clicked() {
        let mut commands = layer_commands(state, w, shown.cut, shown.engrave);
        let center = bed.center().to_vec2();
        let moved = shapes
            .into_iter()
            .map(|mut s| {
                let place = Affine::translate(center) * Affine::new(s.transform);
                s.transform = place.as_coeffs();
                s
            })
            .collect();
        commands.push(Command::AddShapes { shapes: moved });
        finish(state, w, Dialog::Models, Command::Batch { commands });
    }
}

pub struct SeriesForm {
    /// The application opens the folder dialog.
    pub wants_folder: bool,
    pub folder: PathBuf,
    /// Column of the pictures, 0 for none.
    column: usize,
    /// Table for which the column was guessed.
    guessed: usize,
    first: u32,
    last: u32,
    gap_mm: f64,
    tune: bool,
    task: Background<(u64, Result<Series, SeriesError>)>,
}

impl Default for SeriesForm {
    fn default() -> Self {
        Self {
            wants_folder: false,
            folder: PathBuf::new(),
            column: 0,
            guessed: 0,
            first: 1,
            last: 1,
            gap_mm: 3.0,
            tune: true,
            task: Background::default(),
        }
    }
}

impl SeriesForm {
    pub fn is_busy(&self) -> bool {
        self.task.is_busy()
    }
}

impl Explain for SeriesError {
    fn explain(&self, lang: Lang) -> String {
        if lang == Lang::En {
            return self.to_string();
        }
        match self {
            Self::NothingSelected => "Sélectionnez d'abord le modèle à répéter.".into(),
            Self::NoRows => "Le tableau n'a pas de ligne.".into(),
            Self::TooMany => format!("Une série compte au plus {} pièces.", series::MAX_PIECES),
            Self::NoPicture => {
                "Mettez une image dans le modèle : elle montre où vont les autres.".into()
            }
            Self::TooLarge => "Le modèle est plus grand que le plateau.".into(),
        }
    }
}

pub fn series_window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    ui.set_width(460.0);
    note(
        ui,
        lang.t(
            "Dessinez une pièce, écrivez {csv:1} ou {serial} dans ses textes, sélectionnez-la. CutBeam fait une pièce par ligne du tableau.",
            "Draw one piece, write {csv:1} or {serial} in its texts, select it. CutBeam makes one piece per row of the table.",
        ),
    );
    ui.horizontal(|ui| {
        if ui
            .button(lang.t("Charger un CSV…", "Load a CSV…"))
            .clicked()
        {
            state.dialogs.wants_csv = true;
        }
        let rows = series::row_count(&w.project.variables);
        ui.label(match lang {
            Lang::Fr => format!("Lignes du tableau : {rows}"),
            Lang::En => format!("Rows in the table: {rows}"),
        });
    });
    let data = &w.project.variables;
    let rows = series::row_count(data);
    let Some(names) = data.csv.first().filter(|_| rows > 0).cloned() else {
        return;
    };
    let f = &mut state.dialogs.series;
    // Another table: look at it again.
    let mark = rows * 1000 + names.len();
    if f.guessed != mark {
        f.guessed = mark;
        f.column = series::guess_picture_column(data).map_or(0, |c| c + 1);
        (f.first, f.last) = (1, u32::try_from(rows).unwrap_or(u32::MAX));
    }
    let end = u32::try_from(rows).unwrap_or(u32::MAX);
    form("series").show(ui, |ui| {
        row(ui, lang.t("Lignes", "Rows"), |ui| {
            ui.label(lang.t("de", "from"));
            whole(ui, &mut f.first, 1..=end, lang.t("Première", "First"));
            ui.label(lang.t("à", "to"));
            whole(ui, &mut f.last, 1..=end, lang.t("Dernière", "Last"));
        });
        let none = lang.t("Aucune", "None");
        let name = lang.t("Colonne des images", "Picture column");
        row(ui, name, |ui| {
            let shown = match f.column {
                0 => none.to_owned(),
                c => names.get(c - 1).cloned().unwrap_or_default(),
            };
            combo(ui, "series-column", name, 160.0, shown, |ui| {
                ui.selectable_value(&mut f.column, 0, none);
                for (i, name) in names.iter().enumerate() {
                    ui.selectable_value(&mut f.column, i + 1, name);
                }
            });
        });
        if f.column > 0 {
            row(ui, lang.t("Dossier des images", "Picture folder"), |ui| {
                if ui.button(lang.t("Choisir…", "Choose…")).clicked() {
                    f.wants_folder = true;
                }
                let folder = f.folder.file_name();
                ui.weak(folder.map_or("–".into(), |n| n.to_string_lossy()));
            });
        }
        let name = lang.t("Espace entre pièces", "Gap between pieces");
        row(ui, name, |ui| {
            length(ui, unit, &mut f.gap_mm, 0.0..=500.0, name);
            ui.weak(unit.name());
        });
    });
    if f.column > 0 {
        let label = lang.t(
            "Régler chaque photo automatiquement",
            "Find the best settings of each photo",
        );
        ui.checkbox(&mut f.tune, label);
    }
    let chosen = !state.selection.is_empty();
    if !chosen {
        warn(ui, &SeriesError::NothingSelected.explain(lang));
    }
    let f = &mut state.dialogs.series;
    let folder = f.column == 0 || f.folder.is_dir();
    let ready = chosen && folder && f.first <= f.last && !f.is_busy();
    let mut go = false;
    ui.horizontal(|ui| {
        go = strong_button(ui, ready, lang.t("Créer la série", "Make the series")).clicked();
        if f.is_busy() {
            ui.spinner();
        }
    });
    note(
        ui,
        lang.t(
            "Les pièces vont sur de nouvelles pages, une par plateau. Votre modèle ne change pas.",
            "The pieces go on new pages, one per bed. Your model does not change.",
        ),
    );
    if !go {
        return;
    }
    let options = SeriesOptions {
        picture_column: f.column.checked_sub(1),
        folder: f.folder.clone(),
        rows: (f.first as usize - 1, f.last as usize - 1),
        gap_mm: f.gap_mm,
        margin_mm: 3.0,
        tune: f.tune,
        lightens: Surface::lightens(state.settings.material.as_deref()),
        interval_mm: 0.1,
        page_name: lang.t("Série", "Series").into(),
    };
    let (project, ids) = (w.project.clone(), state.selection.clone());
    let revision = w.registry.revision();
    f.task.start(ui.ctx(), move || {
        (revision, series::make(&project, &ids, &options))
    });
}

/// Takes the series, if it is ready.
pub fn receive(state: &mut State, w: &mut Workspace) {
    let Some((revision, result)) = state.dialogs.series.task.poll() else {
        return;
    };
    let made = match result {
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
    if state.run(w, made.command).is_none() {
        return;
    }
    state.selection.clear();
    state.dialogs.photo = PhotoForm::default();
    state.dialogs.close(Dialog::Series);
    let (pieces, pages) = (made.pieces, made.pages);
    let text = match state.lang() {
        Lang::Fr => {
            format!("Pièces : {pieces}, sur {pages} page(s). Lancez chaque page une par une.")
        }
        Lang::En => format!("Pieces: {pieces}, on {pages} page(s). Start each page in turn."),
    };
    state.toast(Tone::Good, text);
    if !made.missing.is_empty() {
        let few: Vec<&str> = made.missing.iter().take(4).map(String::as_str).collect();
        let more = if made.missing.len() > 4 { "…" } else { "" };
        let intro = state.t("Images introuvables :", "Pictures not found:");
        let text = format!("{intro} {}{more}", few.join(", "));
        state.toast(Tone::Bad, text);
    }
}
