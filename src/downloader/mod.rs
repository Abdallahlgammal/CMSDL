use indicatif::{MultiProgress, ProgressBar, ProgressStyle};

use curl::{
    easy::{Auth, Easy2, Handler, WriteError},
    multi::{Easy2Handle, Multi},
};

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

mod dedup;
mod links;
mod sorting;
mod traits;
use traits::{CourseContent, DownloadHandler, DownloadableItem};

mod error;

use super::{
    DEFAULT_MAX_CONCURRENCY,
    config::{Credentials, DownloadOptions},
    parser::{Content, ContentType, Course},
};

pub use traits::{Download, Summary};

/// Total tries per file before it is reported as failed.
const MAX_ATTEMPTS: u32 = 3;
/// Wait before a retry, multiplied by the number of tries so far.
const RETRY_BACKOFF: Duration = if cfg!(test) {
    Duration::from_millis(50)
} else {
    Duration::from_secs(2)
};
/// Width of the file name column in the progress display.
const NAME_WIDTH: usize = 48;
/// Held while a run uses a save folder, so two runs can't write the same files.
const LOCK_FILE: &str = ".cmsdl.lock";

/// Paths are kept under this many characters so Explorer and Office (which still
/// trip over Windows' old 260-character limit) can open every file.
const MAX_PATH_CHARS: usize = 240;
const MAX_COURSE_CHARS: usize = 60;
const MAX_FOLDER_CHARS: usize = 40;
const MAX_FILE_CHARS: usize = 100;
const MIN_FILE_CHARS: usize = 30;
/// Room kept for suffixes such as " (updated 2026-12-06) (2)".
const SUFFIX_RESERVE: usize = 26;

/// Size limit when `max_file_size` isn't set (0 there means no limit).
const DEFAULT_MAX_FILE_SIZE: usize = 2 * 1024 * 1024 * 1024;
/// Longest a single file may take, so a server that trickles data can't stall a run.
const MAX_TRANSFER_TIME: Duration = Duration::from_secs(3 * 60 * 60);
/// Present while a run is going on. Still there at the start of the next run means
/// the last one was interrupted.
const RUNNING_MARKER: &str = ".cmsdl-running";

impl Handler for DownloadHandler {
    fn header(&mut self, data: &[u8]) -> bool {
        let line = String::from_utf8_lossy(data);
        if line.starts_with("HTTP/") {
            // A new response (after a redirect or the login handshake).
            self.content_disposition = None;
            self.retry_after = None;
            self.status = line.split_whitespace().nth(1).and_then(|s| s.parse().ok());
        } else if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-disposition") {
                self.content_disposition = Some(value.to_string());
            } else if name.eq_ignore_ascii_case("retry-after") {
                self.retry_after = parse_retry_after(value, std::time::SystemTime::now());
            }
        }
        true
    }

    fn write(&mut self, data: &[u8]) -> Result<usize, WriteError> {
        // An error page is not the file: read and thrown away, never written to disk.
        if self.status.is_some_and(|s| s != 200) {
            return Ok(data.len());
        }
        let Some(file) = self.file.as_mut() else {
            return Ok(0);
        };
        if let Err(e) = file.write_all(data) {
            self.error_msg = Some(format!("could not write file: {e}"));
            // Returning fewer bytes than received makes curl abort the transfer.
            return Ok(0);
        }

        self.downloaded_size += data.len();

        if let Some(max_size) = self.max_file_size
            && self.downloaded_size > max_size
        {
            self.error_msg = Some(too_big(self.downloaded_size as f64, max_size));
            return Ok(0);
        }

        Ok(data.len())
    }

    fn progress(&mut self, dltotal: f64, dlnow: f64, _: f64, _: f64) -> bool {
        if dltotal > 0.0 {
            if let Some(max_size) = self.max_file_size
                && dltotal as usize > max_size
            {
                self.error_msg = Some(too_big(dltotal, max_size));
                return false;
            }

            if self.pb.length() != Some(dltotal as u64) {
                self.pb.set_length(dltotal as u64);
            }
            self.pb.set_position(dlnow as u64);
        } else if dlnow > 0.0 && !self.size_unknown_shown {
            // Data is arriving but the server didn't say how much.
            self.size_unknown_shown = true;
            self.pb.set_message("unknown size");
        }

        true
    }
}

/// Marks the messages of transfers stopped by the size limit.
const TOO_BIG: &str = "larger than the";

fn too_big(size: f64, max: usize) -> String {
    format!(
        "{TOO_BIG} {} limit ({} so far); raise max_file_size in config.toml to get it",
        human_size(max as f64),
        human_size(size)
    )
}

/// `1.50 MB`, `12 KB`, `300 bytes`.
fn human_size(bytes: f64) -> String {
    if bytes >= 1_048_576.0 {
        format!("{:.2} MB", bytes / 1_048_576.0)
    } else if bytes >= 1024.0 {
        format!("{:.0} KB", bytes / 1024.0)
    } else {
        format!("{bytes:.0} bytes")
    }
}

impl DownloadableItem {
    fn new(course: Course, content: Content) -> Self {
        Self {
            course,
            title: content.title,
            content_type: content.content_type,
            description: content.description,
            download_link: content.download_link,
            content_id: content.content_id,
            target: None,
            course_dir: PathBuf::new(),
            order: 0,
            url: String::new(),
            link: String::new(),
            is_update: false,
            attempts: 0,
            retry_at: None,
        }
    }

    /// `<base>/<Semester>/<CODE - Course Title>/<Category>/<Title>.<ext>`
    fn path(&self, base: &Path) -> Option<PathBuf> {
        let download_link = self.download_link.as_ref()?;

        let mut dir = course_dir(base, &self.course);
        dir.push(sanitize_component(
            &sorting::category_folder(&self.title, &self.content_type),
            MAX_FOLDER_CHARS,
        ));

        let mut ext = link_extension(download_link);
        // "data.tar.gz" keeps both parts.
        if let Some(e) = &ext
            && matches!(e.as_str(), "gz" | "bz2" | "xz")
            && link_stem(download_link)
                .to_ascii_lowercase()
                .ends_with(".tar")
        {
            ext = Some(format!("tar.{e}"));
        }
        // "Lecture 5.pdf" (or "Lecture 5.pdf.pdf") linking to a .pdf would otherwise
        // become "Lecture 5.pdf.pdf".
        let title = match &ext {
            Some(ext) => {
                let mut t = self.title.trim();
                let suffix = format!(".{ext}");
                while let Some(i) = t.len().checked_sub(suffix.len())
                    && t.is_char_boundary(i)
                    && t[i..].eq_ignore_ascii_case(&suffix)
                {
                    t = t[..i].trim_end();
                }
                t.to_string()
            }
            None => self.title.clone(),
        };
        // Source files keep their exact name ("linked_list.h", "utils.py"): code
        // refers to them by it.
        let code = ext.as_deref().is_some_and(is_code_extension);
        let title = sanitize_name(&title, file_budget(&dir, ext.as_deref()), code);
        dir.push(match ext {
            Some(ext) => format!("{title}.{ext}"),
            None => title,
        });
        Some(dir)
    }

    /// `<base>/<Semester>/<CODE - Course Title>/Descriptions/<Title>.txt`
    fn description_path(&self, base: &Path) -> PathBuf {
        let mut dir = course_dir(base, &self.course);
        dir.push(sorting::DESCRIPTIONS);
        let title = sanitize_component(&self.title, file_budget(&dir, Some("txt")));
        dir.push(format!("{title}.txt"));
        dir
    }

    /// Short label for the progress display and the summary: `CSEN303 | Lecture 5`.
    fn label(&self) -> String {
        let course = if self.course.code.is_empty() {
            &self.course.title
        } else {
            &self.course.code
        };
        // Titles can contain tabs and runs of spaces, which break the column layout.
        let title = self.title.split_whitespace().collect::<Vec<_>>().join(" ");
        format!("{course} | {title}")
    }
}

/// How long a file name in `dir` may be while keeping the whole path in bounds.
/// Windows counts UTF-16 units, and a relative save folder still sits inside the
/// current folder, so both are taken into account.
fn file_budget(dir: &Path, ext: Option<&str>) -> usize {
    let full = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let used = units(&full.to_string_lossy()) + 1 + ext.map_or(0, |e| e.len() + 1);
    MAX_PATH_CHARS
        .saturating_sub(used + SUFFIX_RESERVE)
        .clamp(MIN_FILE_CHARS, MAX_FILE_CHARS)
}

/// `<base>/<Semester>/<CODE - Course Title>`. The semester level keeps a course you
/// take again, or a new course reusing a code, apart from earlier ones.
fn course_dir(base: &Path, course: &Course) -> PathBuf {
    let season = match course.season.trim() {
        "" => format!("Season {}", course.season_id),
        season => season.to_string(),
    };
    let name = match (course.code.trim(), course.title.trim()) {
        ("", "") => format!("Course {}", course.course_id),
        ("", title) => title.to_string(),
        (code, "") => code.to_string(),
        (code, title) => format!("{code} - {title}"),
    };
    base.join(sanitize_component(&season, MAX_FOLDER_CHARS))
        .join(sanitize_component(&name, MAX_COURSE_CHARS))
}

/// Extension of the file a CMS download link points at, ignoring any query string.
fn link_extension(link: &str) -> Option<String> {
    let file = link_stem(link);
    let (_, ext) = file.rsplit_once('.')?;
    is_extension(ext).then(|| ext.to_ascii_lowercase())
}

/// The file name at the end of a link, without query or fragment.
fn link_stem(link: &str) -> &str {
    let path = link.trim().split(['?', '#']).next().unwrap_or("");
    path.rsplit(['/', '\\']).next().unwrap_or("")
}

