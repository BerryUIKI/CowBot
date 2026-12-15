//! Schedule expressions for automations (ADR-0090).
//!
//! Two grammars share one evaluator: a standard five-field cron expression and
//! the bounded RRULE form the four presets compile to
//! (`FREQ=HOURLY|DAILY|WEEKLY`, `BYDAY` for weekly, `BYHOUR` for daily and
//! weekly, `BYMINUTE`). Everything is evaluated in the automation's IANA
//! timezone so a wall-clock time survives daylight saving: an ambiguous time
//! fires once on its first pass, and a time skipped by a spring-forward fires
//! the gap's length later (RFC 5545's rule).
//!
//! The accepted grammar is deliberately small: a schedule that cannot be
//! understood is refused with a message naming the part, never approximated.

use std::collections::BTreeSet;
use std::str::FromStr;

use chrono::{
    DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeZone, Utc,
};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::error::{CowError, CowResult};

/// How far ahead the evaluator scans for an occurrence, in days.
///
/// Eight years covers a leap-day rule across a non-leap century. A schedule
/// with no occurrence in that window is treated as one that can never fire and
/// is refused when it is saved.
const SCAN_DAYS: i64 = 8 * 366;

/// Default hour for an RRULE that omits `BYHOUR`.
const DEFAULT_BYHOUR: u32 = 9;
/// Default minute for an RRULE that omits `BYMINUTE`.
const DEFAULT_BYMINUTE: u32 = 0;

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// Where an automation's schedule runs on the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationSchedulePreset {
    Hourly,
    #[default]
    Daily,
    Weekdays,
    Weekly,
}

impl AutomationSchedulePreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hourly => "hourly",
            Self::Daily => "daily",
            Self::Weekdays => "weekdays",
            Self::Weekly => "weekly",
        }
    }
}

impl FromStr for AutomationSchedulePreset {
    type Err = CowError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "hourly" => Ok(Self::Hourly),
            "daily" => Ok(Self::Daily),
            "weekdays" => Ok(Self::Weekdays),
            "weekly" => Ok(Self::Weekly),
            other => Err(CowError::Config(format!(
                "unknown schedule preset '{other}' (expected hourly, daily, weekdays, or weekly)"
            ))),
        }
    }
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// A schedule: an expression plus the timezone its wall clock is read in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationSchedule {
    /// Canonical five-field cron expression or bounded RRULE.
    pub expression: String,
    /// IANA timezone name, for example `Europe/Stockholm` or `UTC`.
    pub timezone: String,
}

/// Build the canonical RRULE for one of the four presets.
///
/// Hourly ignores the date fields, weekdays expands to Monday through Friday,
/// and weekly takes `day_of_week` with `0` = Sunday (matching cron).
pub fn preset_rrule(
    preset: AutomationSchedulePreset,
    hour: u32,
    minute: u32,
    day_of_week: u32,
) -> String {
    let hour = hour.min(23);
    let minute = minute.min(59);
    let day_of_week = day_of_week.min(6);
    match preset {
        AutomationSchedulePreset::Hourly => format!("FREQ=HOURLY;BYMINUTE={minute}"),
        AutomationSchedulePreset::Daily => format!("FREQ=DAILY;BYHOUR={hour};BYMINUTE={minute}"),
        AutomationSchedulePreset::Weekdays => {
            format!("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR;BYHOUR={hour};BYMINUTE={minute}")
        }
        AutomationSchedulePreset::Weekly => {
            const DAYS: [&str; 7] = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];
            format!(
                "FREQ=WEEKLY;BYDAY={};BYHOUR={hour};BYMINUTE={minute}",
                DAYS[day_of_week as usize]
            )
        }
    }
}

/// Split a preset schedule back into the fields [`preset_rrule`] builds it
/// from, or `None` when the expression is not one of the four preset shapes.
///
/// The desktop's edit form uses this to show a preset's friendly fields again
/// without reimplementing the preset grammar in TypeScript.
#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetFields {
    pub preset: AutomationSchedulePreset,
    pub hour: u32,
    pub minute: u32,
    /// `0` = Sunday through `6` = Saturday; only meaningful for `weekly`.
    pub day_of_week: u32,
}

