//! The report files: `crash-<utc>-<pid>-<kind>.txt`, 0600 in a 0700 directory.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::{frames, time};

/// Older reports are deleted.
const KEEP: usize = 20;
const PREFIX: &str = "crash-";
/// Names the newest report the person has been told about.
const NOTICED: &str = "noticed";

/// The first lines of every report.
pub(crate) fn header(what: &str, build: &str) -> String {
    format!(
        "HiWave crash report\n\
         This file is only on this computer. HiWave never sends it anywhere.\n\
         It leaves out page content and web addresses (\u{2026} stands for a value left out).\n\n\
         What:       {what}\n\
         HiWave:     {build}\n\
         When:       {}\n\
         System:     {} {} {}\n",
        time::readable(time::now()),
        std::env::consts::OS,
        frames::os_version(),
        std::env::consts::ARCH,
    )
}

pub(crate) fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn create(path: &Path, text: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// Write one report; its path when it is on disk.
pub(crate) fn write(dir: &Path, kind: &str, text: &str) -> Option<PathBuf> {
    private_dir(dir).ok()?;
    let base = format!("{PREFIX}{}-{}", time::stamp(time::now()), std::process::id());
    (0..100)
        .map(|n| dir.join(if n == 0 { format!("{base}-{kind}.txt") } else { format!("{base}-{kind}-{n}.txt") }))
        .find(|path| create(path, text).is_ok())
}

/// The saved reports of one profile.
#[derive(Debug, Clone)]
pub struct Reports {
    dir: PathBuf,
}

impl Reports {
    /// The reports in `dir`. Finishes what a crashed run could not (names for the addresses in its
    /// backtrace) and drops all but the newest [`KEEP`]. Creates nothing.
    pub fn open(dir: &Path) -> Reports {
        let reports = Reports { dir: dir.to_path_buf() };
        for raw in reports.files(".raw") {
            finish(&raw);
        }
        let files = reports.files(".txt");
        for old in files.iter().rev().skip(KEEP) {
            let _ = std::fs::remove_file(old);
        }
        reports
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Oldest first: the names sort by time.
    fn files(&self, suffix: &str) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(PREFIX) && n.ends_with(suffix))
            })
            .collect();
        files.sort();
        files
    }

    fn newest_name(&self) -> Option<String> {
        self.files(".txt").last()?.file_name()?.to_str().map(str::to_string)
    }

    /// Whether there is a report the person has not been told about.
    pub fn unnoticed(&self) -> bool {
        let noticed = std::fs::read_to_string(self.dir.join(NOTICED)).unwrap_or_default();
        self.newest_name().is_some_and(|newest| newest > noticed)
    }

    /// The person has been told about every report there is now.
    pub fn set_noticed(&self) {
        if let Some(newest) = self.newest_name() {
            let _ = std::fs::write(self.dir.join(NOTICED), newest);
        }
    }

    /// The reports' text, newest first.
    pub fn read_all(&self) -> Vec<String> {
        let files = self.files(".txt");
        files.iter().rev().filter_map(|path| std::fs::read(path).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).collect()
    }

    /// Delete every report. `Err` when one is still there.
    pub fn delete_all(&self) -> std::io::Result<()> {
        for path in self.files(".txt").into_iter().chain(self.files(".raw")) {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        let _ = std::fs::remove_file(self.dir.join(NOTICED));
        Ok(())
    }
}

/// The signal handler wrote addresses only; name them while this is still the same executable.
fn finish(raw: &Path) {
    let Ok(bytes) = std::fs::read(raw) else { return };
    let text = frames::name_frames(&String::from_utf8_lossy(&bytes));
    if create(&raw.with_extension("txt"), &text).is_ok() {
        let _ = std::fs::remove_file(raw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(dir: &Path, name: &str) {
        std::fs::write(dir.join(name), name).unwrap();
    }

    #[test]
    fn a_report_is_announced_once_and_a_newer_one_again() {
        let dir = tempfile::tempdir().unwrap();
        let reports = Reports::open(dir.path());
        assert!(!reports.unnoticed());
        put(dir.path(), "crash-20260101-000000-1-panic.txt");
        assert!(reports.unnoticed());
        reports.set_noticed();
        assert!(!reports.unnoticed());
        put(dir.path(), "crash-20260102-000000-1-panic.txt");
        assert!(reports.unnoticed());
        assert_eq!(reports.read_all()[0], "crash-20260102-000000-1-panic.txt", "newest first");
    }

    #[test]
    fn delete_removes_the_reports_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "crash-20260101-000000-1-panic.txt");
        put(dir.path(), "keep.txt");
        Reports::open(dir.path()).delete_all().unwrap();
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["keep.txt"]);
    }

    #[test]
    fn only_the_newest_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        for day in 1..=28 {
            put(dir.path(), &format!("crash-202601{day:02}-000000-1-panic.txt"));
        }
        let reports = Reports::open(dir.path());
        assert_eq!(reports.read_all().len(), KEEP);
        assert!(!dir.path().join("crash-20260108-000000-1-panic.txt").exists());
        assert!(dir.path().join("crash-20260109-000000-1-panic.txt").exists());
    }

    #[test]
    #[cfg(unix)]
    fn a_report_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("crash-reports");
        let path = write(&sub, "panic", "x").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(&sub).unwrap().permissions().mode() & 0o777, 0o700);
    }
}