/// A short alphanumeric tail that starts with a letter ("pdf", "mp4"), or one of the
/// few real extensions that don't. "Notes 3.1", "Week 3.5a" and "Fig.1b" have none.
fn is_extension(ext: &str) -> bool {
    (1..=10).contains(&ext.len())
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
        && (ext.starts_with(|c: char| c.is_ascii_alphabetic())
            || matches!(ext.to_ascii_lowercase().as_str(), "7z" | "3gp" | "3g2"))
}

/// Length as Windows counts it (UTF-16 units: an emoji counts twice).
fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Invisible formatting characters (zero-width spaces and text-direction marks).
/// They make names that look the same differ, and a right-to-left override can
/// disguise an extension (U+202E followed by "fdp.exe" shows as "exe.pdf"). Joiners
/// (U+200C, U+200D) stay: Persian words and emoji need them.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}')
}

/// Source code: such files keep their exact name, since code refers to them by it.
fn is_code_extension(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "py" | "ipynb"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "cc"
            | "java"
            | "js"
            | "ts"
            | "m"
            | "r"
            | "sql"
            | "cs"
            | "go"
            | "rs"
            | "kt"
            | "swift"
            | "sh"
            | "asm"
            | "s"
            | "v"
            | "sv"
            | "vhd"
            | "vhdl"
            | "mat"
            | "pl"
            | "pro"
            | "hs"
            | "ml"
            | "lisp"
            | "scm"
            | "rkt"
            | "ino"
            | "php"
            | "rb"
            | "lua"
            | "jl"
            | "dart"
            | "scala"
            | "f90"
            | "f"
    )
}

/// "my_script.py" is a code file.
fn looks_like_code_file(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| is_code_extension(ext))
}

/// Shortens `name` to at most `max` UTF-16 units. The end is kept as well as the
/// start ("Analysis … Part 2"), since that is often what tells two names apart.
fn shorten(name: &str, max: usize) -> String {
    if units(name) <= max {
        return name.to_string();
    }
    const GAP: &str = " … ";
    let take_units = |chars: &mut dyn Iterator<Item = char>, budget: usize| {
        let mut out = String::new();
        for c in chars {
            if units(&out) + c.len_utf16() > budget {
                break;
            }
            out.push(c);
        }
        out
    };
    let room = max.saturating_sub(units(GAP));
    let tail_budget = room / 3;
    let head_budget = room - tail_budget;
    let mut head = take_units(&mut name.chars(), head_budget);
    if let Some(i) = head
        .rfind(' ')
        .filter(|&i| units(&head[..i]) > head_budget / 2)
    {
        head.truncate(i);
    }
    let mut tail: String = take_units(&mut name.chars().rev(), tail_budget)
        .chars()
        .rev()
        .collect();
    if let Some(i) = tail
        .find(' ')
        .filter(|&i| units(&tail[i..]) > tail_budget / 2)
    {
        tail = tail[i + 1..].to_string();
    }
    let joined = format!("{}{GAP}{}", head.trim_end(), tail.trim_start());
    // Very small budgets: just cut.
    if units(&joined) > max || tail.trim().is_empty() {
        return take_units(&mut name.chars(), max);
    }
    joined
}

/// Make a string safe to use as a single file or folder name on Windows, macOS and
/// Linux, at most `max_chars` characters long.
pub(crate) fn sanitize_component(name: &str, max_chars: usize) -> String {
    sanitize_name(name, max_chars, looks_like_code_file(name.trim()))
}

/// [`sanitize_component`]; `code` keeps underscores and the original capitalisation
/// (the name of a source file).
fn sanitize_name(name: &str, max_chars: usize, code: bool) -> String {
    let mut cleaned = String::with_capacity(name.len());
    let keep_underscores = code;
    for c in name.chars() {
        match c {
            c if is_invisible(c) => {}
            '_' if keep_underscores => cleaned.push('_'),
            ':' => cleaned.push_str(" - "),
            '/' | '\\' | '|' => cleaned.push('-'),
            '"' => cleaned.push('\''),
            '?' | '*' => {}
            '<' | '>' => cleaned.push(' '),
            // Underscores are used as word separators in CMS titles ("Students_update").
            '_' => cleaned.push(' '),
            c if c.is_control() => cleaned.push(' '),
            c => cleaned.push(c),
        }
    }
    let mut cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");

    cleaned = shorten(&cleaned, max_chars);

    // Drop dangling separators ("Group-Report-") and trailing dots/spaces Windows
    // rejects. A leading dot is kept when it is part of a word (".NET Basics").
    let mut cleaned = cleaned.trim_end_matches(['-', ' ', '.', ',', ';']);
    loop {
        let trimmed = cleaned.trim_start_matches(['-', ' ']);
        let trimmed = match trimmed.strip_prefix('.') {
            // "..secret" would still be a hidden ".secret" on macOS and Linux.
            Some(rest) if rest.starts_with('.') => rest.trim_start_matches('.'),
            Some(rest) if !rest.starts_with(|c: char| c.is_alphanumeric()) => rest,
            _ => trimmed,
        };
        if trimmed.len() == cleaned.len() {
            break;
        }
        cleaned = trimmed;
    }
    let cleaned = cleaned.to_string();

    // "composites" -> "Composites", but "iPhone notes", "eBook" and "x86 basics" stay
    // as they are.
    let first_word = cleaned.split(' ').next().unwrap_or("");
    let cleaned = if !code
        && first_word.starts_with(|c: char| c.is_ascii_lowercase())
        && first_word.chars().all(char::is_lowercase)
    {
        let mut chars = cleaned.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => cleaned,
        }
    } else {
        cleaned
    };

    const RESERVED: [&str; 32] = [
        "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8",
        "LPT9", "CONIN$", "CONOUT$", "COM¹", "COM²", "COM³", "LPT¹", "LPT²", "LPT³",
    ];
    let stem = cleaned
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();

    if cleaned.is_empty() {
        "untitled".to_string()
    } else if RESERVED.contains(&stem.as_str()) {
        shorten(&format!("_{cleaned}"), max_chars)
    } else {
        cleaned
    }
}

/// Splits a file name into stem and extension, only treating a short alphanumeric tail
/// with a letter in it as an extension: "1. Introduction" and "Notes 3.1" have none,
/// "Lecture 5.pdf" has "pdf".
pub(crate) fn split_name(path: &Path) -> (String, Option<String>) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    for double in [".tar.gz", ".tar.bz2", ".tar.xz"] {
        if lower.ends_with(double) && name.len() > double.len() {
            let i = name.len() - double.len();
            return (name[..i].to_string(), Some(name[i + 1..].to_string()));
        }
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && is_extension(ext) => {
            (stem.to_string(), Some(ext.to_string()))
        }
        _ => (name, None),
    }
}

/// `path` with `suffix` added to the stem: `Notes.pdf` + " (2)" -> `Notes (2).pdf`.
pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let (stem, ext) = split_name(path);
    match ext {
        Some(ext) => path.with_file_name(format!("{stem}{suffix}.{ext}")),
        None => path.with_file_name(format!("{stem}{suffix}")),
    }
}

/// Paths are compared ignoring case, as Windows does: "Lab report A" and
/// "Lab Report A" would otherwise overwrite each other.
fn path_key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.parent(), b.parent()) {
        (Some(a), Some(b)) => path_key(a) == path_key(b),
        _ => false,
    }
}

/// Give items that would land on the same path a " (2)", " (3)"... suffix.
fn disambiguate(path: PathBuf, taken: &mut HashSet<String>) -> PathBuf {
    if taken.insert(path_key(&path)) {
        return path;
    }

    for n in 2.. {
        let candidate = with_suffix(&path, &format!(" ({n})"));
        if taken.insert(path_key(&candidate)) {
            return candidate;
        }
    }
    unreachable!()
}

/// The work a run has to do, worked out before anything is downloaded.
#[derive(Default)]
struct Plan {
    queue: VecDeque<DownloadableItem>,
    up_to_date: usize,
    /// The same upload listed more than once in a course.
    duplicates: usize,
    /// Files already downloaded that now belong somewhere else (from, to).
    moves: Vec<(PathBuf, PathBuf)>,
    /// Text of CMS items, saved as `.txt` files.
    descriptions: Vec<TextFile>,
    /// course folder -> (title, absolute link) of each video, for `Videos.txt`.
    videos: BTreeMap<PathBuf, Vec<(String, String)>>,
    /// Files whose full path is too long for many Windows programs.
    long_paths: usize,
    /// Every name given out (lowercased), so a file renamed after it downloads
    /// (see `served_name`) never takes another item's name.
    taken: HashSet<String>,
    /// The folder of every course on the CMS now (lowercased).
    course_dirs: HashSet<String>,
    /// Names of skipped duplicates that belong in another folder now (from, to).
    skip_moves: Vec<(PathBuf, PathBuf)>,
}

/// Paths longer than this can't be opened by Explorer, Office and most programs.
const WINDOWS_PATH_LIMIT: usize = 259;

/// The text of a CMS item, to be saved in the course's `Descriptions` folder.
struct TextFile {
    path: PathBuf,
    text: String,
    /// Link-list key (see `text_key`), so the file is found again next run.
    key: String,
    course: String,
}

