//! Looks for problems before the job starts, and offers to fix them.

use crate::i18n::{Explain, Lang};
use crate::jobs::Background;
use crate::quick;
use crate::state::State;
use crate::theme;
use crate::widgets::{form, length, row, strong_button};
use cb_cam::check::energy_j_per_mm;
use cb_cam::{Fix, Issue, IssueKind, JobOptions, LayerOrder, Need, check, generate_toolpath};
use cb_controller::{MaterialSetting, Operation};
use cb_core::kurbo::Rect as BedRect;
use cb_core::{CutLayer, LayerId, Project, ShapeId};
use cb_mcp::{JobSettings, Workspace, workspace::layer_for_material};
use eframe::egui::{self, Painter, RichText, Stroke, StrokeKind, Ui};

/// Rounds of fixes in one click. Each one is checked again.
const MAX_ROUNDS: u32 = 12;

#[derive(Clone, PartialEq)]
struct Key {
    revision: u64,
    settings: JobSettings,
    only: Option<Vec<ShapeId>>,
    need: Need,
    brush: u64,
}

type Answer = Result<Vec<Issue>, cb_cam::CamError>;

#[derive(Default)]
pub struct Checks {
    task: Background<(Key, Answer)>,
    last: Option<(Key, Answer)>,
    /// Rounds left when everything is being fixed.
    rounds: u32,
    /// Place shown on the bed.
    look: Option<BedRect>,
}

impl Checks {
    pub fn is_busy(&self) -> bool {
        self.task.is_busy() || self.rounds > 0
    }

    pub fn issues(&self) -> Option<&[Issue]> {
        let (_, answer) = self.last.as_ref()?;
        answer.as_deref().ok()
    }
}

/// Energy to cut the sheet, from the settings known for this material.
pub fn need(state: &State, w: &Workspace) -> Need {
    let Some(profile) = w.profile() else {
        return Need::default();
    };
    let watts = profile.optical_power_w;
    let sheet = state.settings.sheet_mm;
    let far = |m: &MaterialSetting| (m.thickness_mm.unwrap_or(f64::INFINITY) - sheet).abs();
    let known = quick::settings(state, w)
        .filter(|m| Some(&m.material) == state.settings.material.as_ref())
        .filter(|m| m.operation == Operation::Cut && m.thickness_mm.is_some_and(|t| t > 0.0))
        .min_by(|a, b| far(a).total_cmp(&far(b)));
    let energy = known.and_then(|m| {
        let layer = layer_for_material(&CutLayer::new(LayerId::DEFAULT), m);
        // Twice as thick needs twice the energy, more or less.
        Some(energy_j_per_mm(&layer, watts) * sheet / m.thickness_mm?)
    });
    Need {
        watts,
        cut_j_per_mm: energy,
    }
}

fn look_for(project: &Project, options: &JobOptions, need: &Need) -> Answer {
    let toolpath = generate_toolpath(project, options)?;
    Ok(check(project, options, &toolpath, need))
}

fn layer_text(kind: &IssueKind, lang: Lang) -> Option<String> {
    Some(match (*kind, lang) {
        (IssueKind::OpenInFill(id), Lang::Fr) => {
            format!("{id} : des lignes ouvertes ne peuvent pas être remplies.")
        }
        (IssueKind::OpenInFill(id), Lang::En) => format!("{id}: open lines cannot be filled."),
        (
            IssueKind::WeakCut {
                layer,
                passes,
                needed,
            },
            Lang::Fr,
        ) => format!(
            "{layer} : ne traversera sans doute pas la plaque. Passes : {passes}, il en faudrait {needed}. Normal si c'est un simple marquage."
        ),
        (
            IssueKind::WeakCut {
                layer,
                passes,
                needed,
            },
            Lang::En,
        ) => format!(
            "{layer}: will probably not go through the sheet. Passes: {passes}, {needed} needed. Fine if it only marks the surface."
        ),
        (IssueKind::TooFast(id), Lang::Fr) => {
            format!("{id} : plus rapide que la machine. La gravure sera plus foncée que prévu.")
        }
        (IssueKind::TooFast(id), Lang::En) => {
            format!("{id}: faster than the machine. It will burn darker than planned.")
        }
        (IssueKind::Hidden(id), Lang::Fr) => {
            format!("{id} : caché à l'écran, mais il sera gravé.")
        }
        (IssueKind::Hidden(id), Lang::En) => format!("{id}: hidden on screen, but it will burn."),
        _ => return None,
    })
}

impl Explain for IssueKind {
    fn explain(&self, lang: Lang) -> String {
        if let Some(text) = layer_text(self, lang) {
            return text;
        }
        match (self, lang) {
            (Self::Duplicates(n), Lang::Fr) => {
                format!("Traits en double : {n}. Le laser passerait deux fois au même endroit.")
            }
            (Self::Duplicates(n), Lang::En) => {
                format!("Lines drawn twice: {n}. The laser would burn the same place again.")
            }
            (Self::NearlyClosed(n), Lang::Fr) => {
                format!("Contours presque fermés : {n}. La pièce resterait accrochée.")
            }
            (Self::NearlyClosed(n), Lang::En) => {
                format!("Outlines that almost close: {n}. The part would stay attached.")
            }
            (Self::ThinParts(n), Lang::Fr) => {
                format!("Endroits de moins de 1 mm de large : {n}. Ils risquent de casser.")
            }
            (Self::ThinParts(n), Lang::En) => {
                format!("Places less than 1 mm wide: {n}. They may break.")
            }
            (Self::CutsFirst, _) => lang
                .t(
                    "La découpe passe avant la gravure : la pièce peut bouger.",
                    "The cut comes before the engraving: the part may move.",
                )
                .into(),
            (Self::HolesLast, _) => lang
                .t(
                    "Le contour est coupé avant les trous : la pièce peut tomber trop tôt.",
                    "The outline is cut before the holes: the part may fall too early.",
                )
                .into(),
            (Self::OutsideBed, _) => lang
                .t(
                    "Une partie du travail sort du plateau.",
                    "Part of the job is outside the bed.",
                )
                .into(),
            _ => String::new(),
        }
    }
}

