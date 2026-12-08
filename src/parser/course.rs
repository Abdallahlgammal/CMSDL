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

    // Columns are found by their header names, so an added or removed column
    // doesn't shift them; without headers the usual order is assumed.
    let header_selector = Selector::parse("th")?;
    let mut columns = Columns::default();
    if let Some(header) = document
        .select(&row_selector)
        .find(|r| r.select(&header_selector).next().is_some())
    {
        let names: Vec<String> = header
            .select(&header_selector)
            .map(|h| collapse_ws(&h.text().collect::<String>()).to_ascii_lowercase())
            .collect();
        let find = |want: &[&str]| names.iter().position(|n| want.contains(&n.as_str()));
        if let (Some(course_id), Some(season_id)) = (find(&["id", "course id"]), find(&["seasonid", "season id"])) {
            columns = Columns {
                title: find(&["name", "course", "course name"]).unwrap_or(1),
                active: find(&["active", "status"]),
                season: find(&["season", "semester"]),
                course_id,
                season_id,
            };
        }
    }

    let mut courses_list = Vec::new();
    let mut data_rows = 0;
    for row in document.select(&row_selector) {
        let cells: Vec<_> = row.select(&cell_selector).collect();
        if cells.is_empty() {
            continue; // the header row
        }
        data_rows += 1;

        let title = cells.get(columns.title).copied();
        let active = columns.active.and_then(|i| cells.get(i).copied());
        let season = columns.season.and_then(|i| cells.get(i).copied());

        let course_id = cells.get(columns.course_id).copied();
        let season_id = cells.get(columns.season_id).copied();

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

    // Rows that are all unreadable mean the layout changed, not that you have no
    // courses. (A pager row alone is not worth an error.)
    if courses_list.is_empty() && data_rows > 1 {
        return Err(Error::CourseRowsUnreadable(data_rows));
    }
    Ok(courses_list)
}

/// Positions of the course table's columns.
struct Columns {
    title: usize,
    active: Option<usize>,
    season: Option<usize>,
    course_id: usize,
    season_id: usize,
}

impl Default for Columns {
    /// The order the CMS uses: button, name, active, season, id, season id.
    fn default() -> Self {
        Self { title: 1, active: Some(2), season: Some(3), course_id: 4, season_id: 5 }
    }
}