/// `adopt`: a file already at a new item's name, that the link list doesn't know,
/// is taken to be that item (true after an interrupted run, which may not have
/// recorded its last files, or on the first run in a folder). Otherwise such a file
/// is yours and the item gets another name.
fn plan_downloads(
    content: &CourseContent,
    save_path: &Path,
    origin: &str,
    dedup: &dedup::Dedup,
    links: &mut links::Links,
    adopt: bool,
) -> Plan {
    let mut items: Vec<DownloadableItem> = content
        .iter()
        .flat_map(|(course, contents)| {
            contents.iter().map(move |c| {
                let mut item = DownloadableItem::new(course.clone(), c.clone());
                if let Some(l) = &item.download_link {
                    item.url = absolute_url(origin, l);
                    item.link = link_id(&item.url);
                }
                item
            })
        })
        .collect();

    // Sort so the output and the "(2)" suffixes are stable from run to run.
    items.sort_by(|a, b| {
        let key = |i: &DownloadableItem| {
            (
                i.course.code.clone(),
                i.course.title.clone(),
                i.course.season_id,
                i.content_type.clone(),
                i.title.clone(),
                i.link.clone(),
            )
        };
        key(a).cmp(&key(b))
    });

    // Links of everything currently on the CMS, per course; a file holding one of
    // these is another item's current file, not an old version of this one.
    let current: HashSet<String> = items
        .iter()
        .filter(|i| i.content_type != ContentType::VoD && !i.link.is_empty())
        .map(|i| format!("{}\t{}", course_key(&i.course), i.link))
        .collect();

    let mut plan = Plan::default();
    let mut taken = HashSet::new();
    // Notes already given a file in this run: two notes never share one.
    let mut used_notes: HashSet<String> = HashSet::new();
    // (course, link) -> whether it was queued in this run. Per course: a file two
    // courses share is saved in both.
    let mut seen: HashMap<String, bool> = HashMap::new();
    let present = |p: &Path| p.exists() || dedup.is_skipped(p);

    for (order, mut item) in items.into_iter().enumerate() {
        let course_dir = course_dir(save_path, &item.course);
        let course = course_key(&item.course);
        plan.course_dirs.insert(path_key(&course_dir));

        if item.content_type == ContentType::VoD || is_video_site(&item.url) {
            if item.download_link.is_some() {
                plan.videos
                    .entry(course_dir)
                    .or_default()
                    .push((item.title.clone(), item.url.clone()));
            }
            continue;
        }

        if let Some(text) = item.description.as_deref().map(str::trim)
            && !text.is_empty()
            && text != item.title.trim()
        {
            let key = text_key(&item);
            let legacy = legacy_text_key(&item);
            let wanted = item.description_path(save_path);
            // The same item's note from an earlier run, unless another note of this
            // run already has that file.
            let recorded = [&key, &legacy].into_iter().find_map(|k| {
                links
                    .holders(k)
                    .into_iter()
                    .find(|(p, c)| {
                        c.as_deref() == Some(course.as_str())
                            && p.exists()
                            && !used_notes.contains(&path_key(p))
                    })
                    .map(|(p, _)| p)
            });
            let path = match recorded {
                // Keeps its name.
                Some(p) if same_dir(&p, &wanted) => {
                    taken.insert(path_key(&p));
                    p
                }
                // The course or semester was renamed: the note moves with the files.
                Some(p) => {
                    let base = wanted.with_file_name(p.file_name().unwrap_or_default());
                    let mut dest = disambiguate(base.clone(), &mut taken);
                    while dest.exists() {
                        dest = disambiguate(base.clone(), &mut taken);
                    }
                    plan.moves.push((p, dest.clone()));
                    dest
                }
                None => {
                    let mut path = disambiguate(wanted.clone(), &mut taken);
                    // A file there that this tool didn't write for this item is yours
                    // (or another item's): leave it alone.
                    while path.exists()
                        && links.get(&path) != Some(key.as_str())
                        && links.get(&path) != Some(legacy.as_str())
                        && fs::read_to_string(&path).ok().as_deref() != Some(text)
                    {
                        path = disambiguate(wanted.clone(), &mut taken);
                    }
                    path
                }
            };
            used_notes.insert(path_key(&path));
            plan.descriptions.push(TextFile {
                path,
                text: text.to_string(),
                key,
                course: course.clone(),
            });
        }

        let Some(target) = item.path(save_path) else {
            continue;
        };
        let full = std::path::absolute(&target).unwrap_or_else(|_| target.clone());
        if units(&full.to_string_lossy()) + SUFFIX_RESERVE > WINDOWS_PATH_LIMIT {
            plan.long_paths += 1;
        }
        item.course_dir = course_dir;
        item.order = order;
        let link = item.link.clone();
        let seen_key = format!("{course}\t{link}");

        if let Some(&queued) = seen.get(&seen_key) {
            // The same upload listed twice: one copy is enough.
            if queued {
                plan.duplicates += 1;
            } else {
                plan.up_to_date += 1;
            }
            continue;
        }

        // 1. This upload was downloaded for this course before; it may have to move.
        // Only the course's own files count, so a file is never pulled out of
        // another course (or another semester of the same course).
        let holders: Vec<PathBuf> = links
            .holders(&link)
            .into_iter()
            .filter(|(p, c)| match c {
                Some(c) => *c == course,
                None => legacy_holder_matches(p, &item.course_dir, &item.course),
            })
            .map(|(p, _)| p)
            .filter(|p| present(p))
            .collect();
        if !holders.is_empty() {
            seen.insert(seen_key, false);
            if let Some(p) = holders.iter().find(|p| same_dir(p, &target)) {
                taken.insert(path_key(p));
                links.set_in(p, &link, Some(&course));
                plan.up_to_date += 1;
            } else if let Some(p) = holders.iter().find(|p| p.exists()) {
                links.set_in(p, &link, Some(&course));
                // The sorting rules or the course name changed: move the file (keeping
                // its name, which may carry an "(updated …)" suffix).
                let base = target.with_file_name(p.file_name().unwrap_or_default());
                let mut dest = disambiguate(base.clone(), &mut taken);
                while present(&dest) {
                    dest = disambiguate(base.clone(), &mut taken);
                }
                plan.moves.push((p.clone(), dest));
            } else {
                // Only remembered as a skipped duplicate of a file that is still there;
                // the name follows the course if it was renamed.
                if let Some(p) = holders.first() {
                    let dest = target.with_file_name(p.file_name().unwrap_or_default());
                    if !same_dir(p, &dest) {
                        plan.skip_moves.push((p.clone(), dest));
                    }
                }
                plan.up_to_date += 1;
            }
            continue;
        }

        // 2. A new upload: find a free name for it.
        let mut candidate = disambiguate(target.clone(), &mut taken);
        let mut base = target.clone();
        let mut is_update = false;
        loop {
            if !present(&candidate) {
                item.is_update = is_update;
                item.target = Some(candidate);
                plan.queue.push_back(item);
                seen.insert(seen_key, true);
                break;
            }
            match links.get(&candidate) {
                None if candidate.exists() && adopt => {
                    // Downloaded before links were tracked, or by a run that was
                    // interrupted before it could record it: assume it's current.
                    links.set_in(&candidate, &link, Some(&course));
                    plan.up_to_date += 1;
                    seen.insert(seen_key, false);
                    break;
                }
                // A file of yours, or only the name of a skipped duplicate: try the
                // next name.
                None => {}
                Some(old) if !is_update && !current.contains(&format!("{course}\t{old}")) => {
                    // Same title, new upload: keep the old file and add the new
                    // version next to it.
                    is_update = true;
                    base = links::updated_path(&candidate, &link);
                }
                // Another item's current file, or a name already holding a different
                // version: try the next name.
                _ => {}
            }
            candidate = disambiguate(base.clone(), &mut taken);
        }
    }

    plan.taken = taken;
    plan
}

/// `"<save>/<semester>/"` of a course folder, lowercased, for prefix checks.
fn item_season_key(course_dir: &Path) -> String {
    let season = course_dir.parent().unwrap_or(course_dir);
    format!("{}/", path_key(season).trim_end_matches('/'))
}

/// Moves files whose folder or name changed, and removes folders left empty.
fn execute_moves(
    moves: &[(PathBuf, PathBuf)],
    save_path: &Path,
    links: &mut links::Links,
    dedup: &mut dedup::Dedup,
    summary: &mut Summary,
) {
    let mut emptied = BTreeSet::new();
    for (from, to) in moves {
        // Planned not to, but something may have appeared there since.
        if to.exists() {
            summary.warnings.push(format!(
                "did not move {} to {}: a file with that name is already there",
                from.display(),
                to.display()
            ));
            continue;
        }
        let result = to
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| rename_with_retry(from, to));
        if let Err(e) = result {
            summary.warnings.push(format!(
                "could not move {} to {}: {e}",
                from.display(),
                to.display()
            ));
            continue;
        }
        if links.get(from).is_some() {
            links.rename(from, to);
            if let Err(e) = links.save_if_due() {
                summary
                    .warnings
                    .push(format!("could not save the link list: {e}"));
            }
        }
        if let Err(e) = dedup.moved(from, to) {
            summary
                .warnings
                .push(format!("could not update the duplicate list: {e}"));
        }
        summary.moved += 1;
        if let Some(dir) = from.parent() {
            emptied.insert(dir.to_path_buf());
        }
    }

    remove_empty_dirs(emptied, save_path);
}

/// Removes these folders if empty, and then their parents if that left them empty,
/// never going above `save_path`.
fn remove_empty_dirs(dirs: BTreeSet<PathBuf>, save_path: &Path) {
    // Deepest first, so a folder emptied by removing its subfolder goes too.
    for dir in dirs.into_iter().rev() {
        let mut dir = dir.as_path();
        while dir != save_path && dir.starts_with(save_path) && fs::remove_dir(dir).is_ok() {
            match dir.parent() {
                Some(parent) => dir = parent,
                None => break,
            }
        }
    }
}

/// `<save>/<semester>/<course>` of a path inside the save folder.
fn course_dir_of(path: &Path, save_path: &Path) -> Option<PathBuf> {
    let rel = path.strip_prefix(save_path).ok()?;
    let mut parts = rel.components();
    let (season, course) = (parts.next()?, parts.next()?);
    // A file directly in the semester folder has no course folder.
    parts.next()?;
    Some(save_path.join(season).join(course))
}

