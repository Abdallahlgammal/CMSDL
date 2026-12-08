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

impl Handler for DownloadHandler {
    fn write(&mut self, data: &[u8]) -> Result<usize, WriteError> {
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

        let ext = link_extension(download_link);
        // "Lecture 5.pdf" linking to a .pdf would otherwise become "Lecture 5.pdf.pdf".
        let title = match &ext {
            Some(ext) => {
                let t = self.title.trim();
                let suffix = format!(".{ext}");
                match t.len().checked_sub(suffix.len()) {
                    Some(i) if i > 0
                        && t.is_char_boundary(i)
                        && t[i..].eq_ignore_ascii_case(&suffix) => t[..i].to_string(),
                    _ => t.to_string(),
                }
            }
            None => self.title.clone(),
        };
        let title = sanitize_component(&title, file_budget(&dir, ext.as_deref()));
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
    let used = full.to_string_lossy().encode_utf16().count() + 1 + ext.map_or(0, |e| e.len() + 1);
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
    let path = link.trim().split(['?', '#']).next()?;
    let file = path.rsplit(['/', '\\']).next()?;
    let (_, ext) = file.rsplit_once('.')?;

    if !ext.is_empty() && ext.len() <= 10 && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        Some(ext.to_ascii_lowercase())
    } else {
        None
    }
}

