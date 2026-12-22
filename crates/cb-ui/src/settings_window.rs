//! The settings window and its six pages.

use crate::actions::{Action, parse_shortcut, shortcut_of, shortcut_text};
use crate::dialogs::SettingsTab;
use crate::i18n::{Lang, dither_name, origin_name};
use crate::machine_panels::{choose_profile, confidence_note, profile_picker};
use crate::settings::{McpTransport, Unit};
use crate::state::{State, Tone};
use crate::theme;
use crate::widgets::{Number, call_it, combo, form, length, number, row, whole};
use cb_cam::PowerMode;
use cb_controller::FirmwareKind;
use cb_core::{Command, DitherMode, Origin};
use cb_mcp::Workspace;
use eframe::egui::{self, Key, RichText, ScrollArea, Slider, TextEdit, Ui, vec2};
use serde_json::json;

pub fn show(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    egui::Panel::left("settings-tabs")
        .resizable(false)
        .exact_size(170.0)
        .show(ui, |ui| {
            for (tab, fr, en) in [
                (
                    SettingsTab::General,
                    "Général et apparence",
                    "General and look",
                ),
                (
                    SettingsTab::Canvas,
                    "Canvas et édition",
                    "Canvas and editing",
                ),
                (SettingsTab::Files, "Import et export", "Import and export"),
                (
                    SettingsTab::Machine,
                    "Machine et profils",
                    "Machine and profiles",
                ),
                (
                    SettingsTab::Shortcuts,
                    "Raccourcis clavier",
                    "Keyboard shortcuts",
                ),
                (SettingsTab::Mcp, "Serveur MCP", "MCP server"),
            ] {
                let active = state.dialogs.settings_tab == tab;
                let size = vec2(ui.available_width(), 28.0);
                let button = egui::Button::new(lang.t(fr, en)).selected(active);
                if ui.add_sized(size, button).clicked() {
                    state.dialogs.settings_tab = tab;
                }
            }
        });
    egui::CentralPanel::default().show(ui, |ui| {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt(state.dialogs.settings_tab as u8)
            .show(ui, |ui| match state.dialogs.settings_tab {
                SettingsTab::General => general(ui, state),
                SettingsTab::Canvas => canvas(ui, state),
                SettingsTab::Files => files(ui, state, w),
                SettingsTab::Machine => machine(ui, state, w),
                SettingsTab::Shortcuts => shortcuts(ui, state),
                SettingsTab::Mcp => mcp(ui, state),
            });
    });
}

fn hint(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
}

fn general(ui: &mut Ui, state: &mut State) {
    let lang = state.lang();
    let mut pick_folder = false;
    let s = &mut state.settings;
    form("general").show(ui, |ui| {
        row(ui, lang.t("Langue", "Language"), |ui| {
            ui.selectable_value(&mut s.lang, Lang::Fr, "Français");
            ui.selectable_value(&mut s.lang, Lang::En, "English");
        });
        row(ui, lang.t("Contraste", "Contrast"), |ui| {
            let label = lang.t("Contraste renforcé", "High contrast");
            ui.checkbox(&mut s.high_contrast, label);
        });
        row(ui, lang.t("Taille du texte", "Text size"), |ui| {
            ui.add(Slider::new(&mut s.text_size, 10.0..=20.0).step_by(1.0));
        });
        let name = lang.t("Copie de secours", "Backup");
        row(ui, name, |ui| {
            ui.label(lang.t("toutes les", "every"));
            whole(ui, &mut s.autosave_minutes, 0..=60, name);
            ui.label(lang.t("minutes (0 : jamais)", "minutes (0: never)"));
        });
        row(ui, lang.t("Dossier des projets", "Projects folder"), |ui| {
            pick_folder = ui.button(lang.t("Choisir…", "Choose…")).clicked();
            if let Some(dir) = &s.projects_dir {
                ui.add(egui::Label::new(dir.display().to_string()).truncate());
            }
        });
        row(ui, lang.t("Mises à jour", "Updates"), |ui| {
            let label = lang.t("Chercher au démarrage", "Look for them at startup");
            ui.checkbox(&mut s.check_updates, label);
        });
        row(ui, lang.t("Page GitHub", "GitHub page"), |ui| {
            let field = TextEdit::singleline(&mut s.repository_url)
                .hint_text("https://github.com/…/…")
                .desired_width(270.0);
            call_it(&ui.add(field), lang.t("Page GitHub", "GitHub page"));
        });
    });
    hint(
        ui,
        lang.t(
            "L'adresse GitHub sert à la fenêtre Retours.",
            "The GitHub address is used by the Feedback window.",
        ),
    );
    if pick_folder {
        state.pick_projects_dir = true;
    }
}