/// After files moved out of a course's old folder (the course or semester was
/// renamed on the CMS), the video list this tool wrote there is removed, and the
/// folder too once it is empty. Folders of courses still on the CMS are kept.
fn clean_old_course_dirs(
    moves: &[(PathBuf, PathBuf)],
    save_path: &Path,
    current: &HashSet<String>,
) {
    let mut old_dirs = BTreeSet::new();
    for (from, to) in moves {
        if let (Some(old), Some(new)) =
            (course_dir_of(from, save_path), course_dir_of(to, save_path))
            && path_key(&old) != path_key(&new)
            && !current.contains(&path_key(&old))
            && !from.exists()
        {
            old_dirs.insert(old);
        }
    }
    for dir in &old_dirs {
        for name in [sorting::VIDEOS_FILE, sorting::VIDEOS_FILE_ALT] {
            let path = dir.join(name);
            if fs::read_to_string(&path).is_ok_and(|t| t.starts_with(VIDEOS_HEADER)) {
                let _ = fs::remove_file(&path);
            }
        }
    }
    remove_empty_dirs(old_dirs, save_path);
}

/// Saves the text of CMS items, rewriting a file only when the text changed. A note
/// you edited since this tool wrote it is left alone; the CMS text goes next to it
/// as "<name> (CMS).txt".
fn write_descriptions(descriptions: &[TextFile], links: &mut links::Links, summary: &mut Summary) {
    for TextFile {
        path,
        text,
        key,
        course,
    } in descriptions
    {
        let hash = links::text_hash(text.as_bytes());
        let mut path = path.clone();
        let old = fs::read(&path).ok();
        if let Some(old) = &old
            && links.get(&path).is_some()
            && links
                .hash(&path)
                .is_some_and(|h| h != links::text_hash(old))
        {
            links.remove(&path);
            path = with_suffix(&path, " (CMS)");
        }
        if fs::read(&path).is_ok_and(|old| old == text.as_bytes()) {
            links.set_in(&path, key, Some(course));
            links.set_hash(&path, &hash);
            continue;
        }
        let result = links::write_atomic(&path, text.as_bytes());
        match result {
            Ok(()) => {
                links.set_in(&path, key, Some(course));
                links.set_hash(&path, &hash);
                summary.descriptions += 1;
            }
            Err(e) => summary.failed.push((
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                format!("could not save text: {e}"),
            )),
        }
    }
}

const VIDEOS_HEADER: &str = "Videos for this course";

/// Writes `Videos.txt` in each course folder listing the course's video links
/// (videos are not downloaded). Returns (videos listed, files written); a file that
/// can't be written is reported in `warnings` and the other courses go on.
fn write_video_lists(
    videos: &BTreeMap<PathBuf, Vec<(String, String)>>,
    warnings: &mut Vec<String>,
) -> (usize, usize) {
    let (mut listed, mut written) = (0, 0);
    for (dir, list) in videos {
        let mut body = format!(
            "{VIDEOS_HEADER} (open the links in a browser while logged in to the CMS):\r\n\r\n"
        );
        for (title, link) in list {
            body.push_str(&format!("{title}\r\n{link}\r\n\r\n"));
        }
        // A Videos.txt you wrote yourself is left alone, and so is a
        // "Videos (CMS).txt" of yours.
        let ours = |p: &Path| fs::read_to_string(p).map_or(true, |o| o.starts_with(VIDEOS_HEADER));
        let Some(path) = [sorting::VIDEOS_FILE, sorting::VIDEOS_FILE_ALT]
            .into_iter()
            .map(|name| dir.join(name))
            .find(|p| ours(p))
        else {
            warnings.push(format!(
                "did not write the video list in {}: {} and {} there are your own files",
                dir.display(),
                sorting::VIDEOS_FILE,
                sorting::VIDEOS_FILE_ALT
            ));
            continue;
        };
        listed += list.len();
        if fs::read_to_string(&path).ok().as_deref() != Some(body.as_str()) {
            match links::write_atomic(&path, body.as_bytes()) {
                Ok(()) => written += 1,
                Err(e) => warnings.push(format!("could not write {}: {e}", path.display())),
            }
        }
    }
    (listed, written)
}

/// What identifies an upload: the link without scheme and host (so a change of CMS
/// address doesn't make every file look updated), ignoring case.
fn link_id(url: &str) -> String {
    let path = match url.split_once("://") {
        Some((_, rest)) => match rest.find('/') {
            Some(i) => &rest[i..],
            None => "/",
        },
        None => url,
    };
    let path = path.split('#').next().unwrap_or(path);
    // A link to a file (".../GIU_..._2026-12-06T13_14_05.pdf") is identified by its
    // path; a query string there would only be cache-busting. Download scripts
    // ("dl.aspx?id=5") need theirs.
    let path = match path.split_once('?') {
        Some((file, _)) if link_extension(file).is_some() && !is_script_link(path) => file,
        _ => path,
    };
    links::normalize_link(&path.replace(' ', "%20"))
}

/// Does `url` point at the CMS itself (same scheme, host and port)? Your login is
/// only ever sent there.
fn same_origin(url: &str, origin: &str) -> bool {
    fn authority(u: &str) -> Option<(String, String)> {
        let (scheme, rest) = u.trim().split_once("://")?;
        let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
        let scheme = scheme.to_ascii_lowercase();
        let host = match (scheme.as_str(), host.rsplit_once(':')) {
            ("https", Some((h, "443"))) | ("http", Some((h, "80"))) => h.to_string(),
            _ => host,
        };
        Some((scheme, host))
    }
    match (authority(url), authority(origin)) {
        (Some(a), Some(b)) => a == b && !a.1.contains('@'),
        _ => false,
    }
}

/// Origin (scheme + host) that relative CMS links are resolved against.
fn cms_origin() -> String {
    crate::client::base_url().trim_end_matches('/').to_string()
}

/// Turn the `href` of a CMS download button into an absolute URL.
fn absolute_url(origin: &str, link: &str) -> String {
    let origin = origin.trim_end_matches('/');
    let link = link.trim();
    let lower = link.to_ascii_lowercase();
    // Scheme and host of the CMS, without any path.
    let site = match origin.split_once("://") {
        Some((scheme, rest)) => format!("{scheme}://{}", rest.split('/').next().unwrap_or("")),
        None => origin.to_string(),
    };
    if lower.starts_with("http://") {
        // A plain-http link to the CMS itself is fetched over https like the rest, so
        // it gets the login (which is never sent unencrypted).
        let secure = format!("https://{}", &link["http://".len()..]);
        if origin.to_ascii_lowercase().starts_with("https://") && same_origin(&secure, origin) {
            secure
        } else {
            link.to_string()
        }
    } else if lower.starts_with("https://") {
        link.to_string()
    } else if link.starts_with("//") {
        // Protocol-relative: same scheme as the CMS.
        let scheme = origin.split_once("://").map_or("https", |(s, _)| s);
        format!("{scheme}:{link}")
    } else if link.starts_with('/') {
        format!("{site}{link}")
    } else {
        // Relative to the course page, which lives under /apps/student/.
        format!("{origin}/apps/student/{}", link.trim_start_matches("./"))
    }
}

/// Added to the name of a file while it downloads. Specific to this tool, so the
/// clean-up at the start of a run never touches anyone else's `.part` files (a
/// browser's, in a Downloads folder).
pub(crate) const PART_SUFFIX: &str = ".cmsdl-part";

fn part_path(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(PART_SUFFIX);
    target.with_file_name(name)
}

/// Which course a file belongs to, for the link list: stays the same when the
/// course or the semester is renamed on the CMS.
fn course_key(course: &Course) -> String {
    format!("c{}s{}", course.course_id, course.season_id)
}

/// The link-list key for an item's text note: the CMS's number for the item, so two
/// notes with the same title (or the same file listed twice) stay apart.
fn text_key(item: &DownloadableItem) -> String {
    match item.content_id {
        Some(id) => format!("text:id:{id}"),
        None => legacy_text_key(item),
    }
}

/// The key notes had before items' numbers were used (and still have without one).
fn legacy_text_key(item: &DownloadableItem) -> String {
    let what = if item.link.is_empty() {
        item.title.trim().to_lowercase()
    } else {
        item.link.clone()
    };
    links::normalize_link(&format!("text:{what}"))
}

/// A recorded file from before the link list stored courses: it counts for this
/// item if it is in the same semester and in this course's folder (or a folder
/// with the same course code, the course having been renamed).
fn legacy_holder_matches(holder: &Path, course_dir: &Path, course: &Course) -> bool {
    let season = item_season_key(course_dir);
    let key = path_key(holder);
    let Some(rest) = key.strip_prefix(&season) else {
        return false;
    };
    let folder = rest.split('/').next().unwrap_or_default();
    let own = path_key(course_dir);
    let own = own.rsplit('/').next().unwrap_or_default();
    let code = sanitize_component(course.code.trim(), MAX_COURSE_CHARS).to_lowercase();
    folder == own || (!course.code.trim().is_empty() && folder.starts_with(&format!("{code} - ")))
}

