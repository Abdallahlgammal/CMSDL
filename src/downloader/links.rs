//! Remembers which CMS link each downloaded file came from.
//!
//! CMS download links contain the upload time
//! (`/Uploads/70/64/37700/GIU_64_70_37700_2026-12-06T13_14_05.pdf`), so when a
//! professor replaces a file the link changes even if the title doesn't. A changed
//! link means a new version, which is saved next to the old file as
//! `<Title> (updated <date>).<ext>`.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use regex::Regex;

pub(crate) const STATE_FILE: &str = ".cmsdl-links.tsv";

pub(crate) struct Links {
    save_path: PathBuf,
    map: HashMap<String, String>,
    dirty: bool,
}

impl Links {
    pub(crate) fn load(save_path: &Path) -> Self {
        let map = fs::read_to_string(save_path.join(STATE_FILE))
            .map(|s| {
                s.lines()
                    .filter_map(|l| l.split_once('\t'))
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        Self {
            save_path: save_path.to_path_buf(),
            map,
            dirty: false,
        }
    }

    fn key(&self, path: &Path) -> String {
        path.strip_prefix(&self.save_path)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    pub(crate) fn get(&self, path: &Path) -> Option<&str> {
        self.map.get(&self.key(path)).map(String::as_str)
    }

    pub(crate) fn set(&mut self, path: &Path, link: &str) {
        let key = self.key(path);
        if self.map.get(&key).map(String::as_str) != Some(link) {
            self.map.insert(key, link.to_string());
            self.dirty = true;
        }
    }

    pub(crate) fn save(&mut self) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let mut lines: Vec<String> = self.map.iter().map(|(k, v)| format!("{k}\t{v}\n")).collect();
        lines.sort();
        write_atomic(&self.save_path.join(STATE_FILE), lines.concat().as_bytes())?;
        self.dirty = false;
        Ok(())
    }
}

/// Writes via a temporary file so a crash mid-write can't leave a truncated file.
pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)
}

static UPLOAD_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{4}-\d{2}-\d{2})T\d{2}").expect("valid regex"));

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
        assert_eq!(
            updated_path(Path::new("s/C/Notes/1. Introduction"), "/U/a_2026-12-06T13_14_05"),
            PathBuf::from("s/C/Notes/1. Introduction (updated 2026-12-06)")
        );
        assert_eq!(
            updated_path(Path::new("s/C/Lectures/Notes.pdf"), "https://x/y.pdf"),
            PathBuf::from("s/C/Lectures/Notes (updated new version).pdf")
        );
    }

    #[test]
    fn persists_links_between_runs() {
        let root = std::env::temp_dir().join(format!("cmsdl-links-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let file = root.join("Winter 2026").join("C").join("Lectures").join("L1.pdf");

        let mut l = Links::load(&root);
        assert_eq!(l.get(&file), None);
        l.set(&file, "/a/1.pdf");
        l.save().unwrap();

        let mut l = Links::load(&root);
        assert_eq!(l.get(&file), Some("/a/1.pdf"));
        l.set(&file, "/a/2.pdf");
        l.save().unwrap();
        assert_eq!(Links::load(&root).get(&file), Some("/a/2.pdf"));

        let raw = fs::read_to_string(root.join(STATE_FILE)).unwrap();
        assert_eq!(raw, "Winter 2026/C/Lectures/L1.pdf\t/a/2.pdf\n");
        let _ = fs::remove_dir_all(&root);
    }
}
