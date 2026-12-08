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
/// spaces) into a single space and trims both ends. Invisible characters
/// (zero-width spaces, joiners, byte-order marks) are dropped.
fn collapse_ws(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}'))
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
