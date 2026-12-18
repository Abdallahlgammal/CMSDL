use std::{path::PathBuf, time::Instant};

use super::{
    Content, ContentType, Course, Credentials, DownloadOptions, File, HashMap, ProgressBar, error,
};

pub(crate) struct DownloadHandler {
    pub(crate) max_file_size: Option<usize>,
    pub(crate) downloaded_size: usize,
    /// `None` once the transfer has finished and the file was closed.
    pub(crate) file: Option<File>,
    pub(crate) part_path: PathBuf,
    pub(crate) pb: ProgressBar,
    /// The "unknown size" note has been shown.
    pub(crate) size_unknown_shown: bool,

    /// Set when we aborted the transfer on purpose (size limit, disk error); such
    /// failures are not retried.
    pub(crate) error_msg: Option<String>,

    /// The queue item being downloaded, handed back for a retry or the summary.
    pub(crate) item: Option<DownloadableItem>,

    /// Your login was attached to this request (it goes to the CMS).
    pub(crate) sent_login: bool,
    /// Headers of the final response (earlier ones, from redirects and the login
    /// handshake, are dropped).
    pub(crate) content_disposition: Option<String>,
    pub(crate) retry_after: Option<u64>,
    /// Status of the response being received; the body of anything but a 200 is
    /// not written to the file.
    pub(crate) status: Option<u32>,
}

pub(crate) struct DownloadableItem {
    pub(crate) course: Course,
    pub(crate) title: String,
    pub(crate) content_type: ContentType,

    pub(crate) description: Option<String>,
    pub(crate) download_link: Option<String>,
    /// The CMS's number for the item, when known.
    pub(crate) content_id: Option<u64>,

    /// Where this item will be written, resolved once the whole queue is known.
    pub(crate) target: Option<PathBuf>,
    /// The course's folder, the scope within which duplicates are detected.
    pub(crate) course_dir: PathBuf,
    /// Position in the sorted queue; among identical files the lowest one is kept.
    pub(crate) order: usize,
    /// The absolute URL to download.
    pub(crate) url: String,
    /// What identifies this upload (see `link_id`).
    pub(crate) link: String,
    /// This is a newer version of a file that was downloaded before.
    pub(crate) is_update: bool,

    pub(crate) attempts: u32,
    pub(crate) retry_at: Option<Instant>,
}

/// What a download run did, printed at the end.
#[derive(Debug, Default)]
pub struct Summary {
    pub downloaded: usize,
    pub updated: usize,
    pub duplicates: usize,
    pub up_to_date: usize,
    /// Files found under an old folder or name and moved to where they belong now.
    pub moved: usize,
    pub descriptions: usize,
    pub videos_listed: usize,
    pub retries: usize,
    /// (file, reason): failures worth another run.
    pub failed: Vec<(String, String)>,
    /// (file, reason): files that can't be downloaded however often you retry
    /// (removed from the CMS, over the size limit). They don't count as failures.
    pub unavailable: Vec<(String, String)>,
    /// Problems that did not stop the run.
    pub warnings: Vec<String>,
    /// The CMS stopped accepting the login part-way through; remaining files were
    /// not tried.
    pub login_rejected: bool,
}

pub trait Download<'a> {
    fn download(
        &self,
        download_options: DownloadOptions,
        credentials: &'a Credentials,
    ) -> Result<Summary, error::Error>;
}

pub type CourseContent = HashMap<Course, Vec<Content>>;
