//! Parser tests against anonymized fixtures that keep the real CMS markup
//! structure (see `tests/fixtures/`).

use scraper::Html;

use super::{ContentType, error::Error, parse_content, parse_courses};

const HOME: &str = include_str!("../../tests/fixtures/home.html");
const COURSE: &str = include_str!("../../tests/fixtures/course.html");

#[test]
fn parses_every_course_row() {
    let courses = parse_courses(&Html::parse_document(HOME)).unwrap();
    assert_eq!(courses.len(), 3);

    let first = &courses[0];
    assert_eq!(first.code, "TEST101");
    assert_eq!(first.title, "Introduction to Testing");
    assert_eq!(first.season, "Winter 2000");
    assert!(first.is_active);
    assert_eq!((first.course_id, first.season_id), (1001, 99));
}

#[test]
fn keeps_section_suffix_and_decodes_entities() {
    let courses = parse_courses(&Html::parse_document(HOME)).unwrap();
    let c = &courses[1];
    assert_eq!(c.code, "TST-202");
    assert_eq!(c.title, "Communication & Presentation Skills (A2)");
    assert_eq!(c.course_id, 1002);
}

#[test]
fn falls_back_to_raw_title_when_row_format_is_unknown() {
    let courses = parse_courses(&Html::parse_document(HOME)).unwrap();
    let c = &courses[2];
    assert_eq!(c.code, "");
    assert_eq!(c.title, "Placeholder Course Without Code");
    assert!(!c.is_active);
}

#[test]
fn real_course_row_example() {
    let html = format!(
        r#"<table id="ContentPlaceHolderright_ContentPlaceHoldercontent_GridViewcourses">
        <tr><td></td><td>{}</td><td>Active</td><td>Winter</td><td>101</td><td>70</td></tr>
        </table>"#,
        "(|CPS402|) Communication &amp; Presentation Skills (A2) (101)"
    );
    let courses = parse_courses(&Html::parse_document(&html)).unwrap();
    assert_eq!(courses[0].code, "CPS402");
    assert_eq!(courses[0].title, "Communication & Presentation Skills (A2)");
}

#[test]
fn missing_course_table_is_an_error() {
    let doc = Html::parse_document("<html><body><p>Login failed</p></body></html>");
    let err = parse_courses(&doc).unwrap_err();
    assert!(matches!(err, Error::CourseListNotFound));
    assert!(err.to_string().contains("could not find the course list"));
}

#[test]
fn parses_every_content_card() {
    let page = parse_content(&Html::parse_document(COURSE)).unwrap();
    let titles: Vec<&str> = page.items.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Lecture One",
            "Placeholder Time Table",
            "Recorded Session",
            "Course Outline",
            "Sheet One & Notes",
            "Broken Card",
            "Lab Manual Part A",
            "Weekly notes",
        ]
    );
    // A card without a "(Type)" label is still an item, of type Other.
    assert_eq!(page.skipped_cards, 0);
}

#[test]
fn content_types() {
    let page = parse_content(&Html::parse_document(COURSE)).unwrap();
    let types: Vec<ContentType> = page.items.iter().map(|c| c.content_type.clone()).collect();
    assert_eq!(
        types,
        [
            ContentType::LectureSlides,
            ContentType::Other,
            ContentType::VoD,
            ContentType::Other,
            ContentType::Exercise,
            ContentType::Other,
            ContentType::LabManual,
            ContentType::Other,
        ]
    );
}

#[test]
fn descriptions() {
    let page = parse_content(&Html::parse_document(COURSE)).unwrap();
    let outline = page
        .items
        .iter()
        .find(|c| c.title == "Course Outline")
        .unwrap();
    assert_eq!(
        outline.description.as_deref(),
        Some("Outline placeholder\nsecond line\nthird line")
    );
    assert!(
        page.items[0].description.is_none(),
        "empty description div -> None"
    );
}

