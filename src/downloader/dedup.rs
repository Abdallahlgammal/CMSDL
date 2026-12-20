//! Skips files a professor uploaded more than once.
//!
//! After each download the file is compared with the other files of the same course
//! that have the same size; if one is byte-for-byte identical, only one copy is kept.
//! A file that was already there (downloaded earlier, or put there by you) always
//! wins, so only the fresh download is ever removed. Skipped paths are recorded, with
//! the file that was kept and its size and modification time, in a list in the save
//! folder so later runs don't download them again. If the kept file is deleted or
//! changed (you annotated it, say), the skipped one is downloaded again.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

pub(crate) const MANIFEST: &str = ".cmsdl-duplicates.txt";

struct Known {
    path: PathBuf,
    /// Queue position for files downloaded in this run; `None` for files that were
    /// already on disk, which always win so a re-run never deletes an existing file.
    order: Option<usize>,
}

/// What a kept file looked like when a copy of it was skipped.
#[derive(Clone, PartialEq, Debug)]
struct Fingerprint {
    size: u64,
    /// Modification time, seconds since 1970.
    modified: u64,
}

impl Fingerprint {
    fn of(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        let modified = meta
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        Some(Self {
            size: meta.len(),
            modified,
        })
    }
}

struct Skip {
    /// Relative path with `/`, in its original case.
    skipped: String,
    /// The file that was kept instead; empty for entries from older versions.
    kept: String,
    /// `None` for entries from older versions.
    fingerprint: Option<Fingerprint>,
}

pub(crate) struct Dedup {
    save_path: PathBuf,
    /// lowercased skipped path -> entry.
    skipped: BTreeMap<String, Skip>,
    /// course folder -> file size -> files of that size
    by_size: HashMap<PathBuf, HashMap<u64, Vec<Known>>>,
}

pub(crate) enum Outcome {
    Kept,
    /// The new file was a duplicate of this file and has been removed.
    DuplicateOf(PathBuf),
    /// An earlier-finished file was a duplicate of the new one and has been removed.
    Replaced(PathBuf),
}

impl Dedup {
    /// Fails if the list exists but can't be read, so it is never overwritten with an
    /// empty one (e.g. while a sync tool or antivirus holds it).
    pub(crate) fn load(save_path: &Path) -> io::Result<Self> {
        let mut skipped = BTreeMap::new();
        let file = save_path.join(MANIFEST);
        let text = match fs::read(&file) {
            Ok(raw) => Some(String::from_utf8_lossy(&raw).into_owned()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => {
                return Err(io::Error::new(
                    e.kind(),
                    format!("could not read {}: {e}", file.display()),
                ));
            }
        };
        if let Some(text) = text {
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let mut parts = line.split('\t').map(str::trim);
                let skip = parts.next().unwrap_or("").replace('\\', "/");
                let kept = parts.next().unwrap_or("").replace('\\', "/");
                let size = parts.next().and_then(|s| s.parse().ok());
                let modified = parts.next().and_then(|s| s.parse().ok());
                // Paths must stay inside the save folder.
                if skip.is_empty()
                    || !super::links::is_safe_relative(&skip)
                    || (!kept.is_empty() && !super::links::is_safe_relative(&kept))
                {
                    continue;
                }
                let fingerprint = size
                    .zip(modified)
                    .map(|(size, modified)| Fingerprint { size, modified });
                skipped.insert(
                    skip.to_lowercase(),
                    Skip {
                        skipped: skip,
                        kept,
                        fingerprint,
                    },
                );
            }
        }

        Ok(Self {
            save_path: save_path.to_path_buf(),
            skipped,
            by_size: HashMap::new(),
        })
    }

