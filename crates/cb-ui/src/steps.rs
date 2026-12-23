//! The three steps of a job, and the bar at the top that leads to them.

use crate::actions::{Action, Dialog};
use crate::bars::{labelled, state_color};
use crate::i18n::{Lang, state_name};
use crate::icons::{Icon, paint};
use crate::state::State;
use crate::theme;
use cb_controller::ControllerState;
use cb_mcp::Workspace;
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Rect, Response, Role, Sense, Stroke, Ui,
    WidgetInfo, vec2,
};

pub const BAR_HEIGHT: f32 = 46.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Step {
    #[default]
    Draw,
    Tune,
    Run,
}

impl Step {
    pub const ALL: [Step; 3] = [Self::Draw, Self::Tune, Self::Run];

    pub fn name(self, lang: Lang) -> &'static str {
        match self {
            Self::Draw => lang.t("Dessiner", "Draw"),
            Self::Tune => lang.t("Régler", "Set up"),
            Self::Run => lang.t("Lancer", "Run"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Draw => Icon::Pencil,
            Self::Tune => Icon::Settings,
            Self::Run => Icon::Play,
        }
    }
}

fn step_button(ui: &mut Ui, step: Step, lang: Lang, active: bool) -> Response {
    let number = step as u8 + 1;
    let text = format!("{number}. {}", step.name(lang));
    let font = FontId::proportional(15.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.clone(), font, Color32::PLACEHOLDER);
    let size = vec2(galley.size().x + 62.0, BAR_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, active, &text));
    let (fill, ink) = if active {
        (theme::CYAN, Color32::WHITE)
    } else if response.hovered() || response.has_focus() {
        (theme::HOVER, theme::TEXT)
    } else {
        (Color32::TRANSPARENT, theme::MUTED)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, fill);
    painter.vline(
        rect.right(),
        rect.y_range(),
        Stroke::new(1.0, theme::RAISED),
    );
    let place = Rect::from_center_size(rect.left_center() + vec2(27.0, 0.0), vec2(18.0, 18.0));
    paint(painter, place, step.icon(), ink, ink);
    let at = rect.left_center() + vec2(45.0, -galley.size().y / 2.0);
    painter.galley(at, galley, ink);
    response
}

/// Button that leads to the next step, at the bottom of a column.
pub fn next(ui: &mut Ui, state: &mut State, step: Step) {
    let lang = state.lang();
    let text = format!("{} {}", lang.t("Suivant :", "Next:"), step.name(lang));
    let label = egui::RichText::new(text)
        .size(15.0)
        .strong()
        .color(Color32::WHITE);
    let size = vec2(ui.available_width(), 40.0);
    let button = egui::Button::new(label).fill(theme::CYAN);
    if crate::widgets::large(ui, true, size, button).clicked() {
        state.ask(Action::Go(step));
    }
}

pub fn bar(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let full = ui.max_rect();
    ui.painter().rect_filled(full, 0.0, theme::FIELD);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let wide = full.width() > 1150.0;
        let width = if wide { 128.0 } else { 46.0 };
        let (rect, _) = ui.allocate_exact_size(vec2(width, BAR_HEIGHT), Sense::hover());
        let place = Rect::from_center_size(rect.left_center() + vec2(24.0, 0.0), vec2(26.0, 26.0));
        cb_brand::logo::paint_logo(ui.painter(), place);
        if wide {
            ui.painter().text(
                rect.left_center() + vec2(46.0, 0.0),
                Align2::LEFT_CENTER,
                "CutBeam",
                FontId::proportional(16.0),
                theme::TEXT,
            );
        }
        for step in Step::ALL {
            if step_button(ui, step, lang, state.step == step).clicked() {
                state.ask(Action::Go(step));
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            ui.add_space(8.0);
            let name = lang.t("Paramètres", "Settings");
            if labelled(ui, Icon::Wrench, name, false).clicked() {
                state.ask(Action::Show(Dialog::Settings));
            }
            let name = lang.t("Aperçu", "Preview");
            if labelled(ui, Icon::Preview, name, state.preview.open).clicked() {
                state.ask(Action::Show(Dialog::Preview));
            }
            machine(ui, state, w);
            crate::bars::update(ui, state);
        });
    });
}

/// State of the machine. While it works, the button that stops it stays here,
/// whatever the step.
fn machine(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let now = w.controller.state().clone();
    if matches!(now, ControllerState::Running | ControllerState::Paused) {
        let label = egui::RichText::new(lang.t("Arrêter", "Stop"))
            .strong()
            .color(Color32::WHITE);
        let stop = egui::Button::new(label).fill(theme::RED);
        if ui.add(stop).clicked()
            && let Err(e) = w.controller.stop()
        {
            state.problem(&e);
        }
        let part = w.controller.progress().fraction();
        ui.label(format!("{:.0} %", part * 100.0));
    }
    let color = state_color(&now);
    let text = egui::RichText::new(state_name(&now, lang)).color(color);
    if now == ControllerState::Disconnected && state.step != Step::Run {
        // The way to the machine, for who is looking for it.
        let name = lang.t("Connecter la machine", "Connect the machine");
        if ui.button(name).clicked() {
            state.ask(Action::Go(Step::Run));
        }
        return;
    }
    if ui
        .add(egui::Label::new(text).sense(Sense::click()))
        .clicked()
    {
        state.ask(Action::Go(Step::Run));
    }
    crate::widgets::dot(ui, color);
}
