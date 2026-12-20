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
    let row_selector = Selector::parse(&format!(
        "#{COURSES_TABLE_ID} > tbody > tr, #{COURSES_TABLE_ID} > thead > tr, #{COURSES_TABLE_ID} > tr"
    ))?;
    let checkbox_selector = Selector::parse("input[type=checkbox]")?;

    if document.select(&table_selector).next().is_none() {
        return Err(Error::CourseListNotFound);
    }

    // Columns are found by their header names, so an added or removed column
    // doesn't shift them; only a table without headers is read by position.
    let mut columns = Columns::default();
    if let Some(header) = document
        .select(&row_selector)
        .find(|r| !cells_of(*r, "th").is_empty())
    {
        let names: Vec<String> = cells_of(header, "th")
            .iter()
            .map(|h| {
                collapse_ws(&h.text().collect::<String>())
                    .to_ascii_lowercase()
                    .replace([' ', '_', '-'], "")
            })
            .collect();
        let find = |want: &[&str]| names.iter().position(|n| want.contains(&n.as_str()));
        let (Some(course_id), Some(season_id)) = (find(&["id", "courseid"]), find(&["seasonid"]))
        else {
            return Err(Error::CourseColumnsUnknown(names.join(", ")));
        };
        columns = Columns {
            title: find(&["name", "course", "coursename", "title"]).unwrap_or(1),
            active: find(&["active", "status", "isactive"]),
            season: find(&["season", "semester", "seasonname"]),
            course_id,
            season_id,
        };
    }
    let needed = [
        Some(columns.title),
        Some(columns.course_id),
        Some(columns.season_id),
    ]
    .into_iter()
    .flatten()
    .max()
    .unwrap_or(0)
        + 1;

    let mut courses_list = Vec::new();
    let mut data_rows = 0;
    for row in document.select(&row_selector) {
        let cells = cells_of(row, "td");
        // The header row, and pager rows (a single cell spanning the table).
        if cells.len() < 2 {
            continue;
        }
        data_rows += 1;
        if cells.len() < needed {
            continue;
        }

        let title = cells.get(columns.title).copied();
        let active = columns.active.and_then(|i| cells.get(i).copied());
        let season = columns.season.and_then(|i| cells.get(i).copied());

        let course_id = cells[columns.course_id];
        let season_id = cells[columns.season_id];

        // Skip rows whose ID cells aren't numbers.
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
                Some(id) if id.as_str().parse::<i32>().ok() != Some(course_id) => raw
                    [caps.name("name").map_or(0, |m| m.start())..]
                    .trim()
                    .to_string(),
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
            // Text ("Active", "True") or a ticked checkbox.
            let text = collapse_ws(&active.text().collect::<String>()).to_ascii_lowercase();
            let ticked = active
                .select(&checkbox_selector)
                .next()
                .is_some_and(|c| c.value().attr("checked").is_some());
            course_builder
                .is_active(ticked || matches!(text.as_str(), "active" | "true" | "yes" | "1"));
        }

        if let Some(season) = season {
            course_builder.season(collapse_ws(&season.text().collect::<String>()));
        }

        courses_list.push(course_builder.build());
    }

    // Course rows that are all unreadable mean the layout changed, not that you
    // have no courses.
    if courses_list.is_empty() && data_rows > 0 {
        return Err(Error::CourseRowsUnreadable(data_rows));
    }
    Ok(courses_list)
}

/// Only a row's own cells: a pager row holds a nested table whose cells must not be
/// read as columns.
fn cells_of<'a>(row: scraper::ElementRef<'a>, tag: &str) -> Vec<scraper::ElementRef<'a>> {
    row.children()
        .filter_map(scraper::ElementRef::wrap)
        .filter(|c| c.value().name().eq_ignore_ascii_case(tag))
        .collect()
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
        Self {
            title: 1,
            active: Some(2),
            season: Some(3),
            course_id: 4,
            season_id: 5,
        }
    }
}
