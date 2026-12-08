use super::*;

const ORIGIN: &str = "https://cms.giu-uni.de";

fn course(season: &str) -> Course {
    Course {
        title: "Software Engineering".into(),
        season: season.into(),
        code: "CSEN303".into(),
        is_active: true,
        course_id: 3021,
        season_id: 70,
    }
}

fn file(title: &str, link: &str) -> Content {
    Content {
        title: title.into(),
        content_type: ContentType::LectureSlides,
        description: None,
        download_link: Some(link.into()),
    }
}

fn plan_for(base: &Path, content: &CourseContent) -> (Plan, links::Links) {
    let dedup = dedup::Dedup::load(base).unwrap();
    let mut links = links::Links::load(base).unwrap();
    let plan = plan_downloads(content, base, ORIGIN, &dedup, &mut links);
    (plan, links)
}

fn lid(link: &str) -> String {
    link_id(&absolute_url(ORIGIN, link))
}

/// Pretends the queued items were downloaded: writes them and records their links.
fn fake_download(base: &Path, plan: &Plan) {
    let mut links = links::Links::load(base).unwrap();
    for item in &plan.queue {
        let t = item.target.as_ref().unwrap();
        fs::create_dir_all(t.parent().unwrap()).unwrap();
        fs::write(t, item.link.as_bytes()).unwrap();
        links.set(t, &item.link);
    }
    links.save().unwrap();
}

const SE: &str = "Winter 2026/CSEN303 - Software Engineering";

#[test]
fn puts_courses_under_their_semester() {
    let base = PathBuf::from("out");
    assert_eq!(
        course_dir(&base, &course("Winter 2026")),
        PathBuf::from("out/Winter 2026/CSEN303 - Software Engineering")
    );
    assert_eq!(
        course_dir(&base, &course("  ")),
        PathBuf::from("out/Season 70/CSEN303 - Software Engineering")
    );
}

