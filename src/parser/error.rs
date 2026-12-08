use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
    #[error("failed to parse regex expression: {0}")]
    Regex(#[from] regex::Error),

    #[error("failed to parse css selector: {0}")]
    Selector(String),

    #[error("{0}")]
    Client(#[from] crate::client::error::Error),

    #[error("failed to parse ID: {0}")]
    ParseInt(#[from] std::num::ParseIntError),

    #[error(
        "could not find the course list on the CMS home page — the page layout may have \
         changed, or the login did not work"
    )]
    CourseListNotFound,

    #[error(
        "could not find any course content on the course page — the page layout may have \
         changed, or the login did not work"
    )]
    ContentContainerNotFound,
}

impl<'a> From<scraper::error::SelectorErrorKind<'a>> for Error {
    fn from(err: scraper::error::SelectorErrorKind<'a>) -> Self {
        Error::Selector(err.to_string())
    }
}
