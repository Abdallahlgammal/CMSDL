use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
    #[error(transparent)]
    Curl(#[from] curl::Error),

    #[error("authentication failed (HTTP 401): check your username and password")]
    Unauthorized,

    #[error("unexpected HTTP status {0} while fetching {1}")]
    HttpStatus(u32, String),
}