fn canvas(ui: &mut Ui, state: &mut State) {
    let lang = state.lang();
    let s = &mut state.settings;
    let unit = s.unit;
    form("canvas").show(ui, |ui| {
        row(ui, lang.t("Unité", "Unit"), |ui| {
            ui.selectable_value(&mut s.unit, Unit::Mm, "mm");
            ui.selectable_value(&mut s.unit, Unit::Inch, lang.t("pouces", "inches"));
        });
        row(ui, lang.t("Grille", "Grid"), |ui| {
            ui.checkbox(&mut s.show_grid, lang.t("Afficher", "Show"));
        });
        let name = lang.t("Pas de la grille", "Grid step");
        row(ui, name, |ui| {
            length(ui, unit, &mut s.grid_mm, 0.1..=1000.0, name)
        });
        row(ui, lang.t("Aimantation", "Snapping"), |ui| {
            ui.checkbox(&mut s.snap_to_grid, lang.t("à la grille", "to the grid"));
            ui.checkbox(&mut s.snap_to_shapes, lang.t("aux formes", "to shapes"));
        });
        row(ui, lang.t("Taille des poignées", "Handle size"), |ui| {
            ui.add(Slider::new(&mut s.handle_px, 5.0..=20.0).step_by(1.0));
        });
        row(
            ui,
            lang.t("Images par seconde", "Frames per second"),
            |ui| {
                ui.add(Slider::new(&mut s.max_fps, 10..=240));
            },
        );
    });
    hint(
        ui,
        lang.t(
            "Alt suspend l'aimantation pendant un déplacement. Changer d'unité ne modifie pas le projet, toujours gardé en millimètres.",
            "Alt pauses snapping while dragging. Changing the unit does not change the project, which is always kept in millimetres.",
        ),
    );
}

fn files(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let s = &mut state.settings;
    form("files").show(ui, |ui| {
        let name = lang.t("Précision des courbes", "Curve precision");
        row(ui, name, |ui| {
            let look = Number {
                range: 0.001..=1.0,
                speed: 0.001,
                decimals: 3,
                suffix: " mm",
            };
            number(ui, &mut w.settings.tolerance_mm, look, name);
        });
        let name = lang.t("Résolution des images", "Picture resolution");
        row(ui, name, |ui| {
            let look = Number {
                range: 10.0..=5000.0,
                speed: 1.0,
                decimals: 0,
                suffix: " dpi",
            };
            number(ui, &mut s.picture_dpi, look, name);
        });
        row(ui, lang.t("Tramage", "Dithering"), |ui| {
            combo(
                ui,
                "default-dither",
                lang.t("Tramage", "Dithering"),
                170.0,
                dither_name(s.dither, lang),
                |ui| {
                    for mode in DitherMode::ALL {
                        ui.selectable_value(&mut s.dither, mode, dither_name(mode, lang));
                    }
                },
            );
        });
        row(ui, lang.t("Format des projets", "Project format"), |ui| {
            ui.label(".cutbeam");
        });
    });
    hint(
        ui,
        lang.t(
            "Un fichier .cutbeam est du texte JSON lisible, avec un numéro de version. Il s'ouvre même sans les polices d'origine.",
            "A .cutbeam file is readable JSON text with a version number. It opens even without the original fonts.",
        ),
    );
}

fn machine(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    if let Some(id) = profile_picker(ui, w, "settings", lang.t("Choisir…", "Choose…")) {
        choose_profile(state, w, &id);
    }
    confidence_note(ui, state, w);
    ui.separator();
    let unit = state.unit();
    let mut bed = w.project.bed.clone();
    form("machine").show(ui, |ui| {
        row(ui, lang.t("Plateau", "Bed"), |ui| {
            let (x, y) = (lang.t("Largeur", "Width"), lang.t("Profondeur", "Depth"));
            length(ui, unit, &mut bed.width_mm, 1.0..=20_000.0, x);
            ui.label("×");
            length(ui, unit, &mut bed.height_mm, 1.0..=20_000.0, y);
            ui.label(unit.name());
        });
        row(ui, lang.t("Origine machine", "Machine origin"), |ui| {
            combo(
                ui,
                "origin",
                lang.t("Origine machine", "Machine origin"),
                130.0,
                origin_name(bed.origin, lang),
                |ui| {
                    for origin in Origin::ALL {
                        ui.selectable_value(&mut bed.origin, origin, origin_name(origin, lang));
                    }
                },
            );
        });
        controller_rows(ui, lang, w);
        overscan_row(ui, state, w);
    });
    if bed != w.project.bed {
        let machine = w.project.machine.clone();
        state.run_live(w, Command::SetBed { bed, machine });
        state.zoom_to_fit = true;
    }
    if let Some(info) = w.controller.firmware().cloned() {
        read_settings(ui, state, w, &info);
    }
    ui.separator();
    let name = lang.t("Liste de machines en ligne", "Online machine list");
    ui.label(name);
    let field = TextEdit::singleline(&mut state.settings.catalog_url)
        .hint_text("https://…/machines_presets.json")
        .desired_width(420.0);
    call_it(&ui.add(field), name);
    crate::dialogs::web(ui, state, w);
}

