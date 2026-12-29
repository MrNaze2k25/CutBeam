//! Menus, toolbars, colour palette and status bar.

use crate::actions::{Action, Dialog, Tool, shortcut_of};
use crate::canvas::choose_layer;
use crate::i18n::{Lang, state_name};
use crate::icons::{Icon, IconButton};
use crate::jobs::Purpose;
use crate::state::State;
use crate::theme;
use crate::update::Stage;
use crate::widgets::{self, Number, combo, length, number, together};
use cb_controller::ControllerState;
use cb_core::kurbo::Affine;
use cb_core::shape::scale_around;
use cb_core::{
    AlignMode, AlignX, AlignY, Axis, BooleanOp, Command, FontBook, ShapeKind, StackOrder, TextShape,
};
use cb_mcp::Workspace;
use eframe::egui::{self, Button, RichText, Sense, Stroke, StrokeKind, Ui, vec2};

fn item(ui: &mut Ui, state: &mut State, action: Action) {
    let shortcut = shortcut_of(action, &state.settings.shortcuts);
    let button = Button::new(action.label(state.lang())).shortcut_text(shortcut);
    if ui.add(button).clicked() {
        state.ask(action);
    }
}

fn items(ui: &mut Ui, state: &mut State, groups: &[&[Action]]) {
    ui.set_min_width(230.0);
    for (i, group) in groups.iter().enumerate() {
        if i > 0 {
            ui.separator();
        }
        for action in *group {
            item(ui, state, *action);
        }
    }
}

pub fn menu(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    egui::MenuBar::new().ui(ui, |ui| {
        use Action as A;
        let menus: [(&str, &str, &[&[Action]]); 8] = [
            (
                "Fichier",
                "File",
                &[
                    &[A::New, A::Open, A::Save, A::SaveAs],
                    &[A::Import, A::ExportSvg, A::ExportDxf, A::ExportGcode],
                    &[A::Quit],
                ],
            ),
            (
                "Modifier",
                "Edit",
                &[
                    &[A::Undo, A::Redo],
                    &[A::Cut, A::Copy, A::Paste, A::Duplicate, A::Delete],
                    &[A::SelectAll, A::Deselect],
                    &[A::ConvertToPath, A::Show(Dialog::TextEditor)],
                    &[A::Show(Dialog::Settings)],
                ],
            ),
            (
                "Outils",
                "Tools",
                &[
                    &[
                        A::Tool(Tool::Select),
                        A::Tool(Tool::Lines),
                        A::Tool(Tool::Rectangle),
                        A::Tool(Tool::Ellipse),
                        A::Tool(Tool::Polygon),
                        A::Tool(Tool::Nodes),
                        A::Tool(Tool::Tabs),
                        A::Tool(Tool::Trim),
                        A::Tool(Tool::Retouch),
                        A::Tool(Tool::Text),
                        A::Tool(Tool::Measure),
                    ],
                    &[
                        A::Show(Dialog::Offset),
                        A::Boolean(BooleanOp::Weld),
                        A::Boolean(BooleanOp::Union),
                        A::Boolean(BooleanOp::Difference),
                        A::Boolean(BooleanOp::Intersection),
                        A::Stencil,
                        A::Puzzle,
                    ],
                    &[
                        A::Show(Dialog::GridArray),
                        A::Show(Dialog::CircularArray),
                        A::Show(Dialog::QrCode),
                    ],
                    &[
                        A::Show(Dialog::Models),
                        A::Show(Dialog::Series),
                        A::Show(Dialog::Photo),
                        A::Show(Dialog::Cutout),
                        A::Show(Dialog::Trace),
                        A::Show(Dialog::BoxMaker),
                        A::Show(Dialog::Hinge),
                        A::Show(Dialog::Nest),
                        A::Show(Dialog::Tiles),
                        A::Show(Dialog::Jig),
                    ],
                ],
            ),
            (
                "Disposer",
                "Arrange",
                &[
                    &[A::Group, A::Ungroup],
                    &[A::MirrorH, A::MirrorV],
                    &[
                        A::Align(AlignMode::Left),
                        A::Align(AlignMode::CenterX),
                        A::Align(AlignMode::Right),
                        A::Align(AlignMode::Top),
                        A::Align(AlignMode::CenterY),
                        A::Align(AlignMode::Bottom),
                        A::Align(AlignMode::BedCenter),
                    ],
                    &[A::Distribute(Axis::X), A::Distribute(Axis::Y)],
                    &[A::Order(StackOrder::Front), A::Order(StackOrder::Back)],
                ],
            ),
            (
                "Outils laser",
                "Laser tools",
                &[
                    &[
                        A::Show(Dialog::Tune),
                        A::Show(Dialog::Check),
                        A::Show(Dialog::Price),
                        A::Show(Dialog::History),
                        A::Show(Dialog::Stock),
                    ],
                    &[
                        A::Show(Dialog::MachineAssistant),
                        A::Show(Dialog::MaterialTest),
                        A::Show(Dialog::ReadTest),
                        A::Show(Dialog::Rotary),
                    ],
                    &[A::Tool(Tool::MoveLaser)],
                    &[A::ToggleMcp],
                ],
            ),
            (
                "Fenêtre",
                "Window",
                &[
                    &[A::Show(Dialog::Preview)],
                    &[A::ZoomIn, A::ZoomOut, A::ZoomPage, A::ZoomSelection],
                    &[A::ResetPanels, A::Fullscreen],
                ],
            ),
            (
                "Langue",
                "Language",
                &[&[A::Language(Lang::Fr), A::Language(Lang::En)]],
            ),
            (
                "Aide",
                "Help",
                &[
                    &[
                        A::Show(Dialog::Bug),
                        A::Show(Dialog::Idea),
                        A::Show(Dialog::Review),
                    ],
                    &[A::Update, A::Show(Dialog::About)],
                ],
            ),
        ];
        for (fr, en, groups) in menus {
            ui.menu_button(state.lang().t(fr, en), |ui| items(ui, state, groups));
        }
        let right = egui::Layout::right_to_left(egui::Align::Center);
        ui.with_layout(right, |ui| corner(ui, state, w));
    });
}

