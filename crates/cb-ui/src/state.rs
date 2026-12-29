//! What the interface remembers, besides the project itself.

use crate::actions::{Action, Dialog, Tool};
use crate::canvas::CanvasState;
use crate::checks::Checks;
use crate::dialogs::Dialogs;
use crate::estimate::Estimates;
use crate::history::History;
use crate::i18n::{Explain, Lang};
use crate::jobs::JobTask;
use crate::panels::Panel;
use crate::preview::PreviewWindow;
use crate::scene::Scene;
use crate::settings::{AppSettings, Folder, McpTransport, Unit};
use crate::tune::Tune;
use crate::unfinished::Unfinished;
use crate::update::Updater;
use crate::view::View;
use cb_core::kurbo::{Affine, Point, Rect};
use cb_core::shape::scale_around;
use cb_core::{Command, LayerId, NewShape, Outcome, ShapeId, ShapeKind, TextSpec};
use cb_mcp::{HttpServer, McpServer, SharedWorkspace, StartError, Workspace};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Bad,
}

pub struct Toast {
    pub tone: Tone,
    pub text: String,
    pub since: Instant,
}

/// What to do once the user has dealt with unsaved changes.
#[derive(Debug, Clone, PartialEq)]
pub enum AfterSave {
    New,
    Open(Option<std::path::PathBuf>),
    Quit,
    /// Close, and let the installer open the new version.
    Update,
}

pub struct Mcp {
    pub server: McpServer,
    http: Option<HttpServer>,
    pub problem: Option<String>,
}

impl Mcp {
    pub fn is_on(&self) -> bool {
        self.http.is_some()
    }

    pub fn url(&self) -> Option<String> {
        self.http.as_ref().map(HttpServer::url)
    }

    /// Starts, stops or restarts the server to follow the settings.
    pub fn apply(&mut self, settings: &AppSettings) {
        let s = &settings.mcp;
        self.server.set_permissions(s.permissions);
        self.problem = None;
        // Closed first, so that a new one can take the same port.
        self.http = None;
        if s.enabled && s.transport == McpTransport::Http {
            match HttpServer::start(self.server.clone(), s.port, Some(s.token.clone())) {
                Ok(http) => self.http = Some(http),
                Err(e) => self.problem = Some(format!("127.0.0.1:{} : {e}", s.port)),
            }
        }
    }
}

pub struct State {
    pub settings: AppSettings,
    pub folder: Folder,
    pub selection: Vec<ShapeId>,
    /// Layer of new shapes, also shown in the layer panel.
    pub layer: LayerId,
    pub tool: Tool,
    /// Tab to bring in front.
    pub show_panel: Option<Panel>,
    pub tune: Tune,
    pub estimates: Estimates,
    /// Copy of a layer to write in another one.
    pub copy_layer: Option<cb_core::CutLayer>,
    pub view: View,
    pub scene: Scene,
    pub canvas: CanvasState,
    pub dialogs: Dialogs,
    pub preview: PreviewWindow,
    pub job: JobTask,
    pub checks: Checks,
    pub history: History,
    /// Colours of the photos opened, to cut them out.
    pub colors: crate::cutout::Colors,
    pub mcp: Mcp,
    pub updater: Updater,
    /// The running job, or one that was interrupted.
    pub unfinished: Option<Unfinished>,
    /// Actions asked in this frame, run before the next one.
    pub queue: Vec<Action>,
    pub toasts: Vec<Toast>,
    /// Text settings of new shapes.
    pub text: TextSpec,
    /// Point that numeric edits keep in place, from 0 to 2 on each axis.
    pub anchor: (u8, u8),
    pub ratio_locked: bool,
    pub polygon_sides: u32,
    pub star: bool,
    pub clipboard: Vec<NewShape>,
    /// Changes when the mouse button is released, so that one drag of a value
    /// is one undo step.
    pub gesture: u64,
    pub after_save: Option<AfterSave>,
    /// The answer was given: do it before the next frame.
    pub go_on: Option<AfterSave>,
    pub pick_projects_dir: bool,
    pub may_close: bool,
    pub zoom_to_fit: bool,
    pub reset_panels: bool,
    /// Something to open, once the user agreed to leave the project.
    pub open_next: Option<AfterSave>,
}

