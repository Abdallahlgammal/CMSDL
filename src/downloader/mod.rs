use indicatif::{MultiProgress, ProgressBar, ProgressStyle};

use curl::{
    easy::{Auth, Easy2, Handler, WriteError},
    multi::{Easy2Handle, Multi},
};

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs::File,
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
/// Width of the file name column in the progress display.
const NAME_WIDTH: usize = 48;

impl Handler for DownloadHandler {
    fn write(&mut self, data: &[u8]) -> Result<usize, WriteError> {
        let Some(file) = self.file.as_mut() else {
            return Ok(0);
        };
        if let Err(e) = file.write_all(data) {
            self.error_msg = Some(format!("Write failed: {}", e));
            // Returning fewer bytes than received makes curl abort the transfer.
            return Ok(0);
        }

        self.downloaded_size += data.len();

        if let Some(max_size) = self.max_file_size
            && self.downloaded_size > max_size
        {
            self.error_msg = Some(format!(
                "Skipped: File size ({:.2} MB) exceeds limit ({:.2} MB)",
                self.downloaded_size as f64 / 1_048_576.0,
                max_size as f64 / 1_048_576.0
            ));

            return Ok(0);
        }

        Ok(data.len())
    }

    fn progress(&mut self, dltotal: f64, dlnow: f64, _: f64, _: f64) -> bool {
        if dltotal > 0.0 {
            if let Some(max_size) = self.max_file_size
                && dltotal as usize > max_size
            {
                self.error_msg = Some(format!(
                    "Skipped: File size ({:.2} MB) exceeds limit ({:.2} MB)",
                    dltotal / 1_048_576.0,
                    max_size as f64 / 1_048_576.0
                ));
                return false;
            }

            self.pb.set_length(dltotal as u64);
            self.pb.set_position(dlnow as u64);
        } else {
            self.pb.set_message("unknown size");
        }

        true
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
            link_key: None,
            is_update: false,
            attempts: 0,
            retry_at: None,
        }
    }

    /// `<base>/<Semester>/<CODE - Course Title>/<Category>/<Title>.<ext>`
    fn path(&self, base: PathBuf) -> Option<PathBuf> {
        let download_link = self.download_link.as_ref()?;

        let mut result = course_dir(base, &self.course);
        result.push(sanitize_component(&sorting::category_folder(
            &self.title,
            &self.content_type,
        )));

        let title = sanitize_component(&self.title);
        match link_extension(download_link) {
            Some(ext) => result.push(format!("{title}.{ext}")),
            None => result.push(title),
        }

        Some(result)
    }

    /// `<base>/<Semester>/<CODE - Course Title>/Descriptions/<Title>.txt`
    fn description_path(&self, base: PathBuf) -> PathBuf {
        let mut result = course_dir(base, &self.course);
        result.push("Descriptions");
        result.push(format!("{}.txt", sanitize_component(&self.title)));
        result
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

/// `<base>/<Semester>/<CODE - Course Title>`. The semester level keeps a course you
/// take again, or a new course reusing a code, apart from earlier ones.
fn course_dir(mut base: PathBuf, course: &Course) -> PathBuf {
    let season = match course.season.trim() {
        "" => format!("Season {}", course.season_id),
        season => season.to_string(),
    };
    base.push(sanitize_component(&season));

    let name = match (course.code.trim(), course.title.trim()) {
        ("", "") => format!("Course {}", course.course_id),
        ("", title) => title.to_string(),
        (code, "") => code.to_string(),
        (code, title) => format!("{code} - {title}"),
    };
    base.push(sanitize_component(&name));
    base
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

/// Make a string safe to use as a single file or folder name on Windows, macOS and Linux.
pub(crate) fn sanitize_component(name: &str) -> String {
    let mut cleaned = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            ':' => cleaned.push_str(" - "),
            '/' | '\\' | '|' => cleaned.push('-'),
            '"' => cleaned.push('\''),
            '<' | '>' | '?' | '*' => cleaned.push('_'),
            c if c.is_control() => cleaned.push(' '),
            c => cleaned.push(c),
        }
    }

    // Underscores are used as word separators in CMS titles ("Students_update").
    let cleaned = cleaned.replace('_', " ");
    let mut cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");

    // Keep paths well under Windows' 260-character limit, cutting at a word boundary.
    const MAX_CHARS: usize = 150;
    if cleaned.chars().count() > MAX_CHARS {
        let cut: String = cleaned.chars().take(MAX_CHARS).collect();
        cleaned = match cut.rfind(' ') {
            Some(i) if i > MAX_CHARS / 2 => cut[..i].to_string(),
            _ => cut,
        };
    }

    // Drop dangling separators ("Group-Report-") and trailing dots/spaces Windows rejects.
    let cleaned = cleaned
        .trim_start_matches(['-', ' ', '.'])
        .trim_end_matches(['-', ' ', '.', ',', ';'])
        .to_string();

    // "composites" -> "Composites"
    let mut chars = cleaned.chars();
    let cleaned = match chars.next() {
        Some(first) if first.is_lowercase() => first.to_uppercase().chain(chars).collect(),
        _ => cleaned,
    };

    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let stem = cleaned.split('.').next().unwrap_or("").to_ascii_uppercase();

    if cleaned.is_empty() {
        "untitled".to_string()
    } else if RESERVED.contains(&stem.as_str()) {
        format!("_{cleaned}")
    } else {
        cleaned
    }
}

