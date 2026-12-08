use super::*;

#[test]
fn test_is_valid_path() {
    assert!(utils::is_valid_path("Downloads/CMS"));
    assert!(utils::is_valid_path(&std::env::temp_dir().to_string_lossy()));
    assert!(!utils::is_valid_path("bad\0path"));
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
    assert_eq!(found.iter().map(|c| c.course_id).collect::<Vec<_>>(), vec![34, 2488]);
    assert_eq!(courses.find_by_ids(&[34, 999, 5]).unwrap_err(), vec![5, 999]);
}
