//! The page with every setting of the job: layers, order, start and end,
//! G-code, rotary, machine and presets. Each setting has its explanation, and
//! a search finds them all.

use crate::actions::{Action, Dialog};
use crate::art::{self, Art};
use crate::i18n::{Explain, Lang, mode_name, origin_name};
use crate::jobs::duration_text;
use crate::machine_panels::{choose_profile, confidence_note, materials, profile_picker};
use crate::settings::Unit;
use crate::state::{State, Tone};
use crate::theme;
use crate::widgets::{Number, call_it, combo, form, length, number, row, whole};
use cb_cam::{AirOutput, LayerOrder, PowerMode, RotaryKind, StartMode};
use cb_controller::{ControllerState, FirmwareKind};
use cb_core::{Command, CutLayer, CutMode, LayerId, Origin};
use cb_mcp::{Workspace, workspace::layer_for_material};
use eframe::egui::{
    self, Align, Color32, FontId, Frame, Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke,
    TextEdit, Ui, UiBuilder, vec2,
};

const NAME_WIDTH: f32 = 218.0;
const FIELD_WIDTH: f32 = 176.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Page {
    /// The layer chosen in the drawing.
    #[default]
    Layer,
    Path,
    StartEnd,
    Gcode,
    Rotary,
    Machine,
    Presets,
}

impl Page {
    pub const ALL: [Page; 7] = [
        Self::Layer,
        Self::Path,
        Self::StartEnd,
        Self::Gcode,
        Self::Rotary,
        Self::Machine,
        Self::Presets,
    ];
    const JOB: [Page; 4] = [Self::Path, Self::StartEnd, Self::Gcode, Self::Rotary];

    fn name(self, lang: Lang) -> &'static str {
        match self {
            Self::Layer => lang.t("Calque", "Layer"),
            Self::Path => lang.t("Ordre et trajets", "Order and paths"),
            Self::StartEnd => lang.t("Départ et fin", "Start and end"),
            Self::Gcode => lang.t("G-code et air", "G-code and air"),
            Self::Rotary => lang.t("Rotatif", "Rotary"),
            Self::Machine => lang.t("Machine", "Machine"),
            Self::Presets => lang.t("Préréglages", "Presets"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Level {
    Simple,
    #[default]
    Advanced,
    All,
}

struct Picked {
    name: String,
    help: String,
    art: Option<Art>,
}

#[derive(Default)]
pub struct Tune {
    pub page: Page,
    pub level: Level,
    pub query: String,
    preset_name: String,
    /// Setting under the mouse, explained at the right.
    picked: Option<Picked>,
}

/// Lower case without accents, to find "épaisseur" with "epaisseur".
fn plain(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'â' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' => 'o',
            'ù' | 'û' => 'u',
            'ç' => 'c',
            other => other,
        })
        .collect()
}

/// Draws the settings that match the level and the search.
struct Sheet<'a> {
    ui: &'a mut Ui,
    lang: Lang,
    unit: Unit,
    level: Level,
    query: String,
    section: Option<&'static str>,
    picked: &'a mut Option<Picked>,
    shown: usize,
}

struct About {
    level: Level,
    name: &'static str,
    help: &'static str,
    art: Option<Art>,
}

impl Sheet<'_> {
    /// Title of the settings that follow. Drawn with the first of them.
    fn section(&mut self, fr: &'static str, en: &'static str) {
        self.section = Some(self.lang.t(fr, en));
    }

    fn about(
        &self,
        level: Level,
        name: (&'static str, &'static str),
        help: (&'static str, &'static str),
    ) -> About {
        About {
            level,
            name: self.lang.t(name.0, name.1),
            help: self.lang.t(help.0, help.1),
            art: None,
        }
    }

    fn wants(&self, about: &About) -> bool {
        if self.query.is_empty() {
            return about.level <= self.level;
        }
        plain(about.name).contains(&self.query) || plain(about.help).contains(&self.query)
    }

    fn option(&mut self, about: About, field: impl FnOnce(&mut Ui, &str)) {
        if !self.wants(&about) {
            return;
        }
        self.shown += 1;
        if let Some(title) = self.section.take() {
            self.ui.add_space(10.0);
            let text = RichText::new(title).size(15.0).strong();
            self.ui.label(text.color(theme::CYAN_BRIGHT));
        }
        let width = self.ui.available_width();
        // Without room beside the field, the help is only at the right.
        let room = width - NAME_WIDTH - FIELD_WIDTH - 24.0;
        let help = (room > 130.0).then(|| {
            let font = FontId::proportional(12.0);
            let painter = self.ui.painter();
            painter.layout(about.help.to_owned(), font, theme::MUTED, room)
        });
        let height = help.as_ref().map_or(0.0, |g| g.size().y + 10.0).max(33.0);
        let (rect, _) = self
            .ui
            .allocate_exact_size(vec2(width, height), Sense::hover());
        let hovered = self.ui.rect_contains_pointer(rect);
        if hovered {
            self.ui.painter().rect_filled(rect, 0.0, theme::PANEL);
        }
        let line = Stroke::new(1.0, theme::RAISED);
        self.ui.painter().hline(rect.x_range(), rect.bottom(), line);
        let cell = |from: f32, width: f32| {
            let corner = rect.left_top() + vec2(from, 0.0);
            Rect::from_min_size(corner, vec2(width, height))
        };
        let row = Layout::left_to_right(Align::Center);
        let build = |at| UiBuilder::new().max_rect(at).layout(row);
        let mut name = self.ui.new_child(build(cell(6.0, NAME_WIDTH - 6.0)));
        name.add(egui::Label::new(about.name).truncate());
        let place = build(cell(NAME_WIDTH, FIELD_WIDTH)).id_salt(about.name);
        let mut child = self.ui.new_child(place);
        child.spacing_mut().interact_size = vec2(108.0, 24.0);
        child.spacing_mut().combo_width = FIELD_WIDTH;
        field(&mut child, about.name);
        if let Some(galley) = help {
            let at = cell(NAME_WIDTH + FIELD_WIDTH + 16.0, room).left_center();
            let at = at - vec2(0.0, galley.size().y / 2.0);
            self.ui.painter().galley(at, galley, theme::MUTED);
        }
        if hovered {
            *self.picked = Some(Picked {
                name: about.name.to_owned(),
                help: about.help.to_owned(),
                art: about.art,
            });
        }
    }

    fn mm(&mut self, about: About, value: &mut f64, range: std::ops::RangeInclusive<f64>) {
        let unit = self.unit;
        self.option(about, |ui, name| {
            length(ui, unit, value, range, name);
            ui.weak(unit.name());
        });
    }

    fn value(&mut self, about: About, value: &mut f64, look: Number<'_>) {
        self.option(about, |ui, name| {
            number(ui, value, look, name);
        });
    }

    fn switch(&mut self, about: About, value: &mut bool) {
        self.option(about, |ui, name| {
            switch(ui, value, name);
        });
    }
}

