//! Skips files a professor uploaded more than once.
//!
//! After each download the file is compared with the other files of the same course
//! that have the same size; if one is byte-for-byte identical, only one copy is kept.
//! Skipped paths are recorded in a list in the save folder so later runs don't
//! download them again.

use std::{
    collections::{HashMap, HashSet},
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

pub(crate) struct Dedup {
    save_path: PathBuf,
    skipped: HashSet<String>,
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
    pub(crate) fn load(save_path: &Path) -> Self {
        let skipped = fs::read_to_string(save_path.join(MANIFEST))
            .map(|s| {
                s.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();

        Self {
            save_path: save_path.to_path_buf(),
            skipped,
            by_size: HashMap::new(),
        }
    }

    fn key(&self, path: &Path) -> String {
        path.strip_prefix(&self.save_path)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// Was this target skipped as a duplicate on an earlier run?
    pub(crate) fn is_skipped(&self, target: &Path) -> bool {
        self.skipped.contains(&self.key(target))
    }

    /// Checks a freshly downloaded file against the other files of its course.
    pub(crate) fn check(&mut self, course_dir: &Path, new: &Path, order: usize) -> io::Result<Outcome> {
        let size = fs::metadata(new)?.len();

        if !self.by_size.contains_key(course_dir) {
            let index = index_dir(course_dir, new);
            self.by_size.insert(course_dir.to_path_buf(), index);
        }
        let sizes = self.by_size.get_mut(course_dir).expect("just inserted");
        let same_size = sizes.entry(size).or_default();

        let mut duplicate = None;
        for (i, known) in same_size.iter().enumerate() {
            if known.path != new && known.path.exists() && same_contents(&known.path, new)? {
                duplicate = Some(i);
                break;
            }
        }

        let Some(i) = duplicate else {
            if !same_size.iter().any(|k| k.path == new) {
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
            fs::remove_file(&loser.path)?;
            self.record(&loser.path)?;
            Ok(Outcome::Replaced(loser.path))
        } else {
            let kept = same_size[i].path.clone();
            fs::remove_file(new)?;
            self.record(new)?;
            Ok(Outcome::DuplicateOf(kept))
        }
    }

    fn record(&mut self, skipped: &Path) -> io::Result<()> {
        if self.skipped.insert(self.key(skipped)) {
            let mut list: Vec<&String> = self.skipped.iter().collect();
            list.sort();
            let body: String = list.into_iter().map(|l| format!("{l}\n")).collect();
            super::links::write_atomic(&self.save_path.join(MANIFEST), body.as_bytes())?;
        }
        Ok(())
    }
}

/// Sizes of every finished file already in a course folder (metadata only).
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
            } else if path != exclude && path.extension().is_none_or(|e| e != "part") {
                index.entry(meta.len()).or_default().push(Known { path, order: None });
            }
        }
    }

    index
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
        let d = std::env::temp_dir().join(format!("cmsdl-dedup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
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
        let mut d = Dedup::load(&root);
        // b (queue position 5) finishes before a (queue position 2).
        fs::write(&b, b"same bytes").unwrap();
        assert!(matches!(d.check(&course, &b, 5).unwrap(), Outcome::Kept));
        fs::write(&c, b"diff bytes").unwrap();
        assert!(matches!(d.check(&course, &c, 6).unwrap(), Outcome::Kept));
        fs::write(&a, b"same bytes").unwrap();
        assert!(matches!(d.check(&course, &a, 2).unwrap(), Outcome::Replaced(p) if p == b));

        assert!(a.exists() && !b.exists() && c.exists());
        let again = Dedup::load(&root);
        assert!(again.is_skipped(&b));
        assert!(!again.is_skipped(&a));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn never_deletes_files_from_earlier_runs() {
        let root = tmp("disk");
        let course = root.join("C");
        let old = course.join("Lectures/Notes.pdf");
        let new = course.join("Lectures/Notes (2).pdf");
        fs::write(&old, b"xyz").unwrap();

        let mut d = Dedup::load(&root);
        fs::write(&new, b"xyz").unwrap();
        assert!(matches!(d.check(&course, &new, 0).unwrap(), Outcome::DuplicateOf(p) if p == old));
        assert!(old.exists() && !new.exists());
        assert!(Dedup::load(&root).is_skipped(&new));
        let _ = fs::remove_dir_all(&root);
    }
}