/// Right end of the menu: windows, news, and the way to stop a running job
/// whatever tab is in front.
fn corner(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let wide = ui.ctx().content_rect().width() > 1100.0;
    for (icon, dialog, fr, en) in [
        (Icon::Wrench, Dialog::Settings, "Paramètres", "Settings"),
        (
            Icon::Settings,
            Dialog::Tune,
            "Réglages du travail",
            "Job settings",
        ),
        (Icon::Preview, Dialog::Preview, "Aperçu", "Preview"),
    ] {
        let name = lang.t(fr, en);
        let clicked = if wide {
            labelled(ui, icon, name, false).clicked()
        } else {
            IconButton::new(icon, name).size(24.0).show(ui).clicked()
        };
        if clicked {
            state.ask(Action::Show(dialog));
        }
    }
    update(ui, state);
    let machine = w.controller.state();
    if matches!(machine, ControllerState::Running | ControllerState::Paused) {
        let label = RichText::new(lang.t("Arrêter", "Stop"))
            .strong()
            .color(egui::Color32::WHITE);
        let part = w.controller.progress().fraction();
        if ui.add(Button::new(label).fill(theme::RED)).clicked()
            && let Err(e) = w.controller.stop()
        {
            state.problem(&e);
        }
        ui.label(format!("{:.0} %", part * 100.0));
    }
}

/// Shown only when there is a new version: a blue pill with the CutBeam sign.
fn update(ui: &mut Ui, state: &mut State) {
    let lang = state.lang();
    let (text, hint, part) = match &state.updater.stage {
        Stage::Nothing | Stage::Checking => return,
        Stage::Available(release) => (
            format!(
                "{} {}",
                lang.t("Mettre à jour vers", "Update to"),
                release.version
            ),
            lang.t(
                "Télécharge la nouvelle version, puis redémarre CutBeam",
                "Downloads the new version, then restarts CutBeam",
            ),
            None,
        ),
        Stage::Downloading(_, part) => (
            format!(
                "{} {:.0} %",
                lang.t("Téléchargement", "Downloading"),
                (part * 100.0).round()
            ),
            lang.t(
                "CutBeam redémarrera tout seul",
                "CutBeam will restart by itself",
            ),
            Some(*part),
        ),
        Stage::Ready(..) => (
            lang.t("Redémarrer et mettre à jour", "Restart and update")
                .to_owned(),
            lang.t(
                "La nouvelle version est téléchargée",
                "The new version is downloaded",
            ),
            None,
        ),
    };
    if pill(ui, &text, part).on_hover_text(hint).clicked() {
        state.ask(Action::Update);
    }
}

