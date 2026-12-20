use super::*;

#[test]
fn test_is_valid_path() {
    assert!(utils::is_valid_path("Downloads/CMS"));
    assert!(utils::is_valid_path(
        &std::env::temp_dir().to_string_lossy()
    ));
    assert!(!utils::is_valid_path("bad\0path"));
    assert!(!utils::is_valid_path("bad\npath"));
    if cfg!(windows) {
        assert!(utils::is_valid_path(r"D:\CMS"));
        assert!(!utils::is_valid_path(r#""D:\CMS""#));
        assert!(!utils::is_valid_path("a|b"));
        assert!(!utils::is_valid_path(r"D:\a:b"));
    }
}

fn course(id: i32) -> Course {
    Course {
        title: format!("Course {id}"),
        season: "Winter 2026".into(),
        code: format!("C{id}"),
        is_active: true,
        course_id: id,
        season_id: 70,
    }
}

#[test]
fn course_filter_reports_unknown_ids() {
    let courses = vec![course(34), course(2488), course(101)];
    let found = courses.find_by_ids(&[2488, 34]).unwrap();
    assert_eq!(
        found.iter().map(|c| c.course_id).collect::<Vec<_>>(),
        vec![34, 2488]
    );
    assert_eq!(
        courses.find_by_ids(&[34, 999, 5]).unwrap_err(),
        vec![5, 999]
    );
}

#[test]
fn colour_codes_are_removed_but_other_text_is_kept() {
    assert_eq!(strip_colours("[1;31mError:[0m bad"), "Error: bad");
    assert_eq!(strip_colours("file.pdf: timeout"), "file.pdf: timeout");
    assert_eq!(strip_colours("a[12xb"), "a[12xb");
    assert_eq!(strip_colours("end"), "end");
}

#[test]
fn a_password_that_is_really_another_option_is_refused() {
    assert!(password_value("--courses=1,2").is_err());
    assert!(password_value("--pick").is_err());
    assert!(password_value("-u").is_err());
    assert_eq!(password_value("-secret-pass").unwrap(), "-secret-pass");
    assert_eq!(password_value("--coursesX").unwrap(), "--coursesX");
}