/// Recover the preset fields from an expression built by [`preset_rrule`].
pub fn preset_fields(expression: &str) -> Option<PresetFields> {
    let Ok(Rule::Rrule(rule)) = parse_expression(expression) else {
        return None;
    };
    match rule.freq {
        Frequency::Hourly => Some(PresetFields {
            preset: AutomationSchedulePreset::Hourly,
            hour: 0,
            minute: rule.by_minute,
            day_of_week: 0,
        }),
        Frequency::Daily => Some(PresetFields {
            preset: AutomationSchedulePreset::Daily,
            hour: rule.by_hour,
            minute: rule.by_minute,
            day_of_week: 0,
        }),
        Frequency::Weekly => {
            // `parse_rrule_day` maps SU..SA to 0..6, the same numbering the
            // weekly preset takes, so no conversion is needed here.
            if rule.by_day == [1, 2, 3, 4, 5] {
                Some(PresetFields {
                    preset: AutomationSchedulePreset::Weekdays,
                    hour: rule.by_hour,
                    minute: rule.by_minute,
                    day_of_week: 1,
                })
            } else if rule.by_day.len() == 1 {
                Some(PresetFields {
                    preset: AutomationSchedulePreset::Weekly,
                    hour: rule.by_hour,
                    minute: rule.by_minute,
                    day_of_week: rule.by_day[0],
                })
            } else {
                None
            }
        }
    }
}

/// A schedule that passed validation, ready to evaluate.
#[derive(Debug, Clone)]
pub struct ParsedSchedule {
    rule: Rule,
    timezone: Tz,
}

#[derive(Debug, Clone)]
enum Rule {
    Cron(CronRule),
    Rrule(RruleRule),
}

#[derive(Debug, Clone)]
struct CronRule {
    minutes: BTreeSet<u32>,
    hours: BTreeSet<u32>,
    days_of_month: BTreeSet<u32>,
    months: BTreeSet<u32>,
    days_of_week: BTreeSet<u32>,
    dom_restricted: bool,
    dow_restricted: bool,
}

#[derive(Debug, Clone)]
struct RruleRule {
    freq: Frequency,
    by_day: Vec<u32>,
    by_hour: u32,
    by_minute: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frequency {
    Hourly,
    Daily,
    Weekly,
}

impl ParsedSchedule {
    /// Parse and validate an expression in `timezone`.
    pub fn parse(expression: &str, timezone: &str) -> CowResult<Self> {
        let timezone = parse_timezone(timezone)?;
        let rule = parse_expression(expression)?;
        let schedule = Self { rule, timezone };
        if schedule
            .next_after_from(DateTime::<Utc>::from_timestamp(946_684_800, 0).unwrap())
            .is_none()
        {
            return Err(CowError::Config(format!(
                "the schedule '{expression}' has no occurrence in the next eight years"
            )));
        }
        Ok(schedule)
    }

    /// The next occurrence strictly after `after`.
    pub fn next_after(&self, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.next_after_from(after)
    }

    fn next_after_from(&self, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        // Start a day early: a time shifted forward across a spring-forward
        // gap can land on the next local day, and a timezone offset can move
        // the local date relative to the UTC date.
        let local_date = after.with_timezone(&self.timezone).date_naive();
        let start = local_date.pred_opt()?;
        let minutes = self.minutes_of_day();
        for offset in 0..SCAN_DAYS {
            let date = start + Duration::days(offset);
            if !self.matches_day(date) {
                continue;
            }
            let mut best: Option<DateTime<Utc>> = None;
            for minute_of_day in &minutes {
                let naive = date.and_time(minutes_to_time(*minute_of_day));
                let Some(instant) = resolve_local(self.timezone, naive) else {
                    continue;
                };
                if instant <= after {
                    continue;
                }
                if best.is_none_or(|current| instant < current) {
                    best = Some(instant);
                }
            }
            if best.is_some() {
                return best;
            }
        }
        None
    }

    /// Every minute of the local day a schedule may fire at.
    fn minutes_of_day(&self) -> Vec<u32> {
        match &self.rule {
            Rule::Cron(cron) => {
                let mut minutes = Vec::new();
                for hour in &cron.hours {
                    for minute in &cron.minutes {
                        minutes.push(hour * 60 + minute);
                    }
                }
                minutes
            }
            Rule::Rrule(rrule) => match rrule.freq {
                Frequency::Hourly => (0..24).map(|hour| hour * 60 + rrule.by_minute).collect(),
                Frequency::Daily | Frequency::Weekly => {
                    vec![rrule.by_hour * 60 + rrule.by_minute]
                }
            },
        }
    }

