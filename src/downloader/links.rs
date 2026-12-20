//! Remembers which CMS link each downloaded file came from.
//!
//! CMS download links contain the upload time
//! (`/Uploads/70/64/37700/GIU_64_70_37700_2026-12-06T13_14_05.pdf`), so when a
//! professor replaces a file the link changes even if the title doesn't. A changed
//! link means a new version, which is saved next to the old file as
//! `<Title> (updated <date>).<ext>`. The link is also how a file is found again
//! after its folder or name changed, so it can be moved instead of downloaded again.
//!
//! Each line is `path<TAB>link<TAB>course<TAB>hash`, where `course` (`c<course
//! id>s<season id>`) says which course the file belongs to, so a file is only ever
//! moved within its own course, even when the course or semester is renamed on the
//! CMS. `hash` is only set for text notes: it is the hash of the text this tool
//! wrote, so a note you edited is recognised and left alone. Lines written by older
//! versions have no course or hash.

use std::{
    collections::{BTreeSet, HashMap},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::LazyLock,
};

use regex::Regex;

pub(crate) const STATE_FILE: &str = ".cmsdl-links.tsv";
/// Unsaved changes after which the list is written out during a run. A file saved
/// by an interrupted run that wasn't recorded yet is recognised by name next time,
/// so this only bounds how much has to be recognised that way.
const SAVE_EVERY: usize = 20;

struct Entry {
    /// Path relative to the save folder, with `/` separators, in its original case.
    rel: String,
    link: String,
    /// The course the file belongs to; `None` for lines from older versions.
    course: Option<String>,
    /// For text notes: hash of the text this tool wrote (see [`text_hash`]).
    hash: Option<String>,
}

pub(crate) struct Links {
    save_path: PathBuf,
    /// lowercased relative path -> entry. Windows and macOS ignore case in paths.
    map: HashMap<String, Entry>,
    /// link -> lowercased relative paths holding it.
    by_link: HashMap<String, BTreeSet<String>>,
    unsaved: usize,
    /// Problems found while loading, for the caller to show.
    pub(crate) warnings: Vec<String>,
    /// The list existed when it was loaded (false on the first run in a folder).
    pub(crate) existed: bool,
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
            by_link: HashMap::new(),
            unsaved: 0,
            warnings: Vec::new(),
            existed: false,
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

