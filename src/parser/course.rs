use super::{
    AuthenticatedClient, CourseBuilder, Courses, CoursesParser, GetHtmlExt, Parsable, Regex,
    Selector, error, fix_html,
};

impl Parsable<Courses> for CoursesParser
where
    CoursesParser: GetHtmlExt,
{
    fn parse(&self, client: &mut AuthenticatedClient) -> Result<Courses, error::Error> {
        let document = self.get_html(client)?;

        let course_selector = Selector::parse("td")?;
        let courses_selector = Selector::parse(
            "#ContentPlaceHolderright_ContentPlaceHoldercontent_GridViewcourses > tbody > tr",
        )?;

        let re = Regex::new(r"(?i)\(\|(?P<code>[A-Za-z0-9]+)\|\)\s+(?P<name>[^()]+)")?;

        let mut courses_list = Vec::new();
        for courses in document.select(&courses_selector) {
            let mut course = courses.select(&course_selector).skip(1);

            let title = course.next();
            let active = course.next();
            let season = course.next();

            let course_id = course.next();
            let season_id = course.next();

            if let Some(course_id) = course_id
                && let Some(season_id) = season_id
            {
                // Skip rows (headers, pagers) whose ID cells aren't numbers.
                let (Ok(course_id), Ok(season_id)) = (
                    course_id.text().collect::<String>().trim().parse(),
                    season_id.text().collect::<String>().trim().parse(),
                ) else {
                    continue;
                };

                let mut course_builder = CourseBuilder::new(course_id, season_id);

                if let Some(title) = title
                    && let Some(caps) = re.captures(&fix_html(title.text().collect()))
                {
                    course_builder.code(caps["code"].trim().to_string().to_uppercase());
                    course_builder.title(caps["name"].trim().to_string());
                }

                if let Some(active) = active {
                    course_builder.is_active(
                        active.text().collect::<String>().trim().eq_ignore_ascii_case("active"),
                    );
                }

                if let Some(season) = season {
                    course_builder.season(season.text().collect::<String>().trim().to_string());
                }

                courses_list.push(course_builder.build());
            }
        }

        Ok(courses_list)
    }
}