/// `[0007] CSEN303 | Lecture 5 - Database        ` (cut with "…" when too long).
fn progress_prefix(token: usize, label: &str) -> String {
    let len = label.chars().count();
    let name = if len > NAME_WIDTH {
        let cut: String = label.chars().take(NAME_WIDTH - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        label.to_string()
    };
    let pad = NAME_WIDTH.saturating_sub(name.chars().count());
    format!("[{token:04}] {name}{}", " ".repeat(pad))
}

/// Network failures worth trying again (as opposed to e.g. a bad URL).
fn is_transient(e: &curl::Error) -> bool {
    e.is_couldnt_resolve_host()
        || e.is_couldnt_connect()
        || e.is_operation_timedout()
        || e.is_partial_file()
        || e.is_got_nothing()
        || e.is_send_error()
        || e.is_recv_error()
        || e.is_ssl_connect_error()
        || e.is_http2_error()
        || e.is_http2_stream_error()
}

/// Should a failed transfer be tried again?
fn is_retryable(transient_error: bool, aborted_on_purpose: bool, http_status: u32) -> bool {
    if aborted_on_purpose {
        return false;
    }
    transient_error || matches!(http_status, 408 | 429 | 500..=599)
}

/// A failure that trying again can't fix (file removed, too big): reported, but it
/// doesn't make the run count as failed.
fn is_permanent(status: u32, too_big: bool) -> bool {
    too_big || matches!(status, 404 | 410)
}

/// Most files downloaded at the same time, whatever the config says.
const MAX_CONCURRENCY: usize = 8;

/// After this many 401 answers in a row the login is taken to have stopped working.
const MAX_401_IN_A_ROW: usize = 3;

/// Ends a progress bar, leaving one line with the result.
fn finish_bar(pb: &ProgressBar, msg: impl AsRef<str>) {
    let line = format!("{} {}", pb.prefix(), msg.as_ref());
    if pb.is_hidden() {
        // Not a terminal (a log file): the bars aren't drawn, print the line itself.
        eprintln!("{}", line.trim_end());
    } else {
        pb.println(line);
    }
    pb.finish_and_clear();
}

/// Deletes unfinished downloads left by a run that was interrupted (the folder is
/// locked, so none of them belongs to a running download). Only this tool's own
/// [`PART_SUFFIX`] files are touched.
fn remove_stale_parts(dir: &Path) -> usize {
    let mut removed = 0;
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(t) if t.is_dir() => removed += remove_stale_parts(&path),
            Ok(t)
                if t.is_file()
                    && (path.to_string_lossy().ends_with(PART_SUFFIX)
                        || path.to_string_lossy().ends_with(links::TMP_SUFFIX))
                    && fs::remove_file(&path).is_ok() =>
            {
                removed += 1;
            }
            _ => {}
        }
    }
    removed
}

fn describe_status(status: u32) -> String {
    match status {
        401 => "the CMS refused access to this file (HTTP 401)".to_string(),
        403 => "access denied by the CMS (HTTP 403)".to_string(),
        404 | 410 => {
            format!("no longer on the CMS (HTTP {status}); the professor may have removed it")
        }
        s => format!("the CMS answered HTTP {s}"),
    }
}

/// Starts the next item whose retry time (if any) has come.
/// Returns `false` when nothing could be started right now.
#[allow(clippy::too_many_arguments)]
fn start_next_download(
    multi: &mut Multi,
    queue: &mut VecDeque<DownloadableItem>,
    handles: &mut HashMap<usize, Easy2Handle<DownloadHandler>>,
    token: &mut usize,
    options: &DownloadOptions,
    credentials: &Credentials,
    origin: &str,
    mp: &MultiProgress,
    style: &ProgressStyle,
    summary: &mut Summary,
) -> bool {
    let now = Instant::now();

    for _ in 0..queue.len() {
        let Some(item) = queue.pop_front() else {
            break;
        };

        if item.retry_at.is_some_and(|t| t > now) {
            queue.push_back(item);
            continue;
        }

        let label = item.label();
        let Some(target) = item.target.clone() else {
            summary
                .failed
                .push((label, "no file name could be worked out".to_string()));
            continue;
        };

        if let Some(parent) = target.parent()
            && let Err(e) = fs::create_dir_all(parent)
        {
            summary
                .failed
                .push((label, format!("could not create folder: {e}")));
            continue;
        }

        let part = part_path(&target);
        let file = match File::create(&part) {
            Ok(f) => f,
            Err(e) => {
                summary
                    .failed
                    .push((label, format!("could not create file: {e}")));
                continue;
            }
        };

        let pb = mp.add(ProgressBar::no_length());
        pb.set_style(style.clone());
        pb.set_prefix(progress_prefix(*token, &label));
        if item.attempts > 0 {
            pb.set_message(format!("retry {}/{}", item.attempts + 1, MAX_ATTEMPTS));
        }

        let url = item.url.clone();
        let mut easy = Easy2::new(DownloadHandler {
            file: Some(file),
            part_path: part.clone(),
            pb,
            size_unknown_shown: false,
            downloaded_size: 0,
            max_file_size: size_limit(options.max_file_size),
            error_msg: None,
            item: Some(item),
            sent_login: false,
            content_disposition: None,
            retry_after: None,
            status: None,
        });

        // Links to other sites are fetched without your login.
        let send_login = same_origin(&url, origin);
        easy.get_mut().sent_login = send_login;
        let setup = (|| -> Result<(), curl::Error> {
            if send_login {
                easy.http_auth(Auth::new().ntlm(true))?;
                easy.username(&credentials.username)?;
                easy.password(&credentials.password)?;
            }
            easy.url(&url)?;
            easy.follow_location(true)?;
            easy.progress(true)?;
            easy.tcp_keepalive(true)?;
            // Give up on a stalled transfer (under 1 KB/s for a minute) so it can be retried.
            easy.low_speed_limit(1024)?;
            easy.low_speed_time(Duration::from_secs(60))?;
            easy.connect_timeout(Duration::from_secs(30))?;
            // ...and on one that trickles just fast enough to avoid that, eventually.
            easy.timeout(MAX_TRANSFER_TIME)?;
            easy.ssl_options(curl::easy::SslOpt::new().revoke_best_effort(true))?;
            Ok(())
        })();

        let pb = easy.get_ref().pb.clone();
        let added = match setup {
            Ok(()) => multi.add2(easy).map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        match added {
            Ok(mut handle) => {
                if let Err(e) = handle.set_token(*token) {
                    // Without a token the transfer can't be matched up when it ends.
                    let _ = multi.remove2(handle);
                    let _ = fs::remove_file(&part);
                    finish_bar(&pb, format!("Failed: could not start download: {e}"));
                    summary
                        .failed
                        .push((label, format!("could not start download: {e}")));
                    continue;
                }
                handles.insert(*token, handle);
                *token += 1;
                return true;
            }
            Err(e) => {
                let _ = fs::remove_file(&part);
                finish_bar(&pb, format!("Failed: could not start download: {e}"));
                summary
                    .failed
                    .push((label, format!("could not start download: {e}")));
            }
        }
    }

    false
}

/// What curl reported about a finished transfer.
struct Finished<'a> {
    content_type: Option<&'a str>,
    /// Where the redirects ended.
    final_url: Option<&'a str>,
    /// The server said how long the file is (curl then checks it all arrived).
    length_known: bool,
}

/// Moves a finished `.part` file into place, records where it came from, and removes
/// it again if it is a byte-identical copy of a file already in the course.
fn finish_success(
    handler: &mut DownloadHandler,
    done: &Finished<'_>,
    origin: &str,
    taken: &mut HashSet<String>,
    dedup: &mut dedup::Dedup,
    links: &mut links::Links,
    summary: &mut Summary,
) {
    let content_type = done.content_type;
    let Some(item) = handler.item.take() else {
        return;
    };
    let Some(mut target) = item.target.clone() else {
        let _ = fs::remove_file(&handler.part_path);
        finish_bar(&handler.pb, "Failed: no file name");
        summary
            .failed
            .push((item.label(), "no file name could be worked out".to_string()));
        return;
    };

    let fail = |handler: &mut DownloadHandler, summary: &mut Summary, problem: String| {
        let _ = fs::remove_file(&handler.part_path);
        finish_bar(&handler.pb, format!("Failed: {problem}"));
        summary.failed.push((item.label(), problem));
    };

    // Make sure the data is on disk before the file is recorded as downloaded.
    if let Some(file) = handler.file.take()
        && let Err(e) = file.sync_all()
    {
        return fail(handler, summary, format!("could not write file: {e}"));
    }

    // A login or error page served with HTTP 200 must not be saved as the document
    // (and then remembered as downloaded).
    // Where the file actually came from: a CMS link may forward to another site.
    let external = !same_origin(done.final_url.unwrap_or(&item.url), origin);
    if let Some(problem) = bad_response(
        &handler.part_path,
        item.download_link.as_deref(),
        content_type,
    ) {
        if external {
            // A link to a web page elsewhere (a video, a shared folder): nothing to
            // download, but worth knowing about.
            let _ = fs::remove_file(&handler.part_path);
            let reason = format!(
                "this link opens a web page, not a file; open it in a browser: {}",
                item.url
            );
            finish_bar(&handler.pb, format!("Not a file: {reason}"));
            summary.unavailable.push((item.label(), reason));
            return;
        }
        return fail(handler, summary, problem);
    }
    if handler.downloaded_size == 0 {
        // Not saved, so it is tried again next run (the professor may fix it).
        let _ = fs::remove_file(&handler.part_path);
        let reason = "the file on the CMS is empty".to_string();
        finish_bar(&handler.pb, format!("Not available: {reason}"));
        summary.unavailable.push((item.label(), reason));
        return;
    }

    // A download script ("download.aspx?id=5") or a link without an extension: name
    // the file after what the server sent. A link whose "extension" isn't a known
    // file type ("Week3.Final") only follows a file name the server gives.
    let link_ext = link_extension(&item.url);
    let script = is_script_link(&item.url);
    let disposition = handler.content_disposition.as_deref();
    let served = if link_ext.is_none() || script {
        served_extension(disposition, content_type)
            .or_else(|| sniff_extension(&handler.part_path))
            .or_else(|| script.then(|| "bin".to_string()))
    } else if link_ext.as_deref().is_some_and(|e| !is_known_extension(e)) {
        disposition_extension(disposition)
    } else {
        None
    };
    if let Some(ext) = served {
        target = served_name(&target, link_ext.as_deref(), &ext, taken);
    }

    // A file whose length the server didn't give can end early without curl
    // noticing; one that is plainly cut off is not kept (and is tried again).
    if !done.length_known
        && let (_, Some(ext)) = split_name(&target)
        && looks_truncated(&handler.part_path, &ext)
    {
        return fail(
            handler,
            summary,
            "the download was cut off before the end".to_string(),
        );
    }

    // Free when the run was planned; never replace a file that appeared since.
    if target.exists() {
        return fail(
            handler,
            summary,
            format!(
                "a file named {} appeared during the run; run again",
                target.display()
            ),
        );
    }
    if let Err(e) = rename_with_retry(&handler.part_path, &target) {
        return fail(handler, summary, format!("could not save file: {e}"));
    }
    if external {
        // Windows then warns before opening it, as for a file from a browser.
        mark_from_internet(&target);
    }

    links.set_in(&target, &item.link, Some(&course_key(&item.course)));
    if let Err(e) = links.save_if_due() {
        summary
            .warnings
            .push(format!("could not save the link list: {e}"));
    }

    let size = human_size(handler.downloaded_size as f64);
    let name = |p: &Path| {
        p.strip_prefix(&item.course_dir)
            .unwrap_or(p)
            .to_string_lossy()
            .into_owned()
    };

    match dedup.check(&item.course_dir, &target, item.order) {
        Ok(dedup::Outcome::DuplicateOf(kept)) => {
            summary.duplicates += 1;
            finish_bar(
                &handler.pb,
                format!("Skipped: identical to {}", name(&kept)),
            );
        }
        Ok(dedup::Outcome::Replaced(removed)) => {
            // The removed copy was already counted when it finished; this file takes
            // its place, so only the duplicate is new.
            summary.duplicates += 1;
            finish_bar(
                &handler.pb,
                format!("Done ({size}); removed identical copy {}", name(&removed)),
            );
        }
        outcome => {
            if item.is_update {
                summary.updated += 1;
                finish_bar(&handler.pb, format!("New version ({size})"));
            } else {
                summary.downloaded += 1;
                finish_bar(&handler.pb, format!("Done ({size})"));
            }
            if let Err(e) = outcome {
                summary
                    .warnings
                    .push(format!("duplicate check failed for {}: {e}", item.label()));
            }
        }
    }
}

