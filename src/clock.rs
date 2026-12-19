//! The clock in the tab bar: in UTC (the default), or in the machine's own time zone for logs
//! that are written in local time (`clock = "local"` in the config).

use serde::Deserialize;

use crate::timestamp;

/// Which time the clock in the tab bar shows.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Clock {
    /// `14:56:04 UTC`: the time of logs written in UTC (containers, Kubernetes, most servers).
    #[default]
    Utc,
    /// `15:56:04 CET`: the machine's own time zone, for logs written in local time.
    Local,
}

impl Clock {
    /// The time `ms` (milliseconds since 1970) as the clock shows it, with its zone.
    pub fn show(self, ms: i64) -> String {
        match self {
            Self::Utc => format!("{} UTC", timestamp::utc_clock(ms)),
            Self::Local => local(ms).unwrap_or_else(|| format!("{} UTC", timestamp::utc_clock(ms))),
        }
    }
}

/// `15:56:04 CET`, from the system's time zone (`TZ`, or `/etc/localtime`). `None` if the
/// system can't say.
fn local(ms: i64) -> Option<String> {
    // `time_t`, whatever its width here (64 bits on most targets, 32 on some): the type comes
    // from `localtime_r` below.
    #[allow(clippy::useless_conversion)]
    let seconds = ms.div_euclid(1000).try_into().ok()?;
    #[allow(unsafe_code)]
    // SAFETY: `tm` is a plain C struct, valid all zeroes (its one pointer then null).
    // `localtime_r` is the thread-safe form: it writes only into `tm`, on this stack frame.
    // `tm_zone`, when not null, points to a NUL-terminated name the C library keeps alive.
    let (tm, zone) = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&seconds, &mut tm).is_null() {
            return None;
        }
        let zone = (!tm.tm_zone.is_null()).then(|| {
            std::ffi::CStr::from_ptr(tm.tm_zone)
                .to_string_lossy()
                .into_owned()
        });
        (tm, zone)
    };
    // A C `long`: 64 bits here, 32 on some targets, hence the conversion.
    #[allow(clippy::useless_conversion)]
    let offset = i64::from(tm.tm_gmtoff);
    let zone = zone
        .filter(|zone| !zone.is_empty())
        .unwrap_or_else(|| zone_offset(offset));
    Some(format!(
        "{:02}:{:02}:{:02} {zone}",
        tm.tm_hour, tm.tm_min, tm.tm_sec
    ))
}

/// A zone with no name, as its offset from UTC: `+0530`, `-0300`.
fn zone_offset(seconds_east: i64) -> String {
    let sign = if seconds_east < 0 { '-' } else { '+' };
    let minutes = seconds_east.abs() / 60;
    format!("{sign}{:02}{:02}", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_is_the_default_and_says_so() {
        assert_eq!(Clock::default(), Clock::Utc);
        assert_eq!(
            Clock::Utc.show(8 * 3_600_000 + 14 * 60_000 + 2000),
            "08:14:02 UTC"
        );
    }

    #[test]
    fn local_time_has_the_shape_of_a_clock_and_a_zone() {
        let shown = Clock::Local.show(timestamp::now_ms());
        let (time, zone) = shown.split_once(' ').expect("a time and a zone");
        assert_eq!(time.len(), 8, "{shown}");
        assert_eq!(time.matches(':').count(), 2, "{shown}");
        assert!(!zone.is_empty() && zone.len() <= 6, "{shown}");
    }

    #[test]
    fn a_zone_without_a_name_is_its_offset() {
        assert_eq!(zone_offset(19_800), "+0530");
        assert_eq!(zone_offset(-10_800), "-0300");
        assert_eq!(zone_offset(0), "+0000");
    }
}