/// Rounded button with the sign. `part` fills it while something is going on,
/// and then it cannot be clicked.
fn pill(ui: &mut Ui, text: &str, part: Option<f32>) -> egui::Response {
    const HEIGHT: f32 = 24.0;
    let font = egui::FontId::proportional(13.0);
    let white = egui::Color32::WHITE;
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, white);
    let size = vec2(galley.size().x + 42.0, HEIGHT);
    let sense = if part.is_some() {
        Sense::hover()
    } else {
        Sense::click()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let ready = part.is_none();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ready, text));
    let painter = ui.painter();
    let round = HEIGHT / 2.0;
    let fill = match part {
        Some(_) => theme::BLUE.gamma_multiply(0.45),
        None if response.hovered() || response.has_focus() => {
            theme::BLUE.lerp_to_gamma(white, 0.18)
        }
        None => theme::BLUE,
    };
    painter.rect_filled(rect, round, fill);
    if let Some(part) = part {
        let mut done = rect;
        done.set_width(rect.width() * part.clamp(0.0, 1.0));
        ui.painter()
            .with_clip_rect(done)
            .rect_filled(rect, round, theme::BLUE);
    }
    let painter = ui.painter();
    let center = rect.left_center() + vec2(round, 0.0);
    painter.circle_filled(center, 9.0, theme::FIELD);
    let sign = egui::Rect::from_center_size(center, vec2(13.0, 13.0));
    cb_brand::logo::paint_logo(painter, sign);
    let at = rect.left_center() + vec2(28.0, -galley.size().y / 2.0);
    painter.galley(at, galley, white);
    response
}

fn tool_button(ui: &mut Ui, state: &mut State, action: Action, active: bool, enabled: bool) {
    let info = action.info();
    let Some(icon) = info.icon else {
        return;
    };
    let shortcut = shortcut_of(action, &state.settings.shortcuts);
    let mut label = action.label(state.lang()).trim_end_matches('…').to_owned();
    if !shortcut.is_empty() {
        label = format!("{label} ({shortcut})");
    }
    let button = IconButton::new(icon, &label)
        .active(active)
        .enabled(enabled);
    if button.show(ui).clicked() {
        state.ask(action);
    }
}

/// Buttons that go together, with their name below.
fn group(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
    const HEIGHT: f32 = 45.0;
    // The width is only known once drawn, so use the one of the last frame.
    let id = ui.make_persistent_id(("group", name));
    let known = ui.data(|d| d.get_temp::<f32>(id));
    let size = vec2(known.unwrap_or(120.0), HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let row = egui::UiBuilder::new()
        .id_salt(name)
        .max_rect(egui::Rect::from_min_size(
            rect.min,
            vec2(rect.width(), 29.0),
        ))
        .layout(egui::Layout::left_to_right(egui::Align::Center));
    let mut child = ui.new_child(row);
    child.spacing_mut().item_spacing.x = 4.0;
    content(&mut child);
    let font = egui::FontId::proportional(10.5);
    let at = rect.left_bottom() + vec2(2.0, 0.0);
    let bottom = egui::Align2::LEFT_BOTTOM;
    let label = ui.painter().text(at, bottom, name, font, theme::MUTED);
    let line = Stroke::new(1.0, theme::BORDER);
    ui.painter().vline(rect.right() - 4.0, rect.y_range(), line);
    let width = child.min_rect().width().max(label.width()).ceil() + 12.0;
    if known != Some(width) {
        ui.data_mut(|d| d.insert_temp(id, width));
        ui.ctx().request_discard("toolbar width");
    }
}

/// Everything about the selection and the file, above the drawing.
pub fn toolbar(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let some = !state.selection.is_empty();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
        group(ui, lang.t("Fichier", "File"), |ui| {
            for action in [Action::New, Action::Open, Action::Save, Action::Import] {
                tool_button(ui, state, action, false, true);
            }
        });
        group(ui, lang.t("Édition", "Edit"), |ui| {
            for (action, enabled) in [
                (Action::Undo, w.registry.can_undo()),
                (Action::Redo, w.registry.can_redo()),
                (Action::Cut, some),
                (Action::Copy, some),
                (Action::Paste, true),
                (Action::Delete, some),
            ] {
                tool_button(ui, state, action, false, enabled);
            }
        });
        placement(ui, state, w);
        group(ui, lang.t("Disposer", "Arrange"), |ui| arrange(ui, state));
    });
}

