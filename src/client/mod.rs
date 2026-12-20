use std::{sync::OnceLock, time::Duration};

use curl::easy::{Auth, Easy};

use super::{
    config::Credentials,
    parser::models::course::{Course, CoursesParser},
};

pub mod error;

const CMS_BASE_URL: &str = "https://cms.giu-uni.de/";

/// Where requests go when `CMSDL_BASE_URL` was set to an address that isn't allowed:
/// nowhere, so neither the real CMS nor another host ever gets the login by mistake.
/// [`check_base_url`] stops the run before this is used.
const REFUSED_BASE_URL: &str = "http://refused.invalid/";

/// The CMS address. `CMSDL_BASE_URL` overrides it, which the end-to-end tests use to
/// point the tool at a local mock server. Only an address on this computer
/// (`localhost`, `127.0.0.1`, `[::1]`) is accepted, so the login can't be sent to
/// another host by changing the environment.
pub fn base_url() -> String {
    resolved_base_url()
        .clone()
        .unwrap_or_else(|_| REFUSED_BASE_URL.to_string())
}

/// Fails when `CMSDL_BASE_URL` is set to an address that isn't allowed. Called before
/// logging in, so the run stops instead of falling back to the real CMS.
pub fn check_base_url() -> Result<(), String> {
    resolved_base_url().clone().map(|_| ())
}

fn resolved_base_url() -> &'static Result<String, String> {
    static BASE_URL: OnceLock<Result<String, String>> = OnceLock::new();
    BASE_URL.get_or_init(|| resolve_base_url(std::env::var("CMSDL_BASE_URL").ok().as_deref()))
}

/// Picks the CMS address from an optional override, or explains why the override
/// can't be used.
fn resolve_base_url(override_url: Option<&str>) -> Result<String, String> {
    let Some(url) = override_url.map(str::trim).filter(|u| !u.is_empty()) else {
        return Ok(CMS_BASE_URL.to_string());
    };

    if is_allowed_override(url) {
        Ok(format!("{}/", url.trim_end_matches('/')))
    } else {
        // Never echo a user name or password that was put in the address.
        let shown = if url.contains('@') {
            "(an address containing '@')"
        } else {
            url
        };
        Err(format!(
            "CMSDL_BASE_URL={shown} is not allowed: it may only point at this computer \
             (http:// or https:// with localhost, 127.0.0.1 or [::1]), without a user name, \
             password, query or fragment. Remove it to use the real CMS"
        ))
    }
}