#[test]
fn download_links_including_hidden_vod_anchor() {
    let page = parse_content(&Html::parse_document(COURSE)).unwrap();
    let links: Vec<Option<&str>> = page
        .items
        .iter()
        .map(|c| c.download_link.as_deref())
        .collect();
    assert_eq!(
        links,
        [
            Some("/Uploads/00/1000/2000/file_one.pdf"),
            Some("/Uploads/00/1000/2000/file_two.pdf"),
            Some("/Uploads/00/1000/2000/video_three.mp4"),
            Some("/Uploads/00/1000/2000/outline.pdf"),
            Some("/Uploads/00/1000/2000/sheet_five.pdf"),
            Some("/Uploads/00/1000/2000/broken.pdf"),
            // anchor with other classes, found through a#download
            Some("/Uploads/00/1000/2000/lab_a.pdf"),
            None,
        ]
    );
}

#[test]
fn missing_content_container_is_an_error() {
    let doc = Html::parse_document("<html><body><p>Session expired</p></body></html>");
    assert!(matches!(
        parse_content(&doc),
        Err(Error::ContentContainerNotFound)
    ));
}

#[test]
fn container_without_cards_is_an_empty_course() {
    let doc = Html::parse_document(
        r#"<div class="card mb-5 weeksdata"><div class="p-3"><div></div></div></div>"#,
    );
    let page = parse_content(&doc).unwrap();
    assert!(page.items.is_empty());
    assert_eq!(page.skipped_cards, 0);
}

#[test]
fn card_without_title_div_is_skipped() {
    let doc = Html::parse_document(
        r#"<div class="card mb-5 weeksdata">
             <div class="card mb-4"><div class="card-body"><p>???</p>
               <a id="download" href="/lost.pdf">Download</a></div></div>
             <div class="card mb-4"><div class="card-body">
               <div id="content1">Untitled Thing (Project)</div><div> </div>
               <div><a id="download" href=" /x.pdf ">Download</a></div>
             </div></div>
           </div>"#,
    );
    let page = parse_content(&doc).unwrap();
    assert_eq!(page.skipped_cards, 1);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].title, "Untitled Thing");
    assert_eq!(page.items[0].content_type, ContentType::Project);
    assert_eq!(page.items[0].description, None);
    assert_eq!(page.items[0].download_link.as_deref(), Some("/x.pdf"));
}

fn one_card(title_html: &str, link_html: &str) -> String {
    format!(
        r#"<div class="card mb-5 weeksdata">
             <div class="card mb-4"><div class="card-body">
               <div id="content1">{title_html}</div><div> </div>
               <div>{link_html}</div>
             </div></div>
           </div>"#
    )
}

#[test]
fn ignores_links_that_are_not_files() {
    for href in [
        "#",
        "#top",
        "javascript:void(0)",
        "JavaScript:download()",
        "mailto:x@y.z",
        "data:,x",
    ] {
        let html = one_card(
            "1 - Notes (Lecture Slides)",
            &format!(
                r#"<a id="download" href="{href}">D</a><a class="contentbtn" href="/real.pdf">D</a>"#
            ),
        );
        let page = parse_content(&Html::parse_document(&html)).unwrap();
        assert_eq!(
            page.items[0].download_link.as_deref(),
            Some("/real.pdf"),
            "{href}"
        );
    }
}

#[test]
fn line_breaks_in_titles_become_spaces() {
    let html = one_card(
        "3 - Lecture<br>Five (Lecture Slides)",
        r#"<a id="download" href="/a.pdf">D</a>"#,
    );
    let page = parse_content(&Html::parse_document(&html)).unwrap();
    assert_eq!(page.items[0].title, "Lecture Five");
}

#[test]
fn only_a_spaced_card_number_is_removed() {
    let html = one_card(
        "10-15 Minute Talk Guide (Assignment)",
        r#"<a id="download" href="/a.pdf">D</a>"#,
    );
    let page = parse_content(&Html::parse_document(&html)).unwrap();
    assert_eq!(page.items[0].title, "10-15 Minute Talk Guide");
    let html = one_card(
        "4 - Sheet 2 (Assignment)",
        r#"<a id="download" href="/a.pdf">D</a>"#,
    );
    let page = parse_content(&Html::parse_document(&html)).unwrap();
    assert_eq!(page.items[0].title, "Sheet 2");
}