fn arrange(ui: &mut Ui, state: &mut State) {
    let lang = state.lang();
    let count = state.selection.len();
    let menu = |ui: &mut Ui, state: &mut State, name: &str, need: usize, actions: &[Action]| {
        ui.add_enabled_ui(count >= need, |ui| {
            ui.menu_button(name, |ui| items(ui, state, &[actions]));
        });
    };
    let name = lang.t("Aligner", "Align");
    let align = [
        AlignMode::Left,
        AlignMode::CenterX,
        AlignMode::Right,
        AlignMode::Top,
        AlignMode::CenterY,
        AlignMode::Bottom,
        AlignMode::BedCenter,
    ]
    .map(Action::Align);
    menu(ui, state, name, 1, &align);
    let name = lang.t("Répartir", "Distribute");
    let axes = [Axis::X, Axis::Y].map(Action::Distribute);
    menu(ui, state, name, 3, &axes);
    for (action, need) in [
        (Action::Align(AlignMode::BedCenter), 1),
        (Action::Group, 2),
        (Action::Ungroup, 1),
    ] {
        tool_button(ui, state, action, false, count >= need);
    }
}

/// Button with an icon and a word.
pub fn labelled(ui: &mut Ui, icon: Icon, label: &str, active: bool) -> egui::Response {
    let id = egui::IdSalt::new(("icon", label));
    let mut button = Button::new((egui::Atom::custom(id, vec2(17.0, 17.0)), label));
    if active {
        button = button.fill(theme::CYAN);
    }
    let response = button.atom_ui(ui);
    if let Some(rect) = response.rect(id) {
        let ink = if ui.is_enabled() {
            theme::TEXT
        } else {
            theme::MUTED
        };
        let accent = if active {
            egui::Color32::WHITE
        } else {
            theme::CYAN_BRIGHT
        };
        crate::icons::paint(ui.painter(), rect, icon, ink, accent);
    }
    response.response
}

/// Place, size and angle of the selection.
fn placement(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let bounds = state.selection_bounds(w);
    let unit = state.unit();
    let b = bounds.unwrap_or_default();
    let enabled = bounds.is_some();
    let anchor = state.anchor_point(b);
    let name = format!("{} ({})", lang.t("Position", "Position"), unit.name());
    group(ui, &name, |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            let (mut x, mut y) = (anchor.x, anchor.y);
            let far = -10_000.0..=10_000.0;
            ui.label("X");
            let moved_x = length(ui, unit, &mut x, far.clone(), "X");
            ui.label("Y");
            let moved_y = length(ui, unit, &mut y, far, "Y");
            if moved_x || moved_y {
                let ids = state.selection.clone();
                state.run_live(w, Command::translate(ids, x - anchor.x, y - anchor.y));
            }
        });
    });
    let name = format!("{} ({})", lang.t("Taille", "Size"), unit.name());
    group(ui, &name, |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            let (mut width, mut height) = (b.width(), b.height());
            let size = 0.001..=10_000.0;
            ui.label(lang.t("L", "W"));
            let name = lang.t("Largeur", "Width");
            let wider = length(ui, unit, &mut width, size.clone(), name);
            ui.label("H");
            let taller = length(ui, unit, &mut height, size, lang.t("Hauteur", "Height"));
            if (wider || taller) && b.width() > 1e-9 && b.height() > 1e-9 {
                let (mut sx, mut sy) = (width / b.width(), height / b.height());
                if state.ratio_locked {
                    if wider {
                        sy = sx;
                    } else {
                        sx = sy;
                    }
                }
                let ids = state.selection.clone();
                state.run_live(w, Command::transform(ids, scale_around(anchor, sx, sy)));
            }
        });
        let icon = if state.ratio_locked {
            Icon::Lock
        } else {
            Icon::Unlock
        };
        let label = lang.t("Garder les proportions", "Keep the ratio");
        if labelled(ui, icon, label, state.ratio_locked).clicked() {
            state.ratio_locked = !state.ratio_locked;
        }
    });
    group(
        ui,
        lang.t("Rotation et miroir", "Rotation and flip"),
        |ui| {
            ui.add_enabled_ui(enabled, |ui| rotation(ui, state, w));
            for action in [Action::MirrorH, Action::MirrorV] {
                tool_button(ui, state, action, false, enabled);
            }
        },
    );
    let name = lang.t("Point fixe", "Fixed point");
    group(ui, name, |ui| {
        crate::tune::point_combo(ui, "fixed-point", name, &mut state.anchor, lang);
    });
}

