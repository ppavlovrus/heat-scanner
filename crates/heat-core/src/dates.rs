//! Timestamps at the edge: HEAT sends RFC 3339 strings. They are parsed
//! only for display (the audience is Russian: MSK) and to build wire
//! filters.

use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{OffsetDateTime, UtcOffset};

/// Display timezone: MSK, which has no daylight saving.
fn msk() -> UtcOffset {
    UtcOffset::from_hms(3, 0, 0).expect("UTC+3 is a valid offset")
}

/// `2027-01-09T06:30:00Z` -> `2027-01-09 09:30` (MSK); the raw string if
/// the API ever sends something RFC 3339 cannot parse.
pub fn display_date(iso: &str) -> String {
    const DATE_TIME: &[time::format_description::FormatItem<'static>] =
        format_description!("[year]-[month]-[day] [hour]:[minute]");
    match OffsetDateTime::parse(iso, &Rfc3339) {
        Ok(moment) => moment
            .to_offset(msk())
            .format(DATE_TIME)
            .unwrap_or_else(|_| iso.to_owned()),
        Err(_) => iso.to_owned(),
    }
}

/// A moment as the wire format (date-time params are RFC 3339).
///
/// # Panics
///
/// Only for a value RFC 3339 cannot write: a year outside `0000..=9999`
/// or an offset that is not a whole number of hours. A `now_utc()` value
/// never triggers it.
pub fn rfc3339(moment: OffsetDateTime) -> String {
    moment
        .format(&Rfc3339)
        .expect("a four-digit year and a whole-hour offset always format as RFC 3339")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_date_converts_utc_to_msk() {
        assert_eq!(display_date("2027-01-09T06:30:00Z"), "2027-01-09 09:30");
    }

    #[test]
    fn display_date_passes_through_what_it_cannot_parse() {
        assert_eq!(display_date("not-a-date"), "not-a-date");
    }

    #[test]
    fn rfc3339_round_trips_through_the_wire_format() {
        let moment = OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("a valid moment");
        let wire = rfc3339(moment);
        assert_eq!(
            OffsetDateTime::parse(&wire, &Rfc3339),
            Ok(moment),
            "wire format {wire}"
        );
    }
}
