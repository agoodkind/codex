// Only describe intervals without calendar restrictions.
pub(super) fn interval(schedule: &str) -> Option<String> {
    let mut rules = schedule
        .lines()
        .filter_map(|line| line.strip_prefix("RRULE:"));
    let rule = rules.next()?;
    if rules.next().is_some() {
        return None;
    }
    let mut unit = None;
    let mut count = None;
    for part in rule.split(';') {
        match part.split_once('=')? {
            ("FREQ", frequency) if unit.is_none() => {
                unit = Some(match frequency {
                    "MINUTELY" => "minute",
                    "HOURLY" => "hour",
                    "DAILY" => "day",
                    "WEEKLY" => "week",
                    _ => return None,
                })
            }
            ("INTERVAL", number) if count.is_none() => count = Some(number.parse::<u32>().ok()?),
            _ => return None,
        }
    }
    let unit = unit?;
    match count.unwrap_or(1) {
        0 => None,
        1 => Some(format!("Every {unit}")),
        n => Some(format!("Every {n} {unit}s")),
    }
}
