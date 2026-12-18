use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
    #[error("failed to parse css selector: {0}")]
    Selector(String),

    #[error("{0}")]
    Client(#[from] crate::client::error::Error),

    #[error(
        "could not find the course list on the CMS home page — the page layout may have \
         changed, or the login did not work"
    )]
    CourseListNotFound,

    #[error(
        "found the course list on the CMS home page but could not read any of its {0} row(s) \
         — the page layout may have changed"
    )]
    CourseRowsUnreadable(usize),

    #[error(
        "the course list on the CMS home page has columns this version doesn't know ({0}) \
         — the page layout may have changed"
    )]
    CourseColumnsUnknown(String),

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