#[test]
fn items_in_renamed_cards_are_still_read() {
    // The CMS renamed the card class: the item is still found by its title.
    let doc = Html::parse_document(
        r#"<div class="card mb-5 weeksdata">
             <div class="card mb-3"><div class="card-body">
               <div id="content1">Lecture 1 (Lecture Slides)</div>
               <div><a id="download" href="/a.pdf">D</a></div>
             </div></div>
           </div>"#,
    );
    let page = parse_content(&doc).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].download_link.as_deref(), Some("/a.pdf"));
    assert_eq!(page.skipped_cards, 0);
}

#[test]
fn trailing_number_is_removed_only_when_it_is_the_course_id() {
    let html = r#"<table id="ContentPlaceHolderright_ContentPlaceHoldercontent_GridViewcourses">
        <tr><td></td><td>(|SEM101|) Seminar (2) (101)</td><td>Active</td><td>Winter</td><td>101</td><td>70</td></tr>
        <tr><td></td><td>(|TOP202|) Topics (2024)</td><td>Active</td><td>Winter</td><td>102</td><td>70</td></tr>
        <tr><td></td><td>Plain Course (103)</td><td>Active</td><td>Winter</td><td>103</td><td>70</td></tr>
        </table>"#;
    let courses = parse_courses(&Html::parse_document(html)).unwrap();
    assert_eq!(courses[0].title, "Seminar (2)");
    assert_eq!(courses[1].title, "Topics (2024)");
    assert_eq!(courses[2].title, "Plain Course");
}

fn title_of(inner: &str) -> (String, ContentType) {
    let html = one_card(inner, r#"<a id="download" href="/a.pdf">D</a>"#);
    let page = parse_content(&Html::parse_document(&html)).unwrap();
    assert_eq!(page.items.len(), 1, "{inner}: {page:?}");
    (
        page.items[0].title.clone(),
        page.items[0].content_type.clone(),
    )
}

#[test]
fn titles_and_types_from_the_bold_part() {
    // No type: still an item.
    assert_eq!(
        title_of("<strong>3 - Lecture 3</strong>"),
        ("Lecture 3".into(), ContentType::Other)
    );
    // A badge or nested bracket after the type is ignored.
    assert_eq!(
        title_of("<strong>3 - Notes</strong> (Lecture Slides) <span>new</span>"),
        ("Notes".into(), ContentType::LectureSlides)
    );
    assert_eq!(
        title_of("<strong>3 - Notes</strong> (Other (old))"),
        ("Notes".into(), ContentType::Other)
    );
    // A bracket inside the bold title belongs to the title.
    assert_eq!(
        title_of("<strong>3 - Lecture 3 (Part 1)</strong>"),
        ("Lecture 3 (Part 1)".into(), ContentType::Other)
    );
    assert_eq!(
        title_of("<strong>Lecture 3 (Part 1)</strong> (Lecture Slides)"),
        ("Lecture 3 (Part 1)".into(), ContentType::LectureSlides)
    );
    // Invisible characters don't stop the number or the type from being read.
    assert_eq!(
        title_of("\u{200b}<strong>3 - Lecture 3</strong> (Lecture Slides\u{200b})"),
        ("Lecture 3".into(), ContentType::LectureSlides)
    );
    // Without <strong>, only a known type is split off.
    assert_eq!(
        title_of("Lecture 3 (Part 1)"),
        ("Lecture 3 (Part 1)".into(), ContentType::Other)
    );
    assert_eq!(
        title_of("2 - Lecture 3 (Lecture Slides)"),
        ("Lecture 3".into(), ContentType::LectureSlides)
    );
}

#[test]
fn a_card_number_alone_is_not_a_title() {
    let html = one_card(
        "<strong>3 - </strong>(Lecture Slides)",
        r#"<a id="download" href="/a.pdf">D</a>"#,
    );
    let page = parse_content(&Html::parse_document(&html)).unwrap();
    assert!(page.items.is_empty());
    assert_eq!(page.skipped_cards, 1);
}

#[test]
fn other_content_ids_and_nested_boxes_are_not_items() {
    let doc = Html::parse_document(
        r#"<div class="card mb-5 weeksdata">
             <div id="contentModal">popup</div>
             <div class="card mb-4"><div class="card-body">
               <div id="content1"><strong>Lecture 1</strong> (Lecture Slides)</div><div></div>
               <div><a id="download" href="/a.pdf">D</a></div>
               <div class="card mb-4"><div class="card-body"><p>tip</p></div></div>
             </div></div>
           </div>"#,
    );
    let page = parse_content(&doc).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.skipped_cards, 0, "no false warning");
}