/// Splits a file name into stem and extension, only treating a short alphanumeric tail
/// as an extension: "1. Introduction" has none, "Lecture 5.pdf" has "pdf".
pub(crate) fn split_name(path: &Path) -> (String, Option<String>) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && (1..=10).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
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
    path.to_string_lossy().to_lowercase()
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
struct Plan {
    queue: VecDeque<DownloadableItem>,
    up_to_date: usize,
    /// course folder -> (title, absolute link) of each video, for `Videos.txt`.
    videos: BTreeMap<PathBuf, Vec<(String, String)>>,
}

fn plan_downloads(
    content: &CourseContent,
    options: &DownloadOptions,
    dedup: &dedup::Dedup,
    links: &mut links::Links,
) -> Plan {
    // Sort so the output and the "(2)" suffixes are stable from run to run.
    let mut items: Vec<DownloadableItem> = content
        .iter()
        .flat_map(|(course, contents)| {
            contents
                .iter()
                .map(move |c| DownloadableItem::new(course.clone(), c.clone()))
        })
        .collect();

    items.sort_by(|a, b| {
        (&a.course.code, &a.course.title, a.course.season_id, &a.content_type, &a.title).cmp(&(
            &b.course.code,
            &b.course.title,
            b.course.season_id,
            &b.content_type,
            &b.title,
        ))
    });

    let mut plan = Plan {
        queue: VecDeque::new(),
        up_to_date: 0,
        videos: BTreeMap::new(),
    };
    let mut taken = HashSet::new();

    for (order, mut item) in items.into_iter().enumerate() {
        let course_dir = course_dir(options.save_path.clone(), &item.course);

        if item.content_type == ContentType::VoD {
            if let Some(link) = &item.download_link {
                plan.videos
                    .entry(course_dir)
                    .or_default()
                    .push((item.title.clone(), absolute_url(link)));
            }
            continue;
        }

        let target = match item.path(options.save_path.clone()) {
            Some(p) => p,
            None if item.description.is_some() => item.description_path(options.save_path.clone()),
            None => continue,
        };
        let target = disambiguate(target, &mut taken);

        item.course_dir = course_dir;
        item.order = order;

        let Some(link) = item.download_link.as_deref().map(|l| link_id(&absolute_url(l))) else {
            // Text-only item: written once.
            if target.exists() {
                plan.up_to_date += 1;
            } else {
                item.target = Some(target);
                plan.queue.push_back(item);
            }
            continue;
        };

        let have_it = target.exists() || dedup.is_skipped(&target);
        let known_link = links.get(&target).map(str::to_string);

        match (have_it, known_link) {
            (false, _) => {
                item.link_key = Some(target.clone());
                item.target = Some(target);
                plan.queue.push_back(item);
            }
            (true, Some(known)) if known == link => plan.up_to_date += 1,
            (true, None) => {
                // Downloaded before links were tracked: assume it's current.
                links.set(&target, &link);
                plan.up_to_date += 1;
            }
            (true, Some(_)) => {
                // Same title, new upload: keep the old file and add the new version.
                // A name already holding a different version (e.g. an earlier update
                // the same day) gets a further " (2)" suffix instead of hiding this one.
                let base = links::updated_path(&target, &link);
                let mut candidate = disambiguate(base.clone(), &mut taken);
                loop {
                    let occupied = candidate.exists() || dedup.is_skipped(&candidate);
                    if !occupied {
                        item.link_key = Some(target);
                        item.is_update = true;
                        item.target = Some(candidate);
                        plan.queue.push_back(item);
                        break;
                    }
                    if links.get(&candidate) == Some(link.as_str()) {
                        links.set(&target, &link);
                        plan.up_to_date += 1;
                        break;
                    }
                    candidate = disambiguate(base.clone(), &mut taken);
                }
            }
        }
    }

    plan
}

