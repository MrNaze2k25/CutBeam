//! Local date and time as text.

use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use std::time::SystemTime;

/// `2026-01-31` and `09:05`, for the variable texts.
pub fn date_and_time() -> (String, String) {
    let now = ZonedDateTime::now();
    (
        now.date().to_string(),
        format!("{:02}:{:02}", now.hour(), now.minute()),
    )
}

/// Date and time that can go in a file name.
pub fn file_stamp() -> String {
    let (date, _) = date_and_time();
    format!("{date}-{}", time_of(SystemTime::now()).replace(':', ""))
}

pub fn time_of(moment: SystemTime) -> String {
    let t = Timestamp::try_from(moment)
        .unwrap_or_default()
        .to_zoned_datetime(TimeZone::system());
    format!("{:02}:{:02}:{:02}", t.hour(), t.minute(), t.second())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_have_a_fixed_shape() {
        let (date, time) = date_and_time();
        assert_eq!((date.len(), time.len()), (10, 5));
        assert_eq!(file_stamp().len(), 17);
    }
}
