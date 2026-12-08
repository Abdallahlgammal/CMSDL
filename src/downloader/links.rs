//! Remembers which CMS link each downloaded file came from.
//!
//! CMS download links contain the upload time
//! (`/Uploads/70/64/37700/GIU_64_70_37700_2026-12-06T13_14_05.pdf`), so when a
//! professor replaces a file the link changes even if the title doesn't. A changed
//! link means a new version, which is saved next to the old file as
//! `<Title> (updated <date>).<ext>`. The link is also how a file is found again
//! after its folder or name changed, so it can be moved instead of downloaded again.

use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::LazyLock,
};

use regex::Regex;

pub(crate) const STATE_FILE: &str = ".cmsdl-links.tsv";
/// Unsaved changes after which the list is written out during a run. Saving after
/// every file means an interrupted run (Ctrl+C, crash, power cut) forgets nothing.
const SAVE_EVERY: usize = 1;

struct Entry {
    /// Path relative to the save folder, with `/` separators, in its original case.
    rel: String,
    link: String,
}

pub(crate) struct Links {
    save_path: PathBuf,
    /// lowercased relative path -> entry. Windows and macOS ignore case in paths.
    map: HashMap<String, Entry>,
    unsaved: usize,
    /// Problems found while loading, for the caller to show.
    pub(crate) warnings: Vec<String>,
}

/// Links are compared ignoring case (the CMS web server does) and without stray
/// whitespace; tabs and line breaks would break the state file's format.
pub(crate) fn normalize_link(link: &str) -> String {
    link.trim()
        .to_lowercase()
        .replace('\t', "%09")
        .replace('\n', "%0a")
        .replace('\r', "%0d")
}

impl Links {
    /// Fails if the list exists but can't be read, so it is never overwritten with an
    /// empty one (e.g. while a sync tool or antivirus holds it).
    pub(crate) fn load(save_path: &Path) -> io::Result<Self> {
        let mut links = Self {
            save_path: save_path.to_path_buf(),
            map: HashMap::new(),
            unsaved: 0,
            warnings: Vec::new(),
        };
        let file = save_path.join(STATE_FILE);

        let raw = match fs::read(&file) {
            Ok(raw) => raw,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(links),
            Err(e) => {
                return Err(io::Error::new(
                    e.kind(),
                    format!("could not read {}: {e}", file.display()),
                ));
            }
        };

        let text = String::from_utf8_lossy(&raw);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let mut bad = 0;
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            match line.split_once('\t') {
                // Paths must stay inside the save folder.
                Some((rel, link))
                    if !rel.trim().is_empty()
                        && !link.trim().is_empty()
                        && is_safe_relative(rel.trim()) =>
                {
                    let rel = rel.trim().replace('\\', "/");
                    links.map.insert(
                        rel.to_lowercase(),
                        Entry {
                            rel,
                            link: normalize_link(link),
                        },
                    );
                }
                _ => bad += 1,
            }
        }

        if bad > 0 || std::str::from_utf8(&raw).is_err() {
            let backup = save_path.join(format!("{STATE_FILE}.bak"));
            let _ = fs::copy(&file, &backup);
            links.warnings.push(format!(
                "{} had {bad} unreadable or unsafe line(s); kept the rest and saved a copy as {}",
                file.display(),
                backup.display()
            ));
            links.unsaved += 1;
        }
        Ok(links)
    }

    fn rel(&self, path: &Path) -> String {
        path.strip_prefix(&self.save_path)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    pub(crate) fn get(&self, path: &Path) -> Option<&str> {
        self.map
            .get(&self.rel(path).to_lowercase())
            .map(|e| e.link.as_str())
    }

    pub(crate) fn set(&mut self, path: &Path, link: &str) {
        let rel = self.rel(path);
        let link = normalize_link(link);
        let key = rel.to_lowercase();
        if self.map.get(&key).is_some_and(|e| e.rel == rel && e.link == link) {
            return;
        }
        self.map.insert(key, Entry { rel, link });
        self.unsaved += 1;
    }

    pub(crate) fn remove(&mut self, path: &Path) {
        if self.map.remove(&self.rel(path).to_lowercase()).is_some() {
            self.unsaved += 1;
        }
    }

    /// Every recorded file that came from `link`, as full paths.
    pub(crate) fn paths_for(&self, link: &str) -> Vec<PathBuf> {
        let link = normalize_link(link);
        let mut paths: Vec<PathBuf> = self
            .map
            .values()
            .filter(|e| e.link == link)
            .map(|e| self.save_path.join(&e.rel))
            .collect();
        paths.sort();
        paths
    }

    /// Forgets files that no longer exist and are not kept for another reason.
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&Path) -> bool) {
        let save_path = self.save_path.clone();
        let before = self.map.len();
        self.map.retain(|_, e| keep(&save_path.join(&e.rel)));
        self.unsaved += before - self.map.len();
    }

    /// Writes the list once enough has changed, so an interrupted run loses little.
    pub(crate) fn save_if_due(&mut self) -> io::Result<()> {
        if self.unsaved >= SAVE_EVERY {
            self.save()
        } else {
            Ok(())
        }
    }

    pub(crate) fn save(&mut self) -> io::Result<()> {
        if self.unsaved == 0 {
            return Ok(());
        }
        let mut lines: Vec<String> = self
            .map
            .values()
            .map(|e| format!("{}\t{}\n", e.rel, e.link))
            .collect();
        lines.sort();
        write_atomic(&self.save_path.join(STATE_FILE), lines.concat().as_bytes())?;
        self.unsaved = 0;
        Ok(())
    }
}