#[test]
fn course_columns_are_found_by_their_headers() {
    // A column was added in front of the IDs.
    let html = r#"<table id="ContentPlaceHolderright_ContentPlaceHoldercontent_GridViewcourses">
        <tr><th></th><th>Name</th><th>Active</th><th>Season</th><th>Credits</th><th>ID</th><th>SeasonId</th></tr>
        <tr><td></td><td>(|SEM101|) Seminar (101)</td><td>Active</td><td>Winter 2026</td><td>6</td><td>101</td><td>70</td></tr>
        </table>"#;
    let courses = parse_courses(&Html::parse_document(html)).unwrap();
    assert_eq!((courses[0].course_id, courses[0].season_id), (101, 70));
    assert_eq!(courses[0].title, "Seminar");
    assert_eq!(courses[0].season, "Winter 2026");
}

#[test]
fn unreadable_course_rows_are_an_error_not_an_empty_list() {
    let html = r#"<table id="ContentPlaceHolderright_ContentPlaceHoldercontent_GridViewcourses">
        <tr><td>(|A|) One</td><td>Active</td></tr>
        <tr><td>(|B|) Two</td><td>Active</td></tr>
        </table>"#;
    let err = parse_courses(&Html::parse_document(html)).unwrap_err();
    assert!(matches!(err, Error::CourseRowsUnreadable(2)), "{err}");
}

fn courses_table(rows: &str) -> String {
    format!(
        r#"<table id="ContentPlaceHolderright_ContentPlaceHoldercontent_GridViewcourses">{rows}</table>"#
    )
}

#[test]
fn unknown_course_id_headers_are_an_error_not_a_guess() {
    let html = courses_table(
        "<tr><th>Name</th><th>Active</th><th>Season</th><th>Credits</th><th>CourseNo</th><th>Term</th></tr>
         <tr><td>(|A|) Alpha (101)</td><td>Active</td><td>W</td><td>6</td><td>101</td><td>70</td></tr>",
    );
    let err = parse_courses(&Html::parse_document(&html)).unwrap_err();
    assert!(matches!(err, Error::CourseColumnsUnknown(_)), "{err}");
    // Spaces and underscores in header names don't matter.
    let html = courses_table(
        "<thead><tr><th></th><th>Course Name</th><th>Credits</th><th>Course_ID</th><th>Season Id</th></tr></thead>
         <tbody><tr><td></td><td>(|A|) Alpha (101)</td><td>6</td><td>101</td><td>70</td></tr></tbody>",
    );
    let courses = parse_courses(&Html::parse_document(&html)).unwrap();
    assert_eq!(
        (
            courses[0].course_id,
            courses[0].season_id,
            courses[0].title.as_str()
        ),
        (101, 70, "Alpha")
    );
}

#[test]
fn a_single_unreadable_course_row_is_an_error() {
    let html = courses_table("<tr><td>(|A|) One</td><td>Active</td></tr>");
    assert!(matches!(
        parse_courses(&Html::parse_document(&html)),
        Err(Error::CourseRowsUnreadable(1))
    ));
}

