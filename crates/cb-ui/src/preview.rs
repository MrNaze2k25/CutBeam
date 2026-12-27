//! Animated preview of the job.
//!
//! Moves are drawn into a picture, so a photo with millions of dots stays
//! smooth: each frame only adds the moves that are new.

use crate::i18n::Explain;
use crate::icons::{Icon, IconButton};
use crate::jobs::{Job, Purpose, duration_text};
use crate::machine_panels::stats_grid;
use crate::state::State;
use crate::surface::Surface;
use crate::theme;
use cb_cam::Move;
use cb_core::kurbo::{Point, Rect as BedRect};
use cb_mcp::Workspace;
use eframe::egui::{
    self, Color32, ColorImage, Pos2, Rect, Sense, Slider, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, pos2, vec2,
};

/// Width of a burnt line.
const LINE_MM: f64 = 0.15;
const TRAVEL: Color32 = Color32::from_rgb(0xF2, 0xA6, 0x9C);

/// Heat received by each pixel, and what it does to the material.
struct Burnt {
    surface: Surface,
    watts: f64,
    /// In joules for a square millimetre.
    heat: Vec<f32>,
}

impl Burnt {
    /// Shares the heat between the four nearest pixels, or thin rows would
    /// draw a pattern that is not on the wood.
    fn add(&mut self, at: (f64, f64), heat: f32, mm: f32, image: &mut ColorImage) {
        let [w, h] = image.resolution();
        let (left, top) = (at.0.floor(), at.1.floor());
        let (u, v) = ((at.0 - left) as f32, (at.1 - top) as f32);
        for (dx, dy, part) in [
            (0.0, 0.0, (1.0 - u) * (1.0 - v)),
            (1.0, 0.0, u * (1.0 - v)),
            (0.0, 1.0, (1.0 - u) * v),
            (1.0, 1.0, u * v),
        ] {
            let (x, y) = (left + dx, top + dy);
            if x < 0.0 || y < 0.0 || x >= w as f64 || y >= h as f64 {
                continue;
            }
            let index = y as usize * w + x as usize;
            self.heat[index] += heat * part;
            let shade = Self::shade(self.heat[index]);
            let color = self.surface.color(x as f32 * mm, y as f32 * mm, shade);
            image.pixels_mut()[index] = color;
        }
    }

    /// Darkest shade reached for a heat: engravings use 0.4 to 1.4 J/mm².
    fn shade(heat: f32) -> f32 {
        1.0 - (-3.2 * heat).exp()
    }
}

/// Picture of the bed with the first `done` moves on it.
struct Plot {
    image: ColorImage,
    /// Shows the burnt material instead of a drawing.
    burnt: Option<Burnt>,
    bed: BedRect,
    travel: bool,
    done: usize,
    texture: Option<TextureHandle>,
}

impl Plot {
    fn new(size: [usize; 2], bed: BedRect, travel: bool, look: Option<(Surface, f64)>) -> Self {
        let mut plot = Self {
            image: ColorImage::filled(size, Color32::WHITE),
            burnt: look.map(|(surface, watts)| Burnt {
                surface,
                watts,
                heat: vec![0.0; size[0] * size[1]],
            }),
            bed,
            travel,
            done: 0,
            texture: None,
        };
        plot.clear();
        plot
    }

    /// The bed before the job.
    fn clear(&mut self) {
        self.done = 0;
        let width = self.image.resolution()[0].max(1);
        let mm = (self.bed.width() / width as f64) as f32;
        let Some(burnt) = &mut self.burnt else {
            return self.image.pixels_mut().fill(Color32::WHITE);
        };
        burnt.heat.fill(0.0);
        for (i, pixel) in self.image.pixels_mut().iter_mut().enumerate() {
            let (x, y) = ((i % width) as f32 * mm, (i / width) as f32 * mm);
            *pixel = burnt.surface.color(x, y, 0.0);
        }
    }

    fn place(&self, p: Point) -> (f64, f64) {
        let [w, h] = self.image.resolution().map(|v| v as f64);
        (
            (p.x - self.bed.x0) / self.bed.width() * w,
            (self.bed.y1 - p.y) / self.bed.height() * h,
        )
    }