    fn matches_day(&self, date: NaiveDate) -> bool {
        match &self.rule {
            Rule::Cron(cron) => {
                let month = date.month();
                if !cron.months.contains(&month) {
                    return false;
                }
                let dom_match = cron.days_of_month.contains(&date.day());
                let dow_match = cron
                    .days_of_week
                    .contains(&date.weekday().num_days_from_sunday());
                match (cron.dom_restricted, cron.dow_restricted) {
                    // POSIX cron: when both day fields are restricted, a date
                    // matching either one matches.
                    (true, true) => dom_match || dow_match,
                    (true, false) => dom_match,
                    (false, true) => dow_match,
                    (false, false) => true,
                }
            }
            Rule::Rrule(rrule) => match rrule.freq {
                Frequency::Hourly | Frequency::Daily => true,
                Frequency::Weekly => rrule
                    .by_day
                    .contains(&date.weekday().num_days_from_sunday()),
            },
        }
    }
}

/// Parse and validate a timezone name.
pub fn parse_timezone(name: &str) -> CowResult<Tz> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(CowError::Config(
            "a timezone name is required, for example UTC or Europe/Stockholm".into(),
        ));
    }
    Tz::from_str(trimmed)
        .map_err(|_| CowError::Config(format!("'{trimmed}' is not an IANA timezone name")))
}

/// Normalise and validate a schedule's expression and timezone.
pub fn validate_schedule(expression: &str, timezone: &str) -> CowResult<AutomationSchedule> {
    let expression = canonical_expression(expression)?;
    let timezone = timezone.trim().to_string();
    ParsedSchedule::parse(&expression, &timezone)?;
    Ok(AutomationSchedule {
        expression,
        timezone,
    })
}

/// The stored form of an expression: whitespace collapsed for cron, keywords
/// upper-cased for RRULE.
pub fn canonical_expression(expression: &str) -> CowResult<String> {
    let trimmed = expression.trim();
    if trimmed.is_empty() {
        return Err(CowError::Config("a schedule expression is required".into()));
    }
    let canonical = if trimmed.contains('=') {
        trimmed
            .split(';')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| {
                part.split_once('=')
                    .map(|(key, value)| {
                        format!(
                            "{}={}",
                            key.to_ascii_uppercase(),
                            value.trim().to_ascii_uppercase()
                        )
                    })
                    .unwrap_or_else(|| part.to_string())
            })
            .collect::<Vec<_>>()
            .join(";")
    } else {
        trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    parse_expression(&canonical)?;
    Ok(canonical)
}

/// A short English description of a schedule, for lists and CLI output.
pub fn describe_schedule(expression: &str) -> String {
    match parse_expression(expression) {
        Ok(Rule::Rrule(rrule)) => describe_rrule(&rrule),
        Ok(Rule::Cron(cron)) => describe_cron(&cron),
        Err(_) => "Invalid schedule".to_string(),
    }
}

fn describe_rrule(rule: &RruleRule) -> String {
    let time = format!("{:02}:{:02}", rule.by_hour, rule.by_minute);
    match rule.freq {
        Frequency::Hourly => format!("Hourly at :{:02}", rule.by_minute),
        Frequency::Daily => format!("Daily at {time}"),
        Frequency::Weekly => {
            if rule.by_day == [1, 2, 3, 4, 5] {
                format!("Weekdays at {time}")
            } else if rule.by_day.len() == 1 {
                format!("{} at {time}", weekday_name(rule.by_day[0]))
            } else {
                "Custom schedule".to_string()
            }
        }
    }
}

