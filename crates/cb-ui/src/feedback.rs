//! Bug reports, suggestions and reviews.
//!
//! Nothing is sent by CutBeam: the text goes to the browser, the clipboard or
//! a file, and only when the user asks.

use crate::i18n::Lang;
use crate::icons::Icon;
use crate::settings::Folder;
use crate::state::{State, Tone};
use crate::theme;
use crate::widgets::{call_it, strong_button};
use cb_controller::Direction;
use cb_mcp::Workspace;
use eframe::egui::{self, RichText, TextEdit, Ui, vec2};
use std::fmt::Write;

/// Browsers refuse longer addresses.
const MAX_URL: usize = 6000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Topic {
    #[default]
    Bug,
    Idea,
    Review,
}

#[derive(Debug, Clone)]
pub struct Draft {
    pub topic: Topic,
    pub title: String,
    pub body: String,
    /// How to make the bug happen again.
    pub steps: String,
    pub stars: u8,
    pub diagnostics: bool,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            topic: Topic::Bug,
            title: String::new(),
            body: String::new(),
            steps: String::new(),
            stars: 0,
            diagnostics: true,
        }
    }
}

/// Removes the user name and folders from a text meant to be published.
pub fn anonymize(text: &str, private: &[String]) -> String {
    let mut out = text.to_owned();
    for word in private.iter().filter(|w| w.len() > 2) {
        out = out.replace(word.as_str(), "<…>");
        out = out.replace(&word.replace('\\', "/"), "<…>");
    }
    out
}