fn rotation(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let (Some(bounds), [first, ..]) = (state.selection_bounds(w), &state.selection[..]) else {
        ui.add(egui::DragValue::new(&mut 0.0).suffix("°"));
        return;
    };
    let current = w.project.shape(*first).map_or(0.0, |s| {
        let m = s.transform;
        m[1].atan2(m[0]).to_degrees()
    });
    let mut angle = (current * 100.0).round() / 100.0 + 0.0;
    let look = Number {
        range: -360.0..=360.0,
        speed: 0.5,
        decimals: 2,
        suffix: "°",
    };
    if number(ui, &mut angle, look, "Rotation") {
        let center = state.anchor_point(bounds);
        let turn = Affine::rotate_about((angle - current).to_radians(), center);
        let ids = state.selection.clone();
        state.run_live(w, Command::transform(ids, turn));
    }
}

/// Nine dots, one of them chosen. The top row is the far side of the bed.
pub fn anchor_picker(ui: &mut Ui, anchor: &mut (u8, u8), hint: &str, size: f32) {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, hint));
    let cell = rect.width() / 3.0;
    if let Some(p) = response
        .interact_pointer_pos()
        .filter(|_| response.clicked())
    {
        let part = |v: f32| (v / cell).floor().clamp(0.0, 2.0) as u8;
        *anchor = (part(p.x - rect.left()), 2 - part(p.y - rect.top()));
    }
    let painter = ui.painter();
    painter.rect(
        rect,
        theme::ROUNDING,
        theme::FIELD,
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Inside,
    );
    for x in 0..3u8 {
        for y in 0..3u8 {
            let center = rect.min + vec2(f32::from(x) + 0.5, 2.5 - f32::from(y)) * cell;
            let (radius, color) = if *anchor == (x, y) {
                (cell * 0.32, theme::CYAN_BRIGHT)
            } else {
                (cell * 0.15, theme::MUTED)
            };
            painter.circle_filled(center, radius, color);
        }
    }
    response.on_hover_text(hint);
}

/// Only shown with a text, or when one is about to be written.
pub fn wants_text(state: &State, w: &Workspace) -> bool {
    state.tool == Tool::Text || state.selected_text(w).is_some()
}