fn apply(state: &mut State, w: &mut Workspace, fix: Fix) {
    match fix {
        Fix::Command(command) => {
            state.run(w, command);
        }
        Fix::EngraveFirst => w.settings.order = LayerOrder::EngraveFirst,
        Fix::HolesFirst => w.settings.inner_first = true,
    }
}

/// Starts a new search when something changed, and goes on with the fixes.
fn refresh(ui: &Ui, state: &mut State, w: &mut Workspace) -> bool {
    if let Some(result) = state.checks.task.poll() {
        state.checks.last = Some(result);
    }
    let options = state.job.options(w, &state.selection);
    let key = Key {
        revision: w.registry.revision(),
        settings: w.settings.clone(),
        only: options.only.clone(),
        need: need(state, w),
        brush: state.job.brush.revision,
    };
    if state.checks.last.as_ref().is_some_and(|(k, _)| *k == key) {
        if state.checks.rounds > 0 {
            let next = state.checks.issues().and_then(|list| {
                let sure = list.iter().filter(|i| !i.kind.may_be_wanted());
                sure.filter_map(|i| i.fix.clone()).next()
            });
            state.checks.rounds -= 1;
            match next {
                Some(fix) => apply(state, w, fix),
                None => state.checks.rounds = 0,
            }
            ui.ctx().request_repaint();
        }
        return true;
    }
    // A value being dragged changes at every frame: wait for its end.
    if !state.checks.task.is_busy() && !ui.input(|i| i.pointer.any_down()) {
        let project = w.project.clone();
        state.checks.task.start(ui.ctx(), move || {
            let answer = look_for(&project, &options, &key.need);
            (key, answer)
        });
    }
    false
}

pub fn window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    ui.set_width(430.0);
    quick::material_menu(ui, state, w);
    form("check").show(ui, |ui| {
        let name = lang.t("Épaisseur de la plaque", "Sheet thickness");
        let unit = state.unit();
        row(ui, name, |ui| {
            length(ui, unit, &mut state.settings.sheet_mm, 0.1..=100.0, name);
            ui.weak(unit.name());
        });
    });
    let fresh = refresh(ui, state, w);
    ui.separator();
    let Some((_, answer)) = state.checks.last.clone() else {
        ui.spinner();
        return;
    };
    let list = match answer {
        Ok(list) => list,
        Err(e) => {
            ui.add(egui::Label::new(RichText::new(e.explain(lang)).color(theme::AMBER)).wrap());
            return;
        }
    };
    if list.is_empty() {
        state.checks.look = None;
        let text = if state.job.brush.is_on() {
            lang.t(
                "Retouche en cours : rien d'autre à vérifier.",
                "Touch-up in progress: nothing else to check.",
            )
        } else {
            lang.t("Rien à signaler.", "Nothing to report.")
        };
        ui.label(RichText::new(text).color(theme::GREEN).strong());
    }
    let mut chosen = None;
    for (index, issue) in list.iter().enumerate() {
        ui.push_id(index, |ui| {
            let color = if issue.kind.may_be_wanted() {
                theme::TEXT
            } else {
                theme::AMBER
            };
            let text = RichText::new(issue.kind.explain(lang)).color(color);
            ui.add(egui::Label::new(text).wrap());
            ui.horizontal(|ui| {
                if let Some(place) = issue.place
                    && ui.button(lang.t("Voir", "Show")).clicked()
                {
                    let around = place.width().max(place.height()).max(10.0) * 0.3;
                    state.view.fit(place.inflate(around, around));
                    state.checks.look = Some(place);
                }
                if let Some(fix) = &issue.fix {
                    let button = egui::Button::new(lang.t("Corriger", "Fix"));
                    if ui.add_enabled(fresh, button).clicked() {
                        chosen = Some(fix.clone());
                    }
                }
            });
        });
        ui.separator();
    }
    if let Some(fix) = chosen {
        state.checks.look = None;
        apply(state, w, fix);
    }
    let sure = list
        .iter()
        .filter(|i| i.fix.is_some() && !i.kind.may_be_wanted())
        .count();
    ui.horizontal(|ui| {
        if sure > 1 {
            let name = lang.t("Tout corriger", "Fix everything");
            if strong_button(ui, fresh && state.checks.rounds == 0, name).clicked() {
                state.checks.look = None;
                state.checks.rounds = MAX_ROUNDS;
                ui.ctx().request_repaint();
            }
        }
        if !fresh {
            ui.spinner();
        }
    });
    if need(state, w).cut_j_per_mm.is_none() {
        let text = lang.t(
            "Choisissez la machine et le matériau pour vérifier aussi que la découpe traverse.",
            "Choose the machine and the material to also check that the cut goes through.",
        );
        ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
    }
}

pub fn closed(state: &mut State) {
    state.checks.look = None;
    state.checks.rounds = 0;
}

/// Frame around the problem being looked at.
pub fn draw(painter: &Painter, state: &State) {
    if let Some(place) = state.checks.look {
        let r = state.view.rect_to_screen(place).expand(6.0);
        painter.rect_stroke(r, 3.0, Stroke::new(2.5, theme::RED), StrokeKind::Outside);
    }
}