impl About {
    fn art(mut self, art: Art) -> Self {
        self.art = Some(art);
        self
    }
}

pub fn switch(ui: &mut Ui, on: &mut bool, name: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    let state = *on;
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, state, name));
    let part = ui.ctx().animate_bool(response.id, state);
    let fill = theme::BORDER.lerp_to_gamma(theme::CYAN, part);
    ui.painter().rect_filled(rect, 10.0, fill);
    if response.hovered() || response.has_focus() {
        let edge = Stroke::new(1.0, theme::CYAN_BRIGHT);
        ui.painter()
            .rect_stroke(rect, 10.0, edge, egui::StrokeKind::Inside);
    }
    let x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, part);
    let at = egui::pos2(x, rect.center().y);
    ui.painter().circle_filled(at, 7.0, Color32::WHITE);
}

fn percent(high: f64) -> Number<'static> {
    Number {
        range: 0.0..=high,
        speed: 0.5,
        decimals: 1,
        suffix: " %",
    }
}

/// Layers that hold a shape, and the one in use.
fn used_layers(state: &State, w: &Workspace) -> Vec<CutLayer> {
    let shapes = w.project.shapes();
    let used: Vec<LayerId> = shapes
        .iter()
        .flat_map(|s| s.leaves())
        .map(|l| l.shape.layer)
        .collect();
    w.project
        .layers
        .iter()
        .filter(|l| used.contains(&l.id) || l.id == state.layer)
        .cloned()
        .collect()
}

fn title(layer: &CutLayer, lang: Lang) -> String {
    let id = layer.id.to_string();
    let what = if layer.is_guide_layer() {
        lang.t("Guide", "Guide")
    } else {
        mode_name(layer.mode, lang)
    };
    if layer.name == id {
        format!("{id}  {what}")
    } else {
        format!("{id}  {}", layer.name)
    }
}

pub fn show(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let side = Frame::new()
        .fill(theme::PANEL)
        .inner_margin(Margin::same(9));
    let narrow = ui.available_width() < 1150.0;
    egui::Panel::left("tune-pages")
        .resizable(false)
        .exact_size(if narrow { 180.0 } else { 224.0 })
        .frame(side)
        .show(ui, |ui| {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| pages(ui, state, w));
        });
    egui::Panel::right("tune-help")
        .resizable(false)
        .exact_size(if narrow { 250.0 } else { 320.0 })
        .frame(side)
        .show(ui, |ui| {
            egui::Panel::bottom("tune-done")
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::NONE)
                .show(ui, |ui| {
                    let label = RichText::new(state.t("Terminé", "Done"))
                        .strong()
                        .color(Color32::WHITE);
                    let button = egui::Button::new(label).fill(theme::CYAN);
                    let size = vec2(ui.available_width(), 32.0);
                    if crate::widgets::large(ui, true, size, button).clicked() {
                        state.dialogs.close(Dialog::Tune);
                    }
                });
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| help(ui, state, w));
        });
    let page = Frame::new()
        .fill(theme::BACKGROUND)
        .inner_margin(Margin::symmetric(18, 10));
    egui::CentralPanel::default().frame(page).show(ui, |ui| {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt(state.tune.page as u8)
            .show(ui, |ui| content(ui, state, w));
    });
}

fn entry(ui: &mut Ui, active: bool, color: Option<[u8; 3]>, text: &str) -> bool {
    let size = vec2(ui.available_width(), 31.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, text));
    let fill = if active {
        theme::CYAN
    } else if response.hovered() || response.has_focus() {
        theme::HOVER
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, theme::ROUNDING, fill);
    let mut x = rect.left() + 10.0;
    if let Some(color) = color {
        let place = Rect::from_center_size(egui::pos2(x + 8.0, rect.center().y), vec2(16.0, 16.0));
        painter.rect(
            place,
            2.0,
            theme::rgb(color),
            Stroke::new(1.0, theme::MUTED),
            egui::StrokeKind::Outside,
        );
        x += 26.0;
    }
    let ink = if active { Color32::WHITE } else { theme::TEXT };
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        egui::TextStyle::Body.resolve(ui.style()),
        ink,
    );
    response.clicked()
}

fn pages(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let name = lang.t("Chercher un réglage", "Find a setting");
    let field = TextEdit::singleline(&mut state.tune.query)
        .hint_text(name)
        .desired_width(f32::INFINITY)
        .margin(Margin::symmetric(8, 6));
    call_it(&ui.add(field), name);
    let searching = !state.tune.query.trim().is_empty();
    let mut open = None;
    let caption = |ui: &mut Ui, fr, en| {
        ui.add_space(8.0);
        ui.weak(lang.t(fr, en));
    };
    caption(ui, "Calques du dessin", "Layers of the drawing");
    for layer in used_layers(state, w) {
        let active = !searching && state.tune.page == Page::Layer && layer.id == state.layer;
        if entry(ui, active, Some(layer.color), &title(&layer, lang)) {
            state.layer = layer.id;
            open = Some(Page::Layer);
        }
    }
    caption(ui, "Tout le travail", "The whole job");
    for page in Page::JOB {
        let active = !searching && state.tune.page == page;
        if entry(ui, active, None, page.name(lang)) {
            open = Some(page);
        }
    }
    caption(ui, "Atelier", "Workshop");
    for page in [Page::Machine, Page::Presets] {
        let active = !searching && state.tune.page == page;
        if entry(ui, active, None, page.name(lang)) {
            open = Some(page);
        }
    }
    if let Some(page) = open {
        state.tune.page = page;
        state.tune.query.clear();
        state.tune.picked = None;
    }
}

