//! Menus, toolbars, colour palette and status bar.

use crate::actions::{Action, Dialog, Tool, shortcut_of};
use crate::canvas::choose_layer;
use crate::i18n::{Lang, state_name};
use crate::icons::{Icon, IconButton};
use crate::jobs::Purpose;
use crate::settings::Unit;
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

pub fn menu(ui: &mut Ui, state: &mut State) {
    egui::MenuBar::new().ui(ui, |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
        cb_brand::logo::paint_logo(ui.painter(), rect);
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
                        A::Tool(Tool::Text),
                        A::Tool(Tool::Measure),
                    ],
                    &[
                        A::Show(Dialog::Offset),
                        A::Boolean(BooleanOp::Weld),
                        A::Boolean(BooleanOp::Union),
                        A::Boolean(BooleanOp::Difference),
                        A::Boolean(BooleanOp::Intersection),
                    ],
                    &[
                        A::Show(Dialog::GridArray),
                        A::Show(Dialog::CircularArray),
                        A::Show(Dialog::QrCode),
                    ],
                    &[
                        A::Show(Dialog::Trace),
                        A::Show(Dialog::BoxMaker),
                        A::Show(Dialog::Nest),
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
                        A::Show(Dialog::MachineAssistant),
                        A::Show(Dialog::MaterialTest),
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
        ui.with_layout(right, |ui| update(ui, state));
    });
}

/// Shown only when there is a new version.
fn update(ui: &mut Ui, state: &mut State) {
    let lang = state.lang();
    let (text, hint) = match &state.updater.stage {
        Stage::Nothing | Stage::Checking => return,
        Stage::Downloading(_, part) => {
            let percent = (part * 100.0).round();
            let text = lang.t("Téléchargement", "Downloading");
            ui.label(format!("{text} {percent:.0} %"));
            ui.add(egui::Spinner::new().size(14.0));
            return;
        }
        Stage::Available(release) => (
            format!(
                "{} {}",
                lang.t("Mettre à jour :", "Update:"),
                release.version
            ),
            lang.t(
                "Télécharge la nouvelle version, puis redémarre CutBeam",
                "Downloads the new version, then restarts CutBeam",
            ),
        ),
        Stage::Ready(..) => (
            lang.t("Redémarrer et mettre à jour", "Restart and update")
                .to_owned(),
            lang.t(
                "La nouvelle version est téléchargée",
                "The new version is downloaded",
            ),
        ),
    };
    let button = widgets::strong_button(ui, true, &text).on_hover_text(hint);
    if button.clicked() {
        state.ask(Action::Update);
    }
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

pub fn main_toolbar(ui: &mut Ui, state: &mut State, w: &Workspace) {
    let some = !state.selection.is_empty();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let groups: [&[(Action, bool)]; 5] = [
            &[
                (Action::New, true),
                (Action::Open, true),
                (Action::Save, true),
                (Action::Import, true),
                (Action::ExportSvg, true),
            ],
            &[
                (Action::Cut, some),
                (Action::Copy, some),
                (Action::Paste, true),
            ],
            &[
                (Action::Undo, w.registry.can_undo()),
                (Action::Redo, w.registry.can_redo()),
            ],
            &[
                (Action::ZoomIn, true),
                (Action::ZoomOut, true),
                (Action::ZoomPage, true),
                (Action::ZoomSelection, true),
            ],
            &[
                (Action::Show(Dialog::Preview), true),
                (Action::ExportGcode, true),
            ],
        ];
        for group in groups {
            for (action, enabled) in group {
                let active = *action == Action::Show(Dialog::Preview) && state.preview.open;
                tool_button(ui, state, *action, active, *enabled);
            }
            ui.separator();
        }
        let settings = state.t("Réglages", "Settings");
        if labelled(ui, Icon::Settings, settings, false)
            .on_hover_text("Ctrl+,")
            .clicked()
        {
            state.ask(Action::Show(Dialog::Settings));
        }
        let on = state.mcp.is_on();
        let label = if on { "MCP ON" } else { "MCP OFF" };
        let hint = state.t(
            "Serveur pour agents IA, sur cet ordinateur seulement",
            "Server for AI agents, on this computer only",
        );
        let button = Button::new((
            egui::Atom::custom(egui::IdSalt::new("mcp-dot"), vec2(10.0, 10.0)),
            label,
        ));
        let response = button.atom_ui(ui);
        let color = if on { theme::GREEN } else { theme::MUTED };
        if let Some(rect) = response.rect(egui::IdSalt::new("mcp-dot")) {
            ui.painter().circle_filled(rect.center(), 4.5, color);
        }
        if response.response.on_hover_text(hint).clicked() {
            state.ask(Action::ToggleMcp);
        }
        let feedback = state.t("Retours", "Feedback");
        if labelled(ui, Icon::Feedback, feedback, false).clicked() {
            state.ask(Action::Show(Dialog::Bug));
        }
    });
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