/// Make a string safe to use as a single file or folder name on Windows, macOS and
/// Linux, at most `max_chars` characters long.
pub(crate) fn sanitize_component(name: &str, max_chars: usize) -> String {
    let mut cleaned = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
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

    // Cut long names at a word boundary.
    if cleaned.chars().count() > max_chars {
        let cut: String = cleaned.chars().take(max_chars).collect();
        cleaned = match cut.rfind(' ') {
            Some(i) if cut[..i].chars().count() > max_chars / 2 => cut[..i].to_string(),
            _ => cut,
        };
    }

    // Drop dangling separators ("Group-Report-") and trailing dots/spaces Windows
    // rejects. A leading dot is kept when it is part of a word (".NET Basics").
    let mut cleaned = cleaned.trim_end_matches(['-', ' ', '.', ',', ';']);
    loop {
        let trimmed = cleaned.trim_start_matches(['-', ' ']);
        let trimmed = match trimmed.strip_prefix('.') {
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
    let cleaned = if !first_word.is_empty() && first_word.chars().all(char::is_lowercase) {
        let mut chars = cleaned.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => cleaned,
        }
    } else {
        cleaned
    };

    const RESERVED: [&str; 26] = [
        "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6",
        "COM7", "COM8", "COM9", "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7",
        "LPT8", "LPT9", "CONIN$", "CONOUT$",
    ];
    let stem = cleaned.split('.').next().unwrap_or("").trim().to_ascii_uppercase();

    if cleaned.is_empty() {
        "untitled".to_string()
    } else if RESERVED.contains(&stem.as_str()) {
        format!("_{cleaned}")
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
    match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && (1..=10).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
                && ext.chars().any(|c| c.is_ascii_alphabetic()) =>
        {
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
    /// Text of CMS items, saved as `.txt` files (path, text).
    descriptions: Vec<(PathBuf, String)>,
    /// course folder -> (title, absolute link) of each video, for `Videos.txt`.
    videos: BTreeMap<PathBuf, Vec<(String, String)>>,
}

fn plan_downloads(
    content: &CourseContent,
    save_path: &Path,
    origin: &str,
    dedup: &dedup::Dedup,
    links: &mut links::Links,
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

    // Links of everything currently on the CMS; a file holding one of these is
    // another item's current file, not an old version of this one.
    let current: HashSet<String> = items
        .iter()
        .filter(|i| i.content_type != ContentType::VoD && !i.link.is_empty())
        .map(|i| i.link.clone())
        .collect();

    let mut plan = Plan::default();
    let mut taken = HashSet::new();
    // link -> whether it was queued in this run
    let mut seen: HashMap<String, bool> = HashMap::new();
    let present = |p: &Path| p.exists() || dedup.is_skipped(p);

    for (order, mut item) in items.into_iter().enumerate() {
        let course_dir = course_dir(save_path, &item.course);

        if item.content_type == ContentType::VoD {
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
            let path = disambiguate(item.description_path(save_path), &mut taken);
            plan.descriptions.push((path, text.to_string()));
        }

        let Some(target) = item.path(save_path) else {
            continue;
        };
        item.course_dir = course_dir;
        item.order = order;
        let link = item.link.clone();

        if let Some(&queued) = seen.get(&link) {
            // The same upload listed twice: one copy is enough.
            if queued {
                plan.duplicates += 1;
            } else {
                plan.up_to_date += 1;
            }
            continue;
        }

        // 1. This upload was downloaded before; it may have to move. Only files of
        // the same semester count, so a file is never pulled out of another
        // semester's folder when a course reuses an upload.
        let season = item_season_key(&item.course_dir);
        let holders: Vec<PathBuf> = links
            .paths_for(&link)
            .into_iter()
            .filter(|p| path_key(p).starts_with(&season) && present(p))
            .collect();
        if !holders.is_empty() {
            seen.insert(link, false);
            if let Some(p) = holders.iter().find(|p| same_dir(p, &target)) {
                taken.insert(path_key(p));
                plan.up_to_date += 1;
            } else if let Some(p) = holders.iter().find(|p| p.exists()) {
                // The sorting rules or the course name changed: move the file (keeping
                // its name, which may carry an "(updated …)" suffix).
                let base = target.with_file_name(p.file_name().unwrap_or_default());
                let mut dest = disambiguate(base.clone(), &mut taken);
                while present(&dest) {
                    dest = disambiguate(base.clone(), &mut taken);
                }
                plan.moves.push((p.clone(), dest));
            } else {
                // Only remembered as a skipped duplicate of a file that is still there.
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
                seen.insert(link, true);
                break;
            }
            match links.get(&candidate) {
                None => {
                    // Downloaded before links were tracked, or by a run that was
                    // interrupted before it could record it: assume it's current.
                    links.set(&candidate, &link);
                    plan.up_to_date += 1;
                    seen.insert(link, false);
                    break;
                }
                Some(old) if !is_update && !current.contains(old) => {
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
        if let Some(link) = links.get(from).map(str::to_string) {
            links.remove(from);
            links.set(to, &link);
            // Record each move at once, so a crash part-way can't lose track of it.
            if let Err(e) = links.save() {
                summary.warnings.push(format!("could not save the link list: {e}"));
            }
        }
        if let Err(e) = dedup.moved(from, to) {
            summary.warnings.push(format!("could not update the duplicate list: {e}"));
        }
        summary.moved += 1;
        if let Some(dir) = from.parent() {
            emptied.insert(dir.to_path_buf());
        }
    }

    // Deepest first, so a folder emptied by removing its subfolder goes too.
    for dir in emptied.into_iter().rev() {
        let mut dir = dir.as_path();
        while dir != save_path && dir.starts_with(save_path) && fs::remove_dir(dir).is_ok() {
            match dir.parent() {
                Some(parent) => dir = parent,
                None => break,
            }
        }
    }
}

/// Saves the text of CMS items, rewriting a file only when the text changed.
fn write_descriptions(descriptions: &[(PathBuf, String)], summary: &mut Summary) {
    for (path, text) in descriptions {
        if fs::read_to_string(path).is_ok_and(|old| old == *text) {
            continue;
        }
        let result = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(path, text));
        match result {
            Ok(()) => summary.descriptions += 1,
            Err(e) => summary.failed.push((
                path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                format!("could not save text: {e}"),
            )),
        }
    }
}

/// Writes `Videos.txt` in each course folder listing the course's video links
/// (videos are not downloaded). Returns (videos listed, files written).
fn write_video_lists(
    videos: &BTreeMap<PathBuf, Vec<(String, String)>>,
) -> std::io::Result<(usize, usize)> {
    let (mut listed, mut written) = (0, 0);
    for (dir, list) in videos {
        let mut body = String::from(
            "Videos for this course (open the links in a browser while logged in to the CMS):\r\n\r\n",
        );
        for (title, link) in list {
            body.push_str(&format!("{title}\r\n{link}\r\n\r\n"));
        }
        let path = dir.join(sorting::VIDEOS_FILE);
        if fs::read_to_string(&path).ok().as_deref() != Some(body.as_str()) {
            fs::create_dir_all(dir)?;
            fs::write(&path, body)?;
            written += 1;
        }
        listed += list.len();
    }
    Ok((listed, written))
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
        Some((file, _))
            if link_extension(file).is_some_and(|ext| {
                !matches!(ext.as_str(), "aspx" | "asp" | "ashx" | "php" | "jsp" | "cgi" | "pl" | "py")
            }) =>
        {
            file
        }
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
    if link.starts_with("http://") || link.starts_with("https://") {
        link.to_string()
    } else if link.starts_with('/') {
        format!("{origin}{link}")
    } else {
        // Relative to the course page, which lives under /apps/student/.
        format!("{origin}/apps/student/{}", link.trim_start_matches("./"))
    }
}

fn part_path(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    target.with_file_name(name)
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

/// After this many 401 answers in a row the login is taken to have stopped working.
const MAX_401_IN_A_ROW: usize = 3;

/// Ends a progress bar, leaving one line with the result.
fn finish_bar(pb: &ProgressBar, msg: impl AsRef<str>) {
    pb.println(format!("{} {}", pb.prefix(), msg.as_ref()));
    pb.finish_and_clear();
}

/// Deletes `.part` files left by a run that was interrupted (the folder is locked,
/// so none of them belongs to a running download).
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
                    && path.extension().is_some_and(|e| e == "part")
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
        404 | 410 => "no longer on the CMS (HTTP 404); the professor may have removed it".to_string(),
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
            summary.failed.push((label, "no file name could be worked out".to_string()));
            continue;
        };

        if let Some(parent) = target.parent()
            && let Err(e) = fs::create_dir_all(parent)
        {
            summary.failed.push((label, format!("could not create folder: {e}")));
            continue;
        }

        let part = part_path(&target);
        let file = match File::create(&part) {
            Ok(f) => f,
            Err(e) => {
                summary.failed.push((label, format!("could not create file: {e}")));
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
            max_file_size: options.max_file_size,
            error_msg: None,
            item: Some(item),
        });

        // Links to other sites are fetched without your login.
        let send_login = same_origin(&url, origin);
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
                    summary.failed.push((label, format!("could not start download: {e}")));
                    continue;
                }
                handles.insert(*token, handle);
                *token += 1;
                return true;
            }
            Err(e) => {
                let _ = fs::remove_file(&part);
                finish_bar(&pb, format!("Failed: could not start download: {e}"));
                summary.failed.push((label, format!("could not start download: {e}")));
            }
        }
    }

    false
}