        links.existed = true;
        let text = String::from_utf8_lossy(&raw);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let mut bad = 0;
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let mut parts = line.split('\t');
            let (rel, link, course, hash) =
                (parts.next(), parts.next(), parts.next(), parts.next());
            match (rel, link) {
                // Paths must stay inside the save folder.
                (Some(rel), Some(link))
                    if !rel.trim().is_empty()
                        && !link.trim().is_empty()
                        && is_safe_relative(rel.trim()) =>
                {
                    let rel = rel.trim().replace('\\', "/");
                    let field = |f: Option<&str>| {
                        f.map(str::trim).filter(|c| !c.is_empty()).map(String::from)
                    };
                    links.insert(rel, normalize_link(link), field(course), field(hash));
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

    fn insert(&mut self, rel: String, link: String, course: Option<String>, hash: Option<String>) {
        let key = rel.to_lowercase();
        self.unindex(&key);
        self.by_link
            .entry(link.clone())
            .or_default()
            .insert(key.clone());
        self.map.insert(
            key,
            Entry {
                rel,
                link,
                course,
                hash,
            },
        );
    }

    fn unindex(&mut self, key: &str) {
        if let Some(old) = self.map.get(key)
            && let Some(set) = self.by_link.get_mut(&old.link)
        {
            set.remove(key);
            if set.is_empty() {
                self.by_link.remove(&old.link);
            }
        }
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

    /// The course a recorded file belongs to, if known.
    #[cfg(test)]
    pub(crate) fn course(&self, path: &Path) -> Option<&str> {
        self.map
            .get(&self.rel(path).to_lowercase())
            .and_then(|e| e.course.as_deref())
    }

    /// Records that `path` came from `link`, keeping the course already known for it.
    #[cfg(test)]
    pub(crate) fn set(&mut self, path: &Path, link: &str) {
        let course = self.course(path).map(String::from);
        self.set_in(path, link, course.as_deref());
    }

    /// Records that `path` came from `link` and belongs to `course`. A note's hash is
    /// kept while the link stays the same.
    pub(crate) fn set_in(&mut self, path: &Path, link: &str, course: Option<&str>) {
        let rel = self.rel(path);
        let link = normalize_link(link);
        let key = rel.to_lowercase();
        let course = course.map(String::from);
        let old = self.map.get(&key);
        if old.is_some_and(|e| e.rel == rel && e.link == link && e.course == course) {
            return;
        }
        let hash = old.filter(|e| e.link == link).and_then(|e| e.hash.clone());
        self.insert(rel, link, course, hash);
        self.unsaved += 1;
    }

    /// The hash of the text this tool last wrote to a note, if recorded.
    pub(crate) fn hash(&self, path: &Path) -> Option<&str> {
        self.map
            .get(&self.rel(path).to_lowercase())
            .and_then(|e| e.hash.as_deref())
    }

    /// Records the hash of the text just written to a recorded note.
    pub(crate) fn set_hash(&mut self, path: &Path, hash: &str) {
        let key = self.rel(path).to_lowercase();
        if let Some(e) = self.map.get_mut(&key)
            && e.hash.as_deref() != Some(hash)
        {
            e.hash = Some(hash.to_string());
            self.unsaved += 1;
        }
    }

    /// A recorded file moved: everything recorded about it moves along.
    pub(crate) fn rename(&mut self, from: &Path, to: &Path) {
        let key = self.rel(from).to_lowercase();
        self.unindex(&key);
        if let Some(e) = self.map.remove(&key) {
            self.insert(self.rel(to), e.link, e.course, e.hash);
            self.unsaved += 1;
        }
    }

    pub(crate) fn remove(&mut self, path: &Path) {
        let key = self.rel(path).to_lowercase();
        self.unindex(&key);
        if self.map.remove(&key).is_some() {
            self.unsaved += 1;
        }
    }

    /// Every recorded file that came from `link`, as full paths, with its course.
    pub(crate) fn holders(&self, link: &str) -> Vec<(PathBuf, Option<String>)> {
        let link = normalize_link(link);
        let Some(keys) = self.by_link.get(&link) else {
            return Vec::new();
        };
        keys.iter()
            .filter_map(|k| self.map.get(k))
            .map(|e| (self.save_path.join(&e.rel), e.course.clone()))
            .collect()
    }

    /// Every recorded file that came from `link`, as full paths.
    #[cfg(test)]
    pub(crate) fn paths_for(&self, link: &str) -> Vec<PathBuf> {
        self.holders(link).into_iter().map(|(p, _)| p).collect()
    }

    /// Forgets files that no longer exist and are not kept for another reason.
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&Path) -> bool) {
        let save_path = self.save_path.clone();
        let gone: Vec<String> = self
            .map
            .iter()
            .filter(|(_, e)| !keep(&save_path.join(&e.rel)))
            .map(|(k, _)| k.clone())
            .collect();
        for key in gone {
            self.unindex(&key);
            self.map.remove(&key);
            self.unsaved += 1;
        }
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
            .map(|e| match (&e.course, &e.hash) {
                (course, Some(hash)) => {
                    format!(
                        "{}\t{}\t{}\t{hash}\n",
                        e.rel,
                        e.link,
                        course.as_deref().unwrap_or("")
                    )
                }
                (Some(course), None) => format!("{}\t{}\t{course}\n", e.rel, e.link),
                (None, None) => format!("{}\t{}\n", e.rel, e.link),
            })
            .collect();
        lines.sort();
        write_atomic(&self.save_path.join(STATE_FILE), lines.concat().as_bytes())?;
        self.unsaved = 0;
        Ok(())
    }
}

/// A relative path that can't point outside the folder it is joined to.
pub(crate) fn is_safe_relative(rel: &str) -> bool {
    let path = Path::new(rel);
    !path.is_absolute()
        && !rel.starts_with('/')
        && !rel.starts_with('\\')
        && !rel.contains(':')
        && path
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// Added to a file's name while it is written. Specific to this tool, so leftovers
/// of a crash can be cleaned up without touching anyone else's `.tmp` files.
pub(crate) const TMP_SUFFIX: &str = ".cmsdl-tmp";

/// Hash of a note's text (64-bit FNV-1a, which stays the same across versions).
pub(crate) fn text_hash(data: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in data {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Writes via a temporary file so a crash or power cut mid-write can't leave a
/// truncated file.
pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(TMP_SUFFIX);
    let tmp = path.with_file_name(tmp_name);
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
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
            updated_path(
                Path::new("s/C/Notes/1. Introduction"),
                "/u/a_2026-12-06t13_14_05"
            ),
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
        let file = root
            .join("Winter 2026")
            .join("C")
            .join("Lectures")
            .join("L1.pdf");

        let mut l = Links::load(&root).unwrap();
        assert_eq!(l.get(&file), None);
        l.set(&file, "/a/1.PDF");
        l.save().unwrap();

        let mut l = Links::load(&root).unwrap();
        assert_eq!(l.get(&file), Some("/a/1.pdf"));
        // Lookups ignore case, as Windows does.
        let other_case = root.join("winter 2026/c/lectures/l1.PDF");
        assert_eq!(l.get(&other_case), Some("/a/1.pdf"));
        assert_eq!(
            l.paths_for("/A/1.pdf"),
            vec![root.join("Winter 2026/C/Lectures/L1.pdf")]
        );
        l.set(&file, "/a/2.pdf");
        l.save().unwrap();
        assert_eq!(Links::load(&root).unwrap().get(&file), Some("/a/2.pdf"));

        let raw = fs::read_to_string(root.join(STATE_FILE)).unwrap();
        assert_eq!(raw, "Winter 2026/C/Lectures/L1.pdf\t/a/2.pdf\n");

        // The course is stored and survives a reload; `set` keeps it.
        let mut l = Links::load(&root).unwrap();
        l.set_in(&file, "/a/2.pdf", Some("c1s70"));
        l.set(&file, "/a/3.pdf");
        l.save().unwrap();
        let l = Links::load(&root).unwrap();
        assert_eq!(l.course(&file), Some("c1s70"));
        assert_eq!(
            l.holders("/a/3.pdf"),
            vec![(file.clone(), Some("c1s70".to_string()))]
        );
        assert!(l.holders("/a/2.pdf").is_empty());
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
        assert!(l.warnings[0].contains("2 unreadable"), "{:?}", l.warnings);
        // The unsafe line is not loaded.
        assert!(l.paths_for("/a/3.pdf").is_empty());
        assert!(root.join(format!("{STATE_FILE}.bak")).exists());
        // The cleaned list is written back on the next save.
        l.save().unwrap();
        assert!(
            !fs::read_to_string(root.join(STATE_FILE))
                .unwrap()
                .contains("garbage")
        );

        l.retain(|p| p.ends_with("L2.pdf"));
        assert_eq!(l.get(&root.join("C/L1.pdf")), None);
        let _ = fs::remove_dir_all(&root);
    }
}
