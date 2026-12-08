pub mod client;
use client::AuthenticatedClient;

pub mod parser;
use parser::{Content, Course, CoursesParser, Parsable};

pub mod downloader;
use downloader::Download;

pub mod utils;
use utils::CourseFilter;

pub mod config;
use config::{Config, Credentials, DownloadOptions, GeneralOptions};

use clap::Parser;
use dialoguer::{MultiSelect, theme::ColorfulTheme};
use indicatif::{ProgressBar, ProgressStyle};

use std::{collections::HashMap, error::Error, path::PathBuf, time::Duration};

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub const DEFAULT_MAX_CONCURRENCY: usize = 3;

/// CLI app to download & sync content from GIU CMS.
#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
struct Args {
    /// Your GIU account username.
    #[arg(short, long)]
    username: Option<String>,

    /// Your GIU account pasword.
    #[arg(short, long)]
    password: Option<String>,

    /// Where all downloaded content is saved.
    #[arg(long)]
    path: Option<PathBuf>,

    /// Course IDs to download (downloads all if not specified) [e.g: --courses=34,2488]
    #[arg(long, value_delimiter = ',')]
    courses: Option<Vec<i32>>,
}

fn main() {
    if let Err(e) = run() {
        eprintln!("[1;31mError:[0m {e}");
        std::process::exit(1);
    }
}

fn print_summary(s: &downloader::Summary) {
    eprintln!();
    eprintln!("[1mSummary[0m");
    eprintln!("  Downloaded:          {}", s.downloaded);
    if s.updated > 0 {
        eprintln!("  New versions:        {}", s.updated);
    }
    eprintln!("  Already up to date:  {}", s.up_to_date);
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
        eprintln!("  [1;31mFailed:              {}[0m", s.failed.len());
        for (file, reason) in &s.failed {
            eprintln!("    - {file}: {reason}");
        }
    }
    eprintln!();
}

fn run() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();

    let config: Config;

    let mut courses_to_dl = Vec::new();
    if let Some(courses) = args.courses {
        courses_to_dl = courses;
    }

    if let Some(username) = args.username
        && let Some(password) = args.password
        && let Some(save_path) = args.path
    {
        config = Config {
            credentials: Credentials::new(&username, &password),
            general_options: GeneralOptions::default(),
            download_options: DownloadOptions {
                max_concurrency: None,
                max_file_size: None,
                save_path,
            },
        };

        config.save()?;
    } else {
        config = Config::load()?;
    }

    let bar = ProgressBar::new_spinner();
    bar.enable_steady_tick(Duration::from_millis(10));
    bar.set_style(ProgressStyle::with_template(
        "{spinner:.cyan.bold} {msg:.bold}",
    )?);

    bar.set_message("Authenticating Client...");

    let mut client = AuthenticatedClient::new();
    client.authenticate(&config.credentials)?;

    bar.finish_with_message(format!(
        "Successfully authenticated user: {}",
        config.credentials.username
    ));
    eprintln!("\n");

    bar.reset();
    bar.enable_steady_tick(Duration::from_millis(10));
    bar.set_message("Scraping Courses...");

    let fetched_courses: Vec<Course> = CoursesParser::new().parse(&mut client)?.deduplicate();

    bar.finish_with_message(format!("Got {} Courses.", fetched_courses.len()));
    eprintln!("\n");

    let mut courses = fetched_courses;
    if config.general_options.interactive_filtering {
        let selection = MultiSelect::with_theme(&ColorfulTheme::default())
            .with_prompt("Select courses to download. (ESC or 'q' to download all)")
            .items_checked(
                courses
                    .iter()
                    .cloned()
                    .map(|x| (x, false))
                    .collect::<Vec<(Course, bool)>>(),
            )
            .interact_opt()?;

        if let Some(selection_idcs) = selection {
            courses = selection_idcs.iter().map(|&i| courses[i].clone()).collect();
        }
    }

    if !courses_to_dl.is_empty() {
        courses = match courses.find_by_ids(&courses_to_dl) {
            Ok(found) => found,
            Err(missing) => {
                let missing: Vec<String> = missing.iter().map(|id| id.to_string()).collect();
                let mut msg = format!(
                    "no course with ID {} on your CMS account. Your courses are:
",
                    missing.join(", ")
                );
                for c in &courses {
                    msg.push_str(&format!("  {:>6}  {} - {} ({})
", c.course_id, c.code, c.title, c.season));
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
                return Err(msg.into());
            }
        };
        eprintln!("Downloading {} selected course(s).
", courses.len());
    }

    let mut course_content: HashMap<Course, Vec<Content>> = HashMap::new();

    let mut total_count = 0;
    let mut failed_courses: Vec<(String, String)> = Vec::new();
    for course in courses {
        bar.reset();
        bar.enable_steady_tick(Duration::from_millis(10));
        bar.set_message(format!("Scraping {} Content...", course.title));

        let content = match course.parse(&mut client) {
            Ok(content) => content,
            Err(e) => {
                bar.finish_with_message(format!("Failed to scrape {}: {e}", course.title));
                eprintln!();
                failed_courses.push((
                    format!("{} - {} (whole course page)", course.code, course.title),
                    e.to_string(),
                ));
                continue;
            }
        };

        let size = content.len();

        course_content.insert(course, content);

        bar.finish_with_message(format!("Got {} Files.", size));
        total_count += size;
        eprintln!();
    }

    eprintln!("\x1b[1mGot {} Total Files.\x1b[0m", total_count);

    let mut summary = course_content.download(config.download_options, &config.credentials)?;
    summary.failed.extend(failed_courses);
    print_summary(&summary);

    if !summary.failed.is_empty() {
        return Err(format!(
            "{} file(s) failed to download; run again to retry them",
            summary.failed.len()
        )
        .into());
    }

    Ok(())
}
