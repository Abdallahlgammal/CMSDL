use std::{sync::OnceLock, time::Duration};

use curl::easy::{Auth, Easy};

use super::{
    config::Credentials,
    parser::models::course::{Course, CoursesParser},
};

pub mod error;

const CMS_BASE_URL: &str = "https://cms.giu-uni.de/";

/// The CMS address. `CMSDL_BASE_URL` overrides it, which the end-to-end tests use to
/// point the tool at a local mock server. The override is only honoured for `https://`
/// URLs, or `http://` on the local machine, so credentials never travel over plain
/// HTTP to another host; otherwise a warning is printed once and the real CMS is used.
pub fn base_url() -> String {
    static BASE_URL: OnceLock<String> = OnceLock::new();
    BASE_URL
        .get_or_init(|| {
            let override_url = std::env::var("CMSDL_BASE_URL").ok();
            let (url, warning) = resolve_base_url(override_url.as_deref());
            if let Some(warning) = warning {
                eprintln!("warning: {warning}");
            }
            url
        })
        .clone()
}

/// Picks the CMS address from an optional override; returns the address and, when
/// the override had to be ignored, a warning explaining why.
fn resolve_base_url(override_url: Option<&str>) -> (String, Option<String>) {
    let Some(url) = override_url.map(str::trim).filter(|u| !u.is_empty()) else {
        return (CMS_BASE_URL.to_string(), None);
    };

    if is_allowed_override(url) {
        (format!("{}/", url.trim_end_matches('/')), None)
    } else {
        // Never echo a user name or password that was put in the address.
        let shown = if url.contains('@') { "(an address containing '@')" } else { url };
        (
            CMS_BASE_URL.to_string(),
            Some(format!(
                "ignoring CMSDL_BASE_URL={shown}: only https:// URLs (or http:// on localhost) without a user name, password, query or fragment are allowed, so your password is never sent unencrypted; using {CMS_BASE_URL}"
            )),
        )
    }
}

fn is_allowed_override(url: &str) -> bool {
    // Credentials, queries and fragments in the base address would end up in every
    // request (and in error messages).
    if url.contains(['@', '?', '#']) || url.chars().any(char::is_whitespace) {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("https://") {
        return !rest.is_empty();
    }
    let Some(rest) = lower.strip_prefix("http://") else {
        return false;
    };

    // Authority = up to the first '/', '?' or '#'; drop any userinfo.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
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
        self.handle.ssl_options(curl::easy::SslOpt::new().revoke_best_effort(true))?;

        Ok(())
    }

    pub fn get(&mut self, url: &str) -> Result<String, error::Error> {
        self.handle.url(url)?;

        let mut response_data = Vec::new();
        {
            let mut transfer = self.handle.transfer();
            transfer.write_function(|data| {
                // A CMS page is far smaller; anything bigger is not a page.
                if response_data.len() + data.len() > MAX_PAGE_BYTES {
                    return Ok(0);
                }
                response_data.extend_from_slice(data);
                Ok(data.len())
            })?;
            transfer.perform()?;
        }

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

    fn accepted(url: &str) -> bool {
        let (resolved, warning) = resolve_base_url(Some(url));
        resolved != CMS_BASE_URL && warning.is_none()
    }

    #[test]
    fn base_url_defaults_without_override() {
        assert_eq!(resolve_base_url(None), (CMS_BASE_URL.to_string(), None));
        assert_eq!(
            resolve_base_url(Some("  ")),
            (CMS_BASE_URL.to_string(), None)
        );
    }

    #[test]
    fn base_url_accepts_https_and_local_http() {
        assert_eq!(
            resolve_base_url(Some("https://mirror.example.org/cms//")).0,
            "https://mirror.example.org/cms/"
        );
        assert!(accepted("http://localhost:8080"));
        assert!(accepted("http://127.0.0.1:3000/"));
        assert!(accepted("http://[::1]:9000/path"));
        assert!(accepted("HTTP://LOCALHOST"));
    }

    #[test]
    fn base_url_rejects_plain_http_to_other_hosts() {
        for url in [
            "http://example.org",
            "http://localhost.example.org",
            "http://127.0.0.1.example.org/",
            "http://localhost@evil.example.org",
            "ftp://localhost",
            "localhost:8080",
            "https://user:secret@mirror.example.org",
            "https://mirror.example.org/?next=evil",
            "https://mirror.example.org/#x",
            "https://mirror.example.org/a b",
        ] {
            let (resolved, warning) = resolve_base_url(Some(url));
            assert_eq!(resolved, CMS_BASE_URL, "{url} should be ignored");
            assert!(warning.is_some(), "{url} should warn");
            assert!(!warning.unwrap().contains("secret"), "never echo a password");
        }
    }
}