fn controller_rows(ui: &mut Ui, lang: Lang, w: &mut Workspace) {
    let s = &mut w.settings;
    row(ui, "Firmware", |ui| {
        combo(
            ui,
            "firmware",
            "Firmware",
            130.0,
            s.firmware.label(),
            |ui| {
                for kind in FirmwareKind::ALL {
                    ui.selectable_value(&mut s.firmware, kind, kind.label());
                }
            },
        );
    });
    row(ui, lang.t("Vitesse du port", "Baud rate"), |ui| {
        combo(
            ui,
            "baud",
            lang.t("Vitesse du port", "Baud rate"),
            130.0,
            s.baud_rate.to_string(),
            |ui| {
                for rate in [9600, 57_600, 115_200, 230_400, 250_000, 921_600] {
                    ui.selectable_value(&mut s.baud_rate, rate, rate.to_string());
                }
            },
        );
    });
    let look = |high: f64, suffix| Number {
        range: 1.0..=high,
        speed: 10.0,
        decimals: 0,
        suffix,
    };
    let name = lang.t("S à pleine puissance", "S at full power");
    row(ui, name, |ui| {
        number(ui, &mut s.s_max, look(1e6, ""), name);
        ui.weak("$30");
    });
    row(ui, lang.t("Puissance", "Power"), |ui| {
        let dynamic = lang.t("M4, suit la vitesse", "M4, follows the speed");
        let constant = lang.t("M3, constante", "M3, constant");
        ui.selectable_value(&mut s.power_mode, PowerMode::Dynamic, dynamic);
        ui.selectable_value(&mut s.power_mode, PowerMode::Constant, constant);
    });
    let name = lang.t("Vitesse maximale", "Top speed");
    row(ui, name, |ui| {
        number(ui, &mut s.max_speed_mm_min, look(1e6, " mm/min"), name);
        ui.weak("$110");
    });
    let name = lang.t("Accélération", "Acceleration");
    row(ui, name, |ui| {
        number(ui, &mut s.acceleration_mm_s2, look(1e5, " mm/s²"), name);
        ui.weak("$120");
    });
}

/// Run-up length, set on every layer at once.
fn overscan_row(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    let Some(layer) = w.project.layer(state.layer) else {
        return;
    };
    let mut overscan = layer.overscan_mm;
    let name = lang.t("Dépassement", "Overscan");
    let changed = row(ui, name, |ui| {
        let changed = length(ui, unit, &mut overscan, 0.0..=50.0, name);
        ui.weak(lang.t("pour tous les calques", "for every layer"));
        changed
    });
    if !changed {
        return;
    }
    let layers = w.project.layers.iter().cloned();
    let commands = layers
        .map(|l| Command::UpdateLayer {
            layer: cb_core::CutLayer {
                overscan_mm: overscan,
                ..l
            },
        })
        .collect();
    state.run_live(w, Command::Batch { commands });
}

/// Copies the values read on the connected machine.
fn read_settings(
    ui: &mut Ui,
    state: &mut State,
    w: &mut Workspace,
    info: &cb_controller::FirmwareInfo,
) {
    if info.settings.is_empty() {
        return;
    }
    let lang = state.lang();
    let label = lang.t(
        "Reprendre les valeurs de la machine connectée",
        "Use the values of the connected machine",
    );
    if !ui.button(label).clicked() {
        return;
    }
    let get = |n: u32| info.setting(n).filter(|v| *v > 0.0);
    let s = &mut w.settings;
    s.s_max = get(30).unwrap_or(s.s_max);
    s.max_speed_mm_min = get(110).unwrap_or(s.max_speed_mm_min);
    s.acceleration_mm_s2 = get(120).unwrap_or(s.acceleration_mm_s2);
    let mut bed = w.project.bed.clone();
    bed.width_mm = get(130).unwrap_or(bed.width_mm);
    bed.height_mm = get(131).unwrap_or(bed.height_mm);
    let machine = w.project.machine.clone();
    state.run(w, Command::SetBed { bed, machine });
    state.zoom_to_fit = true;
    if info.setting(32) == Some(0.0) {
        let text = lang.t(
            "Le mode laser de la machine est coupé ($32=0). Envoyez $32=1 depuis la console.",
            "Laser mode is off on the machine ($32=0). Send $32=1 from the console.",
        );
        state.toast(Tone::Bad, text);
    }
}