fn describe_cron(rule: &CronRule) -> String {
    let single = |set: &BTreeSet<u32>| (set.len() == 1).then(|| *set.iter().next().unwrap());
    let every_minute = rule.minutes.len() == 60;
    let every_hour = rule.hours.len() == 24;
    if every_minute && every_hour && !rule.dom_restricted && !rule.dow_restricted {
        return "Every minute".to_string();
    }
    if let Some(minute) = single(&rule.minutes) {
        if every_hour && !rule.dom_restricted && !rule.dow_restricted {
            return format!("Hourly at :{minute:02}");
        }
        if let Some(hour) = single(&rule.hours) {
            let time = format!("{hour:02}:{minute:02}");
            if !rule.dom_restricted && !rule.dow_restricted {
                return format!("Daily at {time}");
            }
            if !rule.dom_restricted
                && rule.dow_restricted
                && rule.days_of_week.iter().copied().collect::<Vec<_>>() == vec![1, 2, 3, 4, 5]
            {
                return format!("Weekdays at {time}");
            }
            if !rule.dom_restricted && rule.days_of_week.len() == 1 {
                let day = *rule.days_of_week.iter().next().unwrap();
                return format!("{} at {time}", weekday_name(day));
            }
        }
    }
    "Custom schedule".to_string()
}

fn weekday_name(day: u32) -> &'static str {
    match day {
        0 => "Sundays",
        1 => "Mondays",
        2 => "Tuesdays",
        3 => "Wednesdays",
        4 => "Thursdays",
        5 => "Fridays",
        _ => "Saturdays",
    }
}

fn minutes_to_time(minute_of_day: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(minute_of_day / 60, minute_of_day % 60, 0)
        .expect("minute_of_day is below 1440")
}

/// Resolve a local wall-clock time to one UTC instant.
///
/// An ambiguous time (the repeated hour of a fall-back) resolves to its first
/// pass. A time inside a spring-forward gap resolves by advancing it by the
/// gap's length, which is what RFC 5545 specifies.
fn resolve_local(timezone: Tz, naive: NaiveDateTime) -> Option<DateTime<Utc>> {
    match timezone.from_local_datetime(&naive) {
        chrono::LocalResult::Single(instant) => Some(instant.with_timezone(&Utc)),
        chrono::LocalResult::Ambiguous(first, second) => {
            Some(first.min(second).with_timezone(&Utc))
        }
        chrono::LocalResult::None => {
            // RFC 5545: a time inside a spring-forward gap is interpreted with
            // the offset in effect before the gap, which lands it one gap
            // length after the wall clock — 02:30 CET becomes 03:30 CEST.
            // Walk back to the nearest local minute that exists and reuse its
            // offset.
            let mut before = naive - Duration::minutes(15);
            for _ in 0..16 {
                if let chrono::LocalResult::Single(instant) = timezone.from_local_datetime(&before)
                {
                    let fixed = instant.offset().fix();
                    if let Some(resolved) = fixed.from_local_datetime(&naive).single() {
                        return Some(resolved.with_timezone(&Utc));
                    }
                }
                before -= Duration::minutes(15);
            }
            None
        }
    }
}

fn parse_expression(expression: &str) -> CowResult<Rule> {
    let trimmed = expression.trim();
    if trimmed.is_empty() {
        return Err(CowError::Config("a schedule expression is required".into()));
    }
    if trimmed.contains('=') {
        parse_rrule(trimmed).map(Rule::Rrule)
    } else {
        parse_cron(trimmed).map(Rule::Cron)
    }
}