fn content(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let query = plain(state.tune.query.trim());
    let page = state.tune.page;
    ui.horizontal(|ui| {
        let heading = if !query.is_empty() {
            lang.t("Résultats", "Results").to_owned()
        } else if page == Page::Layer {
            let layer = w.project.layer(state.layer);
            layer.map_or_else(String::new, |l| title(l, lang))
        } else {
            page.name(lang).to_owned()
        };
        ui.add(egui::Label::new(RichText::new(heading).size(20.0).strong()).truncate());
        if !query.is_empty() || matches!(page, Page::Presets | Page::Rotary) {
            return;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for (level, fr, en) in [
                (Level::All, "Tout", "All"),
                (Level::Advanced, "Avancé", "Advanced"),
                (Level::Simple, "Simple", "Simple"),
            ] {
                let button = egui::Button::new(lang.t(fr, en))
                    .selected(state.tune.level == level)
                    .min_size(vec2(70.0, 26.0));
                if ui.add(button).clicked() {
                    state.tune.level = level;
                }
            }
        });
    });
    // Taken out while the page changes the rest of the state.
    let mut picked = state.tune.picked.take();
    let mut sheet = Sheet {
        lang,
        unit: state.unit(),
        level: state.tune.level,
        query: query.clone(),
        section: None,
        picked: &mut picked,
        shown: 0,
        ui,
    };
    if query.is_empty() {
        one_page(&mut sheet, page, state, w);
    } else {
        for page in [
            Page::Layer,
            Page::Path,
            Page::StartEnd,
            Page::Gcode,
            Page::Machine,
        ] {
            one_page(&mut sheet, page, state, w);
        }
        if sheet.shown == 0 {
            let text = lang.t(
                "Aucun réglage ne porte ce nom.",
                "No setting has this name.",
            );
            sheet.ui.add_space(12.0);
            sheet.ui.weak(text);
        }
    }
    state.tune.picked = picked;
}

fn one_page(s: &mut Sheet<'_>, page: Page, state: &mut State, w: &mut Workspace) {
    match page {
        Page::Layer => layer_page(s, state, w),
        Page::Path => path_page(s, w),
        Page::StartEnd => start_page(s, w),
        Page::Gcode => gcode_page(s, w),
        Page::Rotary => rotary_page(s, state, w),
        Page::Machine => machine_page(s, state, w),
        Page::Presets => presets_page(s.ui, state, w),
    }
}

fn layer_page(s: &mut Sheet<'_>, state: &mut State, w: &mut Workspace) {
    let Some(mut layer) = w.project.layer(state.layer).cloned() else {
        return;
    };
    let before = layer.clone();
    if s.query.is_empty() {
        presets_bar(s.ui, state, w, &mut layer);
    }
    if layer.is_guide_layer() {
        let text = s.lang.t(
            "Un guide aide à dessiner. Il ne va jamais au laser.",
            "A guide helps you draw. It never goes to the laser.",
        );
        s.ui.add_space(12.0);
        s.ui.label(text);
        return;
    }
    let top = w.settings.max_speed_mm_min;
    layer_power(s, &mut layer, top);
    match layer.mode {
        CutMode::Line => layer_cut(s, &mut layer),
        _ => layer_fill(s, &mut layer),
    }
    use Level::{Advanced, Simple};
    s.section("Air et envoi", "Air and output");
    let about = s.about(
        Simple,
        ("Assistance d'air", "Air assist"),
        (
            "Allume la pompe pendant ce calque",
            "Turns the pump on during this layer",
        ),
    );
    s.switch(about, &mut layer.air_assist);
    let about = s.about(
        Advanced,
        ("Envoyer au laser", "Send to the laser"),
        (
            "Éteint : le calque reste dans le dessin, mais ne brûle pas",
            "Off: the layer stays in the drawing, but does not burn",
        ),
    );
    s.switch(about, &mut layer.output_enabled);
    if layer != before {
        state.run_live(w, Command::UpdateLayer { layer });
    }
}

fn layer_power(s: &mut Sheet<'_>, layer: &mut CutLayer, top: f64) {
    use Level::{All, Simple};
    let lang = s.lang;
    s.section("Puissance et vitesse", "Power and speed");
    let about = s.about(
        Simple,
        ("Mode", "Mode"),
        (
            "Suivre le trait, remplir la surface, ou graver une photo",
            "Follow the line, fill the area, or engrave a photo",
        ),
    );
    s.option(about, |ui, name| {
        combo(
            ui,
            "tune-mode",
            name,
            150.0,
            mode_name(layer.mode, lang),
            |ui| {
                for mode in CutMode::ALL {
                    ui.selectable_value(&mut layer.mode, mode, mode_name(mode, lang));
                }
            },
        );
    });
    let about = s.about(
        Simple,
        ("Vitesse", "Speed"),
        ("Plus lent brûle plus profond", "Slower burns deeper"),
    );
    let mut speed = layer.speed_mm_per_min.min(top);
    let look = Number {
        range: 1.0..=top,
        speed: 20.0,
        decimals: 0,
        suffix: " mm/min",
    };
    let shown = speed;
    s.value(about, &mut speed, look);
    if speed != shown {
        layer.speed_mm_per_min = speed;
    }
    let about = s.about(
        Simple,
        ("Puissance", "Power"),
        (
            "Force du laser. Commencez bas, puis montez",
            "Strength of the laser. Start low, then go up",
        ),
    );
    s.value(about, &mut layer.max_power_pct, percent(100.0));
    layer.min_power_pct = layer.min_power_pct.min(layer.max_power_pct);
    if layer.mode == CutMode::Image {
        let about = s.about(
            Simple,
            ("Puissance minimale", "Lowest power"),
            (
                "Pour les gris les plus clairs, en niveaux de gris",
                "For the lightest grays, in grayscale",
            ),
        );
        let high = layer.max_power_pct;
        s.value(about, &mut layer.min_power_pct, percent(high));
    }
    let about = s.about(
        Simple,
        ("Passes", "Passes"),
        (
            "Nombre de fois où le laser repasse",
            "How many times the laser goes over",
        ),
    );
    s.option(about, |ui, name| {
        whole(ui, &mut layer.passes, 1..=100, name);
    });
    let about = s
        .about(
            All,
            ("Descente par passe", "Step down per pass"),
            (
                "Baisse la tête à chaque passe. Il faut un axe Z motorisé",
                "Lowers the head at each pass. Needs a motorised Z axis",
            ),
        )
        .art(Art::ZStep);
    s.mm(about, &mut layer.z_step_mm, 0.0..=20.0);
}