#[test]
fn detects_new_versions_of_files_by_link() {
    let base = test_dir("versions");
    let old_link = "/Uploads/70/3021/1/GIU_3021_70_1_2026-10-01T10_00_00.pdf";
    let new_link = "/Uploads/70/3021/9/GIU_3021_70_9_2026-12-06T21_40_20.pdf";
    let lec = base.join(SE).join("Lectures/Lecture 5.pdf");
    fs::create_dir_all(lec.parent().unwrap()).unwrap();
    fs::write(&lec, b"old").unwrap();

    // 1. A file from before link tracking is adopted as current.
    let mut content = CourseContent::new();
    content.insert(course("Winter 2026"), vec![file("Lecture 5", old_link)]);
    let (plan, mut links) = plan_for(&base, &content);
    assert!(plan.queue.is_empty());
    assert_eq!(plan.up_to_date, 1);
    links.save().unwrap();

    // 2. Same link again: nothing to do.
    let (plan, _) = plan_for(&base, &content);
    assert!(plan.queue.is_empty());

    // 3. The professor re-uploads: a new version is queued next to the old file.
    content.insert(course("Winter 2026"), vec![file("Lecture 5", new_link)]);
    let (plan, _) = plan_for(&base, &content);
    assert_eq!(plan.queue.len(), 1);
    let item = &plan.queue[0];
    assert!(item.is_update);
    let updated = lec.with_file_name("Lecture 5 (updated 2026-12-06).pdf");
    assert_eq!(item.target.as_ref().unwrap(), &updated);
    fake_download(&base, &plan);

    // 4. Next run: up to date, and the original still remembers its own link.
    let (plan, links) = plan_for(&base, &content);
    assert!(plan.queue.is_empty());
    assert_eq!(plan.up_to_date, 1);
    assert_eq!(links.get(&lec), Some(lid(old_link).as_str()));
    assert_eq!(links.get(&updated), Some(lid(new_link).as_str()));

    // 5. Even if the original is deleted, the new version is not downloaded again.
    fs::remove_file(&lec).unwrap();
    let (plan, _) = plan_for(&base, &content);
    assert!(plan.queue.is_empty());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn second_update_on_the_same_day_is_not_lost() {
    let base = test_dir("sameday");
    let dir = base.join(SE).join("Lectures");
    fs::create_dir_all(&dir).unwrap();
    let v1 = "/Uploads/1/GIU_1_2026-10-01T10_00_00.pdf";
    let v2 = "/Uploads/2/GIU_2_2026-12-06T10_00_00.pdf";
    let v3 = "/Uploads/3/GIU_3_2026-12-06T15_00_00.pdf";
    let mut links = links::Links::load(&base).unwrap();
    fs::write(dir.join("Lecture 5.pdf"), b"v1").unwrap();
    links.set(&dir.join("Lecture 5.pdf"), &lid(v1));
    fs::write(dir.join("Lecture 5 (updated 2026-12-06).pdf"), b"v2").unwrap();
    links.set(&dir.join("Lecture 5 (updated 2026-12-06).pdf"), &lid(v2));
    links.save().unwrap();

    let mut content = CourseContent::new();
    content.insert(course("Winter 2026"), vec![file("Lecture 5", v3)]);
    let (plan, _) = plan_for(&base, &content);
    assert_eq!(plan.queue.len(), 1, "the 15:00 upload must be downloaded");
    assert_eq!(
        plan.queue[0].target.as_ref().unwrap(),
        &dir.join("Lecture 5 (updated 2026-12-06) (2).pdf")
    );

    // And the 10:00 version, already on disk, is recognised as up to date.
    content.insert(course("Winter 2026"), vec![file("Lecture 5", v2)]);
    let (plan, _) = plan_for(&base, &content);
    assert!(plan.queue.is_empty());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_new_file_with_a_taken_title_is_not_called_an_update() {
    let base = test_dir("sametitle");
    let a = "/Uploads/a_2026-10-01T10_00_00.pdf";
    let b = "/Uploads/b_2026-12-01T10_00_00.pdf";
    let mut content = CourseContent::new();
    content.insert(course("Winter 2026"), vec![file("Lecture 1", a)]);
    let (plan, _) = plan_for(&base, &content);
    fake_download(&base, &plan);

    // A second, different "Lecture 1" appears while the first is still listed.
    content.insert(course("Winter 2026"), vec![file("Lecture 1", a), file("Lecture 1", b)]);
    let (plan, _) = plan_for(&base, &content);
    assert_eq!(plan.queue.len(), 1);
    assert!(!plan.queue[0].is_update);
    assert!(plan.queue[0].target.as_ref().unwrap().ends_with("Lectures/Lecture 1 (2).pdf"));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn moves_files_when_their_folder_changes() {
    let base = test_dir("moves");
    let link = "/Uploads/x/Lec5.pdf";
    // Saved by an older version under the course's old name and another category.
    let old = base.join("Winter 2026/CSEN303 - Old Name/Other/Lecture 5.pdf");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, b"pdf").unwrap();
    let mut links = links::Links::load(&base).unwrap();
    links.set(&old, &lid(link));
    links.save().unwrap();

    let mut content = CourseContent::new();
    content.insert(course("Winter 2026"), vec![file("Lecture 5", link)]);
    let (plan, mut links) = plan_for(&base, &content);
    assert!(plan.queue.is_empty(), "must not download again");
    let new = base.join(SE).join("Lectures/Lecture 5.pdf");
    assert_eq!(plan.moves, vec![(old.clone(), new.clone())]);

    let mut dedup = dedup::Dedup::load(&base).unwrap();
    let mut summary = Summary::default();
    execute_moves(&plan.moves, &base, &mut links, &mut dedup, &mut summary);
    assert_eq!(summary.moved, 1);
    assert!(new.exists() && !old.exists());
    assert!(!base.join("Winter 2026/CSEN303 - Old Name").exists(), "empty folders removed");
    assert_eq!(links.get(&new), Some(lid(link).as_str()));
    assert_eq!(links.get(&old), None);
    links.save().unwrap();

    let (plan, _) = plan_for(&base, &content);
    assert!(plan.queue.is_empty() && plan.moves.is_empty());
    assert_eq!(plan.up_to_date, 1);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn same_upload_listed_twice_is_downloaded_once() {
    let base = test_dir("twice");
    let mut content = CourseContent::new();
    content.insert(
        course("Winter 2026"),
        vec![file("Lecture 1", "/Uploads/l1.pdf"), file("Lecture 1 again", "/Uploads/L1.PDF")],
    );
    let (plan, _) = plan_for(&base, &content);
    assert_eq!(plan.queue.len(), 1);
    assert_eq!(plan.duplicates, 1);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn saves_and_refreshes_descriptions() {
    let base = test_dir("desc");
    let mut content = CourseContent::new();
    let mut with_text = file("Lecture 1", "/Uploads/l1.pdf");
    with_text.description = Some("Read chapter 2 first".into());
    content.insert(
        course("Winter 2026"),
        vec![
            with_text,
            Content {
                title: "Announcement".into(),
                content_type: ContentType::Other,
                description: Some("Quiz on Monday".into()),
                download_link: None,
            },
        ],
    );
    let (plan, _) = plan_for(&base, &content);
    assert_eq!(plan.queue.len(), 1);
    let mut summary = Summary::default();
    write_descriptions(&plan.descriptions, &mut summary);
    assert_eq!(summary.descriptions, 2);
    let note = base.join(SE).join("Descriptions/Announcement.txt");
    assert_eq!(fs::read_to_string(&note).unwrap(), "Quiz on Monday");
    assert!(base.join(SE).join("Descriptions/Lecture 1.txt").exists());

    // Unchanged: nothing rewritten. Changed: rewritten.
    let mut summary = Summary::default();
    write_descriptions(&plan.descriptions, &mut summary);
    assert_eq!(summary.descriptions, 0);
    let changed = vec![(note.clone(), "Quiz moved to Tuesday".to_string())];
    write_descriptions(&changed, &mut summary);
    assert_eq!(fs::read_to_string(&note).unwrap(), "Quiz moved to Tuesday");
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn link_identity_ignores_host_and_case() {
    // A cache-busting query on a file link is not part of its identity...
    assert_eq!(link_id("https://cms.giu-uni.de/Uploads/a.pdf?x=1#p2"), "/uploads/a.pdf");
    // ...but a download script needs its query.
    assert_eq!(link_id("https://cms.giu-uni.de/dl.aspx?id=5"), "/dl.aspx?id=5");
    assert!(same_origin("https://CMS.giu-uni.de:443/Uploads/a.pdf", "https://cms.giu-uni.de"));
    assert!(!same_origin("https://drive.google.com/x", "https://cms.giu-uni.de"));
    assert!(!same_origin("http://cms.giu-uni.de/x", "https://cms.giu-uni.de"));
    assert!(!same_origin("https://cms.giu-uni.de.evil.com/x", "https://cms.giu-uni.de"));
    assert_eq!(link_id("http://127.0.0.1:8765/Uploads/a.pdf"), "/uploads/a.pdf");
    assert_eq!(link_id("/Uploads/a.pdf"), "/uploads/a.pdf");
}

#[test]
fn rejects_login_pages_and_empty_files() {
    let base = test_dir("badresp");
    let f = base.join("x.part");
    fs::write(&f, b"  <!DOCTYPE html><html><body>Login</body></html>").unwrap();
    assert!(bad_response(&f, Some("/Uploads/a.pdf"), None).unwrap().contains("web page"));
    assert!(bad_response(&f, Some("/Uploads/a.html"), None).is_none());
    fs::write(&f, b"\xEF\xBB\xBF\r\n<head><title>Sign in</title></head>").unwrap();
    assert!(bad_response(&f, Some("/Uploads/a.pdf"), None).is_some());
    fs::write(&f, b"<!-- x --><html>").unwrap();
    assert!(bad_response(&f, Some("/Uploads/a.pdf"), None).is_some());
    fs::write(&f, b"<?xml version=\"1.0\"?><svg/>").unwrap();
    assert!(bad_response(&f, Some("/Uploads/a.svg"), None).is_none());
    // An empty upload is saved (with a warning), not failed on every run.
    fs::write(&f, b"").unwrap();
    assert!(bad_response(&f, Some("/Uploads/a.pdf"), None).is_none());
    // The server says it is a web page although a PDF was linked.
    fs::write(&f, b"Please sign in").unwrap();
    assert!(bad_response(&f, Some("/Uploads/a.pdf"), Some("text/html; charset=utf-8")).is_some());
    assert!(bad_response(&f, Some("/Uploads/a.pdf"), Some("application/pdf")).is_none());
    fs::write(&f, b"<?xml version=\"1.0\"?>
<html><body>Login</body></html>").unwrap();
    assert!(bad_response(&f, Some("/Uploads/a.pdf"), None).is_some());
    fs::write(&f, b"%PDF-1.7 ...").unwrap();
    assert!(bad_response(&f, Some("/Uploads/a.pdf"), None).is_none());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn splits_names_only_on_real_extensions() {
    assert_eq!(split_name(Path::new("a/Lecture 5.pdf")), ("Lecture 5".into(), Some("pdf".into())));
    assert_eq!(split_name(Path::new("a/1. Introduction")), ("1. Introduction".into(), None));
    assert_eq!(with_suffix(Path::new("a/Notes.docx"), " (2)"), PathBuf::from("a/Notes (2).docx"));
    assert_eq!(with_suffix(Path::new("a/Notes 3.1"), " (2)"), PathBuf::from("a/Notes 3.1 (2)"));
    let item = DownloadableItem::new(course("Winter 2026"), file("Lecture 5.PDF", "/Uploads/x.pdf"));
    assert!(item.path(Path::new("out")).unwrap().ends_with("Lectures/Lecture 5.pdf"));
}

#[test]
fn progress_names_are_cut_cleanly() {
    let p = progress_prefix(7, "CSEN303 | Lecture 5 - Database");
    assert!(p.starts_with("[0007] CSEN303 | Lecture 5 - Database "));
    assert_eq!(p.chars().count(), 7 + NAME_WIDTH);
    let mut item = DownloadableItem::new(
        course("Winter 2026"),
        file("Lecturer Time Table Winter 2026\t", "/a.pdf"),
    );
    assert_eq!(item.label(), "CSEN303 | Lecturer Time Table Winter 2026");
    item.title = "Topic 1 - notes  - Milling".into();
    assert_eq!(item.label(), "CSEN303 | Topic 1 - notes - Milling");
    let long = progress_prefix(1, &"x".repeat(100));
    assert!(long.ends_with('…'));
    assert_eq!(long.chars().count(), 7 + NAME_WIDTH);
}

#[test]
fn retries_only_transient_failures() {
    assert!(is_retryable(true, false, 0)); // connection reset, timeout
    assert!(is_retryable(false, false, 503));
    assert!(is_retryable(false, false, 429));
    assert!(!is_retryable(false, false, 404));
    assert!(!is_retryable(false, false, 401));
    assert!(!is_retryable(false, false, 0)); // e.g. malformed URL
    assert!(!is_retryable(true, true, 0)); // size limit / disk error
}

#[test]
fn writes_video_lists_once() {
    let base = test_dir("videos");
    let dir = base.join("Winter 2026/C");
    let mut videos = BTreeMap::new();
    videos.insert(dir.clone(), vec![("Unit 6".to_string(), "https://x/a.mp4".to_string())]);
    assert_eq!(write_video_lists(&videos).unwrap(), (1, 1));
    let text = fs::read_to_string(dir.join("Videos.txt")).unwrap();
    assert!(text.contains("Unit 6\r\nhttps://x/a.mp4\r\n"));
    // Unchanged list: the file is left alone.
    assert_eq!(write_video_lists(&videos).unwrap(), (1, 0));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn maps_cms_type_labels_to_folders() {
    assert_eq!(ContentType::from("Lecture notes").to_string(), "Lecture Notes");
    assert_eq!(ContentType::from("Exercise").to_string(), "Exercise");
    assert_eq!(ContentType::from("Assignment ").to_string(), "Assignment");
    assert_eq!(ContentType::from("Other").to_string(), "Other");
    assert_eq!(ContentType::from("quiz solutions").to_string(), "Quiz Solutions");
}

#[test]
fn sanitizes_names_for_windows() {
    let s = |n: &str| sanitize_component(n, 150);
    assert_eq!(s("Lecture 1: Intro/Basics?"), "Lecture 1 - Intro-Basics");
    assert_eq!(s("Lecture 1 : SDL"), "Lecture 1 - SDL");
    assert_eq!(s("Group-Report-"), "Group-Report");
    assert_eq!(s("Unregistered Students_update"), "Unregistered Students update");
    assert_eq!(s("Tutorial 3 _ Concurency Model_JavaScript"), "Tutorial 3 Concurency Model JavaScript");
    assert_eq!(s("composites"), "Composites");
    assert_eq!(s("iPhone app notes"), "iPhone app notes");
    assert_eq!(s("eBook"), "eBook");
    assert_eq!(s("x86 assembly"), "x86 assembly");
    assert_eq!(s("conin$"), "_conin$");
    assert_eq!(s("1. Introduction"), "1. Introduction");
    assert_eq!(s(".NET Basics"), ".NET Basics");
    assert_eq!(s("- . Intro"), "Intro");
    assert_eq!(s("What is <b>this</b>?"), "What is b this -b");
    let long = "Design; Architecture; Physical Therapy; Pharmaceutical Engineering; Biotechnology; BA- GIU -CPS Winter 2026 Course Outline";
    assert_eq!(s(long), long);
    let too_long = format!("{long} {long}");
    let cut = s(&too_long);
    assert!(cut.chars().count() <= 150 && too_long.starts_with(&cut) && !cut.ends_with(' '));
    let next = too_long[cut.len()..].chars().next().unwrap();
    assert!(!next.is_alphanumeric(), "cut mid-word: {cut}");
    // Multi-byte text is cut by characters, at a word boundary.
    let arabic = "محاضرة ".repeat(30);
    let cut = sanitize_component(&arabic, 40);
    assert!(cut.chars().count() <= 40 && cut.ends_with("محاضرة"));
    assert_eq!(s("  trailing dots...  "), "Trailing dots");
    assert_eq!(s("CON"), "_CON");
    assert_eq!(s("com0.txt"), "_com0.txt");
    assert_eq!(s("tab\there"), "Tab here");
    assert_eq!(s(""), "untitled");
}

#[test]
fn keeps_paths_short_enough_for_windows() {
    let mut c = course("Winter 2026");
    c.title = "A Very Long Course Title That Goes On And On About Many Different Things".into();
    let base = PathBuf::from("C:/Users/Someone With A Long Name/OneDrive - University/Study Material");
    let item = DownloadableItem::new(c, file(&"Long lecture title ".repeat(12), "/Uploads/a.pdf"));
    let path = item.path(&base).unwrap();
    let len = path.to_string_lossy().chars().count();
    assert!(len + SUFFIX_RESERVE <= MAX_PATH_CHARS, "{len}: {}", path.display());
    let course_folder = path.parent().unwrap().parent().unwrap().file_name().unwrap();
    assert!(course_folder.to_string_lossy().chars().count() <= MAX_COURSE_CHARS);
}

#[test]
fn extracts_extension_from_link() {
    assert_eq!(link_extension("/Uploads/a/b/Lec1.PDF").as_deref(), Some("pdf"));
    assert_eq!(link_extension("/Uploads/x.pptx?v=3#top").as_deref(), Some("pptx"));
    assert_eq!(link_extension("/a.b/download"), None);
    assert_eq!(link_extension("/file"), None);
}

#[test]
fn builds_absolute_urls() {
    assert_eq!(absolute_url(ORIGIN, "/Uploads/a.pdf"), "https://cms.giu-uni.de/Uploads/a.pdf");
    assert_eq!(absolute_url(ORIGIN, "https://x.y/a.pdf"), "https://x.y/a.pdf");
    assert_eq!(
        absolute_url("http://127.0.0.1:9/", "dl.aspx?id=1"),
        "http://127.0.0.1:9/apps/student/dl.aspx?id=1"
    );
}

#[test]
fn disambiguates_colliding_paths() {
    let mut taken = HashSet::new();
    let p = PathBuf::from("out/C/Lecture Slides/Week 1.pdf");
    assert_eq!(
        disambiguate(PathBuf::from("out/C/x/1. Introduction"), &mut taken),
        PathBuf::from("out/C/x/1. Introduction")
    );
    assert_eq!(
        disambiguate(PathBuf::from("out/C/x/1. INTRODUCTION"), &mut taken),
        PathBuf::from("out/C/x/1. INTRODUCTION (2)")
    );
    assert_eq!(disambiguate(p.clone(), &mut taken), p);
    assert_eq!(disambiguate(p.clone(), &mut taken), PathBuf::from("out/C/Lecture Slides/Week 1 (2).pdf"));
    assert_eq!(disambiguate(p, &mut taken), PathBuf::from("out/C/Lecture Slides/Week 1 (3).pdf"));
}

#[test]
fn sorts_into_course_and_type_folders() {
    let course = Course {
        title: "Data Structures".into(),
        season: "Winter 2026".into(),
        code: "CSEN301".into(),
        is_active: true,
        course_id: 34,
        season_id: 70,
    };
    let mut content = CourseContent::new();
    content.insert(
        course,
        vec![
            file("Lecture 1: Intro", "/Uploads/l1.pdf"),
            file("Lecture 1: Intro", "/Uploads/l1b.pdf"),
            Content {
                title: "Recording".into(),
                content_type: ContentType::VoD,
                description: None,
                download_link: Some("/v.mp4".into()),
            },
        ],
    );

    let base = test_dir("sorts");
    let (plan, _) = plan_for(&base, &content);
    let targets: Vec<PathBuf> = plan
        .queue
        .into_iter()
        .map(|i| i.target.unwrap().strip_prefix(&base).unwrap().to_path_buf())
        .collect();

    let course_dir = PathBuf::from("Winter 2026").join("CSEN301 - Data Structures");
    assert_eq!(
        targets,
        vec![
            course_dir.join("Lectures").join("Lecture 1 - Intro.pdf"),
            course_dir.join("Lectures").join("Lecture 1 - Intro (2).pdf"),
        ]
    );
    // The video is listed, not queued.
    assert_eq!(
        plan.videos.get(&base.join(&course_dir)).unwrap(),
        &vec![("Recording".to_string(), "https://cms.giu-uni.de/v.mp4".to_string())]
    );
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn only_one_run_per_folder() {
    let base = test_dir("lock");
    let first = lock_save_folder(&base).unwrap();
    assert!(matches!(lock_save_folder(&base), Err(error::Error::Locked(_))));
    drop(first);
    assert!(lock_save_folder(&base).is_ok());
    let _ = fs::remove_dir_all(&base);
}

/// A tiny HTTP server for the download loop: each path behaves differently.
fn mock_server() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{Read, Write};
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let flaky_hits = Arc::new(AtomicUsize::new(0));
    let hits = flaky_hits.clone();

    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let hits = hits.clone();
            std::thread::spawn(move || {
                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                }
                let req = String::from_utf8_lossy(&req);
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (status, body): (&str, Vec<u8>) = match path.as_str() {
                    "/Uploads/ok.pdf" | "/Uploads/copy.pdf" => ("200 OK", b"%PDF-1.4 same".to_vec()),
                    "/Uploads/other.pdf" => ("200 OK", b"%PDF-1.4 other".to_vec()),
                    "/Uploads/flaky.pdf" => {
                        if hits.fetch_add(1, Ordering::SeqCst) == 0 {
                            ("503 Service Unavailable", b"busy".to_vec())
                        } else {
                            ("200 OK", b"%PDF-1.4 flaky".to_vec())
                        }
                    }
                    "/Uploads/login.pdf" => (
                        "200 OK",
                        b"<!DOCTYPE html><html><body>Please log in</body></html>".to_vec(),
                    ),
                    "/Uploads/big.pdf" => ("200 OK", vec![b'x'; 300_000]),
                    p if p.starts_with("/Uploads/denied") => ("401 Unauthorized", b"no".to_vec()),
                    _ => ("404 Not Found", b"nope".to_vec()),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            });
        }
    });
    (origin, flaky_hits)
}

#[test]
fn download_loop_end_to_end() {
    let (origin, flaky_hits) = mock_server();
    let base = test_dir("e2e");
    let mut content = CourseContent::new();
    content.insert(
        course("Winter 2026"),
        vec![
            file("Lecture 1", "/Uploads/ok.pdf"),
            file("Lecture 2", "/Uploads/copy.pdf"),
            file("Lecture 3", "/Uploads/other.pdf"),
            file("Lecture 4", "/Uploads/flaky.pdf"),
            file("Lecture 5", "/Uploads/missing.pdf"),
            file("Lecture 6", "/Uploads/login.pdf"),
            file("Lecture 7", "/Uploads/big.pdf"),
        ],
    );
    let options = DownloadOptions {
        max_concurrency: Some(3),
        max_file_size: Some(100_000),
        save_path: base.clone(),
    };
    let creds = Credentials {
        username: "test".into(),
        password: "test-password".into(),
    };

    let s = download_from(&content, options.clone(), &creds, &origin).unwrap();
    let lectures = base.join(SE).join("Lectures");
    assert_eq!(s.downloaded, 3, "{s:?}"); // 1, 3 and the retried 4
    assert_eq!(s.duplicates, 1, "{s:?}"); // 2 is identical to 1
    assert_eq!(s.retries, 1, "{s:?}");
    assert_eq!(flaky_hits.load(std::sync::atomic::Ordering::SeqCst), 2);
    // Only the login page is a failure worth retrying; a removed file and an
    // oversized one are reported as not available.
    assert_eq!(s.failed.len(), 1, "{s:?}");
    assert!(s.failed.iter().any(|(f, r)| f.ends_with("Lecture 6") && r.contains("web page")));
    assert_eq!(s.unavailable.len(), 2, "{s:?}");
    assert!(s.unavailable.iter().any(|(f, r)| f.ends_with("Lecture 5") && r.contains("404")));
    assert!(s.unavailable.iter().any(|(f, r)| f.ends_with("Lecture 7") && r.contains("limit")));
    assert_eq!(fs::read(lectures.join("Lecture 1.pdf")).unwrap(), b"%PDF-1.4 same");
    assert!(!lectures.join("Lecture 2.pdf").exists());
    assert_eq!(fs::read(lectures.join("Lecture 4.pdf")).unwrap(), b"%PDF-1.4 flaky");
    for bad in ["Lecture 5.pdf", "Lecture 6.pdf", "Lecture 7.pdf"] {
        assert!(!lectures.join(bad).exists() && !lectures.join(format!("{bad}.part")).exists());
    }

    // Second run: everything that worked is up to date; only the failures are tried.
    let s = download_from(&content, options, &creds, &origin).unwrap();
    assert_eq!((s.downloaded, s.duplicates, s.up_to_date), (0, 0, 4), "{s:?}");
    assert_eq!((s.failed.len(), s.unavailable.len()), (1, 2));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn stale_parts_are_removed_and_repeated_401s_mean_the_login_stopped_working() {
    let (origin, _) = mock_server();
    let base = test_dir("e2e401");
    // Left behind by a run that was killed.
    let stale = base.join(SE).join("Lectures/Lecture 9.pdf.part");
    fs::create_dir_all(stale.parent().unwrap()).unwrap();
    fs::write(&stale, b"half").unwrap();

    let mut content = CourseContent::new();
    content.insert(
        course("Winter 2026"),
        (1..=4).map(|i| file(&format!("Lecture {i}"), &format!("/Uploads/denied{i}.pdf"))).collect(),
    );
    let options = DownloadOptions {
        max_concurrency: Some(1),
        max_file_size: Some(100_000),
        save_path: base.clone(),
    };
    let creds = Credentials { username: "test".into(), password: "test-password".into() };
    let s = download_from(&content, options, &creds, &origin).unwrap();
    assert!(!stale.exists(), "stale .part file must be removed");
    assert!(s.login_rejected, "{s:?}");
    assert_eq!(s.failed.len(), 4, "every item is reported, none silently dropped: {s:?}");
    assert_eq!(s.downloaded, 0);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn an_update_saved_before_a_crash_is_adopted_not_downloaded_again() {
    let base = test_dir("crash");
    let old_link = "/Uploads/1/GIU_1_2026-10-01T10_00_00.pdf";
    let new_link = "/Uploads/2/GIU_2_2026-12-06T10_00_00.pdf";
    let dir = base.join(SE).join("Lectures");
    fs::create_dir_all(&dir).unwrap();
    let mut links = links::Links::load(&base).unwrap();
    fs::write(dir.join("Lecture 5.pdf"), b"v1").unwrap();
    links.set(&dir.join("Lecture 5.pdf"), &lid(old_link));
    links.save().unwrap();
    // The new version was written, but the run died before recording its link.
    let updated = dir.join("Lecture 5 (updated 2026-12-06).pdf");
    fs::write(&updated, b"v2").unwrap();

    let mut content = CourseContent::new();
    content.insert(course("Winter 2026"), vec![file("Lecture 5", new_link)]);
    let (plan, links) = plan_for(&base, &content);
    assert!(plan.queue.is_empty(), "{:?}", plan.queue.iter().map(|i| &i.target).collect::<Vec<_>>());
    assert_eq!(links.get(&updated), Some(lid(new_link).as_str()));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_move_never_overwrites_a_file_already_at_the_destination() {
    let base = test_dir("moveclash");
    let link = "/Uploads/x/Lec5.pdf";
    let old = base.join(SE).join("Other/Lecture 5.pdf");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, b"from the cms").unwrap();
    let mut links = links::Links::load(&base).unwrap();
    links.set(&old, &lid(link));
    // A different file of the student's own, with the same name, where the
    // download now belongs.
    let theirs = base.join(SE).join("Lectures/Lecture 5.pdf");
    fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    fs::write(&theirs, b"my notes").unwrap();
    links.set(&base.join(SE).join("Lectures/Lecture 5 (2).pdf"), "/uploads/skipped.pdf");
    links.save().unwrap();

    let mut content = CourseContent::new();
    content.insert(course("Winter 2026"), vec![file("Lecture 5", link)]);
    let (plan, mut links) = plan_for(&base, &content);
    assert!(plan.queue.is_empty());
    let mut dedup = dedup::Dedup::load(&base).unwrap();
    let mut summary = Summary::default();
    execute_moves(&plan.moves, &base, &mut links, &mut dedup, &mut summary);
    assert_eq!(fs::read(&theirs).unwrap(), b"my notes");
    for (_, dest) in &plan.moves {
        assert_ne!(dest, &theirs);
        assert_eq!(fs::read(dest).unwrap(), b"from the cms");
    }
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn an_unreadable_link_list_stops_the_run() {
    let base = test_dir("badlinks");
    // A folder where the list should be: it can't be read as a file.
    fs::create_dir_all(base.join(".cmsdl-links.tsv")).unwrap();
    assert!(links::Links::load(&base).is_err());
    let _ = fs::remove_dir_all(&base);
}

/// Plans a run against saved CMS pages and a copy of a real save folder, and carries
/// out the moves, without downloading anything. Run by hand:
/// `CMSDL_DRYRUN_DUMP=<pages> CMSDL_DRYRUN_SAVE=<copy> cargo test dry_run -- --ignored --nocapture`
#[test]
#[ignore]
fn dry_run_against_saved_pages() {
    let (Ok(dump), Ok(save)) = (std::env::var("CMSDL_DRYRUN_DUMP"), std::env::var("CMSDL_DRYRUN_SAVE")) else {
        return;
    };
    let (dump, save) = (PathBuf::from(dump), PathBuf::from(save));
    let page = |name: &str| scraper::Html::parse_document(&fs::read_to_string(dump.join(name)).unwrap());
    let courses = crate::parser::parse_courses(&page("apps_student_HomePageStn_aspx.html")).unwrap();
    let mut content = CourseContent::new();
    for c in courses {
        let name = format!("apps_student_CourseViewStn_aspx_id_{}_sid_{}.html", c.course_id, c.season_id);
        if dump.join(&name).exists() {
            content.insert(c, crate::parser::parse_content(&page(&name)).unwrap().items);
        }
    }

    let mut dedup = dedup::Dedup::load(&save).unwrap();
    let mut links = links::Links::load(&save).unwrap();
    println!("warnings: {:?}", links.warnings);
    let plan = plan_downloads(&content, &save, ORIGIN, &dedup, &mut links);
    println!(
        "up to date {}, duplicates {}, moves {}, queued {}, texts {}, videos {}",
        plan.up_to_date,
        plan.duplicates,
        plan.moves.len(),
        plan.queue.len(),
        plan.descriptions.len(),
        plan.videos.values().map(Vec::len).sum::<usize>()
    );
    let rel = |p: &Path| p.strip_prefix(&save).unwrap_or(p).display().to_string();
    for (from, to) in &plan.moves {
        println!("MOVE {}  ->  {}", rel(from), rel(to));
    }
    for item in &plan.queue {
        println!("QUEUE {} (update: {})", rel(item.target.as_ref().unwrap()), item.is_update);
    }
    let mut summary = Summary::default();
    execute_moves(&plan.moves, &save, &mut links, &mut dedup, &mut summary);
    links.retain(|p| p.exists() || dedup.is_skipped(p));
    links.save().unwrap();
    write_descriptions(&plan.descriptions, &mut summary);
    println!("moved {}, texts written {}, warnings {:?}", summary.moved, summary.descriptions, summary.warnings);

    // A second plan must be a no-op.
    let plan = plan_downloads(&content, &save, ORIGIN, &dedup, &mut links);
    println!("second plan: moves {}, queued {}, up to date {}", plan.moves.len(), plan.queue.len(), plan.up_to_date);
}
