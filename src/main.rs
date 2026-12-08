pub mod client;
use client::AuthenticatedClient;

pub mod parser;
use parser::{Content, Course, CoursesParser, Parsable};

pub mod downloader;
use downloader::Download;

pub mod utils;
use utils::CourseFilter;

pub mod config;
use config::{CliOverrides, Config};

use clap::Parser;
use dialoguer::{MultiSelect, theme::ColorfulTheme};
use indicatif::{ProgressBar, ProgressStyle};

use std::{
    collections::HashMap,
    error::Error,
    io::IsTerminal,
    path::PathBuf,
    process::ExitCode,
    time::Duration,
};

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub const DEFAULT_MAX_CONCURRENCY: usize = 3;

/// CLI app to download & sync content from GIU CMS.
#[derive(Parser, Debug)]
#[command(
    version,
    about,
    long_about = None,
    after_help = "Exit codes: 0 = everything downloaded, 1 = the run could not start or was \
                  stopped by an error, 2 = some files failed (run again to retry them)."
)]
struct Args {
    /// Your GIU account username.
    #[arg(short, long)]
    username: Option<String>,

    /// Your GIU account password.
    #[arg(short, long)]
    password: Option<String>,

    /// Use this config file instead of ./config.toml.
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Where all downloaded content is saved.
    #[arg(long)]
    path: Option<PathBuf>,

    /// Course IDs to download (downloads all if not specified) [e.g: --courses=34,2488]
    #[arg(long, value_delimiter = ',')]
    courses: Option<Vec<i32>>,

    /// Choose the courses to download from a list, even if interactive_filtering is
    /// off in config.toml.
    #[arg(long, conflicts_with = "courses")]
    pick: bool,
}

/// How a run ended, when it got to the end.
enum Outcome {
    Complete,
    SomeFailed,
}

fn main() -> ExitCode {
    let args = match Args::try_parse() {
        Ok(args) => args,
        Err(e) => {
            // --help and --version are not errors; anything else is a usage error.
            let _ = e.print();
            return if e.use_stderr() { ExitCode::from(1) } else { ExitCode::SUCCESS };
        }
    };
    match run(args) {
        Ok(Outcome::Complete) => ExitCode::SUCCESS,
        Ok(Outcome::SomeFailed) => ExitCode::from(2),
        Err(e) => {
            eprintln!("\x1b[1;31mError:\x1b[0m {e}");
            ExitCode::from(1)
        }
    }
}

fn print_summary(s: &downloader::Summary) {
    eprintln!();
    eprintln!("\x1b[1mSummary\x1b[0m");
    eprintln!("  Downloaded:          {}", s.downloaded);
    if s.updated > 0 {
        eprintln!("  New versions:        {}", s.updated);
    }
    eprintln!("  Already up to date:  {}", s.up_to_date);
    if s.moved > 0 {
        eprintln!("  Moved to new folder: {}", s.moved);
    }
    if s.duplicates > 0 {
        eprintln!("  Duplicates skipped:  {}", s.duplicates);
    }
    if s.descriptions > 0 {
        eprintln!("  Text notes saved:    {}", s.descriptions);
    }
    if s.videos_listed > 0 {
        eprintln!("  Videos listed:       {} (links in each course's Videos.txt)", s.videos_listed);
    }
    if s.retries > 0 {
        eprintln!("  Retries:             {}", s.retries);
    }
    if s.failed.is_empty() {
        eprintln!("  Failed:              0");
    } else {
        eprintln!("  \x1b[1;31mFailed:              {}\x1b[0m", s.failed.len());
        for (file, reason) in &s.failed {
            eprintln!("    - {file}: {reason}");
        }
    }
    if !s.unavailable.is_empty() {
        eprintln!(
            "  \x1b[1;33mNot available:       {}\x1b[0m (removed from the CMS or over max_file_size; not retried this run)",
            s.unavailable.len()
        );
        for (file, reason) in &s.unavailable {
            eprintln!("    - {file}: {reason}");
        }
    }
    if !s.warnings.is_empty() {
        eprintln!("  \x1b[1;33mWarnings:\x1b[0m");
        for w in &s.warnings {
            eprintln!("    - {w}");
        }
    }
    if s.login_rejected {
        eprintln!(
            "\n  The CMS stopped accepting your login during the run. Check your username and \
             password in config.toml (or pass -u/-p), then run again."
        );
    }
    eprintln!();
}

fn spinner(message: impl Into<String>) -> Result<ProgressBar, Box<dyn Error>> {
    let bar = ProgressBar::new_spinner();
    bar.enable_steady_tick(Duration::from_millis(80));
    bar.set_style(ProgressStyle::with_template("{spinner:.cyan.bold} {msg:.bold}")?);
    bar.set_message(message.into());
    Ok(bar)
}

/// Lets the student choose courses. `None` means "all of them"; an empty list means
/// they confirmed without selecting anything.
fn pick_courses(courses: &[Course]) -> Result<Option<Vec<Course>>, Box<dyn Error>> {
    let selection = MultiSelect::with_theme(&ColorfulTheme::default())
        .with_prompt("Select courses with Space, confirm with Enter (Esc downloads all)")
        .items(courses)
        .interact_opt()?;

    match selection {
        None => Ok(None),
        Some(picked) => Ok(Some(picked.iter().map(|&i| courses[i].clone()).collect())),
    }
}

