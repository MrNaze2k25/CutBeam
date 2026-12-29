//! Everything a menu, a button or a key can trigger.

use crate::i18n::Lang;
use crate::icons::Icon;
use cb_core::{AlignMode, Axis, BooleanOp, StackOrder};
use eframe::egui::{Context, Key, KeyboardShortcut, Modifiers};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tool {
    Select,
    Lines,
    Rectangle,
    Ellipse,
    Polygon,
    Nodes,
    Tabs,
    /// Removes a stretch of outline between two crossings.
    Trim,
    /// Paints the places to burn again.
    Retouch,
    Text,
    Measure,
    MoveLaser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dialog {
    Settings,
    Preview,
    MachineAssistant,
    MaterialTest,
    Offset,
    GridArray,
    CircularArray,
    QrCode,
    /// Finds the best settings of a photo.
    Photo,
    /// Takes the background off a photo.
    Cutout,
    /// A large drawing in several parts.
    Tiles,
    /// Cardboard that holds blank pieces.
    Jig,
    /// Reads the photo of a material test.
    ReadTest,
    /// Objects ready to make.
    Models,
    /// One piece per row of a table.
    Series,
    /// Jobs done.
    History,
    /// Leftover pieces of sheet.
    Stock,
    Trace,
    BoxMaker,
    /// Slits that let the wood bend.
    Hinge,
    Nest,
    /// Looks for problems before starting.
    Check,
    Price,
    /// Every setting of the job.
    Tune,
    Rotary,
    Resume,
    TextEditor,
    Bug,
    Idea,
    Review,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    New,
    Open,
    Save,
    SaveAs,
    Import,
    ExportSvg,
    ExportDxf,
    ExportGcode,
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    SelectAll,
    Deselect,
    ConvertToPath,
    Group,
    Ungroup,
    MirrorH,
    MirrorV,
    Align(AlignMode),
    Distribute(Axis),
    Order(StackOrder),
    Boolean(BooleanOp),
    ZoomIn,
    ZoomOut,
    ZoomPage,
    ZoomSelection,
    Tool(Tool),
    Show(Dialog),
    /// Bridges in the letters, so that their middle does not fall.
    Stencil,
    /// Cuts the selection into jigsaw pieces.
    Puzzle,
    ToggleMcp,
    ResetPanels,
    Fullscreen,
    Language(Lang),
    /// Look for a new version, or install the one that was found.
    Update,
}

pub struct Info {
    /// Stable name used to store custom shortcuts.
    pub key: &'static str,
    pub fr: &'static str,
    pub en: &'static str,
    pub icon: Option<Icon>,
    pub shortcut: &'static str,
}

const fn info(
    key: &'static str,
    fr: &'static str,
    en: &'static str,
    icon: Option<Icon>,
    shortcut: &'static str,
) -> Info {
    Info {
        key,
        fr,
        en,
        icon,
        shortcut,
    }
}

impl Action {
    /// Actions that can have a shortcut, in the order of the settings page.
    pub const ALL: [Action; 86] = [
        Self::Show(Dialog::Tune),
        Self::New,
        Self::Open,
        Self::Save,
        Self::SaveAs,
        Self::Import,
        Self::ExportSvg,
        Self::ExportDxf,
        Self::ExportGcode,
        Self::Quit,
        Self::Undo,
        Self::Redo,
        Self::Cut,
        Self::Copy,
        Self::Paste,
        Self::Duplicate,
        Self::Delete,
        Self::SelectAll,
        Self::Deselect,
        Self::ConvertToPath,
        Self::Group,
        Self::Ungroup,
        Self::MirrorH,
        Self::MirrorV,
        Self::Align(AlignMode::Left),
        Self::Align(AlignMode::CenterX),
        Self::Align(AlignMode::Right),
        Self::Align(AlignMode::Top),
        Self::Align(AlignMode::CenterY),
        Self::Align(AlignMode::Bottom),
        Self::Align(AlignMode::BedCenter),
        Self::Distribute(Axis::X),
        Self::Distribute(Axis::Y),
        Self::Order(StackOrder::Front),
        Self::Order(StackOrder::Back),
        Self::Boolean(BooleanOp::Weld),
        Self::Boolean(BooleanOp::Union),
        Self::Boolean(BooleanOp::Difference),
        Self::Boolean(BooleanOp::Intersection),
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ZoomPage,
        Self::ZoomSelection,
        Self::Tool(Tool::Select),
        Self::Tool(Tool::Lines),
        Self::Tool(Tool::Rectangle),
        Self::Tool(Tool::Ellipse),
        Self::Tool(Tool::Polygon),
        Self::Tool(Tool::Nodes),
        Self::Tool(Tool::Tabs),
        Self::Tool(Tool::Trim),
        Self::Tool(Tool::Retouch),
        Self::Tool(Tool::Text),
        Self::Tool(Tool::Measure),
        Self::Tool(Tool::MoveLaser),
        Self::Show(Dialog::Settings),
        Self::Show(Dialog::Preview),
        Self::Show(Dialog::MachineAssistant),
        Self::Show(Dialog::MaterialTest),
        Self::Show(Dialog::Offset),
        Self::Show(Dialog::GridArray),
        Self::Show(Dialog::CircularArray),
        Self::Show(Dialog::QrCode),
        Self::Show(Dialog::Photo),
        Self::Show(Dialog::Cutout),
        Self::Show(Dialog::Tiles),
        Self::Show(Dialog::Jig),
        Self::Show(Dialog::ReadTest),
        Self::Show(Dialog::Models),
        Self::Show(Dialog::Series),
        Self::Show(Dialog::History),
        Self::Show(Dialog::Stock),
        Self::Show(Dialog::Trace),
        Self::Show(Dialog::BoxMaker),
        Self::Show(Dialog::Hinge),
        Self::Show(Dialog::Check),
        Self::Show(Dialog::Price),
        Self::Show(Dialog::Nest),
        Self::Show(Dialog::Rotary),
        Self::Show(Dialog::Bug),
        Self::Show(Dialog::Idea),
        Self::Show(Dialog::Review),
        Self::Stencil,
        Self::Puzzle,
        Self::ToggleMcp,
        Self::Fullscreen,
    ];

    pub fn info(self) -> Info {
        use Icon as I;
        match self {
            Self::New => info("new", "Nouveau", "New", Some(I::New), "Ctrl+N"),
            Self::Open => info("open", "Ouvrir…", "Open…", Some(I::Open), "Ctrl+O"),
            Self::Save => info("save", "Enregistrer", "Save", Some(I::Save), "Ctrl+S"),
            Self::SaveAs => info(
                "save_as",
                "Enregistrer sous…",
                "Save as…",
                None,
                "Ctrl+Shift+S",
            ),
            Self::Import => info("import", "Importer…", "Import…", Some(I::Import), "Ctrl+I"),
            Self::ExportSvg => info(
                "export_svg",
                "Exporter en SVG…",
                "Export as SVG…",
                Some(I::Export),
                "Ctrl+E",
            ),
            Self::ExportDxf => info("export_dxf", "Exporter en DXF…", "Export as DXF…", None, ""),
            Self::ExportGcode => info(
                "export_gcode",
                "Enregistrer le G-code…",
                "Save G-code…",
                Some(I::Gcode),
                "Ctrl+G",
            ),
            Self::Quit => info("quit", "Quitter", "Quit", None, "Ctrl+Q"),
            Self::Undo => info("undo", "Annuler", "Undo", Some(I::Undo), "Ctrl+Z"),
            Self::Redo => info("redo", "Rétablir", "Redo", Some(I::Redo), "Ctrl+Y"),
            Self::Cut => info("cut", "Couper", "Cut", Some(I::Cut), "Ctrl+X"),
            Self::Copy => info("copy", "Copier", "Copy", Some(I::Copy), "Ctrl+C"),
            Self::Paste => info("paste", "Coller", "Paste", Some(I::Paste), "Ctrl+V"),
            Self::Duplicate => info("duplicate", "Dupliquer", "Duplicate", None, "Ctrl+D"),
            Self::Delete => info("delete", "Supprimer", "Delete", Some(I::Trash), "Delete"),
            Self::SelectAll => info(
                "select_all",
                "Tout sélectionner",
                "Select all",
                None,
                "Ctrl+A",
            ),
            Self::Deselect => info(
                "deselect",
                "Tout désélectionner",
                "Select none",
                None,
                "Ctrl+Shift+A",
            ),
            Self::ConvertToPath => info(
                "convert_to_path",
                "Convertir en tracé",
                "Convert to path",
                None,
                "Ctrl+Shift+P",
            ),
            Self::Group => info("group", "Grouper", "Group", Some(I::Group), "Ctrl+Shift+G"),
            Self::Ungroup => info(
                "ungroup",
                "Dégrouper",
                "Ungroup",
                Some(I::Ungroup),
                "Ctrl+U",
            ),
            Self::MirrorH => info(
                "mirror_h",
                "Miroir horizontal",
                "Flip horizontally",
                Some(I::MirrorH),
                "Ctrl+Shift+H",
            ),
            Self::MirrorV => info(
                "mirror_v",
                "Miroir vertical",
                "Flip vertically",
                Some(I::MirrorV),
                "Ctrl+Shift+V",
            ),
            Self::Align(mode) => match mode {
                AlignMode::Left => info(
                    "align_left",
                    "Aligner à gauche",
                    "Align left",
                    Some(I::AlignLeft),
                    "",
                ),
                AlignMode::CenterX => info(
                    "align_center_x",
                    "Centrer en X",
                    "Center in X",
                    Some(I::AlignCenterX),
                    "",
                ),
                AlignMode::Right => info(
                    "align_right",
                    "Aligner à droite",
                    "Align right",
                    Some(I::AlignRight),
                    "",
                ),
                AlignMode::Top => info(
                    "align_top",
                    "Aligner en haut",
                    "Align top",
                    Some(I::AlignTop),
                    "",
                ),
                AlignMode::CenterY => info(
                    "align_center_y",
                    "Centrer en Y",
                    "Center in Y",
                    Some(I::AlignCenterY),
                    "",
                ),
                AlignMode::Bottom => info(
                    "align_bottom",
                    "Aligner en bas",
                    "Align bottom",
                    Some(I::AlignBottom),
                    "",
                ),
                AlignMode::BedCenter => info(
                    "bed_center",
                    "Centrer sur le plateau",
                    "Center on the bed",
                    Some(I::BedCenter),
                    "Ctrl+B",
                ),
            },
            Self::Distribute(Axis::X) => info(
                "distribute_x",
                "Répartir en X",
                "Distribute in X",
                Some(I::DistributeX),
                "",
            ),
            Self::Distribute(Axis::Y) => info(
                "distribute_y",
                "Répartir en Y",
                "Distribute in Y",
                Some(I::DistributeY),
                "",
            ),
            Self::Order(StackOrder::Front) => info(
                "to_front",
                "Mettre au premier plan",
                "Bring to front",
                None,
                "Ctrl+PageUp",
            ),
            Self::Order(StackOrder::Back) => info(
                "to_back",
                "Mettre à l'arrière-plan",
                "Send to back",
                None,
                "Ctrl+PageDown",
            ),
            Self::Boolean(op) => match op {
                BooleanOp::Weld => info(
                    "weld",
                    "Souder la sélection",
                    "Weld the selection",
                    Some(I::Weld),
                    "Ctrl+W",
                ),
                BooleanOp::Union => info(
                    "union",
                    "Union de deux formes ou plus",
                    "Union of two shapes or more",
                    Some(I::Union),
                    "Alt+U",
                ),
                BooleanOp::Difference => info(
                    "difference",
                    "Soustraire de la première forme",
                    "Subtract from the first shape",
                    Some(I::Difference),
                    "Alt+S",
                ),
                BooleanOp::Intersection => info(
                    "intersection",
                    "Garder la partie commune",
                    "Keep the common part",
                    Some(I::Intersection),
                    "Alt+I",
                ),
            },
            Self::ZoomIn => info(
                "zoom_in",
                "Zoom avant",
                "Zoom in",
                Some(I::ZoomIn),
                "Ctrl+Plus",
            ),
            Self::ZoomOut => info(
                "zoom_out",
                "Zoom arrière",
                "Zoom out",
                Some(I::ZoomOut),
                "Ctrl+Minus",
            ),
            Self::ZoomPage => info(
                "zoom_page",
                "Voir tout le plateau",
                "Show the whole bed",
                Some(I::ZoomPage),
                "Ctrl+0",
            ),
            Self::ZoomSelection => info(
                "zoom_selection",
                "Zoomer sur la sélection",
                "Zoom to the selection",
                Some(I::ZoomSelection),
                "Ctrl+Shift+0",
            ),
            Self::Tool(tool) => match tool {
                Tool::Select => info(
                    "tool_select",
                    "Sélection",
                    "Select",
                    Some(I::Select),
                    "Escape",
                ),
                Tool::Lines => info("tool_lines", "Lignes", "Lines", Some(I::Lines), "L"),
                Tool::Rectangle => info(
                    "tool_rectangle",
                    "Rectangle",
                    "Rectangle",
                    Some(I::Rectangle),
                    "R",
                ),
                Tool::Ellipse => info("tool_ellipse", "Ellipse", "Ellipse", Some(I::Ellipse), "E"),
                Tool::Polygon => info("tool_polygon", "Polygone", "Polygon", Some(I::Polygon), "P"),
                Tool::Nodes => info(
                    "tool_nodes",
                    "Éditer les nœuds",
                    "Edit nodes",
                    Some(I::Nodes),
                    "N",
                ),
                Tool::Trim => info(
                    "tool_trim",
                    "Ciseaux",
                    "Scissors",
                    Some(I::Scissors),
                    "Ctrl+K",
                ),
                Tool::Retouch => info(
                    "tool_retouch",
                    "Repasser ici",
                    "Burn again here",
                    Some(I::Brush),
                    "B",
                ),
                Tool::Tabs => info("tool_tabs", "Attaches", "Tabs", Some(I::Tabs), "A"),
                Tool::Text => info("tool_text", "Texte", "Text", Some(I::Text), "T"),
                Tool::Measure => info("tool_measure", "Mesurer", "Measure", Some(I::Measure), "M"),
                Tool::MoveLaser => info(
                    "tool_move_laser",
                    "Placer la tête laser",
                    "Move the laser head here",
                    Some(I::MoveLaser),
                    "G",
                ),
            },
            Self::Show(dialog) => match dialog {
                Dialog::Settings => info(
                    "settings",
                    "Paramètres…",
                    "Settings…",
                    Some(I::Settings),
                    "Ctrl+Comma",
                ),
                Dialog::Preview => info("preview", "Aperçu", "Preview", Some(I::Preview), "Alt+P"),
                Dialog::MachineAssistant => info(
                    "machine_assistant",
                    "Assistant machine…",
                    "Machine assistant…",
                    Some(I::Wizard),
                    "",
                ),
                Dialog::MaterialTest => info(
                    "material_test",
                    "Test de matériau…",
                    "Material test…",
                    None,
                    "",
                ),
                Dialog::Offset => info(
                    "offset",
                    "Décaler le contour…",
                    "Offset the outline…",
                    Some(I::Offset),
                    "Alt+O",
                ),
                Dialog::GridArray => info(
                    "grid_array",
                    "Matrice en grille…",
                    "Grid array…",
                    Some(I::GridArray),
                    "Alt+G",
                ),
                Dialog::CircularArray => info(
                    "circular_array",
                    "Matrice circulaire…",
                    "Circular array…",
                    Some(I::CircularArray),
                    "Alt+C",
                ),
                Dialog::QrCode => info("qr_code", "Code QR…", "QR code…", Some(I::QrCode), "Alt+Q"),
                Dialog::Photo => info(
                    "photo",
                    "Photo : réglage automatique…",
                    "Photo: automatic settings…",
                    Some(I::Photo),
                    "",
                ),
                Dialog::Cutout => info(
                    "cutout",
                    "Détourer une photo…",
                    "Cut out a photo…",
                    Some(I::Cutout),
                    "",
                ),
                Dialog::Tiles => info(
                    "tiles",
                    "Grand dessin en morceaux…",
                    "Large drawing in parts…",
                    Some(I::Tiles),
                    "",
                ),
                Dialog::Jig => info(
                    "jig",
                    "Gabarit de pose…",
                    "Template for pieces…",
                    Some(I::Jig),
                    "",
                ),
                Dialog::ReadTest => info(
                    "read_test",
                    "Lire la photo d'un test…",
                    "Read the photo of a test…",
                    None,
                    "",
                ),
                Dialog::Models => info(
                    "models",
                    "Modèles prêts…",
                    "Ready-made models…",
                    Some(I::Models),
                    "",
                ),
                Dialog::Series => info(
                    "series",
                    "Série de pièces différentes…",
                    "Series of different pieces…",
                    Some(I::Series),
                    "",
                ),
                Dialog::History => info(
                    "history",
                    "Historique des travaux…",
                    "Job history…",
                    None,
                    "",
                ),
                Dialog::Stock => info("stock", "Chutes de plaque…", "Leftover pieces…", None, ""),
                Dialog::Trace => info(
                    "trace",
                    "Image en tracé…",
                    "Picture to outline…",
                    Some(I::Picture),
                    "",
                ),
                Dialog::BoxMaker => info(
                    "box_maker",
                    "Créer une boîte…",
                    "Make a box…",
                    Some(I::Box),
                    "",
                ),
                Dialog::Hinge => info(
                    "hinge",
                    "Bois pliable…",
                    "Bending wood…",
                    Some(I::Hinge),
                    "",
                ),
                Dialog::Check => info(
                    "check",
                    "Vérifier le travail…",
                    "Check the job…",
                    Some(I::Check),
                    "",
                ),
                Dialog::Price => info(
                    "price",
                    "Calculer le prix…",
                    "Work out the price…",
                    Some(I::Price),
                    "",
                ),
                Dialog::Nest => info(
                    "nest",
                    "Placement automatique…",
                    "Automatic nesting…",
                    Some(I::Nest),
                    "",
                ),
                Dialog::Tune => info(
                    "tune",
                    "Réglages du travail…",
                    "Job settings…",
                    Some(I::Settings),
                    "Ctrl+J",
                ),
                Dialog::Rotary => info("rotary", "Mode rotatif…", "Rotary mode…", None, ""),
                Dialog::Resume => {
                    info("resume", "Reprendre un travail…", "Resume a job…", None, "")
                }
                Dialog::TextEditor => info(
                    "text_editor",
                    "Modifier le texte…",
                    "Edit the text…",
                    Some(I::Text),
                    "",
                ),
                Dialog::Bug => info(
                    "bug",
                    "Signaler un bug…",
                    "Report a bug…",
                    Some(I::Feedback),
                    "",
                ),
                Dialog::Idea => info(
                    "idea",
                    "Proposer une amélioration…",
                    "Suggest an improvement…",
                    None,
                    "",
                ),
                Dialog::Review => info("review", "Donner un avis…", "Leave a review…", None, ""),
                Dialog::About => info("about", "À propos de CutBeam", "About CutBeam", None, ""),
            },
            Self::ToggleMcp => info(
                "toggle_mcp",
                "Serveur MCP",
                "MCP server",
                Some(I::Server),
                "",
            ),
            Self::ResetPanels => info(
                "reset_panels",
                "Remettre les panneaux en place",
                "Reset the panels",
                None,
                "",
            ),
            Self::Stencil => info(
                "stencil",
                "Pochoir : tenir le milieu des lettres",
                "Stencil: hold the middle of the letters",
                None,
                "",
            ),
            Self::Puzzle => info(
                "puzzle",
                "Puzzle : découper en pièces",
                "Puzzle: cut into pieces",
                None,
                "",
            ),
            Self::Fullscreen => info("fullscreen", "Plein écran", "Full screen", None, "F11"),
            Self::Update => info(
                "update",
                "Rechercher une mise à jour",
                "Look for an update",
                None,
                "",
            ),
            Self::Language(Lang::Fr) => info("french", "Français", "Français", None, ""),
            Self::Language(Lang::En) => info("english", "English", "English", None, ""),
        }
    }

    /// False for what would change a drawing hidden by a large window.
    pub fn works_everywhere(self) -> bool {
        matches!(
            self,
            Self::New
                | Self::Open
                | Self::Save
                | Self::SaveAs
                | Self::Import
                | Self::ExportSvg
                | Self::ExportDxf
                | Self::ExportGcode
                | Self::Quit
                | Self::Undo
                | Self::Redo
                | Self::ZoomIn
                | Self::ZoomOut
                | Self::ZoomPage
                | Self::ToggleMcp
                | Self::ResetPanels
                | Self::Fullscreen
                | Self::Language(_)
                | Self::Update
                | Self::Show(
                    Dialog::Settings
                        | Dialog::Tune
                        | Dialog::Preview
                        | Dialog::Check
                        | Dialog::History
                        | Dialog::ReadTest
                        | Dialog::Price
                        | Dialog::MachineAssistant
                        | Dialog::MaterialTest
                        | Dialog::Rotary
                        | Dialog::Resume
                        | Dialog::Bug
                        | Dialog::Idea
                        | Dialog::Review
                        | Dialog::About
                )
        )
    }

    pub fn label(self, lang: Lang) -> &'static str {
        let info = self.info();
        match lang {
            Lang::Fr => info.fr,
            Lang::En => info.en,
        }
    }
}

