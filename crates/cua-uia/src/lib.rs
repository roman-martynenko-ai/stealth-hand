//! Own windows-rs UIA backend (spec 4). Runs inside the child worker process (see bin/worker.rs).
//! Nothing here is async: one dedicated MTA thread owns all COM objects.

pub mod bgmsg;
pub mod input;
pub mod uia;
pub mod winevents;
pub mod winutil;

pub use uia::Engine;

/// Normalise text for selector matching (trim, collapse whitespace, case-fold).
pub fn norm(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::norm;
    #[test]
    fn normalisation() {
        assert_eq!(norm("  Hello \t World "), "hello world");
        assert_eq!(norm("ПРИВЕТ  Мир"), "привет мир");
    }
}