fn layer_cut(s: &mut Sheet<'_>, layer: &mut CutLayer) {
    use Level::{Advanced, All, Simple};
    s.section("Découpe", "Cutting");
    let about = s
        .about(
            Simple,
            ("Trait de coupe (kerf)", "Kerf"),
            (
                "Largeur brûlée par le laser. CutBeam décale le tracé de la moitié, pour que la pièce ait la bonne taille",
                "Width burnt by the laser. CutBeam shifts the path by half of it, so that parts have the right size",
            ),
        )
        .art(Art::Kerf);
    s.mm(about, &mut layer.kerf_mm, 0.0..=5.0);
    let about = s
        .about(
            Advanced,
            ("Dépasser le point de départ", "Overcut"),
            (
                "Continue un peu après avoir fermé le contour, pour bien le détacher",
                "Goes on a little after closing the outline, to free the part",
            ),
        )
        .art(Art::Overcut);
    s.mm(about, &mut layer.overcut_mm, 0.0..=20.0);
    let about = s
        .about(
            Advanced,
            ("Entrée hors de la pièce", "Lead-in"),
            (
                "Commence dans la chute, pour ne pas marquer le bord de la pièce",
                "Starts in the waste, to keep the edge of the part clean",
            ),
        )
        .art(Art::LeadIn);
    s.mm(about, &mut layer.lead_in_mm, 0.0..=20.0);
    let about = s
        .about(
            Advanced,
            ("Largeur des attaches", "Tab width"),
            (
                "Petits ponts non coupés, posés avec l'outil Attaches",
                "Small uncut bridges, placed with the Tabs tool",
            ),
        )
        .art(Art::Tabs);
    s.mm(about, &mut layer.tab_width_mm, 0.0..=50.0);
    let about = s.about(
        All,
        ("Attente au départ", "Pierce time"),
        (
            "Laser allumé sans bouger, pour percer un matériau épais. Attention aux flammes",
            "Laser on without moving, to go through thick material. Beware of flames",
        ),
    );
    let look = Number {
        range: 0.0..=3000.0,
        speed: 10.0,
        decimals: 0,
        suffix: " ms",
    };
    s.value(about, &mut layer.pierce_ms, look);
    let about = s
        .about(
            Advanced,
            ("Pointillés", "Dashes"),
            (
                "Coupe et saute, pour plier ou détacher à la main",
                "Cuts and skips, to fold or tear by hand",
            ),
        )
        .art(Art::Dashes);
    s.switch(about, &mut layer.perforated);
    if layer.perforated {
        let about = s
            .about(
                Advanced,
                ("Longueur coupée", "Cut length"),
                ("Longueur de chaque tiret", "Length of each dash"),
            )
            .art(Art::Dashes);
        s.mm(about, &mut layer.dash_mm, 0.1..=100.0);
        let about = s
            .about(
                Advanced,
                ("Longueur sautée", "Skipped length"),
                ("Vide entre deux tirets", "Gap between two dashes"),
            )
            .art(Art::Dashes);
        s.mm(about, &mut layer.skip_mm, 0.1..=100.0);
    }
}

fn layer_fill(s: &mut Sheet<'_>, layer: &mut CutLayer) {
    use Level::{Advanced, All, Simple};
    let sweeps = matches!(layer.mode, CutMode::Fill | CutMode::Image);
    let unit = s.unit;
    s.section("Remplissage", "Filling");
    let about = s
        .about(
            Simple,
            ("Intervalle", "Interval"),
            (
                "Écart entre deux lignes. Plus petit : plus foncé et plus long",
                "Gap between two lines. Smaller is darker and slower",
            ),
        )
        .art(Art::Interval);
    s.option(about, |ui, name| {
        length(ui, unit, &mut layer.interval_mm, 0.01..=50.0, name);
        ui.weak(format!("{:.0} dpi", 25.4 / layer.interval_mm));
    });
    if sweeps {
        let about = s
            .about(
                Advanced,
                ("Angle", "Angle"),
                ("Direction des lignes", "Direction of the lines"),
            )
            .art(Art::Angle);
        let look = Number {
            range: -360.0..=360.0,
            speed: 1.0,
            decimals: 1,
            suffix: "°",
        };
        s.value(about, &mut layer.fill_angle_deg, look);
    }
    if layer.mode == CutMode::Fill {
        let about = s
            .about(
                Advanced,
                ("Croisé", "Crossed"),
                (
                    "Repasse à 90 degrés, pour un fond plus régulier",
                    "Goes over again at 90 degrees, for an even result",
                ),
            )
            .art(Art::Cross);
        s.switch(about, &mut layer.cross_hatch);
    }
    if layer.mode != CutMode::Image {
        let about = s
            .about(
                Simple,
                ("Contour après remplissage", "Outline after filling"),
                (
                    "Suit le bord à la fin, pour des lettres plus nettes",
                    "Follows the edge at the end, for sharper letters",
                ),
            )
            .art(Art::Outline);
        s.switch(about, &mut layer.outline);
    }
    if !sweeps {
        return;
    }
    let about = s
        .about(
            Advanced,
            ("Aller-retour", "Both ways"),
            (
                "Grave dans les deux sens : deux fois plus rapide",
                "Engraves in both directions: twice as fast",
            ),
        )
        .art(Art::BothWays);
    s.switch(about, &mut layer.bidirectional);
    if layer.bidirectional {
        let about = s
            .about(
                All,
                ("Décalage du retour", "Way back offset"),
                (
                    "Corrige des bords en dents de scie, quand l'aller et le retour ne tombent pas en face",
                    "Fixes jagged edges, when the two directions do not line up",
                ),
            )
            .art(Art::ScanOffset);
        s.mm(about, &mut layer.scan_offset_mm, -2.0..=2.0);
    }
    let about = s
        .about(
            Advanced,
            ("Dépassement", "Overscan"),
            (
                "Élan laser éteint de chaque côté, pour ne pas brûler les bords",
                "Run-up with the laser off at each side, to avoid burnt edges",
            ),
        )
        .art(Art::Overscan);
    s.mm(about, &mut layer.overscan_mm, 0.0..=50.0);
}