/// Writes `Videos.txt` in each course folder listing the course's video links
/// (videos are not downloaded). Returns how many videos were listed.
fn write_video_lists(videos: &BTreeMap<PathBuf, Vec<(String, String)>>) -> std::io::Result<usize> {
    let mut count = 0;
    for (dir, list) in videos {
        let mut body = String::from("Videos for this course (open the links in a browser while logged in to the CMS):\r\n\r\n");
        for (title, link) in list {
            body.push_str(&format!("{title}\r\n{link}\r\n\r\n"));
        }
        let path = dir.join("Videos.txt");
        if std::fs::read_to_string(&path).ok().as_deref() != Some(body.as_str()) {
            std::fs::create_dir_all(dir)?;
            std::fs::write(&path, body)?;
        }
        count += list.len();
    }
    Ok(count)
}

/// What identifies an upload: the link without scheme and host, so a change of CMS
/// address doesn't make every file look updated.
fn link_id(url: &str) -> String {
    match url.split_once("://") {
        Some((_, rest)) => match rest.find('/') {
            Some(i) => rest[i..].to_string(),
            None => "/".to_string(),
        },
        None => url.to_string(),
    }
}

/// Origin (scheme + host) that relative CMS links are resolved against.
fn cms_origin() -> String {
    crate::client::base_url().trim_end_matches('/').to_string()
}

