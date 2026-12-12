//! Own windows-rs UIA backend (spec 4). Runs inside the child worker process (see bin/worker.rs).
//! Nothing here is async: one dedicated MTA thread owns all COM objects.

pub mod bgmsg;
pub mod fgwatch;
pub mod input;
pub mod richedit;
pub mod text;
pub mod uia;
pub mod winevents;
pub mod winutil;

pub use uia::Engine;

/// Normalise text for selector matching (trim, collapse whitespace, case-fold).
/// Selector name match: exact (normalised) or any `|`-separated alternative (locale-independent skills: "File|Файл").
pub fn name_eq(sel: &str, actual: &str) -> bool {
    let a = norm(actual);
    norm(sel) == a || (sel.contains('|') && sel.split('|').any(|x| norm(x) == a))
}

pub fn norm(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::{name_eq, norm};
    #[test]
    fn name_alternatives() {
        assert!(name_eq("File|Файл", "Файл"));
        assert!(name_eq("file", " File "));
        assert!(!name_eq("File|Edit", "Save"));
    }
    #[test]
    fn normalisation() {
        assert_eq!(norm("  Hello \t World "), "hello world");
        assert_eq!(norm("ПРИВЕТ  Мир"), "привет мир");
    }
}