/// Shapes on the system clipboard, to paste between two windows.
#[derive(Serialize, Deserialize)]
struct Clip {
    cutbeam_shapes: Vec<NewShape>,
}

impl State {
    pub fn new(
        settings: AppSettings,
        folder: Folder,
        shared: &SharedWorkspace,
        ctx: &Context,
    ) -> Self {
        let repaint = ctx.clone();
        let server = McpServer::with_listener(
            shared.clone(),
            settings.mcp.permissions,
            Some(Box::new(move || repaint.request_repaint())),
        );
        let mut mcp = Mcp {
            server,
            http: None,
            problem: None,
        };
        mcp.apply(&settings);
        let mut dialogs = Dialogs::default();
        if let Some(test) = &settings.last_test {
            dialogs.test = test.clone();
        }
        Self {
            selection: Vec::new(),
            layer: LayerId::DEFAULT,
            tool: Tool::Select,
            show_panel: None,
            tune: Tune::default(),
            estimates: Estimates::default(),
            copy_layer: None,
            view: View::default(),
            scene: Scene::default(),
            canvas: CanvasState::default(),
            dialogs,
            preview: PreviewWindow::default(),
            job: JobTask::default(),
            checks: Checks::default(),
            history: History::load(&folder),
            colors: crate::cutout::Colors::default(),
            mcp,
            updater: Updater::default(),
            unfinished: None,
            queue: Vec::new(),
            toasts: Vec::new(),
            text: TextSpec::default(),
            anchor: (1, 1),
            ratio_locked: true,
            polygon_sides: 6,
            star: false,
            clipboard: Vec::new(),
            gesture: 1,
            after_save: None,
            go_on: None,
            pick_projects_dir: false,
            may_close: false,
            zoom_to_fit: true,
            reset_panels: false,
            open_next: None,
            settings,
            folder,
        }
    }

    pub fn lang(&self) -> Lang {
        self.settings.lang
    }

    pub fn t<'a>(&self, fr: &'a str, en: &'a str) -> &'a str {
        self.settings.lang.t(fr, en)
    }

    pub fn unit(&self) -> Unit {
        self.settings.unit
    }

    pub fn bed_to_screen(&self, x: f64, y: f64) -> eframe::egui::Pos2 {
        self.view.to_screen(Point::new(x, y))
    }

    pub fn job_is_busy(&self) -> bool {
        self.job.is_busy()
    }

    pub fn ask(&mut self, action: Action) {
        self.queue.push(action);
    }

