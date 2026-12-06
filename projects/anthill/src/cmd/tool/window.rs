//! The time a tool reads, shared by logs and metrics: --since back from now, or a --from/--to
//! window, always in UTC.

use anyhow::Context;
use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};

#[derive(clap::Args)]
pub struct Window {
    /// How far back to look, like 30m, 6h or 2d. Back from --to, when given.
    #[arg(long)]
    since: Option<String>,

    /// The window's start in UTC, "2026-12-05 23:26" or RFC 3339, in place of --since.
    #[arg(long, conflicts_with = "since")]
    from: Option<String>,

    /// The window's end in UTC, like --from. Defaults to now.
    #[arg(long)]
    to: Option<String>,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Range {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

impl Window {
    /// The window's end: --to, or now.
    pub fn end(&self, now: DateTime<Utc>) -> Result<DateTime<Utc>, anyhow::Error> {
        self.to.as_deref().map(utc).unwrap_or(Ok(now))
    }

    /// The range read, or None for a single moment when neither --since nor --from is given and
    /// there's no `default_since`.
    pub fn range(
        &self,
        now: DateTime<Utc>,
        default_since: Option<TimeDelta>,
    ) -> Result<Option<Range>, anyhow::Error> {
        let end = self.end(now)?;
        let start = match (&self.from, &self.since) {
            (Some(from), _) => utc(from)?,
            (None, Some(since)) => end - duration(since)?,
            (None, None) => match default_since {
                Some(since) => end - since,
                None => return Ok(None),
            },
        };
        anyhow::ensure!(
            start < end,
            "the window starts at {} but ends earlier, at {}",
            format(start),
            format(end)
        );
        Ok(Some(Range { start, end }))
    }
}

impl Range {
    /// About a hundred and twenty steps across the range, each a round length.
    pub fn step(&self) -> TimeDelta {
        let fits = (self.end - self.start) / 120;
        [
            TimeDelta::seconds(15),
            TimeDelta::seconds(30),
            TimeDelta::minutes(1),
            TimeDelta::minutes(2),
            TimeDelta::minutes(5),
            TimeDelta::minutes(10),
            TimeDelta::minutes(15),
            TimeDelta::minutes(30),
            TimeDelta::hours(1),
            TimeDelta::hours(2),
            TimeDelta::hours(6),
            TimeDelta::hours(12),
        ]
        .into_iter()
        .find(|step| *step >= fits)
        .unwrap_or(TimeDelta::days(1))
    }
}

/// A duration like 30s, 30m, 6h, 2d or 1w.
pub fn duration(duration: &str) -> Result<TimeDelta, anyhow::Error> {
    let unreadable = || format!("{duration:?} isn't a duration, like 30s, 30m, 6h, 2d or 1w");
    let split = duration.len().saturating_sub(1);
    let count: i64 = duration[..split].parse().with_context(unreadable)?;
    match &duration[split..] {
        "s" => Ok(TimeDelta::seconds(count)),
        "m" => Ok(TimeDelta::minutes(count)),
        "h" => Ok(TimeDelta::hours(count)),
        "d" => Ok(TimeDelta::days(count)),
        "w" => Ok(TimeDelta::weeks(count)),
        _ => anyhow::bail!(unreadable()),
    }
}

/// A time from RFC 3339 or a UTC "YYYY-MM-DD HH:MM[:SS]".
pub fn utc(time: &str) -> Result<DateTime<Utc>, anyhow::Error> {
    if let Ok(time) = DateTime::parse_from_rfc3339(time) {
        return Ok(time.with_timezone(&Utc));
    }
    ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(time, format).ok())
        .map(|time| time.and_utc())
        .with_context(|| {
            format!("{time:?} isn't a time, like \"2026-12-05 23:26\" (UTC) or RFC 3339")
        })
}

/// A time as --from and --to take it back.
pub fn format(time: DateTime<Utc>) -> String {
    time.format("%Y-%m-%d %H:%M:%S").to_string()
}

#[cfg(test)]
mod test {
    use chrono::{DateTime, TimeDelta, Utc};
    use clap::Parser;