    /// `width_mm` is the strip burnt by a sweep; outlines are always solid.
    fn draw(&mut self, m: &Move, width_mm: Option<f64>) {
        let color = match m {
            Move::Cut(c) if c.power_pct > 0.0 => {
                // Never lighter than a visible gray.
                let level = 200.0 - f64::from(c.power_pct) * 2.0;
                Color32::from_gray(level.clamp(0.0, 200.0) as u8)
            }
            _ if self.travel && self.burnt.is_none() => TRAVEL,
            _ => return,
        };
        let (from, to) = m.ends();
        let (a, b) = (self.place(from), self.place(to));
        let steps = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.0);
        // The bed never spans more pixels than a screen; far moves are cut.
        let steps = steps.min(20_000.0) as u32;
        let [w, h] = self.image.resolution();
        let pixels_per_mm = w as f64 / self.bed.width();
        let length = (b.0 - a.0).hypot(b.1 - a.1) / f64::from(steps + 1);
        let cover = width_mm.map_or(1.0, |mm| {
            (length * (mm * pixels_per_mm).min(1.0)).clamp(0.0, 1.0) as f32
        });
        // Heat of this move on the pixels it covers.
        let heat = self.burnt.as_ref().map_or(0.0, |b| {
            let Move::Cut(c) = m else {
                return 0.0;
            };
            let speed = (f64::from(c.speed_mm_min) / 60.0).max(1e-6);
            let on_line = b.watts * f64::from(c.power_pct) / 100.0 / speed;
            (on_line / width_mm.unwrap_or(LINE_MM).max(0.01)) as f32 * cover
        });
        let mm = (1.0 / pixels_per_mm) as f32;
        for i in 0..=steps {
            let t = f64::from(i) / f64::from(steps);
            let x = a.0 + (b.0 - a.0) * t;
            let y = a.1 + (b.1 - a.1) * t;
            if x < 0.0 || y < 0.0 || x >= w as f64 || y >= h as f64 {
                continue;
            }
            if let Some(b) = &mut self.burnt {
                b.add((x - 0.5, y - 0.5), heat, mm, &mut self.image);
                continue;
            }
            let index = y as usize * w + x as usize;
            let pixel = &mut self.image.pixels_mut()[index];
            // Travel lines stay behind the burnt ones.
            if color == TRAVEL {
                if *pixel == Color32::WHITE {
                    *pixel = color;
                }
                continue;
            }
            if *pixel == TRAVEL {
                *pixel = Color32::WHITE;
            }
            // Dots smaller than a pixel only darken it a little, so a dithered
            // photo keeps its shades.
            *pixel = pixel.lerp_to_gamma(color, cover);
        }
    }

    fn advance(&mut self, moves: &[(&Move, Option<f64>)], until: usize) -> bool {
        let changed = until != self.done || self.texture.is_none();
        if until < self.done {
            self.clear();
        }
        for (m, width) in &moves[self.done..until] {
            self.draw(m, *width);
        }
        self.done = until;
        changed
    }
}

pub struct PreviewWindow {
    pub open: bool,
    job: Option<Job>,
    problem: Option<String>,
    /// Drawing and painted places the job was computed from.
    revision: Option<(u64, u64)>,
    time: f64,
    playing: bool,
    speed: f64,
    travel: bool,
    plot: Option<Plot>,
}

impl Default for PreviewWindow {
    fn default() -> Self {
        Self {
            open: false,
            job: None,
            problem: None,
            revision: None,
            time: 0.0,
            playing: false,
            speed: 10.0,
            travel: true,
            plot: None,
        }
    }
}

impl PreviewWindow {
    pub fn toggle(&mut self, _w: &Workspace) {
        self.open = !self.open;
        self.revision = None;
        self.playing = false;
    }

    pub fn receive(&mut self, result: Result<Job, cb_cam::CamError>, lang: crate::i18n::Lang) {
        self.plot = None;
        self.problem = None;
        match result {
            Ok(job) => {
                self.time = job.timeline.duration();
                self.job = Some(job);
            }
            Err(e) => {
                self.job = None;
                self.problem = Some(e.explain(lang));
            }
        }
    }

    pub fn is_playing(&self) -> bool {
        self.open && self.playing
    }
}

/// Changes with the drawing and with the painted places.
fn revision(state: &State, w: &Workspace) -> (u64, u64) {
    (w.registry.revision(), state.job.brush.revision)
}