    pub fn toast(&mut self, tone: Tone, text: impl Into<String>) {
        let text = text.into();
        // The same message again only stays longer.
        self.toasts.retain(|t| t.text != text);
        self.toasts.push(Toast {
            tone,
            text,
            since: Instant::now(),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn problem(&mut self, error: &impl Explain) {
        let text = error.explain(self.lang());
        self.toast(Tone::Bad, text);
    }

    /// The machine did not start. When the head is lost, asks where it is.
    pub fn refused(&mut self, error: &StartError) {
        if *error == StartError::PositionUnknown {
            self.dialogs.locate = true;
        } else {
            self.problem(error);
        }
    }

    /// Problems stay longer than good news.
    pub fn drop_old_toasts(&mut self) {
        self.toasts.retain(|t| {
            let limit = if t.tone == Tone::Bad { 9 } else { 4 };
            t.since.elapsed() < Duration::from_secs(limit)
        });
    }

    pub fn run(&mut self, w: &mut Workspace, command: Command) -> Option<Outcome> {
        match w.execute(command) {
            Ok(outcome) => Some(outcome),
            Err(e) => {
                self.problem(&e);
                None
            }
        }
    }

    /// For values that change while a mouse button is held.
    pub fn run_live(&mut self, w: &mut Workspace, command: Command) -> Option<Outcome> {
        let result = w
            .registry
            .execute_in_gesture(&mut w.project, command, self.gesture);
        match result {
            Ok(outcome) => Some(outcome),
            Err(e) => {
                self.problem(&e);
                None
            }
        }
    }

    pub fn run_and_select(&mut self, w: &mut Workspace, command: Command) {
        if let Some(outcome) = self.run(w, command)
            && !outcome.created.is_empty()
        {
            self.selection = outcome.created;
        }
    }

    /// Forgets shapes that an undo or an agent removed.
    pub fn clean_selection(&mut self, w: &Workspace) {
        self.selection.retain(|id| w.project.shape(*id).is_some());
    }

    pub fn selection_bounds(&self, w: &Workspace) -> Option<Rect> {
        if self.selection.is_empty() {
            return None;
        }
        self.scene
            .bounds(&self.selection)
            .or_else(|| w.project.bounds(&self.selection))
    }

    pub fn anchor_point(&self, bounds: Rect) -> Point {
        cb_cam::Anchor {
            x: self.anchor.0,
            y: self.anchor.1,
        }
        .point(bounds)
    }

    /// The text being edited, when a single text is selected.
    pub fn selected_text(&self, w: &Workspace) -> Option<(ShapeId, TextSpec)> {
        let [id] = self.selection[..] else {
            return None;
        };
        match &w.project.shape(id)?.kind {
            ShapeKind::Text(t) => Some((id, t.spec.clone())),
            _ => None,
        }
    }

    fn clip(&self, w: &Workspace) -> Vec<NewShape> {
        w.project
            .shapes()
            .iter()
            .filter(|s| self.selection.contains(&s.id))
            .map(|s| NewShape {
                name: s.name.clone(),
                layer: s.layer,
                transform: s.transform,
                kind: s.kind.clone(),
            })
            .collect()
    }

    fn paste(&mut self, w: &mut Workspace, mut shapes: Vec<NewShape>) {
        if shapes.is_empty() {
            return;
        }
        for shape in &mut shapes {
            let affine = Affine::translate((5.0, -5.0)) * Affine::new(shape.transform);
            shape.transform = affine.as_coeffs();
        }
        // The next paste lands a little further.
        self.clipboard.clone_from(&shapes);
        self.run_and_select(w, Command::AddShapes { shapes });
        self.tool = Tool::Select;
    }

    /// Runs everything that does not open a file dialog.
    pub fn perform(&mut self, w: &mut Workspace, ctx: &Context, action: Action) {
        let ids = self.selection.clone();
        match action {
            Action::Undo => {
                w.undo();
            }
            Action::Redo => {
                w.redo();
            }
            Action::Copy | Action::Cut => {
                let shapes = self.clip(w);
                if shapes.is_empty() {
                    return;
                }
                let clip = Clip {
                    cutbeam_shapes: shapes.clone(),
                };
                if let Ok(text) = serde_json::to_string(&clip) {
                    ctx.copy_text(text);
                }
                self.clipboard = shapes;
                if action == Action::Cut {
                    self.run(w, Command::DeleteShapes { ids });
                }
            }
            Action::Paste => {
                // Shapes copied from another window come with the event.
                let text = ctx.input(|i| {
                    i.events.iter().find_map(|e| match e {
                        eframe::egui::Event::Paste(text) => Some(text.clone()),
                        _ => None,
                    })
                });
                let other = text
                    .and_then(|t| serde_json::from_str::<Clip>(&t).ok())
                    .map(|c| c.cutbeam_shapes)
                    .filter(|_| self.clipboard.is_empty());
                let shapes = other.unwrap_or_else(|| self.clipboard.clone());
                self.paste(w, shapes);
            }
            Action::Duplicate => {
                let shapes = self.clip(w);
                self.paste(w, shapes);
            }
            Action::Delete => {
                if self.tool == Tool::Nodes && crate::canvas::delete_selected_node(self, w) {
                    return;
                }
                if !ids.is_empty() {
                    self.run(w, Command::DeleteShapes { ids });
                }
            }
            Action::SelectAll => {
                self.tool = Tool::Select;
                let visible = |layer| w.project.layer(layer).is_none_or(|l| l.visible);
                self.selection = w
                    .project
                    .shapes()
                    .iter()
                    .filter(|s| visible(s.layer))
                    .map(|s| s.id)
                    .collect();
            }
            Action::Deselect => self.selection.clear(),
            Action::ConvertToPath => {
                self.run(w, Command::ConvertToPath { ids });
            }
            Action::Group => self.run_and_select(w, Command::Group { ids }),
            Action::Ungroup => self.run_and_select(w, Command::Ungroup { ids }),
            Action::MirrorH | Action::MirrorV => {
                if let Some(bounds) = self.selection_bounds(w) {
                    let (sx, sy) = if action == Action::MirrorH {
                        (-1.0, 1.0)
                    } else {
                        (1.0, -1.0)
                    };
                    let flip = scale_around(bounds.center(), sx, sy);
                    self.run(w, Command::transform(ids, flip));
                }
            }
            Action::Align(mode) => {
                self.run(w, Command::Align { ids, mode });
            }
            Action::Distribute(axis) => {
                self.run(w, Command::Distribute { ids, axis });
            }
            Action::Order(order) => {
                self.run(w, Command::Reorder { ids, order });
            }
            Action::Boolean(op) => self.run_and_select(w, Command::Boolean { op, ids }),
            Action::ZoomIn => self.view.zoom_at(self.view.area.center(), 1.25),
            Action::ZoomOut => self.view.zoom_at(self.view.area.center(), 0.8),
            Action::ZoomPage => self.view.fit(w.project.bed.rect()),
            Action::ZoomSelection => {
                let bounds = self
                    .selection_bounds(w)
                    .or_else(|| w.project.bounds(&[]))
                    .unwrap_or_else(|| w.project.bed.rect());
                self.view.fit(bounds);
            }
            Action::Tool(tool) => {
                if tool == Tool::MoveLaser {
                    self.show_panel = Some(Panel::Head);
                }
                self.choose_tool(tool);
            }
            Action::Show(dialog) => self.show(w, dialog),
            Action::ToggleMcp => {
                self.settings.mcp.enabled = !self.settings.mcp.enabled;
                if self.settings.mcp.enabled {
                    // This button is about the server inside this window.
                    self.settings.mcp.transport = McpTransport::Http;
                }
                self.apply_mcp();
            }
            Action::Stencil => self.stencil(w),
            Action::Puzzle => self.puzzle(w),
            Action::ResetPanels => self.reset_panels = true,
            Action::Fullscreen => {
                let now = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Fullscreen(!now));
            }
            Action::Language(lang) => self.settings.lang = lang,
            // Handled by the application, which owns the file dialogs.
            Action::New
            | Action::Open
            | Action::Save
            | Action::SaveAs
            | Action::Import
            | Action::ExportSvg
            | Action::ExportDxf
            | Action::ExportGcode
            | Action::Quit
            | Action::Update => {}
        }
    }

    /// Adds the cuts of a puzzle over the selection, on a cutting layer.
    fn puzzle(&mut self, w: &mut Workspace) {
        let area = self.selection_bounds(w).unwrap_or_default();
        // About five pieces on the short side, easy to hold.
        let piece = (area.width().min(area.height()) / 5.0).clamp(15.0, 35.0);
        let made = cb_core::puzzle::puzzle(area, piece);
        let (Some(path), Some((x, y))) = (made, cb_core::puzzle::grid(area, piece)) else {
            let text = self.t(
                "Sélectionnez une photo ou un dessin d'au moins 30 mm.",
                "Select a photo or a drawing of at least 30 mm.",
            );
            return self.toast(Tone::Bad, text);
        };
        let (cut, _) = crate::models::layers(w);
        let mut commands = crate::models::layer_commands(self, w, cut, cut);
        let mut shape = NewShape::path(cut, path);
        shape.name = "Puzzle".into();
        commands.push(Command::add(shape));
        if self.run(w, Command::Batch { commands }).is_some() {
            let text = match self.lang() {
                Lang::Fr => format!(
                    "Puzzle de {} pièces ({x} × {y}), à couper sur {cut}.",
                    x * y
                ),
                Lang::En => format!("Puzzle of {} pieces ({x} × {y}), cut on {cut}.", x * y),
            };
            self.toast(Tone::Good, text);
        }
    }

    /// Replaces the selected texts and shapes by outlines with bridges.
    fn stencil(&mut self, w: &mut Workspace) {
        let mut commands = Vec::new();
        for id in &self.selection {
            let Some(shape) = w.project.shape(*id) else {
                continue;
            };
            // Wide enough to hold, thin enough to read.
            let width = (shape.bounding_box().height() * 0.07).clamp(1.2, 6.0);
            if let Some(area) = cb_core::stencil::bridged(&shape.region(), width) {
                let mut new = NewShape::path(shape.layer, area.to_bezpath());
                new.name.clone_from(&shape.name);
                commands.push(Command::add(new));
                commands.push(Command::DeleteShapes { ids: vec![*id] });
            }
        }
        if commands.is_empty() {
            let text = self.t(
                "Sélectionnez un texte ou une forme avec un trou fermé.",
                "Select a text or a shape with a closed hole.",
            );
            return self.toast(Tone::Bad, text);
        }
        self.run_and_select(w, Command::Batch { commands });
    }

    pub fn resume_after_save(&mut self) {
        self.go_on = self.after_save.take();
    }

    pub fn apply_mcp(&mut self) {
        self.mcp.apply(&self.settings);
        if let Some(problem) = self.mcp.problem.clone() {
            self.settings.mcp.enabled = false;
            let intro = self.t(
                "Le serveur MCP n'a pas démarré",
                "The MCP server did not start",
            );
            self.toast(Tone::Bad, format!("{intro} ({problem})"));
        }
    }

    pub fn choose_tool(&mut self, tool: Tool) {
        self.canvas.cancel();
        self.tool = tool;
        self.canvas.node = None;
        // The brush works on the job, which may be the selection only.
        if !matches!(
            tool,
            Tool::Select | Tool::Nodes | Tool::Tabs | Tool::Trim | Tool::Retouch
        ) {
            self.selection.clear();
        }
    }

    pub fn show(&mut self, w: &mut Workspace, dialog: Dialog) {
        let needs_shapes = matches!(
            dialog,
            Dialog::Offset | Dialog::GridArray | Dialog::CircularArray | Dialog::Jig
        );
        if needs_shapes && self.selection.is_empty() {
            return self.problem(&cb_core::CommandError::NothingSelected);
        }
        match dialog {
            Dialog::Preview => self.preview.toggle(w),
            Dialog::Rotary => {
                self.dialogs.open(Dialog::Tune);
                self.tune.page = crate::tune::Page::Rotary;
            }
            Dialog::Trace if crate::making::selected_picture(self, w).is_none() => {
                let text = self.t("Sélectionnez d'abord une image.", "Select a picture first.");
                self.toast(Tone::Bad, text);
            }
            Dialog::Photo | Dialog::Cutout
                if crate::making::selected_picture(self, w).is_none() =>
            {
                let text = self.t(
                    "Importez une photo, ou sélectionnez-la.",
                    "Import a photo, or select it.",
                );
                self.toast(Tone::Bad, text);
            }
            Dialog::TextEditor if self.selected_text(w).is_none() => {}
            _ => {
                if dialog == Dialog::Models {
                    crate::models::prepare(self, w);
                }
                if dialog == Dialog::Tiles {
                    crate::splitting::prepare(self, w);
                }
                if dialog == Dialog::Hinge {
                    crate::bending::prepare(self, w);
                }
                if dialog == Dialog::CircularArray {
                    let bed = w.project.bed.rect().center();
                    self.dialogs.circular.center = [bed.x, bed.y];
                }
                self.dialogs.open(dialog);
            }
        }
    }
}