/// Reads `Ctrl+Shift+S`. Returns `None` for an empty or unknown text.
pub fn parse_shortcut(text: &str) -> Option<KeyboardShortcut> {
    let mut modifiers = Modifiers::NONE;
    let mut key = None;
    for part in text.split('+') {
        match part {
            "Ctrl" => modifiers |= Modifiers::COMMAND,
            "Shift" => modifiers |= Modifiers::SHIFT,
            "Alt" => modifiers |= Modifiers::ALT,
            name => key = Some(Key::from_name(name)?),
        }
    }
    Some(KeyboardShortcut::new(modifiers, key?))
}

pub fn shortcut_text(modifiers: Modifiers, key: Key) -> String {
    let mut text = String::new();
    for (on, name) in [
        (modifiers.command || modifiers.ctrl, "Ctrl+"),
        (modifiers.shift, "Shift+"),
        (modifiers.alt, "Alt+"),
    ] {
        if on {
            text.push_str(name);
        }
    }
    text + key.name()
}

/// Custom shortcuts, by action name. An empty text removes the default.
pub type CustomShortcuts = BTreeMap<String, String>;

pub fn shortcut_of(action: Action, custom: &CustomShortcuts) -> String {
    let info = action.info();
    custom
        .get(info.key)
        .cloned()
        .unwrap_or_else(|| info.shortcut.to_owned())
}