/// Turn the `href` of a CMS download button into an absolute URL.
fn absolute_url(link: &str) -> String {
    let link = link.trim();
    if link.starts_with("http://") || link.starts_with("https://") {
        link.to_string()
    } else if link.starts_with('/') {
        format!("{}{link}", cms_origin())
    } else {
        // Relative to the course page, which lives under /apps/student/.
        format!("{}/apps/student/{}", cms_origin(), link.trim_start_matches("./"))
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

/// Should a failed transfer be tried again?
fn is_retryable(curl_failed: bool, aborted_on_purpose: bool, http_status: u32) -> bool {
    if aborted_on_purpose {
        return false;
    }
    curl_failed || matches!(http_status, 408 | 429 | 500..=599)
}

/// Starts the next ready item. Description-only items are written along the way;
/// items waiting for a retry are skipped until their time comes.
/// Returns `false` when nothing could be started right now.
#[allow(clippy::too_many_arguments)]
fn start_next_download(
    multi: &mut Multi,
    queue: &mut VecDeque<DownloadableItem>,
    handles: &mut HashMap<usize, Easy2Handle<DownloadHandler>>,
    token: &mut usize,
    options: &DownloadOptions,
    credentials: &Credentials,
    mp: &MultiProgress,
    style: &ProgressStyle,
    summary: &mut Summary,
) -> Result<bool, error::Error> {
    let now = Instant::now();

    for _ in 0..queue.len() {
        let Some(item) = queue.pop_front() else {
            break;
        };

        if item.retry_at.is_some_and(|t| t > now) {
            queue.push_back(item);
            continue;
        }

        let Some(target) = item.target.clone() else {
            continue;
        };

        if let Some(parent) = target.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            summary.failed.push((item.label(), format!("could not create folder: {e}")));
            continue;
        }

        let Some(download_link) = item.download_link.clone() else {
            if let Some(description) = &item.description {
                match std::fs::write(&target, description.as_bytes()) {
                    Ok(()) => summary.descriptions += 1,
                    Err(e) => summary
                        .failed
                        .push((item.label(), format!("could not save note: {e}"))),
                }
            }
            continue;
        };

        let part = part_path(&target);
        let file = match File::create(&part) {
            Ok(f) => f,
            Err(e) => {
                summary.failed.push((item.label(), format!("could not create file: {e}")));
                continue;
            }
        };

        let pb = mp.add(ProgressBar::new(0));
        pb.set_style(style.clone());
        pb.set_prefix(progress_prefix(*token, &item.label()));
        if item.attempts > 0 {
            pb.set_message(format!("retry {}/{}", item.attempts + 1, MAX_ATTEMPTS));
        }

        let mut easy = Easy2::new(DownloadHandler {
            file: Some(file),
            part_path: part,
            pb,
            downloaded_size: 0,
            max_file_size: options.max_file_size,
            error_msg: None,
            item,
        });

        easy.http_auth(Auth::new().ntlm(true))?;
        easy.username(&credentials.username)?;
        easy.password(&credentials.password)?;

        easy.url(&absolute_url(&download_link))?;
        easy.follow_location(true)?;
        easy.progress(true)?;
        easy.tcp_keepalive(true)?;
        // Give up on a stalled transfer (under 1 KB/s for a minute) so it can be retried.
        easy.low_speed_limit(1024)?;
        easy.low_speed_time(Duration::from_secs(60))?;
        easy.connect_timeout(Duration::from_secs(30))?;

        let mut handle = multi.add2(easy)?;
        handle.set_token(*token)?;
        handles.insert(*token, handle);
        *token += 1;

        return Ok(true);
    }

    Ok(false)
}

/// Moves a finished `.part` file into place, records where it came from, and removes
/// it again if it is a byte-identical copy of a file already in the course.
fn finish_success(
    handler: &mut DownloadHandler,
    dedup: &mut dedup::Dedup,
    links: &mut links::Links,
    summary: &mut Summary,
) {
    drop(handler.file.take());
    let item = &handler.item;
    let target = item.target.clone().expect("queued items have a target");

    // A login or error page served with HTTP 200 must not be saved as the document
    // (and then remembered as downloaded).
    if let Some(problem) = bad_response(&handler.part_path, item.download_link.as_deref()) {
        let _ = std::fs::remove_file(&handler.part_path);
        handler.pb.finish_with_message(format!("Failed: {problem}"));
        summary.failed.push((item.label(), problem));
        return;
    }

    if let Err(e) = rename_with_retry(&handler.part_path, &target) {
        let _ = std::fs::remove_file(&handler.part_path);
        handler.pb.finish_with_message(format!("Failed to save file: {e}"));
        summary.failed.push((item.label(), format!("could not save file: {e}")));
        return;
    }

    if let Some(link) = item.download_link.as_deref().map(|l| link_id(&absolute_url(l))) {
        if let Some(key) = &item.link_key {
            links.set(key, &link);
        }
        links.set(&target, &link);
        if let Err(e) = links.save() {
            handler.pb.println(format!("Warning: could not save link list: {e}"));
        }
    }

    let size = format!("{:.2} MB", handler.downloaded_size as f64 / 1_048_576.0);
    let name = |p: &Path| {
        p.strip_prefix(&item.course_dir)
            .unwrap_or(p)
            .to_string_lossy()
            .into_owned()
    };

    match dedup.check(&item.course_dir, &target, item.order) {
        Ok(dedup::Outcome::DuplicateOf(kept)) => {
            summary.duplicates += 1;
            handler
                .pb
                .finish_with_message(format!("Skipped: identical to {}", name(&kept)));
        }
        Ok(dedup::Outcome::Replaced(removed)) => {
            // The removed copy was already counted when it finished; this file takes
            // its place, so only the duplicate is new.
            summary.duplicates += 1;
            handler.pb.finish_with_message(format!(
                "Done ({size}); removed identical copy {}",
                name(&removed)
            ));
        }
        outcome => {
            if item.is_update {
                summary.updated += 1;
                handler.pb.finish_with_message(format!("New version ({size})"));
            } else {
                summary.downloaded += 1;
                handler.pb.finish_with_message(format!("Done ({size})"));
            }
            if let Err(e) = outcome {
                handler
                    .pb
                    .println(format!("  duplicate check failed for {}: {e}", item.label()));
            }
        }
    }
}

/// Why a finished download is not the document it should be, if it isn't.
fn bad_response(part: &Path, link: Option<&str>) -> Option<String> {
    let mut head = [0u8; 512];
    let n = match File::open(part).and_then(|mut f| std::io::Read::read(&mut f, &mut head)) {
        Ok(n) => n,
        Err(e) => return Some(format!("could not read download: {e}")),
    };
    if n == 0 {
        return Some("server sent an empty file".to_string());
    }

    let expects_html = link
        .and_then(link_extension)
        .is_some_and(|e| matches!(e.as_str(), "htm" | "html" | "aspx"));
    let text = String::from_utf8_lossy(&head[..n]).trim_start().to_lowercase();
    if !expects_html && (text.starts_with("<!doctype html") || text.starts_with("<html")) {
        return Some("server sent a web page instead of the file (expired login?)".to_string());
    }
    None
}

/// Antivirus and sync tools briefly lock new files on Windows; try a few times.
fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last = None;
    for attempt in 0..5 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(Duration::from_millis(200 * (attempt + 1)));
    }
    Err(last.expect("loop ran"))
}

