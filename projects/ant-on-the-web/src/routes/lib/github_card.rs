//! A GitHub user's card, the SVG a profile README shows: their four most unusual stats as ants, a
//! gold banner scrolling their grade and a released ant, and a pixel ant wandering over it all.
//! GitHub shows README images with <img>, which runs no script, so everything that moves is SVG
//! animation.

use chrono::{DateTime, Utc};

use crate::github::GitHubStatsBundle;

const WIDTH: f64 = 480.0;
const HEIGHT: f64 = 174.0;
const FONT_SIZE: f64 = 15.0;
const BANNER_X: f64 = 14.0;
const BANNER_Y: f64 = 126.0;
const BANNER_HEIGHT: f64 = 34.0;
/// Where text starts inside the banner, and where the stats start, so they line up.
const INSET: f64 = 12.0;
/// Space between the banner's items.
const GAP: f64 = 60.0;
/// How fast the banner scrolls, in pixels a second.
const SCROLL_SPEED: f64 = 40.0;

/// A stat the card may show, written as an ant: "{lead} {n} {noun}".
struct Stat {
    lead: &'static str,
    singular: &'static str,
    plural: &'static str,
    /// What a typical user has. The card shows the stats furthest above typical.
    typical: f64,
    count: fn(&GitHubStatsBundle, DateTime<Utc>) -> i64,
}

/// In order of preference when two are as far above typical. The first six's typical values are
/// the medians github-readme-stats grades by; the rest are guesses, to tune as cards show up.
const STATS: [Stat; 15] = [
    Stat {
        lead: "ant who made",
        singular: "commit",
        plural: "commits",
        typical: 250.0,
        count: |s, _| s.contributions_collection.total_commit_contributions,
    },
    Stat {
        lead: "ant who opened",
        singular: "PR",
        plural: "PRs",
        typical: 50.0,
        count: |s, _| s.pull_requests.total_count,
    },
    Stat {
        lead: "ant who filed",
        singular: "issue",
        plural: "issues",
        typical: 25.0,
        count: |s, _| s.issues.total_count,
    },
    Stat {
        lead: "ant who reviewed",
        singular: "PR",
        plural: "PRs",
        typical: 2.0,
        count: |s, _| {
            s.contributions_collection
                .total_pull_request_review_contributions
        },
    },
    Stat {
        lead: "ant with",
        singular: "star",
        plural: "stars",
        typical: 50.0,
        count: |s, _| stars(s),
    },
    Stat {
        lead: "ant with",
        singular: "follower",
        plural: "followers",
        typical: 10.0,
        count: |s, _| s.followers.total_count,
    },
    Stat {
        lead: "ant who showed up",
        singular: "day",
        plural: "days",
        typical: 100.0,
        count: |s, _| days(s).filter(|&c| c > 0).count() as i64,
    },
    Stat {
        lead: "ant who kept at it",
        singular: "day",
        plural: "days",
        typical: 10.0,
        count: |s, _| longest_streak(s),
    },
    Stat {
        lead: "ant who did",
        singular: "thing",
        plural: "things",
        typical: 400.0,
        count: |s, _| {
            s.contributions_collection
                .contribution_calendar
                .total_contributions
        },
    },
    Stat {
        lead: "ant who merged",
        singular: "PR",
        plural: "PRs",
        typical: 40.0,
        count: |s, _| s.merged_pull_requests.total_count,
    },
    Stat {
        lead: "ant who helped",
        singular: "repo",
        plural: "repos",
        typical: 10.0,
        count: |s, _| s.repositories_contributed_to.total_count,
    },
    Stat {
        lead: "ant who built",
        singular: "repo",
        plural: "repos",
        typical: 20.0,
        count: |s, _| s.repositories.total_count,
    },
    Stat {
        lead: "ant who got forked",
        singular: "time",
        plural: "times",
        typical: 10.0,
        count: |s, _| s.repositories.nodes.iter().map(|r| r.fork_count).sum(),
    },
    Stat {
        lead: "ant with",
        singular: "sponsor",
        plural: "sponsors",
        typical: 1.0,
        count: |s, _| s.sponsors.total_count,
    },
    Stat {
        lead: "ant who's been here",
        singular: "year",
        plural: "years",
        typical: 5.0,
        count: |s, now| (now - s.created_at).num_days() / 365,
    },
];