pub fn show(ctx: &egui::Context, state: &mut State, w: &Workspace) {
    if !state.preview.open {
        return;
    }
    let revision = revision(state, w);
    if state.preview.revision != Some(revision) && !state.job.is_busy() {
        state.preview.revision = Some(revision);
        let selection = state.selection.clone();
        state.job.start(w, &selection, Purpose::Preview, None);
    }
    let mut open = true;
    let screen = ctx.content_rect();
    let title = state.t("Aperçu", "Preview").to_owned();
    egui::Window::new(title)
        .id(egui::Id::unique("preview"))
        .open(&mut open)
        .default_size(vec2(
            (screen.width() * 0.7).min(980.0),
            (screen.height() * 0.72).min(720.0),
        ))
        .max_size(screen.size() - vec2(40.0, 60.0))
        .min_size(vec2(520.0, 360.0))
        .default_pos(screen.center())
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .resizable(true)
        .show(ctx, |ui| {
            egui::Panel::right("preview-side")
                .resizable(false)
                .exact_size(210.0)
                .show(ui, |ui| side(ui, state, w));
            egui::Panel::bottom("preview-controls")
                .resizable(false)
                .show_separator_line(false)
                .show(ui, |ui| controls(ui, state));
            egui::CentralPanel::no_frame().show(ui, |ui| plate(ui, state, w));
        });
    state.preview.open = open;
}

fn side(ui: &mut Ui, state: &mut State, w: &Workspace) {
    ui.add_space(4.0);
    if let Some(job) = &state.preview.job {
        stats_grid(ui, state, &job.stats);
        for warning in &job.toolpath.warnings {
            ui.colored_label(theme::AMBER, warning.explain(state.lang()));
        }
    }
    ui.separator();
    let label = state.t("Bois brûlé", "Burnt material");
    let mut burnt = state.settings.burnt_view;
    if ui.checkbox(&mut burnt, label).changed() {
        state.settings.burnt_view = burnt;
        state.preview.plot = None;
    }
    if burnt {
        let known = w.profile().is_some() && state.settings.material.is_some();
        let text = if known {
            state.t(
                "Simulation d'après la puissance, la vitesse et le matériau.",
                "Simulation from the power, the speed and the material.",
            )
        } else {
            state.t(
                "Choisissez la machine et le matériau pour un rendu plus juste.",
                "Choose the machine and the material for a truer look.",
            )
        };
        ui.add(egui::Label::new(egui::RichText::new(text).weak()).wrap());
    }
    let label = state.t("Voir les déplacements", "Show travel moves");
    if ui.checkbox(&mut state.preview.travel, label).changed() {
        state.preview.plot = None;
    }
    let label = state.t("Seulement la sélection", "Selection only");
    if ui.checkbox(&mut state.job.selection_only, label).changed() {
        state.preview.revision = None;
    }
    if state.preview.revision != Some(revision(state, w)) {
        ui.weak(state.t("Mise à jour…", "Updating…"));
    }
}

fn controls(ui: &mut Ui, state: &mut State) {
    let lang = state.lang();
    let duration = state
        .preview
        .job
        .as_ref()
        .map_or(0.0, |j| j.timeline.duration());
    let p = &mut state.preview;
    let ready = p.job.is_some();
    if p.playing {
        let dt = f64::from(ui.input(|i| i.stable_dt)).min(0.1);
        p.time += dt * p.speed;
        if p.time >= duration {
            p.time = duration;
            p.playing = false;
        }
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let (icon, name) = if p.playing {
            (Icon::Pause, "Pause")
        } else {
            (Icon::Play, lang.t("Lecture", "Play"))
        };
        if IconButton::new(icon, name)
            .size(30.0)
            .enabled(ready)
            .show(ui)
            .clicked()
        {
            p.playing = !p.playing;
            if p.playing && p.time >= duration {
                p.time = 0.0;
            }
        }
        ui.add_enabled_ui(ready, |ui| {
            // Rounded like the slider does, which otherwise counts its own
            // rounding as a move of the user and stops the playback.
            let mut percent = if duration > 0.0 {
                (p.time / duration * 1000.0).round() / 10.0
            } else {
                0.0
            };
            ui.spacing_mut().slider_width = (ui.available_width() - 330.0).max(80.0);
            let slider = Slider::new(&mut percent, 0.0..=100.0)
                .suffix(" %")
                .max_decimals(1);
            if ui.add(slider).changed() {
                p.time = percent / 100.0 * duration;
                p.playing = false;
            }
        });
        ui.label(format!(
            "{} / {}",
            duration_text(p.time),
            duration_text(duration)
        ));
        ui.spacing_mut().slider_width = 70.0;
        ui.add(
            Slider::new(&mut p.speed, 1.0..=40.0)
                .step_by(1.0)
                .suffix("×")
                .text(lang.t("vitesse", "speed")),
        );
    });
    ui.add_space(4.0);
}

