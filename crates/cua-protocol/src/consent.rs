//! Persistent consent store: executables the owner approved once (`cua allow --app`), so the allowance survives
//! app restarts and daemon restarts. Pure logic + one JSON file; the daemon reloads it when the file changes.
//! The MCP layer has no grant path: only the owner's CLI writes this file.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Executables that can never be controlled, listed or not, pid-allowed or not (lowercase file names).
pub const HARD_DENY: &[&str] = &[
    "explorer.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "searchapp.exe",
    "searchhost.exe",
    "lockapp.exe",
    "sihost.exe",
    "consent.exe",
    "winlogon.exe",
    "logonui.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "windowsterminal.exe",
    "conhost.exe",
    "openconsole.exe",
    "mstsc.exe",
];

/// Lowercased file name of a path or bare name (`C:\x\Foo.EXE` -> `foo.exe`).
pub fn exe_name(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .trim()
        .to_lowercase()
}

/// Why this executable must never be allowed (None = may be allowed).
pub fn deny_reason(path_or_name: &str) -> Option<String> {
    let n = exe_name(path_or_name);
    let stem = n.strip_suffix(".exe").unwrap_or(&n);
    if HARD_DENY.contains(&n.as_str()) {
        return Some(format!(
            "{n} is a system shell/console/security process and is never controlled"
        ));
    }
    if stem == "cua" || stem.starts_with("cua-") || stem.starts_with("claude") {
        return Some(format!(
            "{n} is the runtime itself or the model's own CLI and is never controlled"
        ));
    }
    None
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Full image path as stored by the owner (empty = approved by bare name only).
    #[serde(default)]
    pub path: String,
    /// Lowercased exe file name.
    pub exe: String,
    /// YYYY-MM-DD (UTC).
    pub added: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct FileDoc {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: Vec<Entry>,
}

fn norm_path(p: &str) -> String {
    p.replace('/', "\\").to_lowercase()
}

/// Date (UTC) as YYYY-MM-DD from a unix timestamp (civil-from-days).
pub fn ymd(secs: u64) -> String {
    let z = (secs / 86400) as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn today() -> String {
    ymd(SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0))
}

/// Default location: `CUA_CONSENT_FILE`, else `%LOCALAPPDATA%\cua-runtime\consent.json`.
pub fn default_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CUA_CONSENT_FILE") {
        return Some(PathBuf::from(p));
    }
    let l = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(l).join("cua-runtime").join("consent.json"))
}

#[derive(Debug, Default)]
pub struct Store {
    path: Option<PathBuf>,
    stamp: Option<(SystemTime, u64)>,
    entries: Vec<Entry>,
}

impl Store {
    /// A store that approves nothing and writes nothing (unit tests, no consent file configured).
    pub fn empty() -> Store {
        Store::default()
    }

    pub fn at(path: impl Into<PathBuf>) -> Store {
        let mut s = Store {
            path: Some(path.into()),
            ..Store::default()
        };
        s.reload();
        s
    }