fn parse_rrule(expression: &str) -> CowResult<RruleRule> {
    let mut freq: Option<Frequency> = None;
    let mut by_day: Option<Vec<u32>> = None;
    let mut by_hour: Option<u32> = None;
    let mut by_minute: Option<u32> = None;

    for part in expression
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let Some((key, value)) = part.split_once('=') else {
            return Err(CowError::Config(format!(
                "recurrence part '{part}' must be KEY=VALUE"
            )));
        };
        let key = key.trim().to_ascii_uppercase();
        let value = value.trim().to_ascii_uppercase();
        if value.is_empty() || value.contains('=') {
            return Err(CowError::Config(format!(
                "recurrence part '{part}' must name one value"
            )));
        }
        match key.as_str() {
            "FREQ" => {
                freq = Some(match value.as_str() {
                    "HOURLY" => Frequency::Hourly,
                    "DAILY" => Frequency::Daily,
                    "WEEKLY" => Frequency::Weekly,
                    other => {
                        return Err(CowError::Config(format!(
                            "Unsupported automation recurrence: FREQ={other} (expected HOURLY, DAILY, or WEEKLY)"
                        )))
                    }
                });
            }
            "BYDAY" => {
                let mut days = Vec::new();
                for code in value.split(',') {
                    days.push(parse_rrule_day(code.trim())?);
                }
                if days.is_empty() {
                    return Err(CowError::Config("BYDAY needs at least one day".into()));
                }
                by_day = Some(days);
            }
            "BYHOUR" => by_hour = Some(parse_rrule_number("BYHOUR", &value, 0, 23)?),
            "BYMINUTE" => by_minute = Some(parse_rrule_number("BYMINUTE", &value, 0, 59)?),
            other => {
                return Err(CowError::Config(format!(
                    "Unsupported automation recurrence part '{other}={value}'; supported parts are FREQ, BYDAY, BYHOUR, BYMINUTE"
                )))
            }
        }
    }

    let freq = freq.ok_or_else(|| CowError::Config("recurrence needs FREQ".into()))?;
    match freq {
        Frequency::Hourly => {
            if by_day.is_some() {
                return Err(CowError::Config(
                    "BYDAY is only supported with FREQ=WEEKLY".into(),
                ));
            }
            if by_hour.is_some() {
                return Err(CowError::Config(
                    "BYHOUR is only supported with FREQ=DAILY or FREQ=WEEKLY".into(),
                ));
            }
        }
        Frequency::Daily => {
            if by_day.is_some() {
                return Err(CowError::Config(
                    "BYDAY is only supported with FREQ=WEEKLY".into(),
                ));
            }
        }
        Frequency::Weekly => {
            if by_day.is_none() {
                return Err(CowError::Config(
                    "FREQ=WEEKLY needs BYDAY, for example BYDAY=MO or BYDAY=MO,TU,WE,TH,FR".into(),
                ));
            }
        }
    }
    Ok(RruleRule {
        freq,
        by_day: by_day.unwrap_or_default(),
        by_hour: by_hour.unwrap_or(DEFAULT_BYHOUR),
        by_minute: by_minute.unwrap_or(DEFAULT_BYMINUTE),
    })
}

fn parse_rrule_number(field: &str, value: &str, min: u32, max: u32) -> CowResult<u32> {
    if !value.chars().all(|c| c.is_ascii_digit()) || value.is_empty() {
        return Err(CowError::Config(format!(
            "{field} must be a decimal number, got '{value}'"
        )));
    }
    let number: u32 = value.parse().map_err(|_| {
        CowError::Config(format!("{field} must be a decimal number, got '{value}'"))
    })?;
    if number < min || number > max {
        return Err(CowError::Config(format!(
            "{field} must be between {min} and {max}, got {number}"
        )));
    }
    Ok(number)
}

fn parse_rrule_day(code: &str) -> CowResult<u32> {
    match code {
        "SU" => Ok(0),
        "MO" => Ok(1),
        "TU" => Ok(2),
        "WE" => Ok(3),
        "TH" => Ok(4),
        "FR" => Ok(5),
        "SA" => Ok(6),
        other => Err(CowError::Config(format!(
            "Invalid recurrence day '{other}' (expected SU, MO, TU, WE, TH, FR, or SA)"
        ))),
    }
}

fn parse_cron(expression: &str) -> CowResult<CronRule> {
    let fields: Vec<&str> = expression.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(CowError::Config(format!(
            "Cron schedule must have five fields, got {}",
            fields.len()
        )));
    }
    let minutes = parse_cron_field(fields[0], 0, 59, FieldKind::Number)?;
    let hours = parse_cron_field(fields[1], 0, 23, FieldKind::Number)?;
    let days_of_month = parse_cron_field(fields[2], 1, 31, FieldKind::Number)?;
    let months = parse_cron_field(fields[3], 1, 12, FieldKind::Month)?;
    let raw_days_of_week = parse_cron_field_raw(fields[4], 0, 7, FieldKind::DayOfWeek)?;
    let days_of_week: BTreeSet<u32> = raw_days_of_week
        .iter()
        .map(|day| if *day == 7 { 0 } else { *day })
        .collect();
    Ok(CronRule {
        minutes,
        hours,
        days_of_month,
        months,
        days_of_week,
        dom_restricted: !is_cron_wildcard(fields[2]),
        dow_restricted: !is_cron_wildcard(fields[4]),
    })
}

#[derive(Clone, Copy)]
enum FieldKind {
    Number,
    Month,
    DayOfWeek,
}

