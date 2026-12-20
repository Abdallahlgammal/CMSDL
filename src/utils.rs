use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use super::parser::Course;

/// Whether `path_str` can name a folder: no control characters, and on Windows none
/// of `< > " | ? *` and no `:` except after a drive letter.
pub fn is_valid_path(path_str: &str) -> bool {
    if path_str.chars().any(char::is_control) {
        return false;
    }
    if cfg!(windows) {
        let rest = match path_str.as_bytes() {
            [d, b':', ..] if d.is_ascii_alphabetic() => &path_str[2..],
            _ => path_str,
        };
        // "\?\" long-path prefixes are left alone.
        let rest = rest.strip_prefix(r"\?\").unwrap_or(rest);
        if rest
            .chars()
            .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*' | ':'))
        {
            return false;
        }
    }

    let path = Path::new(path_str);

    let normalized: PathBuf = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(path),
            Err(_) => return false,
        }
    };

    !normalized.as_os_str().is_empty()
}

pub trait CourseFilter {
    fn deduplicate(&self) -> Vec<Course>;
    /// The courses with these IDs, or the IDs that matched no course.
    fn find_by_ids(&self, ids: &[i32]) -> Result<Vec<Course>, Vec<i32>>;
}

impl CourseFilter for Vec<Course> {
    fn deduplicate(&self) -> Vec<Course> {
        let mut seen = HashSet::new();
        let mut unique = Vec::new();

        for c in self {
            let key = (c.title.clone(), c.code.clone(), c.course_id, c.season_id);
            if seen.insert(key) {
                unique.push(c.clone());
            }
        }

        unique
    }

    fn find_by_ids(&self, ids: &[i32]) -> Result<Vec<Course>, Vec<i32>> {
        let id_set: HashSet<i32> = ids.iter().copied().collect();

        let filtered: Vec<Course> = self
            .iter()
            .filter(|c| id_set.contains(&c.course_id))
            .cloned()
            .collect();

        let found_ids: HashSet<i32> = filtered.iter().map(|c| c.course_id).collect();
        let mut missing: Vec<i32> = id_set.difference(&found_ids).copied().collect();
        missing.sort_unstable();

        if missing.is_empty() {
            Ok(filtered)
        } else {
            Err(missing)
        }
    }
}