    fn rel(&self, path: &Path) -> String {
        path.strip_prefix(&self.save_path)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// Was this target skipped as a duplicate of a file that is still there,
    /// unchanged? Entries from older versions, which don't say which file was kept,
    /// don't count: the file is downloaded once more and checked again.
    pub(crate) fn is_skipped(&self, target: &Path) -> bool {
        match self.skipped.get(&self.rel(target).to_lowercase()) {
            None => false,
            Some(s) if s.kept.is_empty() => false,
            Some(s) => {
                let now = Fingerprint::of(&self.save_path.join(&s.kept));
                match (&s.fingerprint, now) {
                    (_, None) => false,
                    (None, Some(_)) => true,
                    (Some(then), Some(now)) => *then == now,
                }
            }
        }
    }

    /// Keeps the list pointing at a kept file that was moved.
    pub(crate) fn moved(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let (from, to) = (self.rel(from).to_lowercase(), self.rel(to));
        let mut changed = false;
        for s in self.skipped.values_mut() {
            if s.kept.to_lowercase() == from {
                s.kept = to.clone();
                changed = true;
            }
        }
        if changed { self.save() } else { Ok(()) }
    }

    /// A skipped name now belongs somewhere else (the course was renamed).
    pub(crate) fn rename_skipped(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let key = self.rel(from).to_lowercase();
        let Some(mut skip) = self.skipped.remove(&key) else {
            return Ok(());
        };
        skip.skipped = self.rel(to);
        self.skipped.insert(skip.skipped.to_lowercase(), skip);
        self.save()
    }

    /// Drops entries that no longer mean anything: the skipped file is there after
    /// all (downloaded again), or the kept file is gone. Saved only if changed.
    pub(crate) fn prune(&mut self) -> io::Result<()> {
        let save_path = self.save_path.clone();
        let before = self.skipped.len();
        self.skipped.retain(|_, s| {
            !save_path.join(&s.skipped).exists()
                && (s.kept.is_empty() || save_path.join(&s.kept).exists())
        });
        if self.skipped.len() == before {
            Ok(())
        } else {
            self.save()
        }
    }

    /// Checks a freshly downloaded file against the other files of its course.
    pub(crate) fn check(
        &mut self,
        course_dir: &Path,
        new: &Path,
        order: usize,
    ) -> io::Result<Outcome> {
        let size = fs::metadata(new)?.len();

        if !self.by_size.contains_key(course_dir) {
            let index = index_dir(course_dir, new);
            self.by_size.insert(course_dir.to_path_buf(), index);
        }
        let sizes = self.by_size.get_mut(course_dir).expect("just inserted");
        let same_size = sizes.entry(size).or_default();

        let mut duplicate = None;
        for (i, known) in same_size.iter().enumerate() {
            if !same_file(&known.path, new)
                && known.path.exists()
                && same_contents(&known.path, new)?
            {
                duplicate = Some(i);
                break;
            }
        }

        let Some(i) = duplicate else {
            if !same_size.iter().any(|k| same_file(&k.path, new)) {
                same_size.push(Known {
                    path: new.to_path_buf(),
                    order: Some(order),
                });
            }
            return Ok(Outcome::Kept);
        };

        let new_wins = matches!(same_size[i].order, Some(existing) if order < existing);
        if new_wins {
            let loser = std::mem::replace(
                &mut same_size[i],
                Known {
                    path: new.to_path_buf(),
                    order: Some(order),
                },
            );
            // Recorded first: if the list can't be saved, nothing is deleted (else
            // the copy would be downloaded and deleted again on every run).
            self.record(&loser.path, new)?;
            fs::remove_file(&loser.path)?;
            Ok(Outcome::Replaced(loser.path))
        } else {
            let kept = same_size[i].path.clone();
            self.record(new, &kept)?;
            fs::remove_file(new)?;
            Ok(Outcome::DuplicateOf(kept))
        }
    }

    fn record(&mut self, skipped: &Path, kept: &Path) -> io::Result<()> {
        let (skipped, kept) = (self.rel(skipped), self.rel(kept));
        if skipped.eq_ignore_ascii_case(&kept) {
            return Ok(());
        }
        let fingerprint = Fingerprint::of(&self.save_path.join(&kept));
        // Files that were skipped in favour of the one now removed follow the new one.
        let removed = skipped.to_lowercase();
        for s in self.skipped.values_mut() {
            if s.kept.to_lowercase() == removed {
                s.kept = kept.clone();
                s.fingerprint = fingerprint.clone();
            }
        }
        self.skipped.insert(
            skipped.to_lowercase(),
            Skip {
                skipped,
                kept,
                fingerprint,
            },
        );
        self.save()
    }

    fn save(&self) -> io::Result<()> {
        let body: String = self
            .skipped
            .values()
            .map(|s| match &s.fingerprint {
                Some(f) => format!("{}\t{}\t{}\t{}\n", s.skipped, s.kept, f.size, f.modified),
                None => format!("{}\t{}\n", s.skipped, s.kept),
            })
            .collect();
        super::links::write_atomic(&self.save_path.join(MANIFEST), body.as_bytes())
    }
}

/// The same file? Windows and macOS ignore case, and a folder on disk may differ in
/// case from the computed one ("lectures" vs "Lectures").
fn same_file(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
    a == b || key(a) == key(b)
}

/// Sizes of every file already in a course folder (metadata only), leaving out the
/// tool's own files.
fn index_dir(dir: &Path, exclude: &Path) -> HashMap<u64, Vec<Known>> {
    let mut index: HashMap<u64, Vec<Known>> = HashMap::new();
    let mut stack = vec![dir.to_path_buf()];

    while let Some(d) = stack.pop() {
        let Ok(entries) = fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
            } else if !same_file(&path, exclude) && !is_tool_file(&path) {
                index
                    .entry(meta.len())
                    .or_default()
                    .push(Known { path, order: None });
            }
        }
    }

    index
}

/// Unfinished downloads, `Videos.txt` and hidden state files are never duplicates.
fn is_tool_file(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    name.starts_with('.')
        || name.ends_with(super::PART_SUFFIX)
        || name.ends_with(super::links::TMP_SUFFIX)
        || name.ends_with(".part")
        || name == super::sorting::VIDEOS_FILE
        || name == super::sorting::VIDEOS_FILE_ALT
}