fn is_cron_wildcard(field: &str) -> bool {
    let trimmed = field.trim();
    trimmed == "*" || trimmed == "?"
}

fn parse_cron_field(field: &str, min: u32, max: u32, kind: FieldKind) -> CowResult<BTreeSet<u32>> {
    parse_cron_field_raw(field, min, max, kind)
}

fn parse_cron_field_raw(
    field: &str,
    min: u32,
    max: u32,
    kind: FieldKind,
) -> CowResult<BTreeSet<u32>> {
    let mut values = BTreeSet::new();
    let field = field.trim();
    if field.is_empty() {
        return Err(CowError::Config("a cron field cannot be empty".into()));
    }
    for token in field.split(',') {
        let token = token.trim();
        if token.is_empty() {
            return Err(CowError::Config(format!(
                "empty list item in cron field '{field}'"
            )));
        }
        let (range, step) = match token.split_once('/') {
            Some((range, step)) => {
                if step.is_empty() || !step.chars().all(|c| c.is_ascii_digit()) {
                    return Err(CowError::Config(format!(
                        "cron step '{step}' must be a positive number"
                    )));
                }
                let step: u32 = step
                    .parse()
                    .map_err(|_| CowError::Config(format!("invalid cron step '{step}'")))?;
                if step == 0 {
                    return Err(CowError::Config(
                        "cron step must be greater than zero".into(),
                    ));
                }
                (range, Some(step))
            }
            None => (token, None),
        };
        let (start, end) = if range == "*" {
            (min, max)
        } else if let Some((left, right)) = range.split_once('-') {
            (
                parse_cron_value(left, kind)?,
                parse_cron_value(right, kind)?,
            )
        } else {
            let value = parse_cron_value(range, kind)?;
            // `5/15` means "from 5 to the end of the field".
            (value, if step.is_some() { max } else { value })
        };
        if start < min || end > max || start > end {
            return Err(CowError::Config(format!(
                "cron value '{token}' is out of range {min}-{max}"
            )));
        }
        let step = step.unwrap_or(1);
        let mut value = start;
        while value <= end {
            values.insert(value);
            match value.checked_add(step) {
                Some(next) if next > value => value = next,
                _ => break,
            }
        }
    }
    if values.is_empty() {
        return Err(CowError::Config(format!(
            "cron field '{field}' matches no value"
        )));
    }
    Ok(values)
}

