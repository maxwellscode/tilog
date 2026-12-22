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
        self.day_and_time(ms).1
    }

    /// `show`, with the date in front if that is another day than the one of `now`:
    /// `2026-10-03 19:32:12 UTC`.
    pub fn show_day(self, ms: i64, now: i64) -> String {
        let (day, time) = self.day_and_time(ms);
        if day == self.day_and_time(now).0 {
            time
        } else {
            format!("{day} {time}")
        }
    }

    /// The date, and the time with its zone, as this clock has them.
    fn day_and_time(self, ms: i64) -> (String, String) {
        let utc = || {
            let day = timestamp::file_stamp(ms)[..10].to_string();
            (day, format!("{} UTC", timestamp::utc_clock(ms)))
        };
        match self {
            Self::Utc => utc(),
            Self::Local => local(ms).unwrap_or_else(utc),
        }
    }
}

/// `2026-10-03` and `15:56:04 CET`, from the system's time zone (`TZ`, or `/etc/localtime`). `None` if the
/// system can't say.
fn local(ms: i64) -> Option<(String, String)> {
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
    Some((
        format!(
            "{:04}-{:02}-{:02}",
            i64::from(tm.tm_year) + 1900,
            tm.tm_mon + 1,
            tm.tm_mday
        ),
        format!("{:02}:{:02}:{:02} {zone}", tm.tm_hour, tm.tm_min, tm.tm_sec),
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
    fn a_moment_of_another_day_has_its_date() {
        let at = |text: &str| timestamp::parse(text, 0).unwrap();
        let now = at("2026-10-04 00:10:00");
        let show = |text: &str| Clock::Utc.show_day(at(text), now);
        assert_eq!(show("2026-10-04 00:01:00"), "00:01:00 UTC");
        assert_eq!(show("2026-10-03 23:59:00"), "2026-10-03 23:59:00 UTC");
        // In whatever zone this runs, a moment is on the day of itself and not of last week.
        let local = |ms: i64| Clock::Local.show_day(ms, now);
        assert_eq!(local(now), Clock::Local.show(now));
        let last_week = now - 7 * 86_400_000;
        assert!(
            local(last_week).starts_with("2026-09-2"),
            "{}",
            local(last_week)
        );
        assert!(local(last_week).ends_with(&Clock::Local.show(last_week)));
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
