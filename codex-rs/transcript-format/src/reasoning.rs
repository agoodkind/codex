use std::path::Path;
use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct Summary {
    parts: Vec<String>,
    cwd: PathBuf,
    started_at_ms: Option<i64>,
    completed_at_ms: Option<i64>,
    finished: bool,
}

impl Summary {
    pub fn timing(&mut self, start: Option<i64>, end: Option<i64>) {
        self.started_at_ms = start.filter(|ms| *ms > 0).or(self.started_at_ms);
        self.completed_at_ms = end.filter(|ms| *ms > 0);
    }

    pub fn replace(&mut self, cwd: &Path, summary: &[String]) {
        if summary.iter().any(|part| !part.is_empty()) {
            self.cwd = cwd.to_owned();
            self.parts = summary.to_vec();
        }
    }

    pub fn append(&mut self, cwd: &Path, text: &str) {
        if self.parts.is_empty() {
            self.cwd = cwd.to_owned();
            self.parts.push(String::new());
        }
        if let Some(last) = self.parts.last_mut() {
            last.push_str(text);
        }
    }

    pub fn section(&mut self) {
        if self.parts.last().is_some_and(|part| !part.is_empty()) {
            self.parts.push(String::new());
        }
    }

    pub fn parts(&self) -> &[String] {
        &self.parts
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn finish(&mut self) {
        self.finished = true;
    }

    pub fn heading(summaries: &mut dyn Iterator<Item = &Self>) -> String {
        let mut elapsed = Some(0_i64);
        for summary in summaries {
            if !summary.finished {
                return "Thinking".into();
            }
            elapsed = elapsed.and_then(|total| {
                let duration = summary
                    .completed_at_ms?
                    .checked_sub(summary.started_at_ms?)?;
                total.checked_add(duration).filter(|_| duration >= 0)
            });
        }
        match elapsed {
            Some(ms) if ms < 1_000 => "Thought for <1s".into(),
            Some(ms) => format!("Thought for {}s", ms / 1_000),
            None => "Thought".into(),
        }
    }
}
