//! Natural-language parsing for Quick Add ("Smart Date Recognition").
//!
//! `Pay rent tomorrow p1 #Home @bills` →
//! content "Pay rent", due tomorrow, priority 1, project "Home", label "bills".

use chrono::{Datelike, Days, NaiveDate, NaiveTime, Weekday};

#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub content: String,
    pub due: Option<NaiveDate>,
    pub due_time: Option<NaiveTime>,
    pub priority: Option<u8>,
    pub project: Option<String>,
    pub labels: Vec<String>,
}

fn weekday(word: &str) -> Option<Weekday> {
    Some(match word {
        "mon" | "monday" => Weekday::Mon,
        "tue" | "tues" | "tuesday" => Weekday::Tue,
        "wed" | "wednesday" => Weekday::Wed,
        "thu" | "thur" | "thurs" | "thursday" => Weekday::Thu,
        "fri" | "friday" => Weekday::Fri,
        "sat" | "saturday" => Weekday::Sat,
        "sun" | "sunday" => Weekday::Sun,
        _ => return None,
    })
}

/// `9am`, `9:30pm`, `12pm`, `18:30`, `noon`, `midnight`.
fn parse_time(word: &str) -> Option<NaiveTime> {
    match word {
        "noon" => return NaiveTime::from_hms_opt(12, 0, 0),
        "midnight" => return NaiveTime::from_hms_opt(0, 0, 0),
        _ => {}
    }
    let (body, meridiem) = if let Some(b) = word.strip_suffix("am") {
        (b, Some(false))
    } else if let Some(b) = word.strip_suffix("pm") {
        (b, Some(true))
    } else {
        (word, None)
    };
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
        // A bare number is only a time with am/pm ("9am"), never "9".
        None if meridiem.is_some() => (body.parse::<u32>().ok()?, 0),
        None => return None,
    };
    let h = match meridiem {
        Some(_) if !(1..=12).contains(&h) => return None,
        Some(true) if h != 12 => h + 12,
        Some(false) if h == 12 => 0,
        _ => h,
    };
    NaiveTime::from_hms_opt(h, m, 0)
}

/// Next occurrence of `day` strictly after `from`.
fn next_weekday(from: NaiveDate, day: Weekday) -> NaiveDate {
    let delta =
        (7 + day.num_days_from_monday() as i64 - from.weekday().num_days_from_monday() as i64) % 7;
    from + Days::new(if delta == 0 { 7 } else { delta as u64 })
}