/// Why a finished download is not the document it should be, if it isn't.
fn bad_response(part: &Path, link: Option<&str>, content_type: Option<&str>) -> Option<String> {
    let mut head = [0u8; 1024];
    let n = match File::open(part).and_then(|mut f| std::io::Read::read(&mut f, &mut head)) {
        Ok(n) => n,
        Err(e) => return Some(format!("could not read download: {e}")),
    };
    // Only a link to an actual .htm/.html file may give a web page. A download
    // script ("download.aspx?id=5") gives one when the login expired.
    let expects_html = link
        .and_then(link_extension)
        .is_some_and(|e| matches!(e.as_str(), "htm" | "html"));
    let page_message = "the CMS sent a web page instead of the file (expired login?)";
    let says_html =
        content_type.is_some_and(|t| t.trim().to_ascii_lowercase().starts_with("text/html"));
    if says_html && !expects_html {
        return Some(page_message.to_string());
    }
    if n == 0 {
        return None;
    }

    let bytes = head[..n]
        .strip_prefix(b"\xEF\xBB\xBF")
        .unwrap_or(&head[..n]);
    let text = String::from_utf8_lossy(bytes).trim_start().to_lowercase();
    let is_page = text.starts_with("<!doctype html")
        || text.starts_with("<html")
        || text.starts_with("<head")
        || ((text.starts_with("<!--")
            || text.starts_with("<?xml")
            || text.starts_with("<meta")
            || text.starts_with("<title")
            || text.starts_with("<script"))
            && (text.contains("<html") || text.contains("<body") || text.contains("<form")));
    if !expects_html && is_page {
        return Some(page_message.to_string());
    }
    None
}

/// Server-side scripts: their extension says nothing about the file they send.
fn is_script_extension(ext: &str) -> bool {
    matches!(ext, "aspx" | "asp" | "ashx" | "axd" | "php" | "jsp" | "cgi")
}

/// A link to a server-side script. ".py" and ".pl" only count with a query string
/// ("run.py?id=3"): "/Uploads/main.py" is a Python file, and "family.pl" Prolog.
fn is_script_link(link: &str) -> bool {
    let query = link.split('#').next().unwrap_or("").contains('?');
    link_extension(link)
        .is_some_and(|e| is_script_extension(&e) || (query && matches!(e.as_str(), "py" | "pl")))
}

/// File types a server may give a file through its name or type. Programs and
/// scripts that run when opened (exe, js, bat, lnk, ...) are not among them, so a
/// site can't turn "Lecture 5" into "Lecture 5.js".
fn is_safe_served(ext: &str) -> bool {
    matches!(
        ext,
        "pdf"
            | "ppt"
            | "pptx"
            | "pps"
            | "ppsx"
            | "doc"
            | "docx"
            | "xls"
            | "xlsx"
            | "csv"
            | "txt"
            | "rtf"
            | "odt"
            | "ods"
            | "odp"
            | "md"
            | "tex"
            | "bib"
            | "epub"
            | "zip"
            | "rar"
            | "7z"
            | "tar"
            | "gz"
            | "tgz"
            | "bz2"
            | "xz"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "bmp"
            | "svg"
            | "webp"
            | "tif"
            | "tiff"
            | "heic"
            | "mp4"
            | "mkv"
            | "avi"
            | "mov"
            | "wmv"
            | "webm"
            | "m4v"
            | "mp3"
            | "wav"
            | "m4a"
            | "ogg"
            | "flac"
            | "aac"
            | "json"
            | "xml"
            | "yaml"
            | "yml"
            | "ini"
            | "cfg"
            | "log"
            | "dat"
            | "mat"
            | "slx"
            | "mdl"
            | "m"
            | "ipynb"
            | "py"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "cc"
            | "java"
            | "r"
            | "sql"
            | "cs"
            | "go"
            | "rs"
            | "kt"
            | "swift"
            | "asm"
            | "s"
            | "v"
            | "sv"
            | "vhd"
            | "vhdl"
            | "pl"
            | "pro"
            | "hs"
            | "ino"
            | "pkt"
            | "circ"
            | "asc"
            | "sch"
            | "brd"
            | "kicad_pcb"
            | "dwg"
            | "dxf"
            | "stl"
            | "step"
            | "stp"
            | "sldprt"
            | "sldasm"
            | "f3d"
            | "drawio"
            | "vsdx"
            | "mpp"
            | "one"
            | "accdb"
            | "sav"
            | "dta"
            | "rds"
            | "rmd"
            | "qmd"
            | "nb"
            | "mw"
            | "ggb"
            | "pbix"
            | "twbx"
            | "psd"
            | "ai"
            | "xd"
            | "fig"
            | "sketch"
    )
}

/// Extensions that name a real file type (so a link ending in one is trusted).
fn is_known_extension(ext: &str) -> bool {
    is_safe_served(ext)
        || is_code_extension(ext)
        || matches!(
            ext,
            "htm"
                | "html"
                | "exe"
                | "msi"
                | "jar"
                | "apk"
                | "dmg"
                | "iso"
                | "img"
                | "bat"
                | "cmd"
                | "ps1"
                | "vbs"
                | "js"
                | "sh"
                | "deb"
                | "rpm"
                | "bin"
                | "hex"
                | "elf"
                | "ova"
                | "vmdk"
                | "pcap"
                | "pcapng"
                | "sav"
                | "lnk"
                | "url"
        )
}

/// The file name a server gives in `Content-Disposition`: `filename*=` (RFC 5987,
/// percent-encoded) wins over `filename=`, and a quoted name may contain `;`.
fn disposition_filename(disposition: &str) -> Option<String> {
    let (mut plain, mut extended) = (None, None);
    let mut rest = disposition;
    while !rest.is_empty() {
        let (param, after) = split_param(rest);
        rest = after;
        let Some((name, value)) = param.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "filename" => {
                let v = value
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .unwrap_or(value);
                plain = Some(v.replace("\\\"", "\"").replace("\\\\", "\\"));
            }
            "filename*" => {
                // charset'language'percent-encoded
                let encoded = value.splitn(3, '\'').nth(2).unwrap_or(value);
                extended = Some(percent_decode(encoded));
            }
            _ => {}
        }
    }
    extended.or(plain).filter(|n| !n.trim().is_empty())
}

/// The next `;`-separated parameter (a `;` inside quotes doesn't count) and the rest.
fn split_param(s: &str) -> (&str, &str) {
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ';' if !quoted => return (&s[..i], &s[i + 1..]),
            _ => {}
        }
    }
    (s, "")
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The extension of the file name in `Content-Disposition`, if it is one a server
/// may give.
fn disposition_extension(disposition: Option<&str>) -> Option<String> {
    let name = disposition_filename(disposition?)?;
    let (_, ext) = name.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    (is_extension(&ext) && is_safe_served(&ext)).then_some(ext)
}

/// The extension of a downloaded file according to the server: the file name in
/// `Content-Disposition`, else the content type.
fn served_extension(disposition: Option<&str>, content_type: Option<&str>) -> Option<String> {
    if let Some(ext) = disposition_extension(disposition) {
        return Some(ext);
    }
    let t = content_type?.split(';').next()?.trim().to_ascii_lowercase();
    let ext = match t.as_str() {
        "application/pdf" => "pdf",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "pptx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        "application/vnd.ms-powerpoint" => "ppt",
        "application/msword" => "doc",
        "application/vnd.ms-excel" => "xls",
        "application/zip" | "application/x-zip-compressed" => "zip",
        "application/x-rar-compressed" | "application/vnd.rar" => "rar",
        "text/plain" => "txt",
        "text/csv" => "csv",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "video/mp4" => "mp4",
        "audio/mpeg" => "mp3",
        _ => return None,
    };
    Some(ext.to_string())
}