/// Choose, save or copy a whole set of values.
fn presets_bar(ui: &mut Ui, state: &mut State, w: &Workspace, layer: &mut CutLayer) {
    let lang = state.lang();
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        let name = lang.t("Appliquer un préréglage", "Apply a preset");
        let own = &state.settings.presets;
        let materials = &state.settings.materials;
        let shared = w.profile().map_or(&[][..], |p| &p.materials[..]);
        let mut chosen = None;
        combo(ui, "presets", name, 210.0, name, |ui| {
            for preset in own {
                if ui.selectable_label(false, &preset.name).clicked() {
                    chosen = Some(from_preset(layer, preset));
                }
            }
            for m in materials.iter().chain(shared) {
                let name = lang.t(&m.name_fr, &m.name_en);
                if ui.selectable_label(false, name).clicked() {
                    chosen = Some(layer_for_material(layer, m));
                }
            }
            if own.is_empty() && materials.is_empty() && shared.is_empty() {
                let text = lang.t("Choisissez d'abord une machine.", "Choose a machine first.");
                ui.weak(text);
            }
        });
        if let Some(new) = chosen {
            *layer = new;
        }
        let name = lang.t("Copier vers…", "Copy to…");
        let mut target = None;
        combo(ui, "copy-to", name, 105.0, name, |ui| {
            for other in w.project.layers.iter().filter(|l| !l.is_guide_layer()) {
                let label = title(other, lang);
                if other.id != layer.id && ui.selectable_label(false, label).clicked() {
                    target = Some(other.clone());
                }
            }
        });
        if let Some(other) = target {
            state.copy_layer = Some(from_preset(&other, layer));
        }
        let hint = lang.t("Nom du préréglage", "Preset name");
        let field = TextEdit::singleline(&mut state.tune.preset_name)
            .hint_text(hint)
            .desired_width(130.0);
        call_it(&ui.add(field), hint);
        let name = state.tune.preset_name.trim().to_owned();
        let button = egui::Button::new(lang.t("Enregistrer", "Save"));
        if ui.add_enabled(!name.is_empty(), button).clicked() {
            let presets = &mut state.settings.presets;
            presets.retain(|p| p.name != name);
            presets.push(CutLayer {
                name,
                ..layer.clone()
            });
            state.tune.preset_name.clear();
            state.toast(Tone::Good, lang.t("Préréglage enregistré", "Preset saved"));
        }
    });
}

/// Values of a preset, with the name and colour of the layer.
pub fn from_preset(layer: &CutLayer, preset: &CutLayer) -> CutLayer {
    CutLayer {
        id: layer.id,
        name: layer.name.clone(),
        color: layer.color,
        visible: layer.visible,
        output_enabled: layer.output_enabled,
        ..preset.clone()
    }
}

fn path_page(s: &mut Sheet<'_>, w: &mut Workspace) {
    use Level::{Advanced, All, Simple};
    let lang = s.lang;
    s.section("Ordre", "Order");
    let name = |order| match order {
        LayerOrder::EngraveFirst => lang.t("Gravures d'abord", "Engrave first"),
        LayerOrder::ByNumber => lang.t("Par numéro", "By number"),
    };
    let about = s.about(
        Simple,
        ("Ordre des calques", "Order of the layers"),
        (
            "Graver avant de couper évite que la pièce bouge",
            "Engraving before cutting keeps the part from moving",
        ),
    );
    let settings = &mut w.settings;
    s.option(about, |ui, label| {
        combo(ui, "tune-order", label, 150.0, name(settings.order), |ui| {
            for order in [LayerOrder::EngraveFirst, LayerOrder::ByNumber] {
                ui.selectable_value(&mut settings.order, order, name(order));
            }
        });
    });
    let about = s
        .about(
            Advanced,
            ("Trous avant le contour", "Holes before the outline"),
            (
                "Coupe l'intérieur d'abord, tant que la pièce tient encore",
                "Cuts the inside first, while the part still holds",
            ),
        )
        .art(Art::InnerFirst);
    s.switch(about, &mut settings.inner_first);
    let about = s
        .about(
            Advanced,
            ("Trajet le plus court", "Shortest way"),
            (
                "Va au contour le plus proche. Éteint : suit l'ordre du dessin",
                "Goes to the nearest outline. Off: follows the order of the drawing",
            ),
        )
        .art(Art::ShortPath);
    s.switch(about, &mut settings.shortest_path);
    s.section("Précision", "Precision");
    let about = s.about(
        All,
        ("Précision des courbes", "Curve precision"),
        (
            "Écart permis entre une courbe et les petits traits qui la suivent",
            "Gap allowed between a curve and the short lines that follow it",
        ),
    );
    let look = Number {
        range: 0.001..=1.0,
        speed: 0.001,
        decimals: 3,
        suffix: " mm",
    };
    s.value(about, &mut settings.tolerance_mm, look);
}

/// Name of one of the nine points of a box.
pub fn point_name(point: (u8, u8), lang: Lang) -> &'static str {
    match point {
        (0, 2) => lang.t("Haut gauche", "Top left"),
        (1, 2) => lang.t("Haut", "Top"),
        (2, 2) => lang.t("Haut droite", "Top right"),
        (0, 1) => lang.t("Gauche", "Left"),
        (2, 1) => lang.t("Droite", "Right"),
        (0, 0) => lang.t("Bas gauche", "Bottom left"),
        (1, 0) => lang.t("Bas", "Bottom"),
        (2, 0) => lang.t("Bas droite", "Bottom right"),
        _ => lang.t("Centre", "Center"),
    }
}

pub fn point_combo(ui: &mut Ui, id: &str, name: &str, point: &mut (u8, u8), lang: Lang) {
    combo(ui, id, name, 104.0, point_name(*point, lang), |ui| {
        for y in (0..3).rev() {
            for x in 0..3 {
                ui.selectable_value(point, (x, y), point_name((x, y), lang));
            }
        }
    });
}