/// A relative path that can't point outside the folder it is joined to.
fn is_safe_relative(rel: &str) -> bool {
    let path = Path::new(rel);
    !path.is_absolute()
        && !rel.starts_with('/')
        && !rel.starts_with('\\')
        && !rel.contains(':')
        && path
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// Writes via a temporary file so a crash or power cut mid-write can't leave a
/// truncated file.
pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)
}

static UPLOAD_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(\d{4}-\d{2}-\d{2})T\d{2}").expect("valid regex"));

/// `Lecture 5.pdf` -> `Lecture 5 (updated 2026-12-06).pdf`, dated from the link.
pub(crate) fn updated_path(original: &Path, new_link: &str) -> PathBuf {
    let date = UPLOAD_DATE
        .captures(new_link)
        .map(|c| c[1].to_string())
        .unwrap_or_else(|| "new version".to_string());

    super::with_suffix(original, &format!(" (updated {date})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_new_versions_by_upload_date() {
        assert_eq!(
            updated_path(
                Path::new("s/C/Lectures/Lecture 5.pdf"),
                "https://cms.giu-uni.de/Uploads/70/64/1/GIU_64_70_1_2026-12-06T13_14_05.pdf"
            ),
            PathBuf::from("s/C/Lectures/Lecture 5 (updated 2026-12-06).pdf")
        );
        // Stored links are lowercased.
        assert_eq!(
            updated_path(Path::new("s/C/Notes/1. Introduction"), "/u/a_2026-12-06t13_14_05"),
            PathBuf::from("s/C/Notes/1. Introduction (updated 2026-12-06)")
        );
        assert_eq!(
            updated_path(Path::new("s/C/Lectures/Notes.pdf"), "https://x/y.pdf"),
            PathBuf::from("s/C/Lectures/Notes (updated new version).pdf")
        );
    }

    #[test]
    fn persists_links_between_runs() {
        let root = crate::downloader::test_dir("links");
        let file = root.join("Winter 2026").join("C").join("Lectures").join("L1.pdf");

        let mut l = Links::load(&root).unwrap();
        assert_eq!(l.get(&file), None);
        l.set(&file, "/a/1.PDF");
        l.save().unwrap();

        let mut l = Links::load(&root).unwrap();
        assert_eq!(l.get(&file), Some("/a/1.pdf"));
        // Lookups ignore case, as Windows does.
        let other_case = root.join("winter 2026/c/lectures/l1.PDF");
        assert_eq!(l.get(&other_case), Some("/a/1.pdf"));
        assert_eq!(l.paths_for("/A/1.pdf"), vec![root.join("Winter 2026/C/Lectures/L1.pdf")]);
        l.set(&file, "/a/2.pdf");
        l.save().unwrap();
        assert_eq!(Links::load(&root).unwrap().get(&file), Some("/a/2.pdf"));

        let raw = fs::read_to_string(root.join(STATE_FILE)).unwrap();
        assert_eq!(raw, "Winter 2026/C/Lectures/L1.pdf\t/a/2.pdf\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn survives_a_damaged_state_file() {
        let root = crate::downloader::test_dir("links-bad");
        fs::write(
            root.join(STATE_FILE),
            "\u{feff}C/L1.pdf\t/a/1.pdf\r\ngarbage line\n../../evil.pdf\t/a/3.pdf\nC/L2.pdf\t/a/2.pdf\n",
        )
        .unwrap();
        let mut l = Links::load(&root).unwrap();
        assert_eq!(l.get(&root.join("C/L1.pdf")), Some("/a/1.pdf"));
        assert_eq!(l.get(&root.join("C/L2.pdf")), Some("/a/2.pdf"));
        assert_eq!(l.warnings.len(), 1);
        assert!(root.join(format!("{STATE_FILE}.bak")).exists());
        // The cleaned list is written back on the next save.
        l.save().unwrap();
        assert!(!fs::read_to_string(root.join(STATE_FILE)).unwrap().contains("garbage"));

        l.retain(|p| p.ends_with("L2.pdf"));
        assert_eq!(l.get(&root.join("C/L1.pdf")), None);
        let _ = fs::remove_dir_all(&root);
    }
}
