use super::*;

pub(super) const GIB: u64 = 1024 * 1024 * 1024;
pub(super) const FAIL_THRESHOLD: u64 = GIB;
pub(super) const WARNING_THRESHOLD: u64 = 5 * GIB;

pub(super) fn report(measurements: [(&str, io::Result<u64>); 2]) -> DoctorCheck {
    let mut check = DoctorCheck::new(
        "system.disk",
        "disk",
        CheckStatus::Ok,
        "sufficient free disk space",
    )
    .detail(format!(
        "warning threshold: {}",
        format_capacity(WARNING_THRESHOLD)
    ))
    .detail(format!(
        "failure threshold: {}",
        format_capacity(FAIL_THRESHOLD)
    ));
    let mut lowest = None;

    for (label, available) in measurements {
        let field = format!("{label} available");
        match available {
            Ok(available) => {
                let measured = format_capacity(available);
                check = check.detail(format!("{field}: {measured}"));
                lowest = Some(lowest.map_or(available, |lowest: u64| lowest.min(available)));

                let status = match available {
                    0..FAIL_THRESHOLD => CheckStatus::Fail,
                    FAIL_THRESHOLD..WARNING_THRESHOLD => CheckStatus::Warning,
                    WARNING_THRESHOLD.. => CheckStatus::Ok,
                };
                if status != CheckStatus::Ok {
                    check.status = check.status.max(status);
                    check = check.issue(
                        DoctorIssue::new(status, format!("{label} has insufficient disk space"))
                            .measured(measured)
                            .expected(format!("at least {}", format_capacity(WARNING_THRESHOLD)))
                            .remedy("Free disk space or move the worktree to a larger volume.")
                            .field(field),
                    );
                }
            }
            Err(error) => {
                check.status = check.status.max(CheckStatus::Warning);
                check = check
                    .detail(format!("{field}: unavailable ({:?})", error.kind()))
                    .issue(
                        DoctorIssue::new(
                            CheckStatus::Warning,
                            format!("disk space for {label} could not be checked"),
                        )
                        .measured(format!("{:?}", error.kind()))
                        .expected("readable filesystem capacity")
                        .remedy("Check filesystem access and available disk space.")
                        .field(field),
                    );
            }
        }
    }

    check.summary = match (check.status, lowest) {
        (CheckStatus::Fail, Some(available)) => {
            format!("critically low disk space ({})", format_capacity(available))
        }
        (CheckStatus::Warning, Some(available)) if available < WARNING_THRESHOLD => {
            format!("low disk space ({})", format_capacity(available))
        }
        (CheckStatus::Warning, _) => "disk capacity could not be fully verified".to_string(),
        (CheckStatus::Ok, Some(available)) => {
            format!(
                "sufficient free disk space ({})",
                format_capacity(available)
            )
        }
        (CheckStatus::Ok | CheckStatus::Fail, None) => {
            "disk capacity could not be verified".to_string()
        }
    };

    check
}

fn format_capacity(bytes: u64) -> String {
    if bytes >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else {
        format!("{:.1} MiB", bytes as f64 / (1024 * 1024) as f64)
    }
}