#[test]
fn a_pager_row_is_not_a_course() {
    let pager: String = (1..=7).map(|n| format!("<td>{n}</td>")).collect();
    let html = courses_table(&format!(
        "<tr><td></td><td>(|A|) Alpha (101)</td><td>Active</td><td>W</td><td>101</td><td>70</td></tr>
         <tr><td colspan=6><table><tr>{pager}</tr></table></td></tr>"
    ));
    let courses = parse_courses(&Html::parse_document(&html)).unwrap();
    assert_eq!(courses.len(), 1);
}

#[test]
fn a_ticked_active_checkbox_counts_as_active() {
    let html = courses_table(
        "<tr><td></td><td>(|A|) Alpha (101)</td><td><input type=checkbox checked disabled></td><td>W</td><td>101</td><td>70</td></tr>
         <tr><td></td><td>(|B|) Beta (102)</td><td><input type=checkbox disabled></td><td>W</td><td>102</td><td>70</td></tr>",
    );
    let courses = parse_courses(&Html::parse_document(&html)).unwrap();
    assert!(courses[0].is_active);
    assert!(!courses[1].is_active);
}

#[test]
fn a_course_page_with_nothing_posted_is_empty_not_an_error() {
    let doc = Html::parse_document(
        r#"<form method="post" action="./CourseViewStn.aspx?id=1&amp;sid=2" id="form1"><p>No content</p></form>"#,
    );
    assert_eq!(parse_content(&doc).unwrap().items.len(), 0);
}

#[test]
fn nested_items_keep_their_own_links() {
    let doc = Html::parse_document(
        r#"<div class="card mb-5 weeksdata">
             <div class="card mb-4"><div class="card-body">
               <div id="content1"><strong>Outer</strong> (Lecture Slides)</div><div></div>
               <div class="card mb-4"><div class="card-body">
                 <div id="content2"><strong>Inner</strong> (Exercise)</div><div></div>
                 <div><a id="download" href="/inner.pdf">D</a></div>
               </div></div>
               <div><a id="download" href="/outer.pdf">D</a></div>
             </div></div>
           </div>"#,
    );
    let page = parse_content(&doc).unwrap();
    let got: Vec<(&str, Option<&str>)> = page
        .items
        .iter()
        .map(|c| (c.title.as_str(), c.download_link.as_deref()))
        .collect();
    assert_eq!(
        got,
        [("Outer", Some("/outer.pdf")), ("Inner", Some("/inner.pdf"))]
    );
    assert_eq!(page.skipped_cards, 0);
}

#[test]
fn links_in_an_untitled_inner_box_belong_to_the_item() {
    let doc = Html::parse_document(
        r#"<div class="card mb-5 weeksdata">
             <div class="card mb-4"><div class="card-body">
               <div id="content1"><strong>Notes</strong> (Lecture Slides)</div><div></div>
               <div class="card mb-4"><a id="download" href="/n.pdf">D</a></div>
             </div></div>
           </div>"#,
    );
    let page = parse_content(&doc).unwrap();
    assert_eq!(page.items[0].download_link.as_deref(), Some("/n.pdf"));
    assert_eq!(page.skipped_cards, 0, "no false warning");
}

#[test]
fn a_second_file_in_a_card_is_its_own_item() {
    let html = one_card(
        "<strong>Sheet</strong> (Exercise)",
        r#"<a id="download" href="/a.pdf">D</a><a id="download" href="/b.pdf">D</a><input class="vodbutton" data-url="/a.pdf">"#,
    );
    let page = parse_content(&Html::parse_document(&html)).unwrap();
    let got: Vec<(&str, Option<&str>)> = page
        .items
        .iter()
        .map(|c| (c.title.as_str(), c.download_link.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            ("Sheet", Some("/a.pdf")),
            ("Sheet (file 2)", Some("/b.pdf"))
        ]
    );
}