fn stars(s: &GitHubStatsBundle) -> i64 {
    s.repositories.nodes.iter().map(|r| r.stargazer_count).sum()
}

fn days(s: &GitHubStatsBundle) -> impl Iterator<Item = i64> + '_ {
    s.contributions_collection
        .contribution_calendar
        .weeks
        .iter()
        .flat_map(|w| w.contribution_days.iter().map(|d| d.contribution_count))
}

fn longest_streak(s: &GitHubStatsBundle) -> i64 {
    days(s)
        .fold((0, 0), |(run, best), c| {
            let run = if c > 0 { run + 1 } else { 0 };
            (run, best.max(run))
        })
        .1
}

/// A stat as the card writes it.
#[derive(Debug, PartialEq, Eq)]
pub struct CardStat {
    pub lead: &'static str,
    pub count: i64,
    pub noun: &'static str,
}

/// The four stats furthest above typical, by how many times typical they are. A stat at 0 is
/// only shown when fewer than four are above it.
pub fn top_stats(s: &GitHubStatsBundle, now: DateTime<Utc>) -> Vec<CardStat> {
    // A clock behind the account's creation would count negative years.
    let counted: Vec<(&Stat, i64)> = STATS
        .iter()
        .map(|st| (st, (st.count)(s, now).max(0)))
        .collect();
    let mut above: Vec<&(&Stat, i64)> = counted.iter().filter(|(_, c)| *c > 0).collect();
    // Stable, so ties keep STATS' order.
    above.sort_by(|(a, ac), (b, bc)| {
        (*bc as f64 / b.typical).total_cmp(&(*ac as f64 / a.typical))
    });
    above
        .into_iter()
        .chain(counted.iter().filter(|(_, c)| *c == 0))
        .take(4)
        .map(|(st, c)| CardStat {
            lead: st.lead,
            count: *c,
            noun: if *c == 1 { st.singular } else { st.plural },
        })
        .collect()
}

fn exponential_cdf(x: f64) -> f64 {
    1.0 - 2f64.powf(-x)
}

fn log_normal_cdf(x: f64) -> f64 {
    x / (1.0 + x)
}

/// github-readme-stats' calculateRank (MIT, Anurag Hazra), so the letter is the one its card
/// showed: a weighted percentile over six stats against their medians, lower being better.
pub fn grade(s: &GitHubStatsBundle) -> &'static str {
    let weighted = [
        (2.0, exponential_cdf(s.contributions_collection.total_commit_contributions as f64 / 250.0)),
        (3.0, exponential_cdf(s.pull_requests.total_count as f64 / 50.0)),
        (1.0, exponential_cdf(s.issues.total_count as f64 / 25.0)),
        (
            1.0,
            exponential_cdf(
                s.contributions_collection
                    .total_pull_request_review_contributions as f64
                    / 2.0,
            ),
        ),
        (4.0, log_normal_cdf(stars(s) as f64 / 50.0)),
        (1.0, log_normal_cdf(s.followers.total_count as f64 / 10.0)),
    ];
    let total: f64 = weighted.iter().map(|(w, _)| w).sum();
    let rank = 1.0 - weighted.iter().map(|(w, cdf)| w * cdf).sum::<f64>() / total;

    const LEVELS: [(f64, &str); 9] = [
        (1.0, "S"),
        (12.5, "A+"),
        (25.0, "A"),
        (37.5, "A-"),
        (50.0, "B+"),
        (62.5, "B"),
        (75.0, "B-"),
        (87.5, "C+"),
        (100.0, "C"),
    ];
    LEVELS
        .iter()
        .find(|(t, _)| rank * 100.0 <= *t)
        .map(|(_, l)| *l)
        .unwrap_or("C")
}

