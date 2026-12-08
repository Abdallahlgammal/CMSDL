use std::sync::LazyLock;

use super::{
    AuthenticatedClient, CourseBuilder, Courses, CoursesParser, GetHtmlExt, Parsable, Regex,
    Selector, collapse_ws, error::Error,
};

const COURSES_TABLE_ID: &str = "ContentPlaceHolderright_ContentPlaceHoldercontent_GridViewcourses";

/// `(|CODE|) Course Name (A2) (101)` -> code `CODE`, name `Course Name (A2)`.
/// Only the trailing numeric `(<course id>)` is stripped; section suffixes stay.
static COURSE_ROW_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\(\|(?P<code>[^|]+)\|\)\s*(?P<name>.*?)\s*(?:\(\s*(?P<id>\d+)\s*\))?$")
        .expect("valid course row regex")
});

/// Fallback when a row doesn't follow the `(|CODE|) Name (id)` format.
static TRAILING_ID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<name>.*?)\s*(?:\(\s*(?P<id>\d+)\s*\))?$").expect("valid trailing id regex")
});

impl Parsable<Courses> for CoursesParser
where
    CoursesParser: GetHtmlExt,
{
    fn parse(&self, client: &mut AuthenticatedClient) -> Result<Courses, Error> {
        let document = self.get_html(client)?;
        parse_courses(&document)
    }
}

/// Parses the course list (the GridView table) from the CMS home page.
///
/// Returns [`Error::CourseListNotFound`] when the table isn't on the page, which
/// usually means the layout changed or the login didn't actually work.
pub fn parse_courses(document: &scraper::Html) -> Result<Courses, Error> {
    let table_selector = Selector::parse(&format!("#{COURSES_TABLE_ID}"))?;
    let row_selector = Selector::parse(&format!("#{COURSES_TABLE_ID} > tbody > tr"))?;
    let cell_selector = Selector::parse("td")?;

    if document.select(&table_selector).next().is_none() {
        return Err(Error::CourseListNotFound);
    }

    let mut courses_list = Vec::new();
    for row in document.select(&row_selector) {
        let mut cells = row.select(&cell_selector).skip(1);

        let title = cells.next();
        let active = cells.next();
        let season = cells.next();

        let course_id = cells.next();
        let season_id = cells.next();

        let (Some(course_id), Some(season_id)) = (course_id, season_id) else {
            continue;
        };

        // Skip rows (headers, pagers) whose ID cells aren't numbers.
        let (Ok(course_id), Ok(season_id)) = (
            collapse_ws(&course_id.text().collect::<String>()).parse(),
            collapse_ws(&season_id.text().collect::<String>()).parse(),
        ) else {
            continue;
        };

        let mut course_builder = CourseBuilder::new(course_id, season_id);

        if let Some(title) = title {
            let raw = collapse_ws(&title.text().collect::<String>());
            // The trailing "(number)" is only dropped when it is this row's course
            // ID; "Seminar (2)" or "Topics (2024)" keep theirs.
            let name = |caps: &regex::Captures<'_>| match caps.name("id") {
                Some(id) if id.as_str().parse::<i32>().ok() != Some(course_id) => {
                    raw[caps.name("name").map_or(0, |m| m.start())..].trim().to_string()
                }
                _ => caps["name"].trim().to_string(),
            };
            if let Some(caps) = COURSE_ROW_RE.captures(&raw) {
                course_builder.code(caps["code"].trim().to_uppercase());
                course_builder.title(name(&caps));
            } else if let Some(caps) = TRAILING_ID_RE.captures(&raw) {
                course_builder.title(name(&caps));
            }
        }

        if let Some(active) = active {
            course_builder.is_active(
                collapse_ws(&active.text().collect::<String>()).eq_ignore_ascii_case("active"),
            );
        }

        if let Some(season) = season {
            course_builder.season(collapse_ws(&season.text().collect::<String>()));
        }

        courses_list.push(course_builder.build());
    }

    Ok(courses_list)
}