fn start_page(s: &mut Sheet<'_>, w: &mut Workspace) {
    use Level::{Advanced, Simple};
    let lang = s.lang;
    let unit = s.unit;
    let bed = w.project.bed.rect();
    let rotary = w.settings.rotary.enabled;
    let settings = &mut w.settings;
    s.section("Départ", "Start");
    let about = s.about(
        Simple,
        ("Où graver", "Where to burn"),
        (
            "Comme dessiné : à la place exacte sur le plateau. Depuis la tête : là où est la tête",
            "As drawn: at the exact place on the bed. From the head: where the head is",
        ),
    );
    let name = |mode| match mode {
        StartMode::Absolute => lang.t("Comme dessiné", "As drawn"),
        StartMode::CurrentPosition => lang.t("Depuis la tête", "From the head"),
    };
    s.option(about, |ui, label| {
        if rotary {
            ui.label(name(StartMode::CurrentPosition));
            return;
        }
        combo(ui, "tune-start", label, 150.0, name(settings.start), |ui| {
            for mode in [StartMode::Absolute, StartMode::CurrentPosition] {
                ui.selectable_value(&mut settings.start, mode, name(mode));
            }
        });
    });
    if rotary || settings.start == StartMode::CurrentPosition {
        let about = s.about(
            Simple,
            ("Point sous la tête", "Point under the head"),
            (
                "Partie du dessin qui se trouve sous la tête au départ",
                "Part of the drawing that is under the head at the start",
            ),
        );
        s.option(about, |ui, label| {
            let mut point = (settings.anchor.x, settings.anchor.y);
            point_combo(ui, "tune-anchor", label, &mut point, lang);
            (settings.anchor.x, settings.anchor.y) = point;
        });
    }
    s.section("Fin", "End");
    let about = s.about(
        Simple,
        ("Tête à la fin", "Head at the end"),
        (
            "Où va la tête quand le travail est fini, laser éteint",
            "Where the head goes when the job is done, laser off",
        ),
    );
    let absolute = !rotary && settings.start == StartMode::Absolute;
    let now = match (settings.park, settings.return_home) {
        (Some(_), _) if absolute => 2,
        (_, true) => 0,
        _ => 1,
    };
    let names = [
        lang.t("Revient au départ", "Goes back"),
        lang.t("Reste sur place", "Stays there"),
        lang.t("À un endroit choisi", "At a chosen place"),
    ];
    let mut next = now;
    s.option(about, |ui, label| {
        combo(ui, "tune-end", label, 150.0, names[now], |ui| {
            for (i, name) in names.iter().enumerate() {
                if i < 2 || absolute {
                    ui.selectable_value(&mut next, i, *name);
                }
            }
        });
    });
    if next != now {
        settings.return_home = next == 0;
        settings.park = (next == 2).then_some([0.0, bed.y1]);
    }
    if let Some([x, y]) = settings.park.as_mut().filter(|_| absolute) {
        let about = s.about(
            Advanced,
            ("Place de repos", "Parking place"),
            (
                "Point du plateau, mesuré comme dans le dessin",
                "Point of the bed, measured as in the drawing",
            ),
        );
        s.option(about, |ui, _| {
            ui.spacing_mut().interact_size.x = 56.0;
            ui.label("X");
            length(ui, unit, x, bed.x0..=bed.x1, "X");
            ui.label("Y");
            length(ui, unit, y, bed.y0..=bed.y1, "Y");
        });
    }
}

fn gcode_page(s: &mut Sheet<'_>, w: &mut Workspace) {
    use Level::{Advanced, All};
    let lang = s.lang;
    let settings = &mut w.settings;
    s.section("Air", "Air");
    let about = s.about(
        Advanced,
        ("Sortie de la pompe", "Pump output"),
        (
            "Commande qui allume l'air. M8 convient à la plupart des machines",
            "Command that turns the air on. M8 suits most machines",
        ),
    );
    s.option(about, |ui, label| {
        combo(ui, "tune-air", label, 90.0, settings.air.word(), |ui| {
            for air in [AirOutput::M8, AirOutput::M7] {
                ui.selectable_value(&mut settings.air, air, air.word());
            }
        });
    });
    s.section("Lignes ajoutées", "Added lines");
    for (value, example, about) in [
        (
            &mut settings.start_gcode,
            "M106 S255",
            s.about(
                Level::Advanced,
                ("G-code de début", "G-code at the start"),
                (
                    "Envoyé avant le travail, une commande par ligne. Le laser est coupé juste après",
                    "Sent before the job, one command per line. The laser is turned off right after",
                ),
            ),
        ),
        (
            &mut settings.end_gcode,
            "M107",
            s.about(
                Level::Advanced,
                ("G-code de fin", "G-code at the end"),
                (
                    "Envoyé après le retour de la tête, une commande par ligne",
                    "Sent after the head has come back, one command per line",
                ),
            ),
        ),
    ] {
        if !s.wants(&about) {
            continue;
        }
        s.shown += 1;
        if let Some(title) = s.section.take() {
            s.ui.add_space(10.0);
            let text = RichText::new(title).size(15.0).strong();
            s.ui.label(text.color(theme::CYAN_BRIGHT));
        }
        s.ui.add_space(6.0);
        s.ui.label(about.name);
        note(s.ui, about.help);
        let field = TextEdit::multiline(value)
            .desired_rows(4)
            .desired_width(f32::INFINITY)
            .font(egui::TextStyle::Monospace)
            .hint_text(example);
        call_it(&s.ui.add(field), about.name);
    }
    if s.query.is_empty() && s.level >= All {
        let text = lang.t(
            "Le bouton Enregistrer le G-code, dans l'onglet Laser, permet de relire le résultat.",
            "The Save G-code button, in the Laser tab, lets you read the result.",
        );
        s.ui.add_space(8.0);
        note(s.ui, text);
    }
}

fn note(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
}

fn rotary_page(s: &mut Sheet<'_>, state: &mut State, w: &mut Workspace) {
    use Level::Simple;
    let lang = s.lang;
    // Always whole: a half set rotary turns too much or too little.
    s.level = Level::All;
    let r = &mut w.settings.rotary;
    s.section("Accessoire", "Attachment");
    let about = s.about(
        Simple,
        (
            "Rotatif branché à la place de Y",
            "Rotary plugged in place of Y",
        ),
        (
            "Le moteur Y fait tourner l'objet. La prise d'origine est bloquée",
            "The Y motor turns the object. Homing is blocked",
        ),
    );
    s.switch(about, &mut r.enabled);
    let name = |kind| match kind {
        RotaryKind::Chuck => lang.t("Mandrin", "Chuck"),
        RotaryKind::Rollers => lang.t("Rouleaux", "Rollers"),
    };
    let about = s.about(
        Simple,
        ("Type", "Type"),
        (
            "Le mandrin serre l'objet. Sur des rouleaux, il est posé",
            "A chuck holds the object. On rollers, it lies",
        ),
    );
    s.option(about, |ui, label| {
        combo(ui, "tune-rotary", label, 150.0, name(r.kind), |ui| {
            for kind in [RotaryKind::Chuck, RotaryKind::Rollers] {
                ui.selectable_value(&mut r.kind, kind, name(kind));
            }
        });
    });
    s.section("Mesures", "Sizes");
    let about = s.about(
        Simple,
        ("Diamètre de l'objet", "Object diameter"),
        (
            "Mesurez là où le laser grave",
            "Measure where the laser engraves",
        ),
    );
    s.mm(about, &mut r.object_diameter_mm, 0.5..=10_000.0);
    if r.kind == RotaryKind::Rollers {
        let about = s.about(
            Simple,
            ("Diamètre des rouleaux", "Roller diameter"),
            (
                "Celui du rouleau que le moteur entraîne",
                "The one of the roller that the motor drives",
            ),
        );
        s.mm(about, &mut r.roller_diameter_mm, 0.5..=10_000.0);
    }
    let about = s.about(
        Simple,
        ("Distance Y pour un tour", "Y distance for one turn"),
        (
            "Faites une marque, testez, puis corrigez jusqu'à un tour exact",
            "Make a mark, test, then correct until it turns exactly once",
        ),
    );
    s.mm(about, &mut r.travel_per_turn_mm, 0.5..=10_000.0);
    let about = s.about(
        Simple,
        ("Sens inverse", "Other direction"),
        (
            "Si le dessin sort en miroir",
            "If the drawing comes out mirrored",
        ),
    );
    s.switch(about, &mut r.reversed);
    let unit = s.unit;
    let text = lang.t(
        "Hauteur de dessin pour un tour d'objet :",
        "Drawing height for one turn of the object:",
    );
    let around = unit.show(r.circumference_mm());
    let digits = unit.decimals();
    s.ui.add_space(8.0);
    s.ui.label(format!("{text} {around:.digits$} {}", unit.name()));
    let turn = r.travel_per_turn_mm * if r.reversed { -1.0 } else { 1.0 };
    let speed = state
        .settings
        .jog_speed_mm_min
        .min(w.settings.max_speed_mm_min);
    let idle = w.settings.rotary.enabled && *w.controller.state() == ControllerState::Idle;
    let button = egui::Button::new(lang.t("Tester un tour", "Test one turn"));
    if s.ui.add_enabled(idle, button).clicked()
        && let Err(e) = w.controller.jog_by(0.0, turn, speed)
    {
        state.problem(&e);
    }
}