pub fn numeric_toolbar(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let bounds = state.selection_bounds(w);
    let unit = state.unit();
    ui.horizontal_wrapped(|ui| {
        let b = bounds.unwrap_or_default();
        let enabled = bounds.is_some();
        ui.add_enabled_ui(enabled, |ui| {
            together(ui, "box", |ui| {
                let anchor = state.anchor_point(b);
                let (mut x, mut y) = (anchor.x, anchor.y);
                let (mut width, mut height) = (b.width(), b.height());
                let far = -10_000.0..=10_000.0;
                ui.label("X");
                let moved_x = length(ui, unit, &mut x, far.clone(), "X");
                ui.label("Y");
                let moved_y = length(ui, unit, &mut y, far, "Y");
                if moved_x || moved_y {
                    let ids = state.selection.clone();
                    state.run_live(w, Command::translate(ids, x - anchor.x, y - anchor.y));
                }
                let (short_w, short_h) = (state.t("L", "W"), "H");
                ui.label(short_w);
                let size = 0.001..=10_000.0;
                let wider = length(
                    ui,
                    unit,
                    &mut width,
                    size.clone(),
                    state.t("Largeur", "Width"),
                );
                ui.label(short_h);
                let taller = length(ui, unit, &mut height, size, state.t("Hauteur", "Height"));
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
        });
        let (icon, label) = if state.ratio_locked {
            (Icon::Lock, state.t("Proportions gardées", "Ratio kept"))
        } else {
            (Icon::Unlock, state.t("Proportions libres", "Ratio free"))
        };
        if IconButton::new(icon, label)
            .active(state.ratio_locked)
            .show(ui)
            .clicked()
        {
            state.ratio_locked = !state.ratio_locked;
        }
        let hint = state.t("Point fixe des modifications", "Point that stays in place");
        anchor_picker(ui, &mut state.anchor, hint);
        ui.separator();
        ui.add_enabled_ui(enabled, |ui| {
            together(ui, "rotation", |ui| rotation(ui, state, w));
        });
        let some = !state.selection.is_empty();
        for action in [Action::MirrorH, Action::MirrorV] {
            tool_button(ui, state, action, false, some);
        }
        ui.separator();
        let mut chosen = unit;
        for other in [Unit::Mm, Unit::Inch] {
            ui.selectable_value(&mut chosen, other, other.name());
        }
        state.settings.unit = chosen;
        ui.separator();
        let many = state.selection.len() > 1;
        for mode in [
            AlignMode::Left,
            AlignMode::CenterX,
            AlignMode::Right,
            AlignMode::Top,
            AlignMode::CenterY,
            AlignMode::Bottom,
        ] {
            tool_button(ui, state, Action::Align(mode), false, many);
        }
        for axis in [Axis::X, Axis::Y] {
            let three = state.selection.len() > 2;
            tool_button(ui, state, Action::Distribute(axis), false, three);
        }
        tool_button(ui, state, Action::Align(AlignMode::BedCenter), false, some);
        tool_button(ui, state, Action::Group, false, many);
        tool_button(ui, state, Action::Ungroup, false, some);
    });
}

fn rotation(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let (Some(bounds), [first, ..]) = (state.selection_bounds(w), &state.selection[..]) else {
        ui.label(state.t("Rotation", "Rotation"));
        ui.add(egui::DragValue::new(&mut 0.0).suffix("°"));
        return;
    };
    let current = w.project.shape(*first).map_or(0.0, |s| {
        let m = s.transform;
        m[1].atan2(m[0]).to_degrees()
    });
    let mut angle = (current * 100.0).round() / 100.0 + 0.0;
    ui.label("Rotation");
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
pub fn anchor_picker(ui: &mut Ui, anchor: &mut (u8, u8), hint: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(27.0, 27.0), Sense::click());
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
                (3.4, theme::CYAN_BRIGHT)
            } else {
                (1.8, theme::MUTED)
            };
            painter.circle_filled(center, radius, color);
        }
    }
    response.on_hover_text(hint);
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

/// Width of the tool bar: a second column when the window is low.
pub fn tools_width(height: f32) -> f32 {
    // 18 tools, a separator and the margins.
    let needed = 19.0 * (TOOL_PX + TOOL_GAP) + 12.0;
    let columns = if height < needed { 2.0 } else { 1.0 };
    columns * TOOL_PX + (columns - 1.0) * TOOL_GAP + 12.0
}

pub fn tools(ui: &mut Ui, state: &mut State) {
    let some = !state.selection.is_empty();
    let many = state.selection.len() > 1;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(TOOL_GAP, TOOL_GAP);
        for tool in [
            Tool::Select,
            Tool::Lines,
            Tool::Rectangle,
            Tool::Ellipse,
            Tool::Polygon,
            Tool::Nodes,
            Tool::Tabs,
            Tool::Text,
            Tool::Measure,
            Tool::MoveLaser,
        ] {
            let active = state.tool == tool;
            tool_button(ui, state, Action::Tool(tool), active, true);
        }
        ui.end_row();
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
        let stroke = Stroke::new(1.0, theme::BORDER);
        ui.painter().hline(line.x_range(), line.center().y, stroke);
        ui.end_row();
        for (action, enabled) in [
            (Action::Show(Dialog::Offset), some),
            (Action::Boolean(BooleanOp::Weld), some),
            (Action::Boolean(BooleanOp::Union), many),
            (Action::Boolean(BooleanOp::Difference), many),
            (Action::Boolean(BooleanOp::Intersection), many),
            (Action::Show(Dialog::GridArray), some),
            (Action::Show(Dialog::CircularArray), some),
            (Action::Show(Dialog::QrCode), true),
        ] {
            tool_button(ui, state, action, false, enabled);
        }
    });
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
        cell(ui, 80.0, format!("Zoom {:.0} %", state.view.percent()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let on = state.mcp.is_on();
            let text = if on {
                format!("MCP {}", state.settings.mcp.port)
            } else {
                lang.t("MCP arrêté", "MCP off").to_owned()
            };
            if ui
                .add(egui::Label::new(text).sense(Sense::click()))
                .on_hover_text(lang.t("Ouvrir les réglages MCP", "Open the MCP settings"))
                .clicked()
            {
                state.dialogs.settings_tab = crate::dialogs::SettingsTab::Mcp;
                state.ask(Action::Show(Dialog::Settings));
            }
            widgets::dot(ui, if on { theme::GREEN } else { theme::MUTED });
            ui.separator();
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
    state.job.start(w, &selection, purpose);
}