/// Parse `input`. When `smart_dates` is false only `p1`–`p4`, `#project` and
/// `@label` are recognised.
pub fn parse(input: &str, today: NaiveDate, smart_dates: bool) -> Parsed {
    let words: Vec<&str> = input.split_whitespace().collect();
    let mut out = Parsed::default();
    let mut kept: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        let lw = w.to_lowercase();
        let next = words.get(i + 1).map(|s| s.to_lowercase());
        let next2 = words.get(i + 2).map(|s| s.to_lowercase());

        if let Some(p) = lw
            .strip_prefix('p')
            .and_then(|n| n.parse::<u8>().ok())
            .filter(|n| (1..=4).contains(n))
        {
            out.priority = Some(p);
        } else if let Some(name) = w.strip_prefix('#').filter(|n| !n.is_empty()) {
            out.project = Some(name.to_string());
        } else if let Some(name) = w.strip_prefix('@').filter(|n| !n.is_empty()) {
            out.labels.push(name.to_string());
        } else if smart_dates && (lw == "today" || lw == "tod") {
            out.due = Some(today);
        } else if smart_dates && (lw == "tomorrow" || lw == "tmr" || lw == "tom") {
            out.due = Some(today + Days::new(1));
        } else if smart_dates && lw == "next" && next.as_deref() == Some("week") {
            out.due = Some(next_weekday(today, Weekday::Mon));
            i += 1;
        } else if smart_dates && lw == "next" && next.as_deref().and_then(weekday).is_some() {
            out.due = Some(next_weekday(
                today,
                weekday(next.as_deref().unwrap()).unwrap(),
            ));
            i += 1;
        } else if smart_dates
            && lw == "in"
            && next
                .as_deref()
                .and_then(|n| n.parse::<u64>().ok())
                .is_some()
            && matches!(next2.as_deref(), Some("day" | "days" | "week" | "weeks"))
        {
            let n: u64 = next.as_deref().unwrap().parse().unwrap();
            let days = if next2.as_deref().unwrap().starts_with("week") {
                n * 7
            } else {
                n
            };
            out.due = Some(today + Days::new(days));
            i += 2;
        } else if smart_dates && lw == "at" && next.as_deref().and_then(parse_time).is_some() {
            out.due_time = next.as_deref().and_then(parse_time);
            i += 1;
        } else if smart_dates && parse_time(&lw).is_some() {
            out.due_time = parse_time(&lw);
        } else if smart_dates && weekday(&lw).is_some() {
            out.due = Some(next_weekday(today, weekday(&lw).unwrap()));
        } else {
            kept.push(w);
        }
        i += 1;
    }
    // A time without a date means today.
    if out.due_time.is_some() && out.due.is_none() {
        out.due = Some(today);
    }
    out.content = kept.join(" ");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    // 2026-11-18 is a Wednesday.
    const TODAY: (i32, u32, u32) = (2026, 11, 18);

    fn t() -> NaiveDate {
        d(TODAY.0, TODAY.1, TODAY.2)
    }

    #[test]
    fn full_example() {
        let p = parse("Pay rent tomorrow p1 #Home @bills", t(), true);
        assert_eq!(p.content, "Pay rent");
        assert_eq!(p.due, Some(d(2026, 11, 19)));
        assert_eq!(p.priority, Some(1));
        assert_eq!(p.project.as_deref(), Some("Home"));
        assert_eq!(p.labels, vec!["bills"]);
    }

    #[test]
    fn weekdays_and_relative() {
        assert_eq!(parse("x friday", t(), true).due, Some(d(2026, 11, 20)));
        assert_eq!(
            parse("x wed", t(), true).due,
            Some(d(2026, 11, 25)),
            "same weekday means next week"
        );
        assert_eq!(parse("x next week", t(), true).due, Some(d(2026, 11, 23)));
        assert_eq!(parse("x in 3 days", t(), true).due, Some(d(2026, 11, 21)));
        assert_eq!(parse("x in 2 weeks", t(), true).due, Some(d(2026, 12, 2)));
    }

    #[test]
    fn smart_dates_off_keeps_words() {
        let p = parse("call mom today p2", t(), false);
        assert_eq!(p.content, "call mom today");
        assert_eq!(p.due, None);
        assert_eq!(p.priority, Some(2));
    }

    #[test]
    fn times() {
        let t = |h, m| Some(NaiveTime::from_hms_opt(h, m, 0).unwrap());
        let p = parse("standup tomorrow 9am", self::t(), true);
        assert_eq!(
            (p.content.as_str(), p.due, p.due_time),
            ("standup", Some(d(2026, 11, 19)), t(9, 0))
        );
        assert_eq!(parse("x at 18:30", self::t(), true).due_time, t(18, 30));
        assert_eq!(parse("x 12pm", self::t(), true).due_time, t(12, 0));
        assert_eq!(parse("x 12am", self::t(), true).due_time, t(0, 0));
        assert_eq!(parse("x 9:15pm fri", self::t(), true).due_time, t(21, 15));
        assert_eq!(
            parse("x noon", self::t(), true).due,
            Some(self::t()),
            "time alone means today"
        );
        let p = parse("read 3 chapters", self::t(), true);
        assert_eq!(
            (p.content.as_str(), p.due_time),
            ("read 3 chapters", None),
            "bare numbers stay text"
        );
        assert_eq!(parse("x 13pm", self::t(), true).due_time, None);
    }

    #[test]
    fn ignores_non_priority_p_words() {
        let p = parse("p5 plan party", t(), true);
        assert_eq!(p.content, "p5 plan party");
        assert_eq!(p.priority, None);
    }
}
