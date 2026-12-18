use regex::Regex;
use scraper::Selector;

pub mod content;
pub mod course;
pub mod error;

#[cfg(test)]
pub(crate) use content::parse_content;
#[cfg(test)]
pub(crate) use course::parse_courses;

/// Collapses every run of whitespace (including tabs, newlines and non-breaking
/// spaces) into a single space and trims both ends. Invisible characters are
/// dropped: zero-width spaces, text-direction marks (common around Arabic text),
/// soft hyphens and byte-order marks. Zero-width joiners stay, since Persian words
/// and emoji need them.
fn collapse_ws(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !matches!(
                c,
                '\u{ad}'
                    | '\u{200b}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2060}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{feff}'
            )
        })
        .collect::<String>()
        .split(|c: char| c.is_whitespace() || c == '\u{a0}')
        .filter(|w| !w.is_empty())
        .collect::<Vec<&str>>()
        .join(" ")
}

pub trait Parsable<O> {
    fn parse(&self, client: &mut AuthenticatedClient) -> Result<O, error::Error>;
}

pub mod models;

use super::client::{AuthenticatedClient, GetHtmlExt};
use models::{content::ContentBuilder, course::CourseBuilder};

pub use models::content::{Content, ContentType};
pub use models::course::{Course, Courses, CoursesParser};

#[cfg(test)]
mod tests;