/// Actions asked with the keyboard in this frame.
pub fn pressed(ctx: &Context, custom: &CustomShortcuts) -> Vec<Action> {
    let typing = ctx.egui_wants_keyboard_input();
    let menu = eframe::egui::Popup::is_any_open(ctx);
    let mut list: Vec<(Action, KeyboardShortcut)> = Action::ALL
        .into_iter()
        .filter_map(|a| Some((a, parse_shortcut(&shortcut_of(a, custom))?)))
        // Plain keys belong to the text being typed.
        .filter(|(_, s)| !typing || s.modifiers.command || s.modifiers.alt)
        // Escape closes an open menu first.
        .filter(|(_, s)| !menu || s.logical_key != Key::Escape)
        // So do the clipboard and undo keys.
        .filter(|(a, _)| {
            !typing
                || !matches!(
                    a,
                    Action::Cut
                        | Action::Copy
                        | Action::Paste
                        | Action::SelectAll
                        | Action::Undo
                        | Action::Redo
                )
        })
        .collect();
    // The most specific first: Ctrl+Shift+S also contains Ctrl+S.
    list.sort_by_key(|(_, s)| {
        std::cmp::Reverse(u8::from(s.modifiers.shift) + u8::from(s.modifiers.alt))
    });
    let mut found: Vec<Action> = ctx.input_mut(|input| {
        list.into_iter()
            .filter(|(_, s)| input.consume_shortcut(s))
            .map(|(a, _)| a)
            .collect()
    });
    if !typing {
        // The clipboard keys arrive as their own events.
        ctx.input(|input| {
            for event in &input.events {
                match event {
                    eframe::egui::Event::Copy => found.push(Action::Copy),
                    eframe::egui::Event::Cut => found.push(Action::Cut),
                    eframe::egui::Event::Paste(_) => found.push(Action::Paste),
                    _ => {}
                }
            }
        });
        found.dedup();
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn default_shortcuts_parse_and_are_unique() {
        let mut keys = HashSet::new();
        let mut shortcuts = HashSet::new();
        for action in Action::ALL {
            let info = action.info();
            assert!(keys.insert(info.key), "{} is used twice", info.key);
            if info.shortcut.is_empty() {
                continue;
            }
            let parsed = parse_shortcut(info.shortcut);
            let parsed = parsed.unwrap_or_else(|| panic!("{}", info.shortcut));
            assert!(shortcuts.insert(info.shortcut), "{}", info.shortcut);
            assert_eq!(
                shortcut_text(parsed.modifiers, parsed.logical_key),
                info.shortcut
            );
        }
        assert_eq!(parse_shortcut(""), None);
        assert_eq!(parse_shortcut("Ctrl+"), None);
    }
}
