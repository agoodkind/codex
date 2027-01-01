use std::io;

pub(super) enum Outcome {
    Complete,
    Browser,
    Failed(io::Error),
}

pub(super) fn outcome(result: io::Result<()>) -> Outcome {
    match result {
        Ok(()) => Outcome::Complete,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Outcome::Browser,
        Err(error) => Outcome::Failed(error),
    }
}
