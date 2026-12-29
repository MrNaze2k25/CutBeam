//! French and English texts.
//!
//! Both versions sit side by side where they are used, so none can be missing.

use cb_cam::{CamError, Warning};
use cb_controller::online::OnlineError;
use cb_controller::{ControllerError, ControllerState};
use cb_core::{CommandError, CutMode, DitherMode, Origin, ShapeError, TextError};
use cb_io::IoError;
use cb_mcp::StartError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    #[default]
    Fr,
    En,
}

impl Lang {
    pub fn t<'a>(self, fr: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Fr => fr,
            Self::En => en,
        }
    }
}

/// Message shown to the user for an error of the libraries.
pub trait Explain {
    fn explain(&self, lang: Lang) -> String;
}

impl Explain for ShapeError {
    fn explain(&self, lang: Lang) -> String {
        if lang == Lang::En {
            return self.to_string();
        }
        match self {
            Self::NotPositive(_) => "Cette dimension doit être supérieure à zéro.".into(),
            Self::Sides(n) => format!("Un polygone a entre 3 et 1000 côtés, pas {n}."),
            Self::Transform => "Cette transformation écrase la forme.".into(),
            Self::Path => "Le tracé est vide ou contient des valeurs invalides.".into(),
            Self::EmptyGroup => "Un groupe contient au moins une forme.".into(),
            Self::TooDeep => "Trop de groupes imbriqués.".into(),
            Self::Text(e) => e.explain(lang),
        }
    }
}

impl Explain for TextError {
    fn explain(&self, lang: Lang) -> String {
        if lang == Lang::En {
            return self.to_string();
        }
        match self {
            Self::NoFont => "Aucune police utilisable sur cet ordinateur.".into(),
            Self::BadFont(name) => format!("La police « {name} » est illisible."),
            Self::BadSetting(name) => format!("Réglage de texte hors limites : {name}."),
            Self::TooLong => "Le texte est trop long.".into(),
            Self::Empty => "Le texte est vide.".into(),
        }
    }
}

impl Explain for CommandError {
    fn explain(&self, lang: Lang) -> String {
        if lang == Lang::En {
            return self.to_string();
        }
        match self {
            Self::UnknownShape(id) => format!("La forme {id} n'existe pas sur cette page."),
            Self::NothingSelected => "Sélectionnez d'abord une forme.".into(),
            Self::NotEnoughShapes(n) => format!("Sélectionnez au moins {n} formes."),
            Self::NoClosedArea => "Il faut des formes fermées pour cette opération.".into(),
            Self::EmptyResult => "Le résultat est vide.".into(),
            Self::BadValue(name) => format!("Valeur invalide : {name}."),
            Self::UnknownPage(_) => "Cette page n'existe pas.".into(),
            Self::GroupedShape => "Dégroupez d'abord ces formes.".into(),
            Self::LastPage => "Un projet garde au moins une page.".into(),
            Self::NestedBatch => "Trop de commandes imbriquées.".into(),
            Self::Shape(e) => e.explain(lang),
            Self::Layer(e) => format!("Réglage de calque refusé : {e}."),
            Self::Text(e) => e.explain(lang),
        }
    }
}

impl Explain for CamError {
    fn explain(&self, lang: Lang) -> String {
        if lang == Lang::En {
            return self.to_string();
        }
        match self {
            Self::NothingToBurn => "Rien à graver : aucune forme sur un calque actif.".into(),
            Self::NothingPainted => "Aucun trait à refaire dans la zone peinte.".into(),
            Self::TooLarge(layer) => format!(
                "Travail trop lourd. Augmentez l'intervalle du calque {layer} ou réduisez le dessin."
            ),
            Self::BadOption(name) => format!("Réglage de travail invalide : {name}."),
            Self::Layer(e) => format!("Réglage de calque refusé : {e}."),
            Self::Text(e) => e.explain(lang),
        }
    }
}

impl Explain for Warning {
    fn explain(&self, lang: Lang) -> String {
        match self {
            Self::OutsideBed => lang
                .t(
                    "Une partie du travail sort du plateau.",
                    "Part of the job is outside the bed.",
                )
                .into(),
            Self::LongerThanTurn => lang
                .t(
                    "Le dessin est plus long que le tour de l'objet : il se recouvrira.",
                    "The drawing is longer than one turn of the object: it will overlap.",
                )
                .into(),
            Self::OpenLinesIgnored(layer) => match lang {
                Lang::Fr => format!("{layer} : les lignes ouvertes ne peuvent pas être remplies."),
                Lang::En => format!("{layer}: open lines cannot be filled."),
            },
        }
    }
}