/// Moves a finished `.part` file into place, records where it came from, and removes
/// it again if it is a byte-identical copy of a file already in the course.
fn finish_success(
    handler: &mut DownloadHandler,
    content_type: Option<&str>,
    dedup: &mut dedup::Dedup,
    links: &mut links::Links,
    summary: &mut Summary,
) {
    let Some(item) = handler.item.take() else {
        return;
    };
    let target = item.target.clone().expect("queued items have a target");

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
    if let Some(problem) =
        bad_response(&handler.part_path, item.download_link.as_deref(), content_type)
    {
        return fail(handler, summary, problem);
    }
    if handler.downloaded_size == 0 {
        summary
            .warnings
            .push(format!("{} is an empty file on the CMS", item.label()));
    }

    if let Err(e) = rename_with_retry(&handler.part_path, &target) {
        return fail(handler, summary, format!("could not save file: {e}"));
    }

    links.set(&target, &item.link);
    if let Err(e) = links.save_if_due() {
        summary.warnings.push(format!("could not save the link list: {e}"));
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
            finish_bar(&handler.pb, format!("Skipped: identical to {}", name(&kept)));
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
    let ext = link.and_then(link_extension);
    let expects_html = ext
        .as_deref()
        .is_some_and(|e| matches!(e, "htm" | "html" | "aspx" | "asp" | "php"));
    let page_message = "the CMS sent a web page instead of the file (expired login?)";
    let says_html = content_type
        .is_some_and(|t| t.trim().to_ascii_lowercase().starts_with("text/html"));
    // A document link (".pdf", ".pptx", ...) answered with an HTML page.
    if says_html && ext.is_some() && !expects_html {
        return Some(page_message.to_string());
    }
    if n == 0 {
        return None;
    }

    let bytes = head[..n].strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&head[..n]);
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
    fs::create_dir_all(save_path)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(save_path.join(LOCK_FILE))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(fs::TryLockError::WouldBlock) => Err(error::Error::Locked(save_path.to_path_buf())),
        Err(fs::TryLockError::Error(e)) => Err(e.into()),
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
    let mut links = links::Links::load(&save_path)?;
    summary.warnings.append(&mut links.warnings);

    let plan = plan_downloads(content, &save_path, origin, &dedup, &mut links);
    summary.up_to_date = plan.up_to_date;
    summary.duplicates = plan.duplicates;

    execute_moves(&plan.moves, &save_path, &mut links, &mut dedup, &mut summary);
    // Forget files that are gone (deleted, or a skipped duplicate whose kept copy is
    // gone), so they are downloaded again.
    links.retain(|p| p.exists() || dedup.is_skipped(p));
    links.save()?;

    write_descriptions(&plan.descriptions, &mut summary);
    match write_video_lists(&plan.videos) {
        Ok((listed, _)) => summary.videos_listed = listed,
        Err(e) => summary.warnings.push(format!("could not write video lists: {e}")),
    }

    let mut queue = plan.queue;
    let mp = MultiProgress::new();
    let style = ProgressStyle::with_template(
        "{prefix:.dim} [{bar:30.magenta/black}] {percent:>3}% {msg:.bold}",
    )?
    .progress_chars("█░ ");

    let mut multi = Multi::new();
    let max_concurrency = options.max_concurrency.unwrap_or(DEFAULT_MAX_CONCURRENCY).max(1);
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
            let mut easy = match multi.remove2(handle) {
                Ok(easy) => easy,
                Err(e) => {
                    engine_error = Some(e.to_string());
                    break 'run;
                }
            };
            let status = easy.response_code().unwrap_or(0);
            let content_type = easy.content_type().ok().flatten().map(str::to_string);
            let handler = easy.get_mut();

            if curl_error.is_none() && (200..300).contains(&status) {
                refused_in_a_row = 0;
                finish_success(handler, content_type.as_deref(), &mut dedup, &mut links, &mut summary);
                continue;
            }

            drop(handler.file.take());
            let _ = fs::remove_file(&handler.part_path);
            let Some(mut item) = handler.item.take() else {
                continue;
            };

            let aborted = handler.error_msg.is_some();
            let transient = curl_error.as_ref().is_some_and(is_transient);
            let reason = handler
                .error_msg
                .clone()
                .or(curl_error.as_ref().map(|e| e.to_string()))
                .unwrap_or_else(|| describe_status(status));

            // One refused file can be a permissions problem on that file; several in a
            // row mean the login stopped working.
            if status == 401 {
                refused_in_a_row += 1;
                if refused_in_a_row >= MAX_401_IN_A_ROW {
                    summary.login_rejected = true;
                }
            } else {
                refused_in_a_row = 0;
            }

            let too_big = handler.error_msg.as_deref().is_some_and(|m| m.starts_with(TOO_BIG));
            if is_retryable(transient, aborted, status) && item.attempts + 1 < MAX_ATTEMPTS {
                summary.retries += 1;
                finish_bar(&handler.pb, format!("{reason}; will retry"));
                item.attempts += 1;
                item.retry_at = Some(Instant::now() + RETRY_BACKOFF * item.attempts);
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
                Ok(Some(duration)) => {
                    multi.wait(&mut [], duration.min(Duration::from_millis(250)))
                }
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
            summary.warnings.push(format!("the download engine failed: {e}"));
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

    if let Err(e) = links.save() {
        summary.warnings.push(format!("could not save the link list: {e}"));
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
