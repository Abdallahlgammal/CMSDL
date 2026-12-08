use regex::Regex;
use scraper::Selector;

pub mod content;
pub mod course;
pub mod error;

pub use content::{ContentPage, parse_content};
pub use course::parse_courses;

/// Collapses every run of whitespace (including tabs, newlines and non-breaking
/// spaces) into a single space and trims both ends.
fn collapse_ws(s: &str) -> String {
    s.split(|c: char| c.is_whitespace() || c == '\u{a0}')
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