fn unknown_course_ids(missing: &[i32], courses: &[Course]) -> String {
    let missing: Vec<String> = missing.iter().map(|id| id.to_string()).collect();
    let mut msg = format!(
        "no course with ID {} on your CMS account. Your courses are:\n",
        missing.join(", ")
    );
    for c in courses {
        msg.push_str(&format!("  {:>6}  {} - {} ({})\n", c.course_id, c.code, c.title, c.season));
    }
    msg.push_str("Use these IDs with --courses, e.g. --courses=");
    msg.push_str(
        &courses
            .iter()
            .take(2)
            .map(|c| c.course_id.to_string())
            .collect::<Vec<_>>()
            .join(","),
    );
    msg
}

fn run(args: Args) -> Result<Outcome, Box<dyn Error>> {
    let overrides = CliOverrides {
        config_path: args.config,
        username: args.username,
        password: args.password,
        save_path: args.path,
    };

    let config = Config::resolve(overrides)?;

    // Taken before logging in, so a second run started by mistake stops at once.
    // Held until the end of the run.
    let _lock = downloader::lock_save_folder(&config.download_options.save_path)?;

    let bar = spinner("Logging in to the CMS...")?;
    let mut client = AuthenticatedClient::new();
    client.authenticate(&config.credentials)?;

    // The login is only known to work once the first page loads.
    let fetched_courses: Vec<Course> = match CoursesParser::new().parse(&mut client) {
        Ok(courses) => courses.deduplicate(),
        Err(e) => {
            bar.finish_and_clear();
            return Err(e.into());
        }
    };
    bar.finish_with_message(format!(
        "Logged in as {}. Found {} course(s).",
        config.credentials.username,
        fetched_courses.len()
    ));
    eprintln!();

    // Only now is the login known to be right, so only now is it remembered.
    match config.save_if_changed() {
        Ok(true) => eprintln!("Settings saved to {}.\n", config.path.display()),
        Ok(false) => {}
        Err(e) => eprintln!("\x1b[1;33mWarning:\x1b[0m could not save your settings: {e}\n"),
    }

    if fetched_courses.is_empty() {
        eprintln!(
            "Your CMS account has no courses listed right now (they appear once you are \
             enrolled). Nothing to download."
        );
        return Ok(Outcome::Complete);
    }

    let mut courses = fetched_courses;
    if let Some(ids) = args.courses.filter(|ids| !ids.is_empty()) {
        courses = courses
            .find_by_ids(&ids)
            .map_err(|missing| unknown_course_ids(&missing, &courses))?;
        eprintln!("Downloading {} selected course(s).\n", courses.len());
    } else if args.pick || config.general_options.interactive_filtering {
        if std::io::stdin().is_terminal() && std::io::stderr().is_terminal() {
            match pick_courses(&courses)? {
                Some(picked) if picked.is_empty() => {
                    eprintln!("No course selected (use Space to select, Enter to confirm). Nothing to download.");
                    return Ok(Outcome::Complete);
                }
                Some(picked) => courses = picked,
                None => {}
            }
        } else if args.pick {
            return Err("--pick needs an interactive terminal; use --courses=ID,... instead".into());
        } else {
            eprintln!("Not running in a terminal: downloading all courses.\n");
        }
    }

    let mut course_content: HashMap<Course, Vec<Content>> = HashMap::new();
    let mut total_count = 0;
    let mut failed_courses: Vec<(String, String)> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    for course in courses {
        let bar = spinner(format!("Reading {} - {}...", course.code, course.title))?;

        let page = match course.parse_page(&mut client) {
            Ok(page) => page,
            Err(e) => {
                bar.finish_with_message(format!("Could not read {}: {e}", course.title));
                failed_courses.push((
                    format!("{} - {} (whole course page)", course.code, course.title),
                    e.to_string(),
                ));
                continue;
            }
        };

        if page.skipped_cards > 0 {
            warnings.push(format!(
                "{} item(s) on the page of {} could not be read and were skipped (the CMS \
                 page layout may have changed)",
                page.skipped_cards, course.title
            ));
        }
        let size = page.items.len();
        bar.finish_with_message(format!("{} - {}: {size} item(s)", course.code, course.title));
        total_count += size;
        course_content.insert(course, page.items);
    }

    eprintln!("\x1b[1mFound {total_count} item(s) in total.\x1b[0m");

    let mut summary = course_content.download(config.download_options, &config.credentials)?;
    summary.failed.extend(failed_courses);
    summary.warnings.extend(warnings);
    summary.failed.sort();
    print_summary(&summary);

    if summary.failed.is_empty() {
        Ok(Outcome::Complete)
    } else {
        eprintln!(
            "{} item(s) failed; run cms_dl again to retry them.",
            summary.failed.len()
        );
        Ok(Outcome::SomeFailed)
    }
}