fn is_allowed_override(url: &str) -> bool {
    // Credentials, queries and fragments in the base address would end up in every
    // request (and in error messages).
    if url.contains(['@', '?', '#']) || url.chars().any(char::is_whitespace) {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    else {
        return false;
    };

    // Authority = up to the first '/'.
    let host_port = rest.split('/').next().unwrap_or("");
    let host = if host_port.starts_with('[') {
        // IPv6 literal: keep the brackets, drop the port.
        match host_port.find(']') {
            Some(end) => &host_port[..=end],
            None => return false,
        }
    } else {
        host_port.split(':').next().unwrap_or("")
    };

    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}
const CMS_HOME: &str = "apps/student/HomePageStn.aspx";
const CMS_COURSE_TEMPLATE: &str = "apps/student/CourseViewStn.aspx";

pub struct AuthenticatedClient {
    handle: Easy,
}

impl Default for AuthenticatedClient {
    fn default() -> AuthenticatedClient {
        Self::new()
    }
}

/// Largest page read into memory.
const MAX_PAGE_BYTES: usize = 32 * 1024 * 1024;

impl AuthenticatedClient {
    pub fn new() -> AuthenticatedClient {
        AuthenticatedClient {
            handle: Easy::new(),
        }
    }

    pub fn authenticate(&mut self, credentials: &Credentials) -> Result<(), curl::Error> {
        self.handle.http_auth(Auth::new().ntlm(true))?;

        self.handle.username(&credentials.username)?;
        self.handle.password(&credentials.password)?;
        self.handle.follow_location(true)?;
        self.handle.cookie_file("")?;

        // Never hang forever on a stalled CMS: give up on slow connects, on
        // transfers that crawl below 1 KiB/s for a minute, and on pages that take
        // longer than three minutes overall.
        self.handle.connect_timeout(Duration::from_secs(30))?;
        self.handle.low_speed_limit(1024)?;
        self.handle.low_speed_time(Duration::from_secs(60))?;
        self.handle.timeout(Duration::from_secs(180))?;
        // Networks that block certificate-revocation servers would otherwise fail
        // every request; the certificate itself is still verified.
        self.handle
            .ssl_options(curl::easy::SslOpt::new().revoke_best_effort(true))?;

        Ok(())
    }

    pub fn get(&mut self, url: &str) -> Result<String, error::Error> {
        self.handle.url(url)?;

        let mut response_data = Vec::new();
        let mut too_large = false;
        let result = {
            let mut transfer = self.handle.transfer();
            transfer.write_function(|data| {
                // A CMS page is far smaller; anything bigger is not a page.
                if response_data.len() + data.len() > MAX_PAGE_BYTES {
                    too_large = true;
                    return Ok(0);
                }
                response_data.extend_from_slice(data);
                Ok(data.len())
            })?;
            transfer.perform()
        };
        if too_large {
            return Err(error::Error::PageTooLarge(url.to_string()));
        }
        result?;

        let status = self.handle.response_code().unwrap_or(0);
        let body = String::from_utf8_lossy(&response_data).into_owned();

        if status == 401 {
            return Err(error::Error::Unauthorized);
        }
        if !(200..300).contains(&status) {
            return Err(error::Error::HttpStatus(status, url.to_string()));
        }

        dump_html(url, &body);

        Ok(body)
    }
}

/// When the `CMSDL_DUMP_DIR` environment variable is set, every successfully fetched page is
/// written there so parser failures can be debugged against the real HTML.
fn dump_html(url: &str, body: &str) {
    let Ok(dir) = std::env::var("CMSDL_DUMP_DIR") else {
        return;
    };

    let name: String = url
        .trim_start_matches(base_url().as_str())
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();

    let dir = std::path::PathBuf::from(dir);
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join(format!("{name}.html")), body);
    }
}

pub trait GetHtmlExt {
    fn get_html(&self, client: &mut AuthenticatedClient) -> Result<scraper::Html, error::Error>;
}

impl GetHtmlExt for CoursesParser {
    fn get_html(&self, client: &mut AuthenticatedClient) -> Result<scraper::Html, error::Error> {
        Ok(scraper::Html::parse_document(
            &client.get(format!("{}{}", base_url(), CMS_HOME).as_str())?,
        ))
    }
}

impl GetHtmlExt for Course {
    fn get_html(&self, client: &mut AuthenticatedClient) -> Result<scraper::Html, error::Error> {
        Ok(scraper::Html::parse_document(
            &client.get(
                format!(
                    "{}{}?id={}&sid={}",
                    base_url(),
                    CMS_COURSE_TEMPLATE,
                    self.course_id,
                    self.season_id,
                )
                .trim(),
            )?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{CMS_BASE_URL, resolve_base_url};

    #[test]
    fn base_url_defaults_without_override() {
        assert_eq!(resolve_base_url(None), Ok(CMS_BASE_URL.to_string()));
        assert_eq!(resolve_base_url(Some("  ")), Ok(CMS_BASE_URL.to_string()));
    }

    #[test]
    fn base_url_accepts_this_computer_only() {
        assert_eq!(
            resolve_base_url(Some("http://127.0.0.1:3000//")).unwrap(),
            "http://127.0.0.1:3000/"
        );
        for url in [
            "http://localhost:8080",
            "https://localhost",
            "http://[::1]:9000/path",
            "HTTP://LOCALHOST",
        ] {
            assert!(resolve_base_url(Some(url)).is_ok(), "{url}");
        }
    }

    #[test]
    fn base_url_refuses_other_hosts_instead_of_falling_back() {
        for url in [
            "http://example.org",
            "https://mirror.example.org/cms/",
            "http://192.168.1.5:8080",
            "http://localhost.example.org",
            "http://127.0.0.1.example.org/",
            "http://localhost@evil.example.org",
            "ftp://localhost",
            "localhost:8080",
            "https://user:secret@localhost",
            "http://localhost/?next=evil",
            "http://localhost/#x",
            "http://localhost/a b",
        ] {
            let err = resolve_base_url(Some(url)).unwrap_err();
            assert!(!err.contains("secret"), "never echo a password: {err}");
        }
    }
}