/// Times' advance widths for ASCII 32 to 126, in thousandths of an em, regular then bold. A
/// README's serif is Times on most machines; the banner places its items by these, so they're
/// evenly spaced and loop without a jump.
const TIMES: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, 921, 722, 667, 667, 722, 611,
    556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722,
    722, 611, 333, 278, 333, 469, 500, 333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500,
    278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
];
const TIMES_BOLD: [u16; 95] = [
    250, 333, 555, 500, 500, 1000, 833, 278, 333, 333, 500, 570, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 333, 333, 570, 570, 570, 500, 930, 722, 667, 722, 722, 667,
    611, 778, 778, 389, 500, 778, 667, 944, 722, 778, 611, 778, 722, 556, 667, 722, 722, 1000, 722,
    722, 667, 333, 278, 333, 581, 500, 333, 500, 556, 444, 556, 444, 333, 500, 556, 278, 333, 556,
    278, 833, 556, 500, 556, 556, 444, 389, 333, 556, 500, 722, 500, 500, 444, 394, 220, 394, 520,
];

fn text_width(text: &str, bold: bool) -> f64 {
    let widths = if bold { &TIMES_BOLD } else { &TIMES };
    let ems: u32 = text
        .chars()
        .map(|c| match c as u32 {
            // Outside ASCII, an average letter's.
            n @ 32..=126 => widths[(n - 32) as usize] as u32,
            _ => 500,
        })
        .sum();
    ems as f64 * FONT_SIZE / 1000.0
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 1204 as "1,204".
fn thousands(n: i64) -> String {
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(d);
    }
    if n < 0 {
        out.insert(0, '-');
    }
    out
}

/// The ant, top-down and facing up, in one walking frame. Its mirror is the other: it swaps which
/// legs step, the way an ant's alternate in threes.
const ANT: [&str; 20] = [
    "...##.....##...",
    "..#..#...#..#..",
    ".....#...#.....",
    ".....#...#.....",
    "......###......",
    ".....#####.....",
    ".....#####.....",
    ".....#####.....",
    "...#..###......",
    "....#..#...#...",
    ".....######....",
    ".....#####..#..",
    "...#########...",
    "..#..#####.....",
    "......###......",
    "....##.#.#.....",
    "......###.#....",
    ".....#####.....",
    ".....#####.....",
    "......###......",
];

/// Where the ant wanders, entering on the left and leaving on the right, over the text.
const WANDER: &str = "M-30 150 C 60 110, 110 175, 170 100 S 260 25, 330 80 S 420 165, 360 150 \
                      S 230 45, 300 20 S 470 45, 520 95";

fn ant_frame(mirrored: bool) -> String {
    let mut d = String::new();
    for (y, row) in ANT.iter().enumerate() {
        for (x, c) in row.chars().enumerate() {
            if c == '#' {
                let x = if mirrored { row.len() - 1 - x } else { x };
                d.push_str(&format!("M{x} {y}h1v1h-1z"));
            }
        }
    }
    d
}

fn ant() -> String {
    let (w, h) = (ANT[0].len() as f64, ANT.len() as f64);
    // animateMotion turns the ant's +x toward where it walks, so the head, up, is turned to +x.
    format!(
        r##"<g><g transform="rotate(90) scale(1.8) translate({} {})" fill="#111" shape-rendering="crispEdges"><path d="{}"><animate attributeName="visibility" values="visible;hidden" dur="0.24s" calcMode="discrete" repeatCount="indefinite"/></path><path d="{}"><animate attributeName="visibility" values="hidden;visible" dur="0.24s" calcMode="discrete" repeatCount="indefinite"/></path></g><animateMotion path="{WANDER}" dur="16s" rotate="auto" repeatCount="indefinite"/></g>"##,
        -w / 2.0,
        -h / 2.0,
        ant_frame(false),
        ant_frame(true),
    )
}

/// One of the banner's items: plain text, then bold.
struct BannerItem {
    plain: String,
    bold: String,
}