fn plate(ui: &mut Ui, state: &mut State, w: &Workspace) {
    let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let painter = ui.painter().with_clip_rect(area);
    painter.rect_filled(area, 3.0, theme::OFF_BED);
    let message = |text: &str| {
        painter.text(
            area.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(14.0),
            theme::TEXT,
        );
    };
    let look = state.settings.burnt_view.then(|| {
        let watts = w.profile().map_or(5.0, |p| p.optical_power_w);
        (Surface::of(state.settings.material.as_deref()), watts)
    });
    let p = &mut state.preview;
    let Some(job) = &p.job else {
        match &p.problem {
            Some(problem) => message(problem),
            None => message(state.settings.lang.t("Calcul…", "Computing…")),
        }
        return;
    };
    let bed = w.project.bed.rect();
    let room = area.shrink(12.0);
    let scale =
        (f64::from(room.width()) / bed.width()).min(f64::from(room.height()) / bed.height());
    let size = vec2((bed.width() * scale) as f32, (bed.height() * scale) as f32);
    if size.x < 2.0 || size.y < 2.0 {
        return;
    }
    let rect = Rect::from_center_size(room.center(), size);
    let dots = ui.ctx().pixels_per_point();
    let pixels = [
        (size.x * dots).round().clamp(2.0, 4096.0) as usize,
        (size.y * dots).round().clamp(2.0, 4096.0) as usize,
    ];
    let fits = p.plot.as_ref().is_some_and(|plot| {
        let shown = plot.burnt.as_ref().map(|b| (b.surface, b.watts));
        plot.image.resolution() == pixels && plot.bed == bed && shown == look
    });
    if !fits {
        p.plot = Some(Plot::new(pixels, bed, p.travel, look));
    }
    let Some(plot) = &mut p.plot else {
        return;
    };
    let moves: Vec<(&Move, Option<f64>)> = job
        .toolpath
        .blocks
        .iter()
        .flat_map(|b| {
            let width = job.intervals.get(&b.layer).copied();
            b.moves.iter().map(move |m| (m, width))
        })
        .collect();
    let (index, part) = job.timeline.at(p.time).unwrap_or((0, 0.0));
    let until = if part >= 1.0 { index + 1 } else { index };
    if plot.advance(&moves, until.min(moves.len())) {
        let image = plot.image.clone();
        match &mut plot.texture {
            Some(texture) => texture.set(image, TextureOptions::LINEAR),
            None => {
                let name = "job-preview";
                plot.texture = Some(ui.ctx().load_texture(name, image, TextureOptions::LINEAR));
            }
        }
    }
    if let Some(texture) = &plot.texture {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), rect, uv, Color32::WHITE);
    }
    painter.rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0, theme::BACKGROUND),
        StrokeKind::Outside,
    );
    if let Some((current, _)) = moves.get(index) {
        let place = |p: Point| -> Pos2 {
            pos2(
                rect.left() + ((p.x - bed.x0) * scale) as f32,
                rect.top() + ((bed.y1 - p.y) * scale) as f32,
            )
        };
        let (from, to) = current.ends();
        let head = place(from.lerp(to, part));
        if part < 1.0 && current.is_burning() {
            painter.line_segment([place(from), head], Stroke::new(1.2, Color32::BLACK));
        }
        let color = if current.is_burning() {
            theme::CYAN_BRIGHT
        } else {
            theme::RED
        };
        painter.circle(head, 4.5, color, Stroke::new(1.5, Color32::WHITE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cb_cam::CutSegment;

    #[test]
    fn plot_draws_forward_and_starts_again_when_going_back() {
        let cut = |x0: f64, x1: f64| {
            Move::Cut(CutSegment {
                from: Point::new(x0, 5.0),
                to: Point::new(x1, 5.0),
                power_pct: 100.0,
                speed_mm_min: 1000.0,
            })
        };
        let list = [cut(0.0, 4.0), cut(6.0, 1e9)];
        let moves: Vec<(&Move, Option<f64>)> = list.iter().map(|m| (m, None)).collect();
        let mut plot = Plot::new([100, 100], BedRect::new(0.0, 0.0, 10.0, 10.0), true, None);
        let dark = |p: &Plot| {
            p.image
                .pixels()
                .iter()
                .filter(|c| **c == Color32::BLACK)
                .count()
        };
        plot.advance(&moves, 1);
        assert_eq!(dark(&plot), 41);
        plot.advance(&moves, 2);
        assert!(dark(&plot) > 41);
        plot.advance(&moves, 1);
        assert_eq!(dark(&plot), 41);
        assert!(plot.advance(&moves, 0), "the empty bed is shown too");
        assert_eq!(dark(&plot), 0);
    }
}
