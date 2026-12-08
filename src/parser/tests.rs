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
            "Lab Manual Part A",
        ]
    );
    assert_eq!(page.skipped_cards, 1, "the card without a (Type) label");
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
            ContentType::LabManual,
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
            // anchor with other classes, found through a#download
            Some("/Uploads/00/1000/2000/lab_a.pdf"),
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
             <div class="card mb-4"><div class="card-body"><p>???</p></div></div>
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
    for href in ["#", "#top", "javascript:void(0)", "JavaScript:download()", "mailto:x@y.z", "data:,x"] {
        let html = one_card(
            "1 - Notes (Lecture Slides)",
            &format!(r#"<a id="download" href="{href}">D</a><a class="contentbtn" href="/real.pdf">D</a>"#),
        );
        let page = parse_content(&Html::parse_document(&html)).unwrap();
        assert_eq!(page.items[0].download_link.as_deref(), Some("/real.pdf"), "{href}");
    }
}

#[test]
fn line_breaks_in_titles_become_spaces() {
    let html = one_card("3 - Lecture<br>Five (Lecture Slides)", r#"<a id="download" href="/a.pdf">D</a>"#);
    let page = parse_content(&Html::parse_document(&html)).unwrap();
    assert_eq!(page.items[0].title, "Lecture Five");
}

#[test]
fn only_a_spaced_card_number_is_removed() {
    let html = one_card("10-15 Minute Talk Guide (Assignment)", r#"<a id="download" href="/a.pdf">D</a>"#);
    let page = parse_content(&Html::parse_document(&html)).unwrap();
    assert_eq!(page.items[0].title, "10-15 Minute Talk Guide");
    let html = one_card("4 - Sheet 2 (Assignment)", r#"<a id="download" href="/a.pdf">D</a>"#);
    let page = parse_content(&Html::parse_document(&html)).unwrap();
    assert_eq!(page.items[0].title, "Sheet 2");
}

#[test]
fn items_in_unrecognised_cards_are_counted_as_skipped() {
    // The CMS renamed the card class: the item is not silently lost.
    let doc = Html::parse_document(
        r#"<div class="card mb-5 weeksdata">
             <div class="card mb-3"><div class="card-body">
               <div id="content1">Lecture 1 (Lecture Slides)</div>
               <div><a id="download" href="/a.pdf">D</a></div>
             </div></div>
           </div>"#,
    );
    let page = parse_content(&doc).unwrap();
    assert!(page.items.is_empty());
    assert_eq!(page.skipped_cards, 1);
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