fn banner(items: &[BannerItem]) -> String {
    let width = WIDTH - 2.0 * BANNER_X;
    let mut texts = String::new();
    let mut x = 0.0;
    // Enough copies to fill the banner, then the same again behind them, so scrolling by one
    // copy's width loops without a jump.
    while x < width * 1.2 {
        for item in items {
            texts.push_str(&format!(
                r#"<text x="{x:.1}" y="0" font-size="{FONT_SIZE}">{}<tspan font-weight="bold">{}</tspan></text>"#,
                escape(&item.plain),
                escape(&item.bold)
            ));
            x += text_width(&item.plain, false) + text_width(&item.bold, true) + GAP;
        }
    }
    let track = x;
    format!(
        r#"<defs><clipPath id="banner"><rect x="{BANNER_X}" y="{BANNER_Y}" width="{width}" height="{BANNER_HEIGHT}" rx="5"/></clipPath></defs><rect x="{BANNER_X}" y="{BANNER_Y}" width="{width}" height="{BANNER_HEIGHT}" rx="5" fill="gold"/><g clip-path="url(#banner)"><g transform="translate({} {})"><g>{texts}<g transform="translate({track:.1} 0)">{texts}</g><animateTransform attributeName="transform" type="translate" from="0 0" to="{:.1} 0" dur="{:.1}s" repeatCount="indefinite"/></g></g></g>"#,
        BANNER_X + INSET,
        BANNER_Y + 22.0,
        -track,
        track / SCROLL_SPEED,
    )
}

/// The card for `s` as of `now`, its banner alternating the grade and `ant`, a released ant's
/// name, when there is one.
pub fn render(s: &GitHubStatsBundle, now: DateTime<Utc>, ant_name: Option<&str>) -> String {
    let stats: String = top_stats(s, now)
        .iter()
        .enumerate()
        .map(|(i, st)| {
            let (col, row) = (i % 2, i / 2);
            format!(
                r#"<text x="{}" y="{}" font-size="{FONT_SIZE}">{} <tspan font-weight="bold">{}</tspan> {}</text>"#,
                BANNER_X + INSET + col as f64 * 224.0,
                84 + row * 26,
                st.lead,
                thousands(st.count),
                st.noun
            )
        })
        .collect();

    let mut items = vec![BannerItem {
        plain: "grade ".to_string(),
        bold: grade(s).to_string(),
    }];
    if let Some(name) = ant_name {
        items.push(BannerItem {
            plain: "a random ant: ".to_string(),
            bold: name.to_string(),
        });
    }

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{HEIGHT}" viewBox="0 0 {WIDTH} {HEIGHT}" font-family="serif"><rect x="0.5" y="0.5" width="{}" height="{}" rx="6" fill="#fff" stroke="#d0d0d0"/><text x="{}" y="44" font-size="28" font-weight="bold" text-anchor="middle">{}</text>{stats}{}{}</svg>"##,
        WIDTH - 1.0,
        HEIGHT - 1.0,
        WIDTH / 2.0,
        escape(&s.login),
        banner(&items),
        ant(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(json: serde_json::Value) -> GitHubStatsBundle {
        serde_json::from_value(json).unwrap()
    }

    fn counts(n: i64) -> GitHubStatsBundle {
        user(serde_json::json!({
            "login": "ant <&> co",
            "createdAt": "2015-09-02T23:44:18Z",
            "followers": { "totalCount": n },
            "sponsors": { "totalCount": n },
            "pullRequests": { "totalCount": n },
            "mergedPullRequests": { "totalCount": n },
            "issues": { "totalCount": n },
            "repositoriesContributedTo": { "totalCount": n },
            "repositories": { "totalCount": n, "nodes": [{ "stargazerCount": n, "forkCount": n }] },
            "contributionsCollection": {
                "totalCommitContributions": n,
                "totalPullRequestReviewContributions": n,
                "contributionCalendar": { "totalContributions": n, "weeks": [] }
            }
        }))
    }

    #[test]
    fn grade_is_c_with_nothing_and_s_with_everything() {
        assert_eq!(grade(&counts(0)), "C");
        assert_eq!(grade(&counts(1_000_000)), "S");
    }

    #[test]
    fn render_escapes_names() {
        let svg = render(&counts(1), Utc::now(), Some("ant that's <scary> & \"big\""));

        assert!(svg.contains(">ant &lt;&amp;&gt; co</text>"), "{svg}");
        assert!(svg.contains("ant that&apos;s &lt;scary&gt; &amp; &quot;big&quot;"), "{svg}");
    }

    #[test]
    fn thousands_separates_every_three_digits() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1204), "1,204");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }
}