pub fn text_toolbar(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let selected = state.selected_text(w);
    let mut spec = selected
        .as_ref()
        .map_or_else(|| state.text.clone(), |(_, s)| s.clone());
    let before = spec.clone();
    let unit = state.unit();
    let lang = state.lang();
    ui.horizontal_wrapped(|ui| {
        ui.label(lang.t("Police", "Font"));
        combo(
            ui,
            "font",
            lang.t("Police", "Font"),
            150.0,
            spec.font_family.clone(),
            |ui| {
                for family in FontBook::system().families() {
                    ui.selectable_value(&mut spec.font_family, family.clone(), family);
                }
            },
        );
        let field = |ui: &mut Ui, fr: &str, en: &str, value: &mut f64, range| {
            together(ui, en, |ui| {
                ui.label(lang.t(fr, en));
                length(ui, unit, value, range, lang.t(fr, en));
            });
        };
        field(ui, "Hauteur", "Height", &mut spec.height_mm, 0.1..=2000.0);
        for (on, fr, en) in [
            (&mut spec.bold, "Gras", "Bold"),
            (&mut spec.italic, "Italique", "Italic"),
            (&mut spec.uppercase, "Majuscules", "Capitals"),
            (&mut spec.welded, "Soudé", "Welded"),
        ] {
            ui.toggle_value(on, lang.t(fr, en));
        }
        ui.separator();
        together(ui, "Bend", |ui| {
            ui.label(lang.t("Déformer", "Bend"));
            let look = Number {
                range: -360.0..=360.0,
                speed: 1.0,
                decimals: 1,
                suffix: "°",
            };
            number(ui, &mut spec.bend_deg, look, lang.t("Déformer", "Bend"));
        });
        field(
            ui,
            "Espace H",
            "H space",
            &mut spec.letter_spacing_mm,
            -500.0..=500.0,
        );
        field(
            ui,
            "Espace V",
            "V space",
            &mut spec.line_spacing_mm,
            -500.0..=500.0,
        );
        together(ui, "Align X", |ui| {
            let name = lang.t("Aligner X", "Align X");
            let names = |value| match value {
                AlignX::Left => lang.t("Gauche", "Left"),
                AlignX::Center => lang.t("Centre", "Center"),
                AlignX::Right => lang.t("Droite", "Right"),
            };
            ui.label(name);
            let shown = names(spec.align_x);
            combo(ui, "align-x", name, 72.0, shown, |ui| {
                for value in [AlignX::Left, AlignX::Center, AlignX::Right] {
                    ui.selectable_value(&mut spec.align_x, value, names(value));
                }
            });
        });
        together(ui, "Align Y", |ui| {
            let name = lang.t("Aligner Y", "Align Y");
            let names = |value| match value {
                AlignY::Top => lang.t("Haut", "Top"),
                AlignY::Middle => lang.t("Milieu", "Middle"),
                AlignY::Baseline => lang.t("Base", "Base"),
            };
            ui.label(name);
            let shown = names(spec.align_y);
            combo(ui, "align-y", name, 72.0, shown, |ui| {
                for value in [AlignY::Top, AlignY::Middle, AlignY::Baseline] {
                    ui.selectable_value(&mut spec.align_y, value, names(value));
                }
            });
        });
        field(
            ui,
            "Décalage",
            "Offset",
            &mut spec.baseline_offset_mm,
            -2000.0..=2000.0,
        );
    });
    if spec == before {
        return;
    }
    // New texts start with the last settings used.
    state.text = cb_core::TextSpec {
        text: state.text.text.clone(),
        ..spec.clone()
    };
    if let Some((id, _)) = selected {
        let kind = ShapeKind::Text(TextShape {
            spec,
            outline: cb_core::kurbo::BezPath::new(),
        });
        state.run_live(w, Command::SetShapeKind { id, kind });
    }
}

const TOOL_PX: f32 = 26.0;
const TOOL_GAP: f32 = 3.0;

/// Height of a tool with its name.
const TOOL_ROW: f32 = 21.0;
const TOOL_TITLE: f32 = 17.0;

type NamedTool = (Action, &'static str, &'static str, usize);

/// Tools by family, with short names and the shapes they need.
const TOOLS: [(&str, &str, &[NamedTool]); 4] = [
    (
        "Dessiner",
        "Draw",
        &[
            (Action::Tool(Tool::Select), "Sélection", "Select", 0),
            (Action::Tool(Tool::Lines), "Lignes", "Lines", 0),
            (Action::Tool(Tool::Rectangle), "Rectangle", "Rectangle", 0),
            (Action::Tool(Tool::Ellipse), "Ellipse", "Ellipse", 0),
            (Action::Tool(Tool::Polygon), "Polygone", "Polygon", 0),
            (Action::Tool(Tool::Text), "Texte", "Text", 0),
            (Action::Tool(Tool::Nodes), "Points", "Nodes", 0),
            (Action::Tool(Tool::Tabs), "Attaches", "Tabs", 0),
            (Action::Tool(Tool::Measure), "Mesurer", "Measure", 0),
        ],
    ),
    (
        "Modifier",
        "Change",
        &[
            (Action::Tool(Tool::Trim), "Ciseaux", "Scissors", 0),
            (Action::Show(Dialog::Offset), "Décaler", "Offset", 1),
            (Action::Boolean(BooleanOp::Weld), "Souder", "Weld", 1),
            (Action::Boolean(BooleanOp::Union), "Unir", "Unite", 2),
            (
                Action::Boolean(BooleanOp::Difference),
                "Soustraire",
                "Subtract",
                2,
            ),
            (
                Action::Boolean(BooleanOp::Intersection),
                "Croiser",
                "Intersect",
                2,
            ),
            (Action::Show(Dialog::GridArray), "Grille", "Grid", 1),
            (Action::Show(Dialog::CircularArray), "Cercle", "Circle", 1),
        ],
    ),
    (
        "Créer",
        "Make",
        &[
            (Action::Show(Dialog::Models), "Modèles", "Models", 0),
            (Action::Show(Dialog::BoxMaker), "Boîte", "Box", 0),
            (Action::Show(Dialog::Hinge), "Bois pliable", "Hinge", 0),
            (Action::Show(Dialog::Photo), "Photo", "Photo", 1),
            (Action::Show(Dialog::Cutout), "Détourer", "Cut out", 1),
            (Action::Show(Dialog::Trace), "Image en tracé", "Trace", 1),
            (Action::Show(Dialog::Nest), "Ranger", "Nest", 0),
            (Action::Show(Dialog::Tiles), "En morceaux", "In parts", 0),
            (Action::Show(Dialog::Jig), "Gabarit", "Template", 1),
            (Action::Show(Dialog::Series), "Série", "Series", 0),
            (Action::Show(Dialog::QrCode), "Code QR", "QR code", 0),
        ],
    ),
    (
        "Machine",
        "Machine",
        &[
            (
                Action::Tool(Tool::MoveLaser),
                "Placer la tête",
                "Move the head",
                0,
            ),
            (Action::Tool(Tool::Retouch), "Repasser ici", "Burn again", 0),
        ],
    ),
];

