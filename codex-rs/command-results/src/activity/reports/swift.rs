use super::*;

pub(super) fn swift(output: &str) -> Option<Outcome> {
    for line in output.lines().rev() {
        if let Some((_, report)) = line.split_once("Test run with ")
            && let Some((_, tail)) = report.split_once(" failed after ")
            && let Some((_, issues)) = tail.split_once(" with ")
            && matches!(report.split_whitespace().nth(1), Some("test" | "tests"))
            && matches!(issues.split_whitespace().nth(1), Some("issue." | "issues."))
        {
            let total = count(report)?;
            let issues = count(issues)?;
            return Some(
                status("ran")
                    .name(&total.to_string())
                    .text(if total == 1 {
                        " Swift test ("
                    } else {
                        " Swift tests ("
                    })
                    .name(&issues.to_string())
                    .text(if issues == 1 { " issue)" } else { " issues)" }),
            );
        }
        if line.starts_with("error: emit-module command failed")
            || line.starts_with("error: SwiftCompile ")
        {
            return Some(status("Swift compilation failed"));
        }
    }
    None
}