fn shortcuts(ui: &mut Ui, state: &mut State) {
    let lang = state.lang();
    if let Some(action) = state.dialogs.capturing {
        capture(ui, state, action);
    }
    hint(
        ui,
        lang.t(
            "Cliquez sur un raccourci, puis tapez le nouveau. Retour arrière l'enlève.",
            "Click a shortcut, then type the new one. Backspace removes it.",
        ),
    );
    let mut reset = None;
    egui::Grid::new("shortcuts")
        .num_columns(3)
        .striped(true)
        .spacing(vec2(12.0, 4.0))
        .show(ui, |ui| {
            for action in Action::ALL {
                let info = action.info();
                ui.label(action.label(lang).trim_end_matches('…'));
                let waiting = state.dialogs.capturing == Some(action);
                let current = shortcut_of(action, &state.settings.shortcuts);
                let text = if waiting {
                    lang.t("Tapez…", "Type…")
                } else if current.is_empty() {
                    "–"
                } else {
                    &current
                };
                let button = egui::Button::new(text)
                    .selected(waiting)
                    .min_size(vec2(130.0, 0.0));
                if ui.push_id(info.key, |ui| ui.add(button)).inner.clicked() {
                    state.dialogs.capturing = if waiting { None } else { Some(action) };
                }
                if state.settings.shortcuts.contains_key(info.key) {
                    let label = lang.t("Par défaut", "Default");
                    let key = (info.key, "reset");
                    if ui.push_id(key, |ui| ui.small_button(label)).inner.clicked() {
                        reset = Some(info.key);
                    }
                } else {
                    ui.label("");
                }
                ui.end_row();
            }
        });
    if let Some(key) = reset {
        state.settings.shortcuts.remove(key);
    }
}

fn capture(ui: &Ui, state: &mut State, action: Action) {
    let event = ui.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => Some((*modifiers, *key)),
            // These three keys arrive as clipboard events.
            egui::Event::Copy => Some((egui::Modifiers::COMMAND, Key::C)),
            egui::Event::Cut => Some((egui::Modifiers::COMMAND, Key::X)),
            egui::Event::Paste(_) => Some((egui::Modifiers::COMMAND, Key::V)),
            _ => None,
        })
    });
    let Some((modifiers, key)) = event else {
        return;
    };
    state.dialogs.capturing = None;
    let text = if key == Key::Backspace && modifiers.is_none() {
        String::new()
    } else {
        shortcut_text(modifiers, key)
    };
    if !text.is_empty() {
        if parse_shortcut(&text).is_none() {
            return;
        }
        let taken = Action::ALL
            .into_iter()
            .find(|a| *a != action && shortcut_of(*a, &state.settings.shortcuts) == text);
        if let Some(other) = taken {
            let used = state.t("est déjà pris par", "is already used by");
            let name = other.label(state.lang());
            let message = format!("{text} {used} : {name}");
            return state.toast(Tone::Bad, message);
        }
    }
    let info = action.info();
    if text == info.shortcut {
        state.settings.shortcuts.remove(info.key);
    } else {
        state.settings.shortcuts.insert(info.key.to_owned(), text);
    }
}

/// Text to paste in the settings of an MCP client.
pub fn client_config(state: &State) -> String {
    let s = &state.settings.mcp;
    let server = match s.transport {
        McpTransport::Http => json!({
            "type": "http",
            "url": format!("http://127.0.0.1:{}/mcp", s.port),
            "headers": {"Authorization": format!("Bearer {}", s.token)},
        }),
        McpTransport::Stdio => {
            let program = std::env::current_exe()
                .map_or_else(|_| "cutbeam".to_owned(), |p| p.display().to_string());
            let mut args = vec!["--mcp"];
            if s.permissions.edit {
                args.push("--allow-edit");
            }
            json!({"command": program, "args": args})
        }
    };
    let config = json!({"mcpServers": {"cutbeam": server}});
    serde_json::to_string_pretty(&config).unwrap_or_default()
}