fn machine_page(s: &mut Sheet<'_>, state: &mut State, w: &mut Workspace) {
    use Level::{Advanced, All, Simple};
    let lang = s.lang;
    let unit = s.unit;
    if s.query.is_empty() {
        s.ui.add_space(6.0);
        s.ui.label(lang.t("Marque et modèle", "Brand and model"));
        if let Some(id) = profile_picker(s.ui, w, "tune", lang.t("Choisir…", "Choose…")) {
            choose_profile(state, w, &id);
        }
        confidence_note(s.ui, state, w);
        s.ui.horizontal_wrapped(|ui| {
            let name = lang.t("Assistant machine…", "Machine assistant…");
            if ui.button(name).clicked() {
                state.ask(Action::Show(Dialog::MachineAssistant));
            }
            let name = lang.t("Test de matériau…", "Material test…");
            if ui.button(name).clicked() {
                state.ask(Action::Show(Dialog::MaterialTest));
            }
            if let Some(info) = w.controller.firmware().cloned() {
                crate::settings_window::read_settings(ui, state, w, &info);
            }
        });
    }
    let mut bed = w.project.bed.clone();
    s.section("Plateau", "Bed");
    let about = s.about(
        Simple,
        ("Taille du plateau", "Bed size"),
        (
            "Surface que la tête peut atteindre",
            "Area that the head can reach",
        ),
    );
    s.option(about, |ui, _| {
        ui.spacing_mut().interact_size.x = 58.0;
        let (x, y) = (lang.t("Largeur", "Width"), lang.t("Profondeur", "Depth"));
        length(ui, unit, &mut bed.width_mm, 1.0..=20_000.0, x);
        ui.label("×");
        length(ui, unit, &mut bed.height_mm, 1.0..=20_000.0, y);
        ui.weak(unit.name());
    });
    let about = s.about(
        Advanced,
        ("Origine machine", "Machine origin"),
        (
            "Coin où la machine place son zéro",
            "Corner where the machine puts its zero",
        ),
    );
    s.option(about, |ui, label| {
        let shown = origin_name(bed.origin, lang);
        combo(ui, "tune-origin", label, 150.0, shown, |ui| {
            for origin in Origin::ALL {
                ui.selectable_value(&mut bed.origin, origin, origin_name(origin, lang));
            }
        });
    });
    if bed != w.project.bed {
        let machine = w.project.machine.clone();
        state.run_live(w, Command::SetBed { bed, machine });
        state.zoom_to_fit = true;
    }
    let profile_homes = w.profile().is_none_or(|p| p.has_homing);
    let settings = &mut w.settings;
    let look = |high: f64, suffix| Number {
        range: 1.0..=high,
        speed: 10.0,
        decimals: 0,
        suffix,
    };
    s.section("Limites", "Limits");
    let about = s.about(
        Simple,
        ("Vitesse maximale", "Top speed"),
        (
            "La machine ne va pas plus vite ($110)",
            "The machine does not go faster ($110)",
        ),
    );
    s.value(about, &mut settings.max_speed_mm_min, look(1e6, " mm/min"));
    let about = s.about(
        Advanced,
        ("Accélération", "Acceleration"),
        (
            "Sert à estimer la durée ($120)",
            "Used to estimate the time ($120)",
        ),
    );
    s.value(about, &mut settings.acceleration_mm_s2, look(1e5, " mm/s²"));
    let about = s.about(
        Simple,
        ("Capteurs de fin de course", "Limit switches"),
        (
            "Éteint : la machine ne trouve pas son origine seule, CutBeam demande où est la tête",
            "Off: the machine cannot find its origin, CutBeam asks where the head is",
        ),
    );
    let mut switches = settings.homing.unwrap_or(profile_homes);
    s.switch(about, &mut switches);
    if switches != settings.homing.unwrap_or(profile_homes) {
        settings.homing = Some(switches);
    }
    s.section("Laser", "Laser");
    let about = s.about(
        Advanced,
        ("Puissance pendant les virages", "Power in the turns"),
        (
            "M4 baisse la puissance quand la tête ralentit. M3 la garde constante",
            "M4 lowers the power when the head slows down. M3 keeps it constant",
        ),
    );
    let name = |mode| match mode {
        PowerMode::Dynamic => lang.t("Suit la vitesse (M4)", "Follows the speed (M4)"),
        PowerMode::Constant => lang.t("Constante (M3)", "Constant (M3)"),
    };
    s.option(about, |ui, label| {
        combo(
            ui,
            "tune-power",
            label,
            160.0,
            name(settings.power_mode),
            |ui| {
                for mode in [PowerMode::Dynamic, PowerMode::Constant] {
                    ui.selectable_value(&mut settings.power_mode, mode, name(mode));
                }
            },
        );
    });
    let about = s.about(
        Advanced,
        ("Valeur S à pleine puissance", "S value at full power"),
        (
            "Doit être égale à $30 de la machine",
            "Must be the same as $30 on the machine",
        ),
    );
    s.value(about, &mut settings.s_max, look(1e6, ""));
    s.section("Liaison", "Link");
    let about = s.about(
        Advanced,
        ("Firmware", "Firmware"),
        (
            "Langage de la carte. GRBL dans la plupart des cas",
            "Language of the board. GRBL in most cases",
        ),
    );
    s.option(about, |ui, label| {
        combo(
            ui,
            "tune-firmware",
            label,
            150.0,
            settings.firmware.label(),
            |ui| {
                for kind in FirmwareKind::ALL {
                    ui.selectable_value(&mut settings.firmware, kind, kind.label());
                }
            },
        );
    });
    let about = s.about(
        All,
        ("Vitesse du port", "Baud rate"),
        (
            "115200 sur presque toutes les machines",
            "115200 on almost every machine",
        ),
    );
    s.option(about, |ui, label| {
        let shown = settings.baud_rate.to_string();
        combo(ui, "tune-baud", label, 150.0, shown, |ui| {
            for rate in [9600, 57_600, 115_200, 230_400, 250_000, 921_600] {
                ui.selectable_value(&mut settings.baud_rate, rate, rate.to_string());
            }
        });
    });
    if s.query.is_empty() && s.level == All {
        s.ui.add_space(12.0);
        let name = lang.t("Liste de machines en ligne", "Online machine list");
        s.ui.label(name);
        let field = TextEdit::singleline(&mut state.settings.catalog_url)
            .hint_text("https://…/machines_presets.json")
            .desired_width(420.0);
        call_it(&s.ui.add(field), name);
        crate::dialogs::web(s.ui, state, w);
    }
}

