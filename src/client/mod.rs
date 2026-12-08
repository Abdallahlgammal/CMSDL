use curl::easy::{Auth, Easy};

use super::{
    config::Credentials,
    parser::models::course::{Course, CoursesParser},
};

pub mod error;

const CMS_BASE_URL: &str = "https://cms.giu-uni.de/";

/// The CMS address. `CMSDL_BASE_URL` overrides it, which the end-to-end tests use to
/// point the tool at a local mock server.
pub fn base_url() -> String {
    match std::env::var("CMSDL_BASE_URL") {
        Ok(url) if !url.trim().is_empty() => format!("{}/", url.trim().trim_end_matches('/')),
        _ => CMS_BASE_URL.to_string(),
    }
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

        Ok(())
    }

    pub fn get(&mut self, url: &str) -> Result<String, error::Error> {
        self.handle.url(url)?;

        let mut response_data = Vec::new();
        {
            let mut transfer = self.handle.transfer();
            transfer.write_function(|data| {
                response_data.extend_from_slice(data);
                Ok(data.len())
            })?;
            transfer.perform()?;
        }

        let status = self.handle.response_code().unwrap_or(0);
        let body = String::from_utf8_lossy(&response_data).into_owned();

        dump_html(url, &body);

        if status == 401 {
            return Err(error::Error::Unauthorized);
        }
        if !(200..300).contains(&status) {
            return Err(error::Error::HttpStatus(status, url.to_string()));
        }

        Ok(body)
    }
}

/// When the `CMSDL_DUMP_DIR` environment variable is set, every fetched page is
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
