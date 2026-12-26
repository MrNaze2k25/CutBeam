//! What a job costs, and a price to sell it.

use serde::{Deserialize, Serialize};

/// A sheet as it is bought.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sheet {
    pub price: f64,
    pub width_mm: f64,
    pub height_mm: f64,
}

impl Default for Sheet {
    fn default() -> Self {
        Self {
            price: 0.0,
            width_mm: 600.0,
            height_mm: 300.0,
        }
    }
}

/// Costs of the workshop.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rates {
    /// Wear, electricity and filters, for one hour of laser.
    pub machine_per_hour: f64,
    /// Drawing, placing, cleaning, packing.
    pub work_minutes: f64,
    pub work_per_hour: f64,
    /// Added to the costs.
    pub margin_pct: f64,
    /// Lost around the drawing.
    pub waste_pct: f64,
}

impl Default for Rates {
    fn default() -> Self {
        Self {
            machine_per_hour: 2.0,
            work_minutes: 10.0,
            work_per_hour: 15.0,
            margin_pct: 30.0,
            waste_pct: 10.0,
        }
    }
}

/// What has to be priced.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Order {
    /// Rectangle that the drawing takes on the sheet.
    pub width_mm: f64,
    pub height_mm: f64,
    pub laser_seconds: f64,
    /// Times the whole drawing is made.
    pub copies: u32,
    /// Objects to sell in one drawing.
    pub pieces: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Price {
    pub material: f64,
    pub machine: f64,
    pub work: f64,
    pub cost: f64,
    pub margin: f64,
    pub total: f64,
    pub per_piece: f64,
    /// Part of a sheet that the whole order takes.
    pub sheets: f64,
}

/// Damaged numbers count for nothing.
fn clean(v: f64) -> f64 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

pub fn price(order: &Order, sheet: &Sheet, rates: &Rates) -> Price {
    let copies = f64::from(order.copies.max(1));
    let area = clean(order.width_mm) * clean(order.height_mm);
    let whole = clean(sheet.width_mm) * clean(sheet.height_mm);
    let sheets = if whole > 0.0 {
        area * (1.0 + clean(rates.waste_pct) / 100.0) / whole * copies
    } else {
        0.0
    };
    let material = sheets * clean(sheet.price);
    let machine = clean(order.laser_seconds) / 3600.0 * copies * clean(rates.machine_per_hour);
    // The preparation is done once, however many copies are made.
    let work = clean(rates.work_minutes) / 60.0 * clean(rates.work_per_hour);
    let cost = material + machine + work;
    let margin = cost * clean(rates.margin_pct) / 100.0;
    let total = cost + margin;
    Price {
        material,
        machine,
        work,
        cost,
        margin,
        total,
        per_piece: total / (copies * f64::from(order.pieces.max(1))),
        sheets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDER: Order = Order {
        width_mm: 300.0,
        height_mm: 150.0,
        laser_seconds: 1800.0,
        copies: 2,
        pieces: 5,
    };

    #[test]
    fn a_price_adds_up() {
        let sheet = Sheet {
            price: 8.0,
            ..Sheet::default()
        };
        let rates = Rates {
            machine_per_hour: 2.0,
            work_minutes: 20.0,
            work_per_hour: 15.0,
            margin_pct: 50.0,
            waste_pct: 0.0,
        };
        let p = price(&ORDER, &sheet, &rates);
        // Two quarters of a sheet, one hour of laser, a third of an hour.
        assert_eq!(
            (p.sheets, p.material, p.machine, p.work),
            (0.5, 4.0, 2.0, 5.0)
        );
        assert_eq!((p.cost, p.margin, p.total), (11.0, 5.5, 16.5));
        assert!((p.per_piece - 1.65).abs() < 1e-12);
    }

    #[test]
    fn damaged_values_never_give_a_strange_price() {
        let sheet = Sheet {
            price: f64::NAN,
            width_mm: 0.0,
            height_mm: -4.0,
        };
        let rates = Rates {
            margin_pct: f64::INFINITY,
            work_minutes: -5.0,
            ..Rates::default()
        };
        let order = Order {
            copies: 0,
            pieces: 0,
            ..ORDER
        };
        let p = price(&order, &sheet, &rates);
        assert!((p.total - 1.0).abs() < 1e-12 && p.per_piece == p.total);
    }
}