fn tool_count() -> f32 {
    TOOLS.iter().map(|t| t.2.len()).sum::<usize>() as f32
}

/// Width of the tool bar. Without room for the names, only the icons stay.
pub fn tools_width(height: f32) -> f32 {
    if named_tools(height) {
        return 136.0;
    }
    let rows = ((height - 12.0) / (TOOL_PX + TOOL_GAP)).floor().max(1.0);
    let columns = (tool_count() / rows).ceil().max(1.0);
    columns * TOOL_PX + (columns - 1.0) * TOOL_GAP + 12.0
}

fn named_tools(height: f32) -> bool {
    height >= tool_count() * TOOL_ROW + 4.0 * TOOL_TITLE + 12.0
}

pub fn tools(ui: &mut Ui, state: &mut State) {
    // The frame around has a margin of 6 points.
    let names = named_tools(ui.available_height() + 12.0);
    let lang = state.lang();
    let count = state.selection.len();
    if names {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (fr, en, tools) in TOOLS {
            let (title, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), TOOL_TITLE), Sense::hover());
            ui.painter().text(
                title.left_bottom() + vec2(6.0, -2.0),
                egui::Align2::LEFT_BOTTOM,
                lang.t(fr, en),
                egui::FontId::proportional(11.0),
                theme::MUTED,
            );
            for (action, fr, en, need) in tools {
                let active = *action == Action::Tool(state.tool);
                named_tool(ui, state, *action, lang.t(fr, en), active, count >= *need);
            }
        }
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(TOOL_GAP, TOOL_GAP);
        for (action, _, _, need) in TOOLS.iter().flat_map(|t| t.2) {
            let active = *action == Action::Tool(state.tool);
            tool_button(ui, state, *action, active, count >= *need);
        }
    });
}

fn named_tool(
    ui: &mut Ui,
    state: &mut State,
    action: Action,
    name: &str,
    active: bool,
    enabled: bool,
) {
    let Some(icon) = action.info().icon else {
        return;
    };
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let size = vec2(ui.available_width(), TOOL_ROW);
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, active, name));
    let fill = if active {
        theme::CYAN
    } else if enabled && (response.hovered() || response.has_focus()) {
        theme::HOVER
    } else {
        egui::Color32::TRANSPARENT
    };
    let (ink, accent) = match (enabled, active) {
        (false, _) => (theme::DISABLED, theme::DISABLED),
        (true, true) => (egui::Color32::WHITE, egui::Color32::WHITE),
        (true, false) => (theme::TEXT, theme::CYAN_BRIGHT),
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, theme::ROUNDING, fill);
    let place =
        egui::Rect::from_center_size(rect.left_center() + vec2(15.0, 0.0), vec2(18.0, 18.0));
    crate::icons::paint(&painter, place, icon, ink, accent);
    painter.text(
        rect.left_center() + vec2(31.0, 0.0),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(13.0),
        ink,
    );
    let shortcut = shortcut_of(action, &state.settings.shortcuts);
    let mut hint = action.label(state.lang()).trim_end_matches('…').to_owned();
    if !shortcut.is_empty() {
        hint = format!("{hint} ({shortcut})");
    }
    if response.on_hover_text(hint).clicked() {
        state.ask(action);
    }
}