impl Explain for IoError {
    fn explain(&self, lang: Lang) -> String {
        if lang == Lang::En {
            return self.to_string();
        }
        match self {
            Self::File { path, source } => {
                format!("Impossible d'accéder à {} : {source}", path.display())
            }
            Self::TooLarge(path) => format!("{} : fichier trop gros.", path.display()),
            Self::NotAProject(e) => format!("Ce n'est pas un projet CutBeam : {e}"),
            Self::NewerVersion { .. } => {
                "Ce projet vient d'une version plus récente de CutBeam. Mettez CutBeam à jour."
                    .into()
            }
            Self::InvalidProject(e) => format!("Le projet contient des données invalides : {e}"),
            Self::Svg(e) => format!("SVG illisible : {e}"),
            Self::Dxf(e) => format!("DXF illisible : {e}"),
            Self::Pdf(e) => format!("PDF illisible : {e}"),
            Self::PdfLocked => {
                "Ce PDF est protégé par un mot de passe. Enregistrez-le sans protection, puis réessayez.".into()
            }
            Self::Picture(e) => format!("Image illisible : {e}"),
            Self::Empty => "Ce fichier ne contient rien à importer.".into(),
            Self::UnknownType(t) => format!("Type de fichier non pris en charge : {t}"),
        }
    }
}

impl Explain for ControllerError {
    fn explain(&self, lang: Lang) -> String {
        if lang == Lang::En {
            return self.to_string();
        }
        match self {
            Self::NotConnected => "La machine n'est pas connectée.".into(),
            Self::NotReady => "La machine n'est pas prête.".into(),
            Self::Open(e) => {
                format!("Impossible d'ouvrir le port. Un autre logiciel l'utilise peut-être. ({e})")
            }
            Self::BadLine { line, text } => {
                format!("Ligne {line} impossible à envoyer : {text}")
            }
            Self::EmptyJob => "Le travail est vide.".into(),
            Self::BadValue(name) => format!("Valeur invalide : {name}."),
        }
    }
}

impl Explain for StartError {
    fn explain(&self, lang: Lang) -> String {
        if lang == Lang::En {
            return self.to_string();
        }
        match self {
            Self::PositionUnknown => {
                "CutBeam ne sait pas où est la tête. Donnez-lui sa place d'abord.".into()
            }
            Self::LeavesBed(mm) => format!(
                "Départ refusé : la tête sortirait du plateau de {} mm et taperait au bout. Déplacez le dessin ou la tête.",
                mm.ceil()
            ),
            Self::Cam(e) => e.explain(lang),
            Self::Controller(e) => e.explain(lang),
        }
    }
}

impl Explain for OnlineError {
    fn explain(&self, lang: Lang) -> String {
        if lang == Lang::En {
            return self.to_string();
        }
        match self {
            Self::NotHttps => "L'adresse doit commencer par https://".into(),
            Self::Download(e) => format!("Téléchargement impossible : {e}"),
            Self::Profile(e) => format!("Liste de machines refusée : {e}"),
        }
    }
}

pub fn state_name(state: &ControllerState, lang: Lang) -> String {
    match state {
        ControllerState::Disconnected => lang.t("Déconnectée", "Disconnected").into(),
        ControllerState::Connecting => lang.t("Connexion…", "Connecting…").into(),
        ControllerState::Idle => lang.t("Prête", "Ready").into(),
        ControllerState::Running => lang.t("En cours", "Running").into(),
        ControllerState::Paused => lang.t("En pause", "Paused").into(),
        ControllerState::Jogging => lang.t("Déplacement", "Moving").into(),
        ControllerState::Homing => lang.t("Prise d'origine", "Homing").into(),
        ControllerState::Alarm(code) if code.is_empty() => lang.t("Alarme", "Alarm").into(),
        ControllerState::Alarm(code) => format!("{} {code}", lang.t("Alarme", "Alarm")),
    }
}

pub fn mode_name(mode: CutMode, lang: Lang) -> &'static str {
    match mode {
        CutMode::Line => lang.t("Ligne", "Line"),
        CutMode::Fill => lang.t("Remplissage", "Fill"),
        CutMode::OffsetFill => lang.t("Contours", "Rings"),
        CutMode::Image => lang.t("Image", "Picture"),
    }
}

pub fn dither_name(mode: DitherMode, lang: Lang) -> &'static str {
    match mode {
        DitherMode::Grayscale => lang.t("Niveaux de gris", "Grayscale"),
        DitherMode::Threshold => lang.t("Seuil", "Threshold"),
        DitherMode::FloydSteinberg => "Floyd-Steinberg",
        DitherMode::JarvisJudiceNinke => "Jarvis-Judice-Ninke",
        DitherMode::Stucki => "Stucki",
        DitherMode::Atkinson => "Atkinson",
        DitherMode::Lines => lang.t("Lignes", "Lines"),
        DitherMode::Waves => lang.t("Vagues", "Waves"),
        DitherMode::Spiral => lang.t("Spirale", "Spiral"),
        DitherMode::Hatching => lang.t("Hachures", "Hatching"),
    }
}

pub fn origin_name(origin: Origin, lang: Lang) -> &'static str {
    match origin {
        Origin::FrontLeft => lang.t("Avant gauche", "Front left"),
        Origin::FrontRight => lang.t("Avant droite", "Front right"),
        Origin::RearLeft => lang.t("Arrière gauche", "Rear left"),
        Origin::RearRight => lang.t("Arrière droite", "Rear right"),
        Origin::Center => lang.t("Centre", "Center"),
    }
}
