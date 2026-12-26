//! The price of what is on the bed.

use crate::i18n::Lang;
use crate::jobs::duration_text;
use crate::quick;
use crate::state::{State, Tone};
use crate::theme;
use crate::widgets::{Number, call_it, form, length, number, row, whole};
use cb_cam::price::{Order, Price, Sheet, price};
use cb_mcp::Workspace;
use eframe::egui::{self, RichText, TextEdit, Ui};

pub struct PriceForm {
    copies: u32,
    pieces: u32,
}

impl Default for PriceForm {
    fn default() -> Self {
        Self {
            copies: 1,
            pieces: 1,
        }
    }
}

/// `12.50 €` in French, `€12.50` in English.
fn money(value: f64, currency: &str, lang: Lang) -> String {
    match lang {
        Lang::Fr => format!("{value:.2} {currency}"),
        Lang::En => format!("{currency}{value:.2}"),
    }
}

pub fn window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    ui.set_width(400.0);
    quick::material_menu(ui, state, w);
    let material = state.settings.material.clone().unwrap_or_default();
    let mut sheet: Sheet = state
        .settings
        .sheets
        .get(&material)
        .copied()
        .unwrap_or_default();
    let before = sheet;
    let coin = format!(" {}", state.settings.currency);
    let hour = format!("{coin}/h");
    let amount = |high: f64, suffix| Number {
        range: 0.0..=high,
        speed: 0.05,
        decimals: 2,
        suffix,
    };
    let percent = || Number {
        range: 0.0..=1000.0,
        speed: 0.5,
        decimals: 0,
        suffix: " %",
    };
    let s = &mut state.settings;
    let f = &mut state.dialogs.price;
    form("price").show(ui, |ui| {
        let name = lang.t("Prix d'une plaque", "Price of a sheet");
        row(ui, name, |ui| {
            number(ui, &mut sheet.price, amount(100_000.0, &coin), name);
            let field = TextEdit::singleline(&mut s.currency)
                .desired_width(34.0)
                .char_limit(4);
            call_it(&ui.add(field), lang.t("Monnaie", "Currency"));
        });
        row(
            ui,
            lang.t("Taille de la plaque", "Size of the sheet"),
            |ui| {
                let (x, y) = (lang.t("Largeur", "Width"), lang.t("Hauteur", "Height"));
                length(ui, unit, &mut sheet.width_mm, 1.0..=10_000.0, x);
                ui.label("×");
                length(ui, unit, &mut sheet.height_mm, 1.0..=10_000.0, y);
                ui.weak(unit.name());
            },
        );
        let name = lang.t("Chutes perdues", "Waste");
        row(ui, name, |ui| {
            number(ui, &mut s.rates.waste_pct, percent(), name)
        });
        let name = lang.t("Machine et électricité", "Machine and electricity");
        row(ui, name, |ui| {
            number(
                ui,
                &mut s.rates.machine_per_hour,
                amount(1000.0, &hour),
                name,
            )
        });
        row(ui, lang.t("Votre travail", "Your work"), |ui| {
            let look = Number {
                range: 0.0..=10_000.0,
                speed: 0.5,
                decimals: 0,
                suffix: " min",
            };
            let name = lang.t("Temps de travail", "Work time");
            number(ui, &mut s.rates.work_minutes, look, name);
            let name = lang.t("Prix de l'heure", "Price of an hour");
            number(
                ui,
                &mut s.rates.work_per_hour,
                amount(10_000.0, &hour),
                name,
            );
        });
        let name = lang.t("Marge", "Margin");
        row(ui, name, |ui| {
            number(ui, &mut s.rates.margin_pct, percent(), name)
        });
        let name = lang.t("Objets dans ce dessin", "Objects in this drawing");
        row(ui, name, |ui| whole(ui, &mut f.pieces, 1..=100_000, name));
        let name = lang.t("Dessin fait combien de fois", "Times the drawing is made");
        row(ui, name, |ui| whole(ui, &mut f.copies, 1..=100_000, name));
    });
    if sheet != before {
        s.sheets.insert(material, sheet);
    }
    ui.separator();
    let known = state.estimates.summary();
    if known.is_none_or(|k| k.job.is_err()) && state.estimates.is_late() {
        ui.spinner();
        return;
    }
    let Some(Ok(estimate)) = known.map(|k| &k.job) else {
        let text = lang.t(
            "Dessinez quelque chose à graver ou à couper pour voir son prix.",
            "Draw something to engrave or cut to see its price.",
        );
        ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
        return;
    };
    let order = Order {
        width_mm: estimate.burnt.width(),
        height_mm: estimate.burnt.height(),
        laser_seconds: estimate.stats.estimated_duration_sec,
        copies: state.dialogs.price.copies,
        pieces: state.dialogs.price.pieces,
    };
    let p = price(&order, &sheet, &state.settings.rates);
    let show = |v: f64| money(v, &state.settings.currency, lang);
    form("total").show(ui, |ui| {
        row(ui, lang.t("Matière", "Material"), |ui| {
            ui.label(show(p.material));
            let sheets = format!("{:.2}", p.sheets);
            ui.weak(match lang {
                Lang::Fr => format!("{sheets} plaque"),
                Lang::En => format!("{sheets} sheet"),
            })
        });
        row(ui, "Laser", |ui| {
            ui.label(show(p.machine));
            let time = order.laser_seconds * f64::from(order.copies);
            ui.weak(duration_text(time))
        });
        row(ui, lang.t("Travail", "Work"), |ui| ui.label(show(p.work)));
        row(ui, lang.t("Coût", "Cost"), |ui| ui.label(show(p.cost)));
        row(ui, lang.t("Marge", "Margin"), |ui| ui.label(show(p.margin)));
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(lang.t("Prix de vente", "Selling price")).size(15.0));
        let total = RichText::new(show(p.total)).size(22.0).strong();
        ui.label(total.color(theme::CYAN_BRIGHT));
    });
    let objects = u64::from(order.pieces) * u64::from(order.copies);
    if objects > 1 {
        let each = show(p.per_piece);
        ui.label(match lang {
            Lang::Fr => format!("Soit {each} par objet, pour {objects} objets."),
            Lang::En => format!("That is {each} each, for {objects} objects."),
        });
    }
    let quote = quote(&p, &order, &state.settings.currency, lang);
    if state.job.brush.is_on() {
        let text = lang.t(
            "Attention : une retouche est en cours, le temps est celui de la zone peinte.",
            "Careful: a touch-up is on, the time is the one of the painted area.",
        );
        ui.add(egui::Label::new(RichText::new(text).color(theme::AMBER)).wrap());
    }
    if ui
        .button(lang.t("Copier le détail", "Copy the details"))
        .clicked()
    {
        ui.ctx().copy_text(quote);
        let text = lang.t("Détail copié", "Details copied");
        state.toast(Tone::Good, text);
    }
    let text = lang.t(
        "Impôts, cotisations et livraison non compris. Le temps est une estimation.",
        "Taxes and delivery are not included. The time is an estimate.",
    );
    ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
}

fn quote(p: &Price, order: &Order, currency: &str, lang: Lang) -> String {
    let show = |v: f64| money(v, currency, lang);
    let time = duration_text(order.laser_seconds * f64::from(order.copies));
    let lines = [
        (lang.t("Matière", "Material"), show(p.material)),
        ("Laser", format!("{} ({time})", show(p.machine))),
        (lang.t("Travail", "Work"), show(p.work)),
        (lang.t("Marge", "Margin"), show(p.margin)),
        ("Total", show(p.total)),
        (lang.t("Par objet", "Each"), show(p.per_piece)),
    ];
    let colon = lang.t(" : ", ": ");
    lines
        .map(|(name, v)| format!("{name}{colon}{v}"))
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_follows_the_language() {
        assert_eq!(money(1234.5, "€", Lang::Fr), "1234.50 €");
        assert_eq!(money(0.056, "$", Lang::En), "$0.06");
    }
}