pub fn palette(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let mut chosen = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
        for layer in &w.project.layers {
            if layer.id == cb_core::LayerId::Guide1 {
                ui.separator();
            }
            let active = state.layer == layer.id;
            if widgets::layer_chip(ui, layer, active, vec2(32.0, 20.0)).clicked() {
                chosen = Some(layer.id);
            }
        }
    });
    if let Some(layer) = chosen {
        choose_layer(state, w, layer);
    }
}

pub fn status(ui: &mut Ui, state: &mut State, w: &Workspace) {
    let unit = state.unit();
    let lang = state.lang();
    let show = |v: f64| format!("{:.*}", unit.decimals(), unit.show(v));
    ui.horizontal(|ui| {
        let text = state.canvas.cursor.map_or_else(
            || "X –   Y –".to_owned(),
            |p| format!("X {}   Y {} {}", show(p.x), show(p.y), unit.name()),
        );
        // Fixed width, so that nothing jumps while the cursor moves.
        let cell = |ui: &mut Ui, width: f32, text: String| {
            let label = egui::Label::new(text).truncate();
            ui.add_sized([width, 18.0], label);
            ui.separator();
        };
        cell(ui, 165.0, text);
        let selected = match state.selection.len() {
            0 => lang.t("Rien de sélectionné", "Nothing selected").to_owned(),
            n => {
                let size = state.selection_bounds(w).map_or_else(String::new, |b| {
                    format!(
                        " : {} × {} {}",
                        show(b.width()),
                        show(b.height()),
                        unit.name()
                    )
                });
                let word = match (lang, n) {
                    (Lang::Fr, 1) => "forme",
                    (Lang::Fr, _) => "formes",
                    (Lang::En, 1) => "shape",
                    (Lang::En, _) => "shapes",
                };
                format!("{n} {word}{size}")
            }
        };
        cell(ui, 230.0, selected);
        {
            for action in [
                Action::ZoomOut,
                Action::ZoomIn,
                Action::ZoomPage,
                Action::ZoomSelection,
            ] {
                let icon = action.info().icon.unwrap_or(Icon::ZoomPage);
                let button = IconButton::new(icon, action.label(lang)).size(20.0);
                if button.show(ui).clicked() {
                    state.ask(action);
                }
            }
            cell(ui, 80.0, format!("Zoom {:.0} %", state.view.percent()));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if state.mcp.is_on() {
                let text = format!("MCP {}", state.settings.mcp.port);
                if ui
                    .add(egui::Label::new(text).sense(Sense::click()))
                    .on_hover_text(lang.t("Ouvrir les réglages MCP", "Open the MCP settings"))
                    .clicked()
                {
                    state.dialogs.settings_tab = crate::dialogs::SettingsTab::Mcp;
                    state.ask(Action::Show(Dialog::Settings));
                }
                widgets::dot(ui, theme::GREEN);
                ui.separator();
            }
            let machine = w.profile().map_or_else(
                || {
                    lang.t("Aucune machine choisie", "No machine chosen")
                        .to_owned()
                },
                cb_controller::MachineProfile::name,
            );
            ui.add(egui::Label::new(machine).truncate());
            ui.separator();
            let color = state_color(w.controller.state());
            let mut text = state_name(w.controller.state(), lang);
            if w.controller.is_simulated() {
                text += lang.t(" (simulation)", " (simulation)");
            }
            ui.label(RichText::new(text).color(color));
            widgets::dot(ui, color);
            if state.job.is_busy() {
                ui.separator();
                ui.label(lang.t("Calcul du travail…", "Computing the job…"));
                ui.spinner();
            }
        });
    });
}

pub fn state_color(state: &ControllerState) -> egui::Color32 {
    match state {
        ControllerState::Disconnected => theme::MUTED,
        ControllerState::Idle => theme::GREEN,
        ControllerState::Alarm(_) => theme::RED,
        ControllerState::Running => theme::CYAN_BRIGHT,
        _ => theme::AMBER,
    }
}

/// Starts the computation that ends with a file or with the machine.
pub fn compute(state: &mut State, w: &Workspace, purpose: Purpose) {
    let selection = state.selection.clone();
    let need = (purpose == Purpose::Start).then(|| crate::checks::need(state, w));
    state.job.start(w, &selection, purpose, need);
}