/// The file type from the first bytes of the file, for a server that says nothing.
fn sniff_extension(path: &Path) -> Option<String> {
    let mut head = [0u8; 4096];
    let n = File::open(path)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
        .ok()?;
    let head = &head[..n];
    let has = |needle: &[u8]| head.windows(needle.len()).any(|w| w == needle);
    let ext = if head.starts_with(b"%PDF") {
        "pdf"
    } else if head.starts_with(b"PK\x03\x04") {
        // Office files are zip archives; their first entries give them away.
        if has(b"word/") {
            "docx"
        } else if has(b"ppt/") {
            "pptx"
        } else if has(b"xl/") {
            "xlsx"
        } else {
            "zip"
        }
    } else if head.starts_with(b"\x89PNG") {
        "png"
    } else if head.starts_with(b"\xFF\xD8\xFF") {
        "jpg"
    } else if head.starts_with(b"GIF8") {
        "gif"
    } else if head.starts_with(b"Rar!") {
        "rar"
    } else if head.starts_with(b"7z\xBC\xAF\x27\x1C") {
        "7z"
    } else if head.len() > 8 && &head[4..8] == b"ftyp" {
        "mp4"
    } else if head.starts_with(b"ID3") {
        "mp3"
    } else {
        return None;
    };
    Some(ext.to_string())
}

/// A file plainly cut off before its end: a PDF without its end marker, or a zip
/// (Office files included) without its directory, which sits at the end.
fn looks_truncated(path: &Path, ext: &str) -> bool {
    let zip = matches!(
        ext.to_ascii_lowercase().as_str(),
        "zip" | "docx" | "pptx" | "xlsx" | "odt" | "ods" | "odp" | "epub" | "jar" | "apk"
    );
    let pdf = ext.eq_ignore_ascii_case("pdf");
    if !zip && !pdf {
        return false;
    }
    let tail = (|| -> std::io::Result<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = File::open(path)?;
        let len = f.metadata()?.len();
        let want: u64 = if zip { 65_557 } else { 8 * 1024 };
        f.seek(SeekFrom::Start(len.saturating_sub(want)))?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)?;
        Ok(buf)
    })();
    let Ok(tail) = tail else { return false };
    let needle: &[u8] = if zip { b"PK\x05\x06" } else { b"%%EOF" };
    !tail.windows(needle.len()).any(|w| w == needle)
}

/// The name for a file once the server said what it is: `ext` instead of the
/// link's own (`old_ext`), not doubled ("Notes.pdf" stays "Notes.pdf"), and through
/// the same reservations as planning, so no other item's name is taken.
fn served_name(
    target: &Path,
    old_ext: Option<&str>,
    ext: &str,
    taken: &mut HashSet<String>,
) -> PathBuf {
    let strip = |name: &str, ext: &str| -> Option<String> {
        let suffix = format!(".{ext}");
        let i = name.len().checked_sub(suffix.len())?;
        (name.is_char_boundary(i) && name[i..].eq_ignore_ascii_case(&suffix))
            .then(|| name[..i].trim_end().to_string())
    };
    let name = target
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut stem = old_ext.and_then(|old| strip(&name, old)).unwrap_or(name);
    while let Some(shorter) = strip(&stem, ext) {
        stem = shorter;
    }
    if stem.is_empty() {
        stem = "untitled".to_string();
    }
    let base = target.with_file_name(format!("{stem}.{ext}"));
    if path_key(&base) == path_key(target) {
        return target.to_path_buf();
    }
    let mut candidate = base.clone();
    let mut n = 1;
    while taken.contains(&path_key(&candidate)) || candidate.exists() {
        n += 1;
        candidate = with_suffix(&base, &format!(" ({n})"));
    }
    taken.insert(path_key(&candidate));
    candidate
}

/// Marks a file as downloaded from the internet (Windows' "Mark of the Web"), so
/// Windows and Office warn before opening it.
fn mark_from_internet(path: &Path) {
    if cfg!(windows) {
        let mut stream = path.as_os_str().to_os_string();
        stream.push(":Zone.Identifier");
        let _ = fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
}

/// `Retry-After`: seconds, or an HTTP date (`Wed, 21 Oct 2026 07:28:00 GMT`).
fn parse_retry_after(value: &str, now: std::time::SystemTime) -> Option<u64> {
    if let Ok(secs) = value.trim().parse() {
        return Some(secs);
    }
    // "Day, DD Mon YYYY HH:MM:SS GMT"
    let parts: Vec<&str> = value
        .split([' ', ',', ':'])
        .filter(|p| !p.is_empty())
        .collect();
    let [_, day, month, year, h, m, s, ..] = parts.as_slice() else {
        return None;
    };
    let month = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ]
    .iter()
    .position(|n| month.eq_ignore_ascii_case(n))? as i64
        + 1;
    let (y, d): (i64, i64) = (year.parse().ok()?, day.parse().ok()?);
    // Days since 1970-01-01 (Howard Hinnant's days_from_civil).
    let y2 = if month <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let at = days * 86_400
        + h.parse::<i64>().ok()? * 3600
        + m.parse::<i64>().ok()? * 60
        + s.parse::<i64>().ok()?;
    let now = now.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some(at.saturating_sub(now).max(0) as u64)
}

/// The effective size limit: `max_file_size` from the config, the default when it
/// isn't set, none when it is 0.
fn size_limit(configured: Option<usize>) -> Option<usize> {
    match configured {
        None => Some(DEFAULT_MAX_FILE_SIZE),
        Some(0) => None,
        Some(n) => Some(n),
    }
}

/// Does the CMS still accept the login? Asked after several files in a row were
/// refused, to tell files the professor locked from a login that stopped working.
fn login_still_works(origin: &str, credentials: &Credentials) -> bool {
    let check = || -> Result<u32, curl::Error> {
        let mut easy = curl::easy::Easy::new();
        easy.url(&format!(
            "{}/apps/student/HomePageStn.aspx",
            origin.trim_end_matches('/')
        ))?;
        easy.http_auth(Auth::new().ntlm(true))?;
        easy.username(&credentials.username)?;
        easy.password(&credentials.password)?;
        easy.follow_location(true)?;
        easy.connect_timeout(Duration::from_secs(30))?;
        easy.timeout(Duration::from_secs(60))?;
        easy.ssl_options(curl::easy::SslOpt::new().revoke_best_effort(true))?;
        {
            let mut transfer = easy.transfer();
            transfer.write_function(|data| Ok(data.len()))?;
            transfer.perform()?;
        }
        easy.response_code()
    };
    // A network hiccup is not proof the login stopped working.
    !matches!(check(), Ok(401))
}

/// Links to video sites are listed in `Videos.txt`, not downloaded.
fn is_video_site(url: &str) -> bool {
    let host = url
        .split_once("://")
        .map_or("", |(_, rest)| {
            rest.split(['/', '?', '#']).next().unwrap_or("")
        })
        .rsplit('@')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let host = host.split(':').next().unwrap_or("");
    [
        "youtube.com",
        "youtu.be",
        "vimeo.com",
        "youtube-nocookie.com",
    ]
    .iter()
    .any(|site| host == *site || host.ends_with(&format!(".{site}")))
}

/// Antivirus and sync tools briefly lock new files on Windows; try a few times.
fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    const TRIES: u32 = 5;
    let mut attempt = 1;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                // 32: the file is in use by another process (sharing violation).
                let locked = e.kind() == std::io::ErrorKind::PermissionDenied
                    || e.raw_os_error() == Some(32);
                if !locked || attempt == TRIES {
                    return Err(e);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200 * attempt as u64));
        attempt += 1;
    }
}

/// Locks the save folder for the duration of a run, so two runs can't write the same
/// files. Keep the returned file alive; the lock is released when it is dropped or
/// the program ends, even after a crash.
pub fn lock_save_folder(save_path: &Path) -> Result<File, error::Error> {
    if save_path.exists() && !save_path.is_dir() {
        return Err(error::Error::NotAFolder(save_path.to_path_buf()));
    }
    let at = |what, path: &Path| {
        let path = path.to_path_buf();
        move |source| error::Error::At { what, path, source }
    };
    fs::create_dir_all(save_path).map_err(at("could not create the save folder", save_path))?;
    let lock_path = save_path.join(LOCK_FILE);
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .map_err(at("could not open", &lock_path))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(fs::TryLockError::WouldBlock) => Err(error::Error::Locked(save_path.to_path_buf())),
        Err(fs::TryLockError::Error(e)) => Err(at("could not lock", &lock_path)(e)),
    }
}

/// The caller must hold [`lock_save_folder`] for the save folder.
impl<'a> Download<'a> for CourseContent {
    fn download(
        &self,
        options: DownloadOptions,
        credentials: &'a Credentials,
    ) -> Result<Summary, error::Error> {
        download_from(self, options, credentials, &cms_origin())
    }
}