fn same_contents(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut fa, mut fb) = (fs::File::open(a)?, fs::File::open(b)?);
    let (mut ba, mut bb) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);

    loop {
        let na = read_full(&mut fa, &mut ba)?;
        let nb = read_full(&mut fb, &mut bb)?;
        if na != nb || ba[..na] != bb[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

fn read_full(f: &mut fs::File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = crate::downloader::test_dir(&format!("dedup-{name}"));
        fs::create_dir_all(d.join("C/Lectures")).unwrap();
        fs::create_dir_all(d.join("C/Books")).unwrap();
        d
    }

    #[test]
    fn keeps_first_in_queue_order_regardless_of_finish_order() {
        let root = tmp("order");
        let course = root.join("C");
        let a = course.join("Books/Transitions - Book Chapter.pdf");
        let b = course.join("Lectures/Using Transitions.pdf");
        let c = course.join("Lectures/Different.pdf");
        let mut d = Dedup::load(&root).unwrap();
        // b (queue position 5) finishes before a (queue position 2).
        fs::write(&b, b"same bytes").unwrap();
        assert!(matches!(d.check(&course, &b, 5).unwrap(), Outcome::Kept));
        fs::write(&c, b"diff bytes").unwrap();
        assert!(matches!(d.check(&course, &c, 6).unwrap(), Outcome::Kept));
        fs::write(&a, b"same bytes").unwrap();
        assert!(matches!(d.check(&course, &a, 2).unwrap(), Outcome::Replaced(p) if p == b));

        assert!(a.exists() && !b.exists() && c.exists());
        let again = Dedup::load(&root).unwrap();
        assert!(again.is_skipped(&b));
        assert!(!again.is_skipped(&a));

        // When the kept copy changes (you annotated it), the skipped one is wanted again.
        let manifest = fs::read_to_string(root.join(MANIFEST)).unwrap();
        let changed = manifest.replace("\t10\t", "\t11\t");
        assert_ne!(manifest, changed, "size is recorded: {manifest}");
        fs::write(root.join(MANIFEST), changed).unwrap();
        assert!(!Dedup::load(&root).unwrap().is_skipped(&b));
        fs::write(root.join(MANIFEST), manifest).unwrap();
        // An entry from an older version (no kept file) is checked again.
        fs::write(root.join(MANIFEST), "C/Lectures/Using Transitions.pdf\n").unwrap();
        assert!(!Dedup::load(&root).unwrap().is_skipped(&b));
        // An unsafe path is ignored.
        fs::write(
            root.join(MANIFEST),
            "../../x.pdf\tC/Books/Transitions - Book Chapter.pdf\n",
        )
        .unwrap();
        assert!(
            !Dedup::load(&root)
                .unwrap()
                .is_skipped(&root.join("../../x.pdf"))
        );
        d.record(&b, &a).unwrap();

        // When the kept copy is deleted, the skipped one is wanted again.
        fs::remove_file(&a).unwrap();
        assert!(!Dedup::load(&root).unwrap().is_skipped(&b));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn never_deletes_files_from_earlier_runs() {
        let root = tmp("disk");
        let course = root.join("C");
        let old = course.join("Lectures/Notes.pdf");
        let new = course.join("Lectures/Notes (2).pdf");
        fs::write(&old, b"xyz").unwrap();

        let mut d = Dedup::load(&root).unwrap();
        fs::write(&new, b"xyz").unwrap();
        assert!(matches!(d.check(&course, &new, 0).unwrap(), Outcome::DuplicateOf(p) if p == old));
        assert!(old.exists() && !new.exists());
        assert!(Dedup::load(&root).unwrap().is_skipped(&new));

        // A move of the kept file is followed.
        let moved = course.join("Books/Notes.pdf");
        fs::rename(&old, &moved).unwrap();
        d.moved(&old, &moved).unwrap();
        assert!(Dedup::load(&root).unwrap().is_skipped(&new));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn keeps_your_own_file_and_drops_the_new_copy() {
        let root = tmp("unmanaged");
        let course = root.join("C");
        let mine = course.join("Lectures/my notes.pdf");
        let new = course.join("Lectures/Lecture 1.pdf");
        fs::write(&mine, b"same").unwrap();
        fs::write(&new, b"same").unwrap();
        let mut d = Dedup::load(&root).unwrap();
        assert!(matches!(d.check(&course, &new, 0).unwrap(), Outcome::DuplicateOf(p) if p == mine));
        assert!(mine.exists() && !new.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_differing_in_case_is_not_a_duplicate_of_itself() {
        let root = tmp("case");
        let course = root.join("D");
        // On disk the folder is "lectures"; the computed path says "Lectures".
        fs::create_dir_all(course.join("lectures")).unwrap();
        let new = course.join("Lectures/L1.pdf");
        fs::write(&new, b"only copy").unwrap();
        let mut d = Dedup::load(&root).unwrap();
        assert!(matches!(d.check(&course, &new, 0).unwrap(), Outcome::Kept));
        assert!(new.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_to_run_on_an_unreadable_list() {
        let root = tmp("unreadable");
        // A folder where the list should be makes reading fail with something other
        // than "not found".
        fs::create_dir_all(root.join(MANIFEST)).unwrap();
        assert!(Dedup::load(&root).is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