    pub fn from_env() -> Store {
        match default_path() {
            Some(p) => Store::at(p),
            None => Store::empty(),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn file_stamp(&self) -> Option<(SystemTime, u64)> {
        let m = std::fs::metadata(self.path.as_ref()?).ok()?;
        Some((m.modified().ok()?, m.len()))
    }

    fn reload(&mut self) {
        self.stamp = self.file_stamp();
        self.entries = match (&self.path, self.stamp) {
            (Some(p), Some(_)) => std::fs::read_to_string(p)
                .ok()
                .and_then(|t| serde_json::from_str::<FileDoc>(&t).ok())
                .map(|d| d.entries)
                .unwrap_or_default(),
            _ => Vec::new(),
        };
    }

    /// Re-read the file when its mtime/size changed (or it appeared/vanished). Returns true when reloaded.
    pub fn reload_if_changed(&mut self) -> bool {
        if self.path.is_none() || self.file_stamp() == self.stamp {
            return false;
        }
        self.reload();
        true
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Is this image approved? A hard-denied executable is never approved. An entry with a path matches only that
    /// exact path; an entry without a path (bare name) matches by file name.
    pub fn matches(&self, image: &str) -> bool {
        if deny_reason(image).is_some() {
            return false;
        }
        let name = exe_name(image);
        let np = norm_path(image);
        self.entries.iter().any(|e| {
            if e.path.is_empty() {
                e.exe == name
            } else {
                norm_path(&e.path) == np
            }
        })
    }

    fn save(&mut self) -> Result<(), String> {
        let p = self.path.clone().ok_or("no consent file configured")?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let doc = FileDoc {
            version: 1,
            entries: self.entries.clone(),
        };
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&doc).unwrap())
            .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
        self.stamp = self.file_stamp();
        Ok(())
    }

    /// Approve an executable (full path, or a bare name when `path_or_name` has no directory part).
    pub fn add(&mut self, path_or_name: &str) -> Result<Entry, String> {
        self.reload_if_changed();
        if let Some(r) = deny_reason(path_or_name) {
            return Err(format!("refused: {r}"));
        }
        let has_dir = path_or_name.contains(['\\', '/']);
        let e = Entry {
            path: if has_dir {
                path_or_name.to_string()
            } else {
                String::new()
            },
            exe: exe_name(path_or_name),
            added: today(),
        };
        if e.exe.is_empty() {
            return Err("empty executable name".into());
        }
        if let Some(old) = self
            .entries
            .iter()
            .find(|o| o.exe == e.exe && norm_path(&o.path) == norm_path(&e.path))
        {
            return Ok(old.clone());
        }
        self.entries.push(e.clone());
        self.save()?;
        Ok(e)
    }

    /// Remove entries matching a path or a bare name; returns how many were removed.
    pub fn remove(&mut self, path_or_name: &str) -> Result<usize, String> {
        self.reload_if_changed();
        let mut name = exe_name(path_or_name);
        if !name.contains('.') {
            name.push_str(".exe");
        }
        let np = norm_path(path_or_name);
        let has_dir = path_or_name.contains(['\\', '/']);
        let before = self.entries.len();
        self.entries.retain(|e| {
            let hit = if has_dir {
                norm_path(&e.path) == np
            } else {
                e.exe == name
            };
            !hit
        });
        let n = before - self.entries.len();
        if n > 0 {
            self.save()?;
        }
        Ok(n)
    }
}

/// Resolve `--app <x>`: a path as given; a bare name against `running` image paths (must be unambiguous), then
/// against `install_dirs` (first directory that holds the file).
pub fn resolve_app(
    arg: &str,
    running: &[String],
    install_dirs: &[PathBuf],
) -> Result<String, String> {
    let a = arg.trim().trim_matches('"');
    if a.is_empty() {
        return Err("empty app".into());
    }
    if a.contains(['\\', '/']) {
        return Ok(a.to_string());
    }
    let name = if a.contains('.') {
        a.to_lowercase()
    } else {
        format!("{}.exe", a.to_lowercase())
    };
    let mut hits: Vec<String> = Vec::new();
    for r in running {
        if exe_name(r) == name && !hits.iter().any(|h| norm_path(h) == norm_path(r)) {
            hits.push(r.clone());
        }
    }
    match hits.len() {
        1 => return Ok(hits.remove(0)),
        0 => {}
        _ => {
            return Err(format!(
                "{name} runs from several paths, pass the full path: {}",
                hits.join(" | ")
            ))
        }
    }
    for d in install_dirs {
        let c = d.join(&name);
        if c.is_file() {
            return Ok(c.to_string_lossy().into_owned());
        }
    }
    Err(format!(
        "{name}: not running: start it first or pass the full path to the .exe (not found in the known install paths either)"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cua-consent-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("consent.json")
    }

    #[test]
    fn matching_by_path_and_by_name() {
        let f = tmp("match");
        let mut s = Store::at(&f);
        s.add(r"C:\Windows\System32\notepad.exe").unwrap();
        s.add("calc.exe").unwrap();
        assert!(s.matches(r"c:\windows\system32\NOTEPAD.EXE"));
        assert!(s.matches("C:/Windows/System32/notepad.exe"));
        // a path entry does not approve the same name from another directory
        assert!(!s.matches(r"C:\Users\x\Downloads\notepad.exe"));
        // a bare-name entry approves by file name
        assert!(s.matches(r"D:\any\Calc.exe"));
        assert!(!s.matches(r"D:\any\other.exe"));
    }

    #[test]
    fn deny_list_wins_even_when_listed() {
        let f = tmp("deny");
        let mut s = Store::at(&f);
        for x in [
            "explorer.exe",
            r"C:\Windows\System32\cmd.exe",
            "pwsh.exe",
            "cua-mcp.exe",
            "claude.exe",
            "consent.exe",
            "OpenConsole.exe",
        ] {
            assert!(s.add(x).is_err(), "{x}");
            assert!(deny_reason(x).is_some());
        }
        // a hand-edited file cannot sneak one in either
        std::fs::write(
            &f,
            r#"{"version":1,"entries":[{"path":"C:\\Windows\\explorer.exe","exe":"explorer.exe","added":"2026-12-12"}]}"#,
        )
        .unwrap();
        let s2 = Store::at(&f);
        assert_eq!(s2.entries().len(), 1);
        assert!(!s2.matches(r"C:\Windows\explorer.exe"));
        assert!(deny_reason("notepad.exe").is_none());
    }

    #[test]
    fn reload_when_mtime_changes_and_survives_restart() {
        let f = tmp("reload");
        let mut a = Store::at(&f);
        assert!(a.entries().is_empty());
        assert!(!a.reload_if_changed());
        // another process (the CLI) writes the file
        let mut cli = Store::at(&f);
        cli.add(r"C:\Apps\foo.exe").unwrap();
        assert!(!a.matches(r"C:\Apps\foo.exe"));
        assert!(a.reload_if_changed());
        assert!(a.matches(r"C:\Apps\foo.exe"));
        // "daemon restart": a brand new store reads the same file
        let b = Store::at(&f);
        assert!(b.matches(r"C:\Apps\foo.exe"));
        // same size, newer mtime is also picked up
        let txt = std::fs::read_to_string(&f).unwrap();
        std::fs::write(&f, &txt).unwrap();
        let t = SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(t)
            .unwrap();
        assert!(a.reload_if_changed());
        // revoke persists
        let mut c = Store::at(&f);
        assert_eq!(c.remove("foo.exe").unwrap(), 1);
        assert!(!Store::at(&f).matches(r"C:\Apps\foo.exe"));
    }

    #[test]
    fn resolve_bare_name() {
        let run = vec![r"C:\P\a\app.exe".to_string()];
        assert_eq!(resolve_app("app", &run, &[]).unwrap(), r"C:\P\a\app.exe");
        let two = vec![r"C:\P\a\app.exe".to_string(), r"C:\Q\app.exe".to_string()];
        assert!(resolve_app("app.exe", &two, &[]).is_err());
        assert!(resolve_app("nope", &[], &[]).is_err());
        assert_eq!(resolve_app(r"C:\x\y.exe", &[], &[]).unwrap(), r"C:\x\y.exe");
    }

    #[test]
    fn app_not_running_says_what_to_do() {
        let e = resolve_app("notepad", &[], &[]).unwrap_err();
        assert!(e.starts_with("notepad.exe: not running"), "{e}");
        assert!(
            e.contains("start it first or pass the full path to the .exe"),
            "{e}"
        );
    }

    #[test]
    fn date_format() {
        assert_eq!(ymd(0), "1970-01-01");
        assert_eq!(ymd(1_797_033_600), "2026-12-12");
    }
}