fn mcp(ui: &mut Ui, state: &mut State) {
    let lang = state.lang();
    let before = state.settings.mcp.clone();
    let intro = lang.t(
        "Permet à un agent IA de lire et de modifier le projet ouvert. Le serveur n'écoute que cet ordinateur.",
        "Lets an AI agent read and change the open project. The server only listens to this computer.",
    );
    ui.add(egui::Label::new(intro).wrap());
    let s = &mut state.settings.mcp;
    form("mcp").show(ui, |ui| {
        row(ui, "Transport", |ui| {
            ui.selectable_value(&mut s.transport, McpTransport::Http, "HTTP / SSE localhost");
            ui.selectable_value(&mut s.transport, McpTransport::Stdio, "Stdio");
        });
        if s.transport != McpTransport::Http {
            return;
        }
        row(ui, lang.t("Serveur", "Server"), |ui| {
            ui.checkbox(&mut s.enabled, lang.t("Activé", "On"));
        });
        row(ui, "Port", |ui| {
            ui.add(
                egui::DragValue::new(&mut s.port)
                    .range(1024..=65_535)
                    .update_while_editing(false),
            );
        });
        row(ui, lang.t("Jeton", "Token"), |ui| {
            let field = TextEdit::singleline(&mut s.token)
                .password(true)
                .desired_width(190.0);
            call_it(&ui.add(field), lang.t("Jeton", "Token"));
            if ui.button(lang.t("Nouveau", "New")).clicked() {
                s.token = cb_mcp::new_token();
            }
        });
    });
    if s.transport == McpTransport::Stdio {
        s.enabled = false;
        hint(
            ui,
            lang.t(
                "L'agent lance lui-même CutBeam sans fenêtre, avec cutbeam --mcp. Il travaille sur son propre projet, pas sur celui de cette fenêtre.",
                "The agent starts CutBeam itself, without a window, with cutbeam --mcp. It works on its own project, not on the one in this window.",
            ),
        );
    } else if s.token.is_empty() {
        let text = lang.t(
            "Sans jeton, tout programme de cet ordinateur peut se connecter.",
            "Without a token, any program on this computer can connect.",
        );
        ui.colored_label(theme::AMBER, text);
    }
    ui.separator();
    ui.strong("Permissions");
    let reading = egui::Checkbox::new(&mut true, lang.t("Lecture", "Read")).ui_disabled(ui);
    reading.on_hover_text(lang.t("Toujours permise", "Always allowed"));
    ui.checkbox(
        &mut s.permissions.edit,
        lang.t("Édition du projet", "Edit the project"),
    );
    ui.checkbox(
        &mut s.permissions.laser,
        lang.t(
            "Contrôle physique du laser",
            "Physical control of the laser",
        ),
    );
    if s.permissions.laser {
        let text = lang.t(
            "Un agent peut déplacer la tête et allumer le laser. Ne laissez jamais la machine sans surveillance.",
            "An agent can move the head and fire the laser. Never leave the machine unattended.",
        );
        ui.add(egui::Label::new(RichText::new(text).color(theme::RED)).wrap());
    }
    if state.settings.mcp != before {
        state.apply_mcp();
    }
    ui.horizontal(|ui| {
        let label = lang.t("Copier la config JSON MCP", "Copy the MCP JSON config");
        if ui.button(label).clicked() {
            ui.ctx().copy_text(client_config(state));
            state.toast(Tone::Good, lang.t("Copié", "Copied"));
        }
        if let Some(url) = state.mcp.url() {
            ui.colored_label(theme::GREEN, url);
        }
    });
    ui.separator();
    journal(ui, state);
}

trait Disabled {
    fn ui_disabled(self, ui: &mut Ui) -> egui::Response;
}

impl Disabled for egui::Checkbox<'_> {
    fn ui_disabled(self, ui: &mut Ui) -> egui::Response {
        ui.add_enabled(false, self)
    }
}

fn journal(ui: &mut Ui, state: &State) {
    let lang = state.lang();
    ui.strong(lang.t("Appels reçus", "Calls received"));
    let journal = state.mcp.server.journal();
    if journal.is_empty() {
        ui.weak(lang.t("Aucun pour l'instant.", "None yet."));
        return;
    }
    egui::Frame::new()
        .fill(theme::FIELD)
        .inner_margin(6.0)
        .corner_radius(3.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for entry in journal.iter().rev().take(60) {
                let time = crate::clock::time_of(entry.time);
                let what = entry.tool.as_deref().unwrap_or(&entry.method);
                let color = if entry.ok { theme::TEXT } else { theme::RED };
                let text = RichText::new(format!("{time}  {what}  {}", entry.detail));
                ui.add(egui::Label::new(text.monospace().color(color)).wrap());
            }
        });
}