pub fn presets_page(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    ui.add_space(8.0);
    ui.strong(lang.t("Mes préréglages complets", "My full presets"));
    if state.settings.presets.is_empty() {
        let text = lang.t(
            "Aucun. Réglez un calque, donnez un nom, puis Enregistrer.",
            "None. Set a layer, give a name, then Save.",
        );
        note(ui, text);
    }
    let mut remove = None;
    let mut apply = None;
    for (index, preset) in state.settings.presets.iter().enumerate() {
        ui.push_id(("preset", index), |ui| {
            ui.horizontal(|ui| {
                if ui.button(lang.t("Appliquer", "Apply")).clicked() {
                    apply = Some(preset.clone());
                }
                if ui.button(lang.t("Supprimer", "Delete")).clicked() {
                    remove = Some(index);
                }
                let text = format!(
                    "{}   {}, {:.0} mm/min, {:.0} %",
                    preset.name,
                    mode_name(preset.mode, lang),
                    preset.speed_mm_per_min,
                    preset.max_power_pct
                );
                ui.add(egui::Label::new(text).truncate());
            });
        });
    }
    if let Some(index) = remove {
        state.settings.presets.remove(index);
    }
    if let (Some(preset), Some(layer)) = (apply, w.project.layer(state.layer)) {
        let layer = from_preset(layer, &preset);
        if state.run(w, Command::UpdateLayer { layer }).is_some() {
            let text = format!("{} : {}", state.layer, preset.name);
            state.toast(Tone::Good, text);
        }
    }
    ui.add_space(10.0);
    ui.separator();
    ui.strong(lang.t("Matériaux", "Materials"));
    materials(ui, state, w);
}

/// Column at the right: the drawing, the time, and the setting in question.
fn help(ui: &mut Ui, state: &mut State, w: &Workspace) {
    let lang = state.lang();
    let bed = (w.project.bed.width_mm, w.project.bed.height_mm);
    let (painter, place) = art::bed_page(ui, 190.0, bed);
    let on_layer = state.tune.page == Page::Layer;
    if let Some(summary) = state.estimates.summary() {
        for outline in &summary.outlines {
            let chosen = !on_layer || outline.layer == state.layer;
            let color = if chosen {
                outline.color
            } else {
                Color32::from_gray(205)
            };
            let stroke = Stroke::new(if chosen { 1.6 } else { 1.0 }, color);
            let points = outline.points.iter().map(|p| place(*p)).collect();
            painter.add(if outline.closed {
                egui::Shape::closed_line(points, stroke)
            } else {
                egui::Shape::line(points, stroke)
            });
        }
    }
    ui.add_space(4.0);
    numbers(ui, state);
    if ui
        .button(lang.t("Voir la simulation", "See the simulation"))
        .clicked()
    {
        state.ask(Action::Show(Dialog::Preview));
    }
    ui.separator();
    match &state.tune.picked {
        Some(picked) => {
            ui.label(RichText::new(&picked.name).size(15.0).strong());
            if let Some(art) = picked.art {
                art::show(ui, art);
            }
            ui.add(egui::Label::new(&picked.help).wrap());
        }
        None => {
            let text = lang.t(
                "Passez la souris sur un réglage pour le comprendre.",
                "Move the mouse over a setting to understand it.",
            );
            note(ui, text);
        }
    }
}

/// Time, length and warnings of the job.
pub fn numbers(ui: &mut Ui, state: &State) {
    let lang = state.lang();
    let unit = state.unit();
    let busy = state.estimates.is_late();
    // An old problem may be solved already.
    let known = state.estimates.summary();
    let Some(summary) = known.filter(|s| !(busy && s.job.is_err())) else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.weak(lang.t("Calcul du travail…", "Computing the job…"));
        });
        return;
    };
    let estimate = match &summary.job {
        Ok(estimate) => estimate,
        Err(e) => {
            let text = RichText::new(e.explain(lang)).color(theme::AMBER);
            ui.add(egui::Label::new(text).wrap());
            return;
        }
    };
    form("numbers").show(ui, |ui| {
        row(ui, lang.t("Durée estimée", "Estimated time"), |ui| {
            ui.strong(duration_text(estimate.stats.estimated_duration_sec));
            if busy {
                ui.add(egui::Spinner::new().size(12.0));
            }
        });
        row(ui, lang.t("Laser allumé", "Laser on"), |ui| {
            ui.label(match unit {
                Unit::Mm => format!("{:.2} m", estimate.stats.cut_distance_mm / 1000.0),
                Unit::Inch => format!("{:.1} in", unit.show(estimate.stats.cut_distance_mm)),
            })
        });
        row(ui, lang.t("Taille", "Size"), |ui| {
            let show = |v: f64| format!("{:.1}", unit.show(v));
            let (x, y) = (estimate.area.width(), estimate.area.height());
            ui.label(format!("{} × {} {}", show(x), show(y), unit.name()))
        });
    });
    for warning in &estimate.warnings {
        let text = RichText::new(warning.explain(lang)).color(theme::AMBER);
        ui.add(egui::Label::new(text).wrap());
    }
}