/// The whole run: plan, move, write texts and video lists, then download.
/// `origin` is the CMS address relative links are resolved against.
fn download_from(
    content: &CourseContent,
    options: DownloadOptions,
    credentials: &Credentials,
    origin: &str,
) -> Result<Summary, error::Error> {
    let mut summary = Summary::default();
    let save_path = options.save_path.clone();
    fs::create_dir_all(&save_path)?;
    remove_stale_parts(&save_path);

    let mut dedup = dedup::Dedup::load(&save_path)?;
    if let Err(e) = dedup.prune() {
        summary
            .warnings
            .push(format!("could not update the duplicate list: {e}"));
    }
    let mut links = links::Links::load(&save_path)?;
    summary.warnings.append(&mut links.warnings);

    // Files at a new item's name are only taken to be that item when the last run
    // may not have recorded them (it was interrupted) or nothing was recorded yet.
    let marker = save_path.join(RUNNING_MARKER);
    let adopt = marker.exists() || !links.existed;
    if let Err(e) = fs::write(&marker, b"") {
        summary
            .warnings
            .push(format!("could not create {}: {e}", marker.display()));
    }

    if let Some(n) = options
        .max_concurrency
        .filter(|n| !(1..=MAX_CONCURRENCY).contains(n))
    {
        summary.warnings.push(format!(
            "max_concurrency = {n} in the config is outside 1 to {MAX_CONCURRENCY}; used {}",
            n.clamp(1, MAX_CONCURRENCY)
        ));
    }

    let mut plan = plan_downloads(content, &save_path, origin, &dedup, &mut links, adopt);
    summary.up_to_date = plan.up_to_date;
    summary.duplicates = plan.duplicates;
    if plan.long_paths > 0 {
        summary.warnings.push(format!(
            "{} file path(s) are close to or over Windows' 260-character limit, so some \
             programs may not open them; a shorter save folder (e.g. C:\\CMS) avoids this",
            plan.long_paths
        ));
    }

    execute_moves(
        &plan.moves,
        &save_path,
        &mut links,
        &mut dedup,
        &mut summary,
    );
    for (from, to) in &plan.skip_moves {
        if let Err(e) = dedup.rename_skipped(from, to) {
            summary
                .warnings
                .push(format!("could not update the duplicate list: {e}"));
        }
        links.rename(from, to);
    }
    clean_old_course_dirs(&plan.moves, &save_path, &plan.course_dirs);
    // Forget files that are gone (deleted, or a skipped duplicate whose kept copy is
    // gone), so they are downloaded again.
    links.retain(|p| p.exists() || dedup.is_skipped(p));
    write_descriptions(&plan.descriptions, &mut links, &mut summary);
    let state = save_path.join(links::STATE_FILE);
    links.save().map_err(|source| error::Error::At {
        what: "could not save",
        path: state.clone(),
        source,
    })?;
    let (listed, _) = write_video_lists(&plan.videos, &mut summary.warnings);
    summary.videos_listed = listed;

    let mut queue = std::mem::take(&mut plan.queue);
    let mut taken = std::mem::take(&mut plan.taken);
    let mp = MultiProgress::new();
    let style = ProgressStyle::with_template(
        "{prefix:.dim} [{bar:30.magenta/black}] {percent:>3}% {msg:.bold}",
    )?
    .progress_chars("█░ ");

    let mut multi = Multi::new();
    // Each connection logs in separately; more than a handful only strains the CMS.
    let max_concurrency = options
        .max_concurrency
        .unwrap_or(DEFAULT_MAX_CONCURRENCY)
        .clamp(1, MAX_CONCURRENCY);
    let mut handles: HashMap<usize, Easy2Handle<DownloadHandler>> = HashMap::new();
    let mut next_token = 0;
    let mut refused_in_a_row = 0;
    let mut engine_error: Option<String> = None;

    'run: loop {
        while !summary.login_rejected
            && handles.len() < max_concurrency
            && start_next_download(
                &mut multi,
                &mut queue,
                &mut handles,
                &mut next_token,
                &options,
                credentials,
                origin,
                &mp,
                &style,
                &mut summary,
            )
        {}

        if (queue.is_empty() || summary.login_rejected) && handles.is_empty() {
            break;
        }
        if handles.is_empty() {
            // Only items waiting to be retried are left.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }

        if let Err(e) = multi.perform() {
            engine_error = Some(e.to_string());
            break 'run;
        }

        let mut finished = Vec::new();
        multi.messages(|msg| {
            let Ok(token) = msg.token() else { return };
            let Some(handle) = handles.get_mut(&token) else {
                return;
            };
            if let Some(result) = msg.result_for2(handle) {
                finished.push((token, result.err()));
            }
        });

        for (token, curl_error) in finished {
            let Some(handle) = handles.remove(&token) else {
                continue;
            };
            let label = handle.get_ref().item.as_ref().map(DownloadableItem::label);
            let part = handle.get_ref().part_path.clone();
            let mut easy = match multi.remove2(handle) {
                Ok(easy) => easy,
                Err(e) => {
                    // The item went with the handle: report it rather than lose it.
                    let _ = fs::remove_file(&part);
                    if let Some(label) = label {
                        summary
                            .failed
                            .push((label, format!("download engine error: {e}")));
                    }
                    engine_error = Some(e.to_string());
                    break 'run;
                }
            };
            let status = easy.response_code().unwrap_or(0);
            let content_type = easy.content_type().ok().flatten().map(str::to_string);
            let final_url = easy.effective_url().ok().flatten().map(str::to_string);
            let length_known = easy.content_length_download().is_ok_and(|l| l >= 0.0);
            let handler = easy.get_mut();

            // Only a complete answer (200) is a file; 204/206 are not.
            if curl_error.is_none() && status == 200 {
                refused_in_a_row = 0;
                let done = Finished {
                    content_type: content_type.as_deref(),
                    final_url: final_url.as_deref(),
                    length_known,
                };
                finish_success(
                    handler,
                    &done,
                    origin,
                    &mut taken,
                    &mut dedup,
                    &mut links,
                    &mut summary,
                );
                continue;
            }

            drop(handler.file.take());
            let _ = fs::remove_file(&handler.part_path);
            let Some(mut item) = handler.item.take() else {
                continue;
            };

            let aborted = handler.error_msg.is_some();
            let transient = curl_error.as_ref().is_some_and(is_transient);
            let forwarded_to_cms = status == 401
                && !handler.sent_login
                && final_url.as_deref().is_some_and(|u| same_origin(u, origin));
            let reason = handler
                .error_msg
                .clone()
                .or(curl_error.as_ref().map(|e| e.to_string()))
                .unwrap_or_else(|| {
                    if forwarded_to_cms {
                        // The login is only sent to links that point at the CMS itself.
                        "this link goes to another site that forwards to the CMS, so it was \
                         fetched without your login (HTTP 401); open it in a browser"
                            .to_string()
                    } else {
                        describe_status(status)
                    }
                });

            // One refused file can be a permissions problem on that file; several in a
            // row mean the login stopped working. Only refusals by the CMS, of a request
            // that carried the login, count (Google Drive answering 401 says nothing
            // about your CMS login).
            let cms_refused = status == 401
                && handler.sent_login
                && final_url.as_deref().is_none_or(|u| same_origin(u, origin));
            if cms_refused {
                refused_in_a_row += 1;
                // Several locked files in a row look the same as a login that stopped
                // working: ask the CMS which it is.
                if refused_in_a_row >= MAX_401_IN_A_ROW {
                    if login_still_works(origin, credentials) {
                        refused_in_a_row = 0;
                    } else {
                        summary.login_rejected = true;
                    }
                }
            } else {
                refused_in_a_row = 0;
            }

            let too_big = handler
                .error_msg
                .as_deref()
                .is_some_and(|m| m.starts_with(TOO_BIG));
            if is_retryable(transient, aborted, status) && item.attempts + 1 < MAX_ATTEMPTS {
                summary.retries += 1;
                finish_bar(&handler.pb, format!("{reason}; will retry"));
                item.attempts += 1;
                // A busy server may say when to come back (capped at a minute).
                let asked = handler
                    .retry_after
                    .map(|s| Duration::from_secs(s.min(60)))
                    .unwrap_or_default();
                item.retry_at = Some(Instant::now() + (RETRY_BACKOFF * item.attempts).max(asked));
                queue.push_back(item);
            } else if is_permanent(status, too_big) {
                finish_bar(&handler.pb, format!("Not available: {reason}"));
                summary.unavailable.push((item.label(), reason));
            } else {
                finish_bar(&handler.pb, format!("Failed: {reason}"));
                summary.failed.push((item.label(), reason));
            }
        }

        if !handles.is_empty() {
            let waited = match multi.get_timeout() {
                Ok(Some(duration)) if duration == Duration::ZERO => Ok(0),
                Ok(Some(duration)) => multi.wait(&mut [], duration.min(Duration::from_millis(250))),
                Ok(None) => multi.wait(&mut [], Duration::from_millis(100)),
                Err(e) => Err(e),
            };
            if let Err(e) = waited {
                engine_error = Some(e.to_string());
                break 'run;
            }
        }
    }

    // Anything still running or waiting when the run had to stop.
    let stop_reason = match &engine_error {
        Some(e) => {
            summary
                .warnings
                .push(format!("the download engine failed: {e}"));
            Some("not finished: the download engine failed".to_string())
        }
        None if summary.login_rejected => {
            Some("not tried: the CMS stopped accepting the login".to_string())
        }
        None => None,
    };
    if let Some(reason) = stop_reason {
        for (_, mut handle) in handles.drain() {
            let handler = handle.get_mut();
            drop(handler.file.take());
            let _ = fs::remove_file(&handler.part_path);
            handler.pb.finish_and_clear();
            if let Some(item) = handler.item.take() {
                summary.failed.push((item.label(), reason.clone()));
            }
        }
        for item in queue.drain(..) {
            summary.failed.push((item.label(), reason.clone()));
        }
    }

    match links.save() {
        // Everything is recorded: the next run need not adopt files by name.
        Ok(()) if engine_error.is_none() => {
            let _ = fs::remove_file(&marker);
        }
        Ok(()) => {}
        Err(e) => summary
            .warnings
            .push(format!("could not save the link list: {e}")),
    }

    Ok(summary)
}

/// A fresh, empty folder for a test.
#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "cmsdl-test-{name}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(test)]
mod tests;