fn parse_cron_value(token: &str, kind: FieldKind) -> CowResult<u32> {
    let token = token.trim();
    if token.is_empty() {
        return Err(CowError::Config("empty cron value".into()));
    }
    let named = match kind {
        FieldKind::Number => None,
        FieldKind::Month => match token.to_ascii_uppercase().as_str() {
            "JAN" => Some(1),
            "FEB" => Some(2),
            "MAR" => Some(3),
            "APR" => Some(4),
            "MAY" => Some(5),
            "JUN" => Some(6),
            "JUL" => Some(7),
            "AUG" => Some(8),
            "SEP" => Some(9),
            "OCT" => Some(10),
            "NOV" => Some(11),
            "DEC" => Some(12),
            _ => None,
        },
        FieldKind::DayOfWeek => match token.to_ascii_uppercase().as_str() {
            "SUN" => Some(0),
            "MON" => Some(1),
            "TUE" => Some(2),
            "WED" => Some(3),
            "THU" => Some(4),
            "FRI" => Some(5),
            "SAT" => Some(6),
            _ => None,
        },
    };
    if let Some(value) = named {
        return Ok(value);
    }
    if !token.chars().all(|c| c.is_ascii_digit()) {
        return Err(CowError::Config(format!(
            "cron value '{token}' is not a number or a known name"
        )));
    }
    token
        .parse::<u32>()
        .map_err(|_| CowError::Config(format!("cron value '{token}' is out of range")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, h, min, 0).unwrap()
    }

    fn next(expression: &str, timezone: &str, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        ParsedSchedule::parse(expression, timezone)
            .unwrap()
            .next_after(after)
    }

    #[test]
    fn preset_fields_round_trip_every_preset() {
        for preset in [
            AutomationSchedulePreset::Hourly,
            AutomationSchedulePreset::Daily,
            AutomationSchedulePreset::Weekdays,
            AutomationSchedulePreset::Weekly,
        ] {
            let expression = preset_rrule(preset, 7, 15, 3);
            let fields = preset_fields(&expression).expect("built by preset_rrule");
            assert_eq!(fields.preset, preset);
            assert_eq!(fields.minute, 15);
            if preset != AutomationSchedulePreset::Hourly {
                assert_eq!(fields.hour, 7);
            }
            if preset == AutomationSchedulePreset::Weekly {
                assert_eq!(fields.day_of_week, 3);
            }
        }
        // A hand-written cron expression is not one of the preset shapes.
        assert!(preset_fields("0 9 * * 1-5").is_none());
    }

    #[test]
    fn presets_compile_to_rrules_that_round_trip() {
        assert_eq!(
            preset_rrule(AutomationSchedulePreset::Hourly, 9, 15, 1),
            "FREQ=HOURLY;BYMINUTE=15"
        );
        assert_eq!(
            preset_rrule(AutomationSchedulePreset::Daily, 9, 0, 1),
            "FREQ=DAILY;BYHOUR=9;BYMINUTE=0"
        );
        assert_eq!(
            preset_rrule(AutomationSchedulePreset::Weekdays, 9, 30, 1),
            "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR;BYHOUR=9;BYMINUTE=30"
        );
        assert_eq!(
            preset_rrule(AutomationSchedulePreset::Weekly, 18, 0, 5),
            "FREQ=WEEKLY;BYDAY=FR;BYHOUR=18;BYMINUTE=0"
        );
        let schedule = validate_schedule("freq=daily;byhour=9;byminute=0", "UTC").unwrap();
        assert_eq!(schedule.expression, "FREQ=DAILY;BYHOUR=9;BYMINUTE=0");
        assert_eq!(schedule.timezone, "UTC");
    }

    #[test]
    fn daily_rrule_fires_at_the_local_time() {
        let after = utc(2026, 12, 16, 8, 59);
        assert_eq!(
            next("FREQ=DAILY;BYHOUR=9;BYMINUTE=0", "UTC", after),
            Some(utc(2026, 12, 16, 9, 0))
        );
        assert_eq!(
            next(
                "FREQ=DAILY;BYHOUR=9;BYMINUTE=0",
                "UTC",
                utc(2026, 12, 16, 9, 0)
            ),
            Some(utc(2026, 12, 17, 9, 0))
        );
    }

    #[test]
    fn weekly_rrule_skips_days_outside_byday() {
        // 2026-12-16 is a Wednesday; next Monday is 2026-12-21.
        let after = utc(2026, 12, 16, 10, 0);
        let next = next("FREQ=WEEKLY;BYDAY=MO;BYHOUR=9;BYMINUTE=0", "UTC", after).unwrap();
        assert_eq!(next, utc(2026, 12, 21, 9, 0));
    }

    #[test]
    fn cron_expression_matches_fields() {
        // 09:30 weekdays: Wednesday 16 Dec 2026 09:30 -> Thursday 17 Dec 09:30.
        let after = utc(2026, 12, 16, 9, 30);
        assert_eq!(
            next("30 9 * * 1-5", "UTC", after),
            Some(utc(2026, 12, 17, 9, 30))
        );
        // Every 15 minutes.
        let after = utc(2026, 12, 16, 9, 1);
        assert_eq!(
            next("*/15 * * * *", "UTC", after),
            Some(utc(2026, 12, 16, 9, 15))
        );
        // Names and Sunday as 7.
        let after = utc(2026, 12, 16, 0, 0);
        assert_eq!(
            next("0 12 * JAN SUN", "UTC", after),
            Some(utc(2027, 1, 3, 12, 0))
        );
    }

    #[test]
    fn cron_day_of_month_and_day_of_week_are_ored_when_both_restricted() {
        // First of the month OR a Monday, after 2026-12-16 (Wednesday).
        let after = utc(2026, 12, 16, 0, 0);
        let next = next("0 8 1 * 1", "UTC", after).unwrap();
        assert_eq!(next, utc(2026, 12, 21, 8, 0));
    }

    #[test]
    fn timezone_moves_the_wall_clock() {
        // 09:00 Stockholm (CET, UTC+1) is 08:00 UTC in December.
        let after = utc(2026, 12, 16, 7, 0);
        assert_eq!(
            next("FREQ=DAILY;BYHOUR=9;BYMINUTE=0", "Europe/Stockholm", after),
            Some(utc(2026, 12, 16, 8, 0))
        );
    }

    #[test]
    fn spring_forward_gap_shifts_the_time_by_the_gap() {
        // Europe/Stockholm springs forward on 2026-03-29 at 02:00 -> 03:00.
        // 02:30 does not exist and resolves to 03:30 CEST = 01:30 UTC.
        let after = utc(2026, 3, 29, 0, 0);
        let next = next("FREQ=DAILY;BYHOUR=2;BYMINUTE=30", "Europe/Stockholm", after).unwrap();
        assert_eq!(next, utc(2026, 3, 29, 1, 30));
    }

    #[test]
    fn fall_back_repeated_time_fires_once() {
        // Europe/Stockholm falls back on 2026-10-25 at 03:00 -> 02:00.
        // 02:30 occurs twice; it fires on the first pass only (00:30 UTC).
        let first = next(
            "FREQ=DAILY;BYHOUR=2;BYMINUTE=30",
            "Europe/Stockholm",
            utc(2026, 10, 24, 23, 0),
        )
        .unwrap();
        assert_eq!(first, utc(2026, 10, 25, 0, 30));
        // After the first pass, the next occurrence is the following day.
        let second = next(
            "FREQ=DAILY;BYHOUR=2;BYMINUTE=30",
            "Europe/Stockholm",
            utc(2026, 10, 25, 0, 30),
        )
        .unwrap();
        assert_eq!(second, utc(2026, 10, 26, 1, 30));
    }

    #[test]
    fn unsupported_rrule_parts_are_refused() {
        let error = validate_schedule("FREQ=DAILY;INTERVAL=2;BYHOUR=9", "UTC")
            .unwrap_err()
            .to_string();
        assert!(error.contains("INTERVAL"), "{error}");
        let error = validate_schedule("FREQ=HOURLY;BYDAY=MO;BYMINUTE=0", "UTC")
            .unwrap_err()
            .to_string();
        assert!(error.contains("BYDAY"), "{error}");
        let error = validate_schedule("FREQ=WEEKLY;BYHOUR=9", "UTC")
            .unwrap_err()
            .to_string();
        assert!(error.contains("BYDAY"), "{error}");
        assert!(validate_schedule("FREQ=YEARLY", "UTC").is_err());
        assert!(validate_schedule("FREQ=DAILY;BYHOUR=25", "UTC").is_err());
        assert!(validate_schedule("FREQ=DAILY;BYHOUR=0x10", "UTC").is_err());
    }

    #[test]
    fn malformed_cron_and_impossible_dates_are_refused() {
        assert!(validate_schedule("0 9 * *", "UTC").is_err());
        assert!(validate_schedule("0 9 * * * *", "UTC").is_err());
        assert!(validate_schedule("60 9 * * *", "UTC").is_err());
        assert!(validate_schedule("* * 31 2 *", "UTC").is_err());
        assert!(validate_schedule("FREQ=DAILY", "Mars/Olympus").is_err());
    }

    #[test]
    fn leap_day_is_accepted_because_a_future_occurrence_exists() {
        let after = utc(2026, 12, 16, 0, 0);
        let next = next("0 0 29 2 *", "UTC", after).unwrap();
        assert_eq!(next, utc(2028, 2, 29, 0, 0));
    }

    #[test]
    fn descriptions_summarize_presets() {
        assert_eq!(
            describe_schedule("FREQ=HOURLY;BYMINUTE=15"),
            "Hourly at :15"
        );
        assert_eq!(
            describe_schedule("FREQ=DAILY;BYHOUR=9;BYMINUTE=0"),
            "Daily at 09:00"
        );
        assert_eq!(
            describe_schedule("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR;BYHOUR=9;BYMINUTE=30"),
            "Weekdays at 09:30"
        );
        assert_eq!(
            describe_schedule("FREQ=WEEKLY;BYDAY=MO;BYHOUR=9;BYMINUTE=0"),
            "Mondays at 09:00"
        );
        assert_eq!(describe_schedule("30 9 * * 1-5"), "Weekdays at 09:30");
        assert_eq!(describe_schedule("0 9 * * *"), "Daily at 09:00");
        assert_eq!(describe_schedule("15 * * * *"), "Hourly at :15");
    }
}
