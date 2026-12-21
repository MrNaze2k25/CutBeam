//! Unit conversions. Stored data is always metric, so switching the display
//! unit never changes a project.

pub const MM_PER_INCH: f64 = 25.4;

pub fn mm_to_inch(mm: f64) -> f64 {
    mm / MM_PER_INCH
}

pub fn inch_to_mm(inch: f64) -> f64 {
    inch * MM_PER_INCH
}

pub fn mm_per_min_to_mm_per_sec(speed: f64) -> f64 {
    speed / 60.0
}

pub fn mm_per_sec_to_mm_per_min(speed: f64) -> f64 {
    speed * 60.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_round_trip() {
        assert_eq!(inch_to_mm(1.0), 25.4);
        assert!((inch_to_mm(mm_to_inch(123.456)) - 123.456).abs() < 1e-12);
        assert_eq!(mm_per_min_to_mm_per_sec(6000.0), 100.0);
        assert_eq!(mm_per_sec_to_mm_per_min(100.0), 6000.0);
    }
}