/// Longest first, so that a folder goes before the name inside it.
fn private_words(folder: &Folder) -> Vec<String> {
    let mut words: Vec<String> = ["USERPROFILE", "HOME", "USERNAME", "USER", "COMPUTERNAME"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .chain([folder.path().display().to_string()])
        .collect();
    words.sort_by_key(|w| std::cmp::Reverse(w.len()));
    words
}

pub fn diagnostics(state: &State, w: &Workspace) -> String {
    let mut out = String::new();
    // Writing to a String cannot fail.
    let _ = writeln!(out, "CutBeam {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(out, "{} {}", std::env::consts::OS, std::env::consts::ARCH);
    let machine = w.profile().map(cb_controller::MachineProfile::name);
    let _ = writeln!(out, "Machine: {}", machine.as_deref().unwrap_or("-"));
    let _ = writeln!(out, "State: {:?}", w.controller.state());
    if let Some(info) = w.controller.firmware() {
        let _ = writeln!(out, "Firmware: {}", info.kind.label());
    }
    let log = w.controller.console();
    for line in log.iter().skip(log.len().saturating_sub(30)) {
        let mark = match line.direction {
            Direction::Sent => ">",
            Direction::Received => "<",
            Direction::Note => "-",
            Direction::Problem => "!",
        };
        let _ = writeln!(out, "{mark} {}", line.text);
    }
    anonymize(&out, &private_words(&state.folder))
}

pub fn markdown(draft: &Draft, diagnostics: Option<&str>, lang: Lang) -> String {
    let mut out = String::new();
    if draft.topic == Topic::Review && draft.stars > 0 {
        let full = "★".repeat(usize::from(draft.stars.min(5)));
        let empty = "☆".repeat(5 - usize::from(draft.stars.min(5)));
        let _ = writeln!(out, "{full}{empty}\n");
    }
    out.push_str(draft.body.trim());
    out.push('\n');
    if draft.topic == Topic::Bug && !draft.steps.trim().is_empty() {
        let title = lang.t("Comment reproduire", "How to reproduce");
        let _ = writeln!(out, "\n## {title}\n\n{}", draft.steps.trim());
    }
    if let Some(text) = diagnostics {
        let title = lang.t("Diagnostic technique", "Technical details");
        let _ = writeln!(out, "\n## {title}\n\n```text\n{}\n```", text.trim());
    }
    out
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Page with the form filled in. `None` without a valid project address.
pub fn online_url(repository: &str, draft: &Draft, body: &str) -> Option<String> {
    let base = repository.trim().trim_end_matches('/');
    let path = base.strip_prefix("https://github.com/")?;
    if path.split('/').filter(|p| !p.is_empty()).count() != 2 {
        return None;
    }
    let page = match draft.topic {
        Topic::Bug => "issues/new?labels=bug",
        Topic::Idea => "discussions/new?category=ideas",
        Topic::Review => "discussions/new?category=general",
    };
    let mut url = format!("{base}/{page}&title={}&body=", escape(draft.title.trim()));
    // Cut between characters, before escaping.
    let mut text = body;
    while url.len() + escape(text).len() > MAX_URL {
        let end = text.len() * 9 / 10;
        let end = (0..=end).rev().find(|i| text.is_char_boundary(*i))?;
        text = &text[..end];
    }
    url.push_str(&escape(text));
    Some(url)
}

pub fn show(ui: &mut Ui, state: &mut State, w: &Workspace) {
    let lang = state.lang();
    let mut draft = std::mem::take(&mut state.dialogs.feedback);
    ui.horizontal(|ui| {
        for (topic, fr, en) in [
            (Topic::Bug, "Signaler un bug", "Report a bug"),
            (
                Topic::Idea,
                "Suggérer une amélioration",
                "Suggest an improvement",
            ),
            (Topic::Review, "Donner un avis", "Leave a review"),
        ] {
            ui.selectable_value(&mut draft.topic, topic, lang.t(fr, en));
        }
    });
    ui.separator();
    if draft.topic == Topic::Review {
        ui.horizontal(|ui| {
            ui.label(lang.t("Votre note", "Your rating"));
            for star in 1..=5 {
                let on = star <= draft.stars;
                let (rect, response) =
                    ui.allocate_exact_size(vec2(24.0, 24.0), egui::Sense::click());
                let name = format!("{star} / 5");
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, on, &name)
                });
                let fill = if on { theme::AMBER } else { theme::PANEL };
                let edge = if on || response.hovered() || response.has_focus() {
                    theme::AMBER
                } else {
                    theme::MUTED
                };
                crate::icons::paint(ui.painter(), rect, Icon::Star, edge, fill);
                if response.clicked() {
                    draft.stars = star;
                }
            }
        });
    }
    let name = lang.t("Titre", "Title");
    ui.label(name);
    let field = TextEdit::singleline(&mut draft.title).desired_width(f32::INFINITY);
    call_it(&ui.add(field), name);
    let name = match draft.topic {
        Topic::Bug => lang.t("Que s'est-il passé ?", "What happened?"),
        Topic::Idea => lang.t(
            "Que voudriez-vous pouvoir faire ?",
            "What would you like to do?",
        ),
        Topic::Review => lang.t(
            "Ce qui vous plaît, ce qui vous gêne",
            "What you like, what gets in your way",
        ),
    };
    ui.label(name);
    let field = TextEdit::multiline(&mut draft.body)
        .desired_rows(5)
        .desired_width(f32::INFINITY);
    call_it(&ui.add(field), name);
    if draft.topic == Topic::Bug {
        let name = lang.t(
            "Que faut-il faire pour le revoir ?",
            "What makes it happen again?",
        );
        ui.label(name);
        let field = TextEdit::multiline(&mut draft.steps)
            .desired_rows(3)
            .desired_width(f32::INFINITY);
        call_it(&ui.add(field), name);
    }
    let label = lang.t(
        "Joindre le diagnostic technique",
        "Attach technical details",
    );
    ui.checkbox(&mut draft.diagnostics, label);
    let details = draft.diagnostics.then(|| diagnostics(state, w));
    if let Some(text) = &details {
        let title = lang.t("Voir ce qui sera joint", "See what will be attached");
        ui.collapsing(title, |ui| {
            egui::ScrollArea::vertical()
                .max_height(110.0)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(text).monospace().small()).wrap());
                });
        });
    }
    ui.separator();
    let text = markdown(&draft, details.as_deref(), lang);
    let filled = !draft.title.trim().is_empty() && !draft.body.trim().is_empty();
    let url = online_url(&state.settings.repository_url, &draft, &text);
    ui.horizontal_wrapped(|ui| {
        let label = if draft.topic == Topic::Bug {
            lang.t("Ouvrir sur GitHub Issues", "Open on GitHub Issues")
        } else {
            lang.t(
                "Ouvrir sur GitHub Discussions",
                "Open on GitHub Discussions",
            )
        };
        if strong_button(ui, filled && url.is_some(), label).clicked()
            && let Some(url) = &url
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
        let copy = egui::Button::new(lang.t("Copier en Markdown", "Copy as Markdown"));
        let full = format!("# {}\n\n{text}", draft.title.trim());
        if ui.add_enabled(filled, copy).clicked() {
            ui.ctx().copy_text(full.clone());
            state.toast(Tone::Good, lang.t("Copié", "Copied"));
        }
        let save = egui::Button::new(lang.t("Enregistrer ici", "Save here"));
        if ui.add_enabled(filled, save).clicked() {
            save_locally(state, &full);
        }
    });
    let hint = if url.is_none() {
        lang.t(
            "L'adresse GitHub du projet n'est pas encore réglée (Réglages > Général). La copie et l'enregistrement marchent.",
            "The GitHub address of the project is not set yet (Settings > General). Copying and saving work.",
        )
    } else {
        lang.t(
            "GitHub s'ouvre dans votre navigateur avec le texte prêt. Rien ne part sans vous.",
            "GitHub opens in your browser with the text ready. Nothing is sent without you.",
        )
    };
    ui.set_max_width(ui.available_width().min(560.0));
    ui.add(egui::Label::new(RichText::new(hint).weak()).wrap());
    state.dialogs.feedback = draft;
}

