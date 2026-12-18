use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
    /// Shows curl's own description (and its extra detail, e.g. which host could
    /// not be resolved) so the cause is visible to the student.
    #[error("{}", describe_curl(.0))]
    Curl(#[from] curl::Error),

    #[error("authentication failed (HTTP 401): check your username and password")]
    Unauthorized,

    #[error("the CMS page {0} is larger than any real page (over 32 MB); stopped reading it")]
    PageTooLarge(String),

    #[error("unexpected HTTP status {0} while fetching {1}")]
    HttpStatus(u32, String),
}

fn describe_curl(err: &curl::Error) -> String {
    let mut msg = format!("network error: {err} (curl code {})", err.code());
    if err.is_operation_timedout() {
        msg.push_str(" — the CMS did not respond in time; check your connection and try again");
    } else if err.is_couldnt_resolve_host() || err.is_couldnt_connect() {
        msg.push_str(" — could not reach the CMS; check your internet connection");
    }
    msg
}