#[test]
fn a_wrapped_title_is_read_once() {
    let doc = Html::parse_document(
        r#"<div class="card mb-5 weeksdata">
             <div class="card mb-4"><div class="card-body"><div class="row">
               <div id="content1"><strong>Notes</strong> (Lecture Slides)</div></div>
               <div><a id="download" href="/n.pdf">D</a></div>
             </div></div>
           </div>"#,
    );
    let page = parse_content(&doc).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.skipped_cards, 0);
}

#[test]
fn bold_markup_variants() {
    // An empty or number-only <strong> is not the title.
    assert_eq!(
        title_of("<strong></strong>Lecture One (Lecture Slides)"),
        ("Lecture One".into(), ContentType::LectureSlides)
    );
    assert_eq!(
        title_of("<strong>2</strong> - Lecture Two (Lecture Slides)"),
        ("Lecture Two".into(), ContentType::LectureSlides)
    );
    // Several bold parts are joined.
    assert_eq!(
        title_of("<strong>3 -</strong> <strong>Lecture Three</strong> (Lecture Slides)"),
        ("Lecture Three".into(), ContentType::LectureSlides)
    );
    // The type is the bracket after the bold part, not an earlier one.
    assert_eq!(
        title_of("<span>Notes (Exam)</span> <strong>Notes</strong> (Lecture Slides)"),
        ("Notes".into(), ContentType::LectureSlides)
    );
    // A nested bracket is read whole when that names a type.
    assert_eq!(
        title_of("<strong>Lab (2)</strong> (Exam (Solution))"),
        ("Lab (2)".into(), ContentType::ExamSolution)
    );
}

#[test]
fn other_dashes_after_the_card_number() {
    assert_eq!(title_of("3 – Lecture (Lecture Slides)").0, "Lecture");
    assert_eq!(title_of("3 -Lecture (Lecture Slides)").0, "Lecture");
    assert_eq!(
        title_of("10-15 Minute Talk (Assignment)").0,
        "10-15 Minute Talk"
    );
}

#[test]
fn arabic_direction_marks_are_removed() {
    assert_eq!(
        title_of("\u{200f}<strong>\u{200f}3 - محاضرة</strong> (Lecture slides\u{200e})"),
        ("محاضرة".into(), ContentType::LectureSlides)
    );
    // Zero-width non-joiners (Persian) stay.
    assert_eq!(
        title_of("<strong>می\u{200c}خواهم</strong>").0,
        "می\u{200c}خواهم"
    );
}

#[test]
fn the_button_row_is_not_a_description() {
    let doc = Html::parse_document(
        r#"<div class="card mb-5 weeksdata"><div class="card mb-4"><div class="card-body">
             <div id="content1"><strong>Notes</strong> (Lecture Slides)</div>
             <div><a id="download" href="/n.pdf">Download Content</a></div>
           </div></div></div>"#,
    );
    assert_eq!(parse_content(&doc).unwrap().items[0].description, None);
}

#[test]
fn week_descriptions_and_announcements_become_one_note() {
    let doc = Html::parse_document(
        r#"<div class="card mb-5 weeksdata"><div class="card-header"><h2 class="text-big">Week: 2026-11-11</h2></div>
             <div class="p-3">
               <div style="display:none;"><div><strong>Announcement</strong></div><p class="m-2 p2"></p></div>
               <div><div><strong>Description</strong></div><p class="m-2 p2">Lecture 5 and Tutorial 4</p></div>
               <div><strong><span>Content</span></strong>
                 <div class="card mb-4"><div class="card-body"><div id="content1"><strong>L5</strong> (Lecture Slides)</div><div></div>
                 <div><a id="download" href="/l5.pdf">D</a></div></div></div>
               </div>
             </div></div>"#,
    );
    let page = parse_content(&doc).unwrap();
    let note = page
        .items
        .iter()
        .find(|c| c.title == "Weekly notes")
        .unwrap();
    assert_eq!(
        note.description.as_deref(),
        Some("Week: 2026-11-11\nDescription:\nLecture 5 and Tutorial 4")
    );
    assert_eq!(note.download_link, None);
    assert_eq!(page.items[0].content_id, Some(1));
}