    use super::{duration, utc, Range, Window};

    #[derive(clap::Parser)]
    struct Cli {
        #[command(flatten)]
        window: Window,
    }

    fn window(args: &[&str]) -> Window {
        Cli::parse_from([&["ah"], args].concat()).window
    }

    fn at(time: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(time).unwrap().into()
    }

    const NOW: &str = "2026-12-06T00:30:00Z";

    #[test]
    fn range_looks_back_since_from_now() {
        assert_eq!(
            window(&["--since", "6h"]).range(at(NOW), None).unwrap(),
            Some(Range {
                start: at("2026-12-05T18:30:00Z"),
                end: at(NOW)
            })
        );
    }

    /// An incident's minutes, hours later, without the time since drowning them out.
    #[test]
    fn range_reads_a_window_in_utc() {
        assert_eq!(
            window(&["--from", "2026-12-05 23:26", "--to", "2026-12-05T23:28:30Z"])
                .range(at(NOW), None)
                .unwrap(),
            Some(Range {
                start: at("2026-12-05T23:26:00Z"),
                end: at("2026-12-05T23:28:30Z")
            })
        );
    }

    #[test]
    fn range_from_alone_reads_until_now() {
        assert_eq!(
            window(&["--from", "2026-12-05 23:26:10"])
                .range(at(NOW), None)
                .unwrap(),
            Some(Range {
                start: at("2026-12-05T23:26:10Z"),
                end: at(NOW)
            })
        );
    }

    #[test]
    fn range_to_alone_looks_back_the_default() {
        assert_eq!(
            window(&["--to", "2026-12-05 23:30"])
                .range(at(NOW), Some(TimeDelta::hours(1)))
                .unwrap(),
            Some(Range {
                start: at("2026-12-05T22:30:00Z"),
                end: at("2026-12-05T23:30:00Z")
            })
        );
    }

    /// Metrics read a single moment unless asked for a range.
    #[test]
    fn range_is_a_moment_without_since_from_or_a_default() {
        assert_eq!(window(&[]).range(at(NOW), None).unwrap(), None);
        assert_eq!(
            window(&["--to", "2026-12-05 23:27:15"])
                .end(at(NOW))
                .unwrap(),
            at("2026-12-05T23:27:15Z")
        );
    }

    #[test]
    fn range_refuses_a_window_ending_before_it_starts() {
        assert!(
            window(&["--from", "2026-12-05 23:30", "--to", "2026-12-05 23:00"])
                .range(at(NOW), None)
                .is_err()
        );
    }

    #[test]
    fn utc_refuses_an_unreadable_time() {
        assert!(utc("yesterday").is_err());
    }

    #[test]
    fn duration_reads_every_unit() {
        assert_eq!(duration("45s").unwrap(), TimeDelta::seconds(45));
        assert_eq!(duration("30m").unwrap(), TimeDelta::minutes(30));
        assert_eq!(duration("6h").unwrap(), TimeDelta::hours(6));
        assert_eq!(duration("2d").unwrap(), TimeDelta::days(2));
        assert_eq!(duration("1w").unwrap(), TimeDelta::weeks(1));
        assert!(duration("6").is_err());
        assert!(duration("h").is_err());
        assert!(duration("6y").is_err());
    }

    #[test]
    fn step_is_round_and_fits_about_a_hundred_and_twenty_in_the_range() {
        let range = |since| Range {
            start: at(NOW) - since,
            end: at(NOW),
        };

        assert_eq!(range(TimeDelta::minutes(10)).step(), TimeDelta::seconds(15));
        assert_eq!(range(TimeDelta::hours(1)).step(), TimeDelta::seconds(30));
        assert_eq!(range(TimeDelta::hours(30)).step(), TimeDelta::minutes(15));
        assert_eq!(range(TimeDelta::weeks(1)).step(), TimeDelta::hours(2));
    }
}