impl<'a> Download<'a> for CourseContent {
    fn download(
        &self,
        options: DownloadOptions,
        credentials: &'a Credentials,
    ) -> Result<Summary, error::Error> {
        let mut summary = Summary::default();

        let mut dedup = dedup::Dedup::load(&options.save_path);
        let mut links = links::Links::load(&options.save_path);
        let plan = plan_downloads(self, &options, &dedup, &mut links);
        links.save()?;

        summary.up_to_date = plan.up_to_date;
        summary.videos_listed = write_video_lists(&plan.videos)?;
        let mut queue = plan.queue;

        let mp = MultiProgress::new();
        let style = ProgressStyle::with_template(
            "{prefix:.dim} [{bar:30.magenta/black}] {percent:>3}% {msg:.bold}",
        )?
        .progress_chars("█░ ");

        let mut multi = Multi::new();
        multi.pipelining(true, true)?;

        let max_concurrency = options.max_concurrency.unwrap_or(DEFAULT_MAX_CONCURRENCY).max(1);
        let mut handles: HashMap<usize, Easy2Handle<DownloadHandler>> = HashMap::new();
        let mut next_token = 0;

        loop {
            while handles.len() < max_concurrency
                && start_next_download(
                    &mut multi,
                    &mut queue,
                    &mut handles,
                    &mut next_token,
                    &options,
                    credentials,
                    &mp,
                    &style,
                    &mut summary,
                )?
            {}

            if queue.is_empty() && handles.is_empty() {
                break;
            }
            if handles.is_empty() {
                // Only items waiting to be retried are left.
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }

            multi.perform()?;

            let mut finished = Vec::new();
            multi.messages(|msg| {
                let token = msg.token().expect("failed to get token");
                let handle = handles
                    .get_mut(&token)
                    .expect("the download value should exist in the HashMap");

                let result = msg
                    .result_for2(handle)
                    .expect("token mismatch with the `EasyHandle`");
                let status = handle.response_code().unwrap_or(0);
                finished.push((token, result.err().map(|e| e.to_string()), status));
            });

            for (token, curl_error, status) in finished {
                let Some(handle) = handles.remove(&token) else {
                    continue;
                };
                let mut easy = multi.remove2(handle)?;
                let handler = easy.get_mut();

                let ok = curl_error.is_none() && (200..300).contains(&status);
                if ok {
                    finish_success(handler, &mut dedup, &mut links, &mut summary);
                    continue;
                }

                drop(handler.file.take());
                let _ = std::fs::remove_file(&handler.part_path);

                let reason = handler
                    .error_msg
                    .clone()
                    .or(curl_error.clone())
                    .unwrap_or_else(|| format!("HTTP {status}"));
                let retry = is_retryable(curl_error.is_some(), handler.error_msg.is_some(), status)
                    && handler.item.attempts + 1 < MAX_ATTEMPTS;

                if retry {
                    summary.retries += 1;
                    handler.pb.finish_with_message(format!("{reason}; will retry"));
                    let placeholder =
                        DownloadableItem::new(handler.item.course.clone(), Content::default());
                    let mut item = std::mem::replace(&mut handler.item, placeholder);
                    item.attempts += 1;
                    item.retry_at = Some(Instant::now() + Duration::from_secs(2 * item.attempts as u64));
                    queue.push_back(item);
                } else {
                    handler.pb.finish_with_message(format!("Failed: {reason}"));
                    summary.failed.push((handler.item.label(), reason));
                }
            }

            if !handles.is_empty() {
                match multi.get_timeout()? {
                    Some(duration) if duration == Duration::ZERO => {}
                    Some(duration) => {
                        multi.wait(&mut [], duration.min(Duration::from_millis(250)))?;
                    }
                    None => {
                        multi.wait(&mut [], Duration::from_millis(100))?;
                    }
                }
            }
        }

        Ok(summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    fn course(season: &str) -> Course {
        Course {
            title: "Software Engineering".into(),
            season: season.into(),
            code: "CSEN303".into(),
            is_active: true,
            course_id: 3021,
            season_id: 70,
        }
    }

    fn file(title: &str, link: &str) -> Content {
        Content {
            title: title.into(),
            content_type: ContentType::LectureSlides,
            description: None,
            download_link: Some(link.into()),
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cmsdl-plan-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn plan_for(base: &Path, content: &CourseContent) -> (Plan, links::Links) {
        let options = DownloadOptions {
            max_concurrency: None,
            max_file_size: None,
            save_path: base.to_path_buf(),
        };
        let dedup = dedup::Dedup::load(base);
        let mut links = links::Links::load(base);
        let plan = plan_downloads(content, &options, &dedup, &mut links);
        (plan, links)
    }

    #[test]
    fn puts_courses_under_their_semester() {
        let base = PathBuf::from("out");
        assert_eq!(
            course_dir(base.clone(), &course("Winter 2026")),
            PathBuf::from("out/Winter 2026/CSEN303 - Software Engineering")
        );
        assert_eq!(
            course_dir(base, &course("  ")),
            PathBuf::from("out/Season 70/CSEN303 - Software Engineering")
        );
    }

    #[test]
    fn detects_new_versions_of_files_by_link() {
        let base = tmp("versions");
        let old_link = "/Uploads/70/3021/1/GIU_3021_70_1_2026-10-01T10_00_00.pdf";
        let new_link = "/Uploads/70/3021/9/GIU_3021_70_9_2026-12-06T21_40_20.pdf";
        let lec = base.join("Winter 2026/CSEN303 - Software Engineering/Lectures/Lecture 5.pdf");
        std::fs::create_dir_all(lec.parent().unwrap()).unwrap();
        std::fs::write(&lec, b"old").unwrap();

        // 1. A file from before link tracking is adopted as current.
        let mut content = CourseContent::new();
        content.insert(course("Winter 2026"), vec![file("Lecture 5", old_link)]);
        let (plan, mut links) = plan_for(&base, &content);
        assert!(plan.queue.is_empty());
        assert_eq!(plan.up_to_date, 1);
        links.save().unwrap();

        // 2. Same link again: nothing to do.
        let (plan, _) = plan_for(&base, &content);
        assert!(plan.queue.is_empty());

        // 3. The professor re-uploads: a new version is queued next to the old file.
        content.insert(course("Winter 2026"), vec![file("Lecture 5", new_link)]);
        let (plan, _) = plan_for(&base, &content);
        assert_eq!(plan.queue.len(), 1);
        let item = &plan.queue[0];
        assert!(item.is_update);
        assert_eq!(
            item.target.as_ref().unwrap(),
            &lec.with_file_name("Lecture 5 (updated 2026-12-06).pdf")
        );
        assert_eq!(item.link_key.as_ref().unwrap(), &lec);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn second_update_on_the_same_day_is_not_lost() {
        let base = tmp("sameday");
        let dir = base.join("Winter 2026/CSEN303 - Software Engineering/Lectures");
        std::fs::create_dir_all(&dir).unwrap();
        let v1 = "/Uploads/1/GIU_1_2026-10-01T10_00_00.pdf";
        let v2 = "/Uploads/2/GIU_2_2026-12-06T10_00_00.pdf";
        let v3 = "/Uploads/3/GIU_3_2026-12-06T15_00_00.pdf";
        let mut links = links::Links::load(&base);
        std::fs::write(dir.join("Lecture 5.pdf"), b"v1").unwrap();
        links.set(&dir.join("Lecture 5.pdf"), &link_id(&absolute_url(v1)));
        std::fs::write(dir.join("Lecture 5 (updated 2026-12-06).pdf"), b"v2").unwrap();
        links.set(&dir.join("Lecture 5.pdf"), &link_id(&absolute_url(v2)));
        links.set(&dir.join("Lecture 5 (updated 2026-12-06).pdf"), &link_id(&absolute_url(v2)));
        links.save().unwrap();

        let mut content = CourseContent::new();
        content.insert(course("Winter 2026"), vec![file("Lecture 5", v3)]);
        let (plan, _) = plan_for(&base, &content);
        assert_eq!(plan.queue.len(), 1, "the 15:00 upload must be downloaded");
        assert_eq!(
            plan.queue[0].target.as_ref().unwrap(),
            &dir.join("Lecture 5 (updated 2026-12-06) (2).pdf")
        );

        // And the 10:00 version, already on disk, is recognised as up to date.
        content.insert(course("Winter 2026"), vec![file("Lecture 5", v2)]);
        let (plan, _) = plan_for(&base, &content);
        assert!(plan.queue.is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn link_identity_ignores_the_host() {
        assert_eq!(link_id("https://cms.giu-uni.de/Uploads/a.pdf?x=1"), "/Uploads/a.pdf?x=1");
        assert_eq!(link_id("http://127.0.0.1:8765/Uploads/a.pdf"), "/Uploads/a.pdf");
        assert_eq!(link_id("/Uploads/a.pdf"), "/Uploads/a.pdf");
    }

    #[test]
    fn rejects_login_pages_and_empty_files() {
        let base = tmp("badresp");
        let f = base.join("x.part");
        std::fs::write(&f, b"  <!DOCTYPE html><html><body>Login</body></html>").unwrap();
        assert!(bad_response(&f, Some("/Uploads/a.pdf")).unwrap().contains("web page"));
        assert!(bad_response(&f, Some("/Uploads/a.html")).is_none());
        std::fs::write(&f, b"").unwrap();
        assert!(bad_response(&f, Some("/Uploads/a.pdf")).unwrap().contains("empty"));
        std::fs::write(&f, b"%PDF-1.7 ...").unwrap();
        assert!(bad_response(&f, Some("/Uploads/a.pdf")).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn splits_names_only_on_real_extensions() {
        assert_eq!(split_name(Path::new("a/Lecture 5.pdf")), ("Lecture 5".into(), Some("pdf".into())));
        assert_eq!(split_name(Path::new("a/1. Introduction")), ("1. Introduction".into(), None));
        assert_eq!(with_suffix(Path::new("a/Notes.docx"), " (2)"), PathBuf::from("a/Notes (2).docx"));
    }

    #[test]
    fn progress_names_are_cut_cleanly() {
        let p = progress_prefix(7, "CSEN303 | Lecture 5 - Database");
        assert!(p.starts_with("[0007] CSEN303 | Lecture 5 - Database "));
        assert_eq!(p.chars().count(), 7 + NAME_WIDTH);
        let mut item = DownloadableItem::new(
            course("Winter 2026"),
            file("Lecturer Time Table Winter 2026	", "/a.pdf"),
        );
        assert_eq!(item.label(), "CSEN303 | Lecturer Time Table Winter 2026");
        item.title = "Topic 1 - notes  - Milling".into();
        assert_eq!(item.label(), "CSEN303 | Topic 1 - notes - Milling");
        let long = progress_prefix(1, &"x".repeat(100));
        assert!(long.ends_with('…'));
        assert_eq!(long.chars().count(), 7 + NAME_WIDTH);
    }

    #[test]
    fn retries_only_transient_failures() {
        assert!(is_retryable(true, false, 0)); // connection reset, timeout
        assert!(is_retryable(false, false, 503));
        assert!(is_retryable(false, false, 429));
        assert!(!is_retryable(false, false, 404));
        assert!(!is_retryable(false, false, 401));
        assert!(!is_retryable(true, true, 0)); // size limit / disk error
    }

    #[test]
    fn writes_video_lists_once() {
        let base = tmp("videos");
        let dir = base.join("Winter 2026/C");
        let mut videos = BTreeMap::new();
        videos.insert(dir.clone(), vec![("Unit 6".to_string(), "https://x/a.mp4".to_string())]);
        assert_eq!(write_video_lists(&videos).unwrap(), 1);
        let text = std::fs::read_to_string(dir.join("Videos.txt")).unwrap();
        assert!(text.contains("Unit 6\r\nhttps://x/a.mp4\r\n"));
        // Unchanged list: the file is left alone.
        let before = std::fs::metadata(dir.join("Videos.txt")).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        write_video_lists(&videos).unwrap();
        let after = std::fs::metadata(dir.join("Videos.txt")).unwrap().modified().unwrap();
        assert_eq!(before, after);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn maps_cms_type_labels_to_folders() {
        assert_eq!(ContentType::from("Lecture notes").to_string(), "Lecture Notes");
        assert_eq!(ContentType::from("Exercise").to_string(), "Exercise");
        assert_eq!(ContentType::from("Assignment ").to_string(), "Assignment");
        assert_eq!(ContentType::from("Other").to_string(), "Other");
        assert_eq!(ContentType::from("quiz solutions").to_string(), "Quiz Solutions");
    }

    #[test]
    fn sanitizes_names_for_windows() {
        assert_eq!(sanitize_component("Lecture 1: Intro/Basics?"), "Lecture 1 - Intro-Basics");
        assert_eq!(sanitize_component("Lecture 1 : SDL"), "Lecture 1 - SDL");
        assert_eq!(sanitize_component("Group-Report-"), "Group-Report");
        assert_eq!(sanitize_component("Unregistered Students_update"), "Unregistered Students update");
        assert_eq!(sanitize_component("Tutorial 3 _ Concurency Model_JavaScript"), "Tutorial 3 Concurency Model JavaScript");
        assert_eq!(sanitize_component("composites"), "Composites");
        assert_eq!(sanitize_component("1. Introduction"), "1. Introduction");
        let long = "Design; Architecture; Physical Therapy; Pharmaceutical Engineering; Biotechnology; BA- GIU -CPS Winter 2026 Course Outline";
        assert_eq!(sanitize_component(long), long);
        let too_long = format!("{long} {long}");
        let cut = sanitize_component(&too_long);
        assert!(cut.chars().count() <= 150 && too_long.starts_with(&cut) && !cut.ends_with(' '));
        let next = too_long[cut.len()..].chars().next().unwrap();
        assert!(!next.is_alphanumeric(), "cut mid-word: {cut}");
        assert_eq!(sanitize_component("  trailing dots...  "), "Trailing dots");
        assert_eq!(sanitize_component("CON"), "_CON");
        assert_eq!(sanitize_component("tab\there"), "Tab here");
        assert_eq!(sanitize_component(""), "untitled");
    }

    #[test]
    fn extracts_extension_from_link() {
        assert_eq!(link_extension("/Uploads/a/b/Lec1.PDF").as_deref(), Some("pdf"));
        assert_eq!(link_extension("/Uploads/x.pptx?v=3#top").as_deref(), Some("pptx"));
        assert_eq!(link_extension("/a.b/download"), None);
        assert_eq!(link_extension("/file"), None);
    }

    #[test]
    fn builds_absolute_urls() {
        assert_eq!(absolute_url("/Uploads/a.pdf"), "https://cms.giu-uni.de/Uploads/a.pdf");
        assert_eq!(absolute_url("https://x.y/a.pdf"), "https://x.y/a.pdf");
        assert_eq!(
            absolute_url("dl.aspx?id=1"),
            "https://cms.giu-uni.de/apps/student/dl.aspx?id=1"
        );
    }

    #[test]
    fn disambiguates_colliding_paths() {
        let mut taken = HashSet::new();
        let p = PathBuf::from("out/C/Lecture Slides/Week 1.pdf");
        assert_eq!(
            disambiguate(PathBuf::from("out/C/x/1. Introduction"), &mut taken),
            PathBuf::from("out/C/x/1. Introduction")
        );
        assert_eq!(
            disambiguate(PathBuf::from("out/C/x/1. INTRODUCTION"), &mut taken),
            PathBuf::from("out/C/x/1. INTRODUCTION (2)")
        );
        assert_eq!(disambiguate(p.clone(), &mut taken), p);
        assert_eq!(
            disambiguate(p.clone(), &mut taken),
            PathBuf::from("out/C/Lecture Slides/Week 1 (2).pdf")
        );
        assert_eq!(
            disambiguate(p, &mut taken),
            PathBuf::from("out/C/Lecture Slides/Week 1 (3).pdf")
        );
    }

    #[test]
    fn sorts_into_course_and_type_folders() {
        let course = Course {
            title: "Data Structures".into(),
            season: "Winter 2026".into(),
            code: "CSEN301".into(),
            is_active: true,
            course_id: 34,
            season_id: 70,
        };
        let mut content = CourseContent::new();
        content.insert(
            course,
            vec![
                Content {
                    title: "Lecture 1: Intro".into(),
                    content_type: ContentType::LectureSlides,
                    description: None,
                    download_link: Some("/Uploads/l1.pdf".into()),
                },
                Content {
                    title: "Lecture 1: Intro".into(),
                    content_type: ContentType::LectureSlides,
                    description: None,
                    download_link: Some("/Uploads/l1b.pdf".into()),
                },
                Content {
                    title: "Announcement".into(),
                    content_type: ContentType::Other,
                    description: Some("hello".into()),
                    download_link: None,
                },
                Content {
                    title: "Recording".into(),
                    content_type: ContentType::VoD,
                    description: None,
                    download_link: Some("/v.mp4".into()),
                },
            ],
        );

        let base = std::env::temp_dir().join("cmsdl-test-does-not-exist");
        let options = DownloadOptions {
            max_concurrency: None,
            max_file_size: None,
            save_path: base.clone(),
        };
        let dedup = dedup::Dedup::load(&base);
        let mut links = links::Links::load(&base);
        let plan = plan_downloads(&content, &options, &dedup, &mut links);
        let targets: Vec<PathBuf> = plan
            .queue
            .into_iter()
            .map(|i| i.target.unwrap().strip_prefix(&base).unwrap().to_path_buf())
            .collect();

        let course_dir = PathBuf::from("Winter 2026").join("CSEN301 - Data Structures");
        assert_eq!(
            targets,
            vec![
                course_dir.join("Lectures").join("Lecture 1 - Intro.pdf"),
                course_dir.join("Lectures").join("Lecture 1 - Intro (2).pdf"),
                course_dir.join("Descriptions").join("Announcement.txt"),
            ]
        );
        // The video is listed, not queued.
        assert_eq!(
            plan.videos.get(&base.join(&course_dir)).unwrap(),
            &vec![("Recording".to_string(), "https://cms.giu-uni.de/v.mp4".to_string())]
        );
    }
}