fn save_locally(state: &mut State, text: &str) {
    let name = format!("feedback-{}.md", crate::clock::file_stamp());
    let path = state.folder.file(&name);
    let lang = state.lang();
    match cb_io::write_atomically(&path, text.as_bytes()) {
        Ok(()) => {
            let done = lang.t("Enregistré dans", "Saved in");
            state.toast(Tone::Good, format!("{done} {}", path.display()));
        }
        Err(e) => state.problem(&e),
    }
}

pub const WINDOW_SIZE: egui::Vec2 = vec2(560.0, 470.0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_words_are_removed() {
        let private = ["C:\\Users\\Marie".to_owned(), "Marie".to_owned()];
        let text = "open C:\\Users\\Marie\\a.svg and C:/Users/Marie/b, by Marie";
        let clean = anonymize(text, &private);
        assert!(!clean.contains("Marie"), "{clean}");
    }

    #[test]
    fn links_are_escaped_and_bounded() {
        let draft = Draft {
            title: "é & co".into(),
            body: "x".into(),
            ..Draft::default()
        };
        let repo = "https://github.com/someone/cutbeam/";
        let url = online_url(repo, &draft, "a b").unwrap();
        assert_eq!(
            url,
            "https://github.com/someone/cutbeam/issues/new?labels=bug&title=%C3%A9%20%26%20co&body=a%20b"
        );
        let long = online_url(repo, &draft, &"é".repeat(5000)).unwrap();
        assert!(long.len() <= MAX_URL);
        for bad in [
            "",
            "http://github.com/a/b",
            "https://example.org/a/b",
            "https://github.com/a",
        ] {
            assert_eq!(online_url(bad, &draft, ""), None, "{bad}");
        }
    }

    #[test]
    fn markdown_keeps_only_what_applies() {
        let mut draft = Draft {
            body: "slow".into(),
            steps: "zoom".into(),
            stars: 4,
            ..Draft::default()
        };
        let bug = markdown(&draft, Some("CutBeam"), Lang::En);
        assert!(bug.contains("How to reproduce") && bug.contains("```text\nCutBeam\n```"));
        assert!(!bug.contains('★'));
        draft.topic = Topic::Review;
        let review = markdown(&draft, None, Lang::En);
        assert!(review.starts_with("★★★★☆") && !review.contains("zoom"));
    }
}
