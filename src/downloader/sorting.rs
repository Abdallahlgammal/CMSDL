//! Decides which folder a file goes into.
//!
//! Instructors label CMS content inconsistently (the same course can put tutorial
//! sheets under "Exercise", "Tutorial notes" and "Assignment"), so the file's own
//! title wins whenever it clearly says what the file is. The CMS label is only the
//! fallback.

use std::sync::LazyLock;

use regex::Regex;

use super::ContentType;

pub(crate) const COURSE_INFO: &str = "Course Info";
pub(crate) const LECTURES: &str = "Lectures";
pub(crate) const TUTORIALS: &str = "Tutorials";
pub(crate) const TUTORIAL_SOLUTIONS: &str = "Tutorial Solutions";
pub(crate) const EXTRA_PROBLEMS: &str = "Extra Problems";
pub(crate) const ASSIGNMENTS: &str = "Assignments";
pub(crate) const ASSIGNMENT_SOLUTIONS: &str = "Assignment Solutions";
pub(crate) const LABS: &str = "Labs";
pub(crate) const LAB_SOLUTIONS: &str = "Lab Solutions";
pub(crate) const PROJECTS: &str = "Projects";
pub(crate) const EXAMS: &str = "Exams";
pub(crate) const EXAM_SOLUTIONS: &str = "Exam Solutions";
pub(crate) const SOLUTIONS: &str = "Solutions";
pub(crate) const BOOKS: &str = "Books";
pub(crate) const EXAMPLES: &str = "Examples";
pub(crate) const FORMS: &str = "Forms";
pub(crate) const GUIDELINES: &str = "Guidelines";
pub(crate) const SUPPLEMENTARY: &str = "Supplementary Notes";
pub(crate) const OTHER: &str = "Other";
pub(crate) const VIDEOS: &str = "Videos";
/// Folder for the text of CMS items (announcements, notes next to files).
pub(crate) const DESCRIPTIONS: &str = "Descriptions";
/// File in each course folder listing the course's videos.
pub(crate) const VIDEOS_FILE: &str = "Videos.txt";
/// Used instead when a `Videos.txt` of your own is already there.
pub(crate) const VIDEOS_FILE_ALT: &str = "Videos (CMS).txt";

fn re(pattern: &str) -> Regex {
    Regex::new(&format!("(?i){pattern}")).expect("invalid sorting regex")
}

macro_rules! rule {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| re($pattern));
    };
}

// English, plus the German and Arabic words that show up in course titles. Arabic
// words may carry the article "ال" in front.

// Words that always mean "this is an answer key", wherever they stand. Arabic "حل"
// only counts without the article ("الحل الأمثل" is "the optimal solution") or
// as the whole title.
rule!(
    SOLUTION_STRONG,
    r"\b(solved|model\s*answers?|(model|worked|full|detailed|complete|official|suggested)\s+solutions?|answer\s*keys?|ans\s+keys?|marking\s+schemes?|musterl(ö|oe)sung(en)?|l(ö|oe)sung(en)?|l(ö|oe)sungs(schlüssel|blatt|hinweise|vorschlag|vorschläge|weg|wege))\b|\b(exam|quiz|test|midterm|final)\s+keys?\b|^keys?$|(^|\s)(حلول|حل|إجابات|إجابة)(\s|$)|^ال(حلول|حل|إجابات|إجابة)$|(ال)?إجابة\s+(ال)?نموذجية"
);
// "Solution", "answer" and their abbreviations are also everyday subject words
// ("Pharmaceutical Solutions", "Solutions of ODEs", "ANS Drugs"), so they only
// count next to a document word or number; see `weak_solution`.
rule!(WEAK_SOLUTION_WORD, r"^(solutions?|answers?|sol|ans)$");
// Parts of a title: "Chapter 6 - Solutions and ...", "Practice Assignment solution (Backend)".
rule!(SEGMENT_SPLIT, r"\s+[-–—]+\s*|[-–—]+\s+|[:()\[\]|,;]");
rule!(WORD, r"[\p{L}\p{N}]+");
rule!(
    DOC_WORD,
    r"^(sheets?|tutorials?|tut|tutorium|exercises?|assignments?|homeworks?|hw|labs?|quiz(zes)?|exams?|mid-?terms?|finals?|tests?|problems?|sections?|chapters?|ch|lectures?|lec|tasks?|projects?|practice|revision|manual|keys?|übung(en)?|uebung(en)?|übungsblatt|aufgaben?|hausaufgaben?|klausur|probeklausur|modell?tests?|worksheets?|workbook|assessments?|papers?|coursework|psets?|recitations?|with)$"
);
// "Keys" alone: an answer key, unless the file is labelled as a lecture.
rule!(KEY_ONLY, r"^keys?$");
// A blank sheet to write answers on, not a solution.
rule!(ANSWER_SHEET, r"\banswer[\s-]*sheets?\b");
rule!(
    COURSE_INFO_RE,
    r"(\bsyllabus|\bcourse\s+(outl|description|policy|policies|info|overview|(knowledge\s+)?map)|\btime\s*-?\s*table|\boffice\s+hours|\bschedules?\b|\bgrading\s+(scheme|policy)|\bgrades\b|\bgrade\s+distribution|\b(mid-?\s*terms?|finals?|exams?|quiz(zes)?|course\s*work|total)\s+(results|marks)\b|\b(tutorial|lab|section)\s+groups?\b|\bseating|\bhall\s+allocation|\bcurriculum)"
);
// Marks, results and groups of something are course admin, whatever comes first:
// "Assignment 4 Grades", "Tutorial 3 Groups".
rule!(
    COURSE_INFO_TAIL,
    r"\b(grades|marks|results|groups|seating)\s*$"
);
// For a file labelled as a lecture only unmistakable admin counts ("Master
// Production Schedule" and "Steel Grades" are lectures).
rule!(
    COURSE_INFO_STRONG,
    r"(\bsyllabus|\bcourse\s+(outl|description|policy|policies|info|overview)|\btime\s*-?\s*table|\boffice\s+hours|\bgrading\s+(scheme|policy)|\bgrade\s+distribution|\bseating|\bhall\s+allocation|\bexam\s+schedules?)"
);
// Data sheets are lab material, and "Formula Student" is a racing series.
rule!(
    FORMULA_SHEET,
    r"\b(formula(e|s)?[\s-]*sheets?|formulas|formulae|formula\s+(lists?|for)|cheat[\s-]*sheets?|equation[\s-]*sheets?|formelsammlung)\b|^formula$"
);
rule!(
    FORMULA_SHEET_STRONG,
    r"\b(formula(e|s)?[\s-]*sheets?|cheat[\s-]*sheets?|equation[\s-]*sheets?|formelsammlung)\b"
);
// What the title starts with says most about it: "Lecture 7 - Midterm revision" is
// a lecture, "Sheet 4 (quiz preparation)" a tutorial sheet, "Tutorial on Exam
// Topics" a tutorial.
rule!(
    LEADING,
    r"^\s*(?:\d+\s*[-.]\s*)?(lectures?|lect|lec|topic|chapter|ch|kapitel|lektion|tutorials?|tut|sheets?|labs?|exercises?|assignments?|homeworks?|hw|projects?|l)(?:\s*[-:#.]?\s*\d|\s+(?:notes?|slides?)\b)|^\s*(tutorials?|assignments?|projects?|labs?|sheets?|exercises?)\s+(?:on|for|about)\b"
);
// An exam word at the very end is what the file is: "Lab 3 Quiz", "Lecture 5 Quiz Solution".
rule!(
    EXAM_TAIL,
    r"\b(quiz(zes)?|exams?|mid-?\s*terms?)(\s+\d+)?(\s+(solutions?|answers?|sol|ans|model\s*answers?|keys?))?\s*$"
);
// "Lecture 3 Sheet", "Lecture 5 - Sheet 2", but not "Lecture 5 - Balance Sheet".
rule!(
    LEADING_SHEET,
    r"\bsheets?\s*#?\s*\d|\b(problem|exercise|work|practice|tutorial|activity)\s*sheets?\b|\bsheets?\s*$"
);
rule!(
    NOT_A_SHEET,
    r"\b(balance|data|spread|cheat|formula|answer|attendance|fact|style|time|score|tally|signup|sign-up)\s*-?\s*sheets?\b|\bsheet\s+(piles?|metal|music)"
);
// "Chapter 7 Problems" is practice, not the chapter.
rule!(PROBLEMS_TAIL, r"\b(problems|exercises|questions|mcqs)\s*$");
rule!(SUMMARY, r"\b(summary|summaries|zusammenfassung)\b|ملخص");
rule!(
    EXAM,
    r"\b(mid-?\s*terms?|final\s+exams?|exams?|quiz(zes)?|modell?\s*-?\s*tests?|past\s+papers?|finals?\s*(\d{4}|\d|papers?)|sample\s+finals?|class\s+tests?|(final|midterm|exam)\s+(topics|coverage))\b|^(class\s+)?tests?\s*\d|\btopics\s+for\s+(the\s+)?(finals?|mid-?\s*terms?|exams?)\b|^finals?$|klausur|prüfung|\b(?:ال)?(امتحان|اختبار|كويز|ميدترم)"
);
// Preparing for an exam is practice material, not the exam.
rule!(
    EXAM_PREP,
    r"\b(mid-?\s*terms?|finals?|exams?|quiz(zes)?)\s+(revision|review|prep|preparation)\b|\b(revision|review|prep|preparation)\s+(for\s+(the\s+)?)?(mid-?\s*terms?|finals?|exams?|quiz(zes)?)\b"
);
// For a file labelled as a lecture an exam word must clearly mean an exam ("Quiz
// Show Theory", "Midterm Elections" are lectures).
rule!(
    EXAM_STRONG,
    r"\b(mid-?\s*terms?|quiz(zes)?|exams?|finals?|class\s+tests?)\s*#?\s*(\d|\(|$)|\b(final|mid-?\s*term)\s+exams?\b|\b(past|sample|practice|mock)\s+(papers?|exams?|finals?|mid-?\s*terms?|quiz(zes)?)\b|klausur|prüfung|\b(?:ال)?(امتحان|اختبار|كويز|ميدترم)"
);
// Lectures about exams, labelled as lectures.
rule!(
    EXAM_TOPIC,
    r"\b(exams?|tests?)\s+(techniques?|strategies|skills|taking|anxiety|stress|tips)\b|\btest[\s-]+taking\b"
);
rule!(
    EXTRA_PROBLEMS_RE,
    r"\b(extra|practice|revision|additional|review)\s+(problems?|exercises?|questions|sheets?)\b|\b(questions?|mcqs?|test)\s+banks?\b|^extra\s+sheets?\b|^revision\b|\b(?:ال)?مراجعة"
);
// "Lab assignment 2" is an assignment, "Lab project" a project.
rule!(LAB_ASSIGNMENT, r"\blab\s+(assignments?|homeworks?|hw)\b");
rule!(LAB_PROJECT, r"\blab\s+projects?\b");
rule!(
    LAB,
    r"(^labs?\b|\blab\s*(reports?|manuals?|sheets?|sessions?|\d+)\b|\w\s+lab$|\blaboratory\b|\b(pre|post)-?\s*labs?\b|\bexperiment\s*\d|\bpraktikum\b|\b(?:ال)?معمل)"
);
// "Report 2" is a lab report only when the file is labelled as lab material (or not
// labelled usefully).
rule!(REPORT_N, r"^reports?\s*\d");
// For a file labelled as a lecture ("Lab Animal Ethics", "Laboratory Medicine").
rule!(
    LAB_STRONG,
    r"\blab\s*(reports?|manuals?|sheets?|sessions?|\d+)\b|\b(pre|post)-?\s*labs?\b|\bexperiment\s*\d|\bpraktikum\b"
);
// Bare "sheet" or "exercise" says little ("Attendance sheet", "Sheet Metal Forming",
// "Exercise Physiology"), so they only count with a number or a clear companion.
rule!(
    TUTORIAL,
    r"\b(tutorials?|tutorium|tut\s*\d+|sheets?\s*#?\s*\d+|(problem|exercise|tutorial|work)\s*sheets?|exercises?\s*#?\s*\d+|problem\s+sets?|exercise\s+(sets?|booklets?)|booklet\s+of\s+exercises|worksheets?|recitations?|übung(en)?|uebung(en)?|übungsblatt|aufgabenblatt|blatt\s*\d+)\b|^sheets?\s+(solutions?|answers?)|^exercises?$|^exercises?\s+(chapter|ch|for|on)\b|\b(?:ال)?(تمارين|تمرين|سكشن|شيت)"
);
// For a file labelled as a lecture ("Tutorial on Kalman Filters" is a lecture).
rule!(
    TUTORIAL_STRONG,
    r"\b(tutorials?|tut|sheets?|exercises?|recitations?|worksheets?|problem\s+sets?)\s*#?\s*\d|^(tutorials?|exercises?|sheets?)$|\b(problem|exercise|practice)\s+sheets?\b|\b(?:ال)?(تمارين|تمرين|سكشن|شيت)"
);
rule!(
    ASSIGNMENT,
    r"\b(assignments?|homeworks?|hw\s*\d+|hausaufgaben?)\b|\b(?:ال)?واجب"
);
// For a file labelled as a lecture ("Assignment Problem", "Register Assignment").
rule!(
    ASSIGNMENT_STRONG,
    r"\b(assignments?|homeworks?|hw)\s*#?\s*\d|^(assignments?|homeworks?)$|\bhausaufgaben?\b|\b(?:ال)?واجب"
);
rule!(
    PROJECT,
    r"\b(projects?|milestones?)\b|projekt|\b(?:ال)?مشروع"
);
// For files the CMS labels as lectures, "project" must clearly mean a project
// ("Software Project Management" is a lecture).
rule!(
    PROJECT_STRONG,
    r"\bprojects?\s*(#?\d|description|report|proposal|submission|groups?|allocation|deliverables?|guidelines|template|phase|rubric)|\bmilestones?\b|projekt|\b(?:ال)?مشروع"
);
rule!(
    LECTURE,
    r"(\blectures?\b|^topic\s*\d|^chapter\s*\d|\bslides\b|\bvorlesung\b|\blektion\b|folien|\bskript\b|(?:ال)?محاضر(ة|ه))"
);
// The weak rules below also match subject words ("Instruction Set Architecture",
// "Book Value", "Sample Size", "Forms of Business Ownership"). For a file with a
// specific CMS label only their `_STRONG` form overrides the label.
rule!(
    GUIDELINES_RE,
    r"\b(guidelines?|instructions?|rubrics?|regulations|installations?|install(ing)?|setup|set-up|how\s+to)\b"
);
rule!(
    GUIDELINES_STRONG,
    r"^\s*guidelines?\s*$|\bhow\s+to\b|\b(installation|setup|install)\s+guides?\b"
);
rule!(
    BOOK,
    r"\b(e-?books?|text\s*books?|books?|lehrbuch)\b|\b\d+(st|nd|rd|th)\s+edition\b"
);
rule!(
    BOOK_STRONG,
    r"\b(e-?books?|text\s*books?|lehrbuch|book\s+chapters?)\b|\bbooks?\s*([-:–(]|$)|\b\d+(st|nd|rd|th)\s+edition\b"
);
rule!(
    EXAMPLE,
    r"(\bannotated\s+transcript|\bsamples?\b|\bexamples?\b)"
);
rule!(
    EXAMPLE_STRONG,
    r"\bannotated\s+transcript|^(worked\s+|solved\s+)?examples?\s*(#?\s*\d.*)?$|\bworked\s+examples?\b|\bexamples?\s*#?\s*\d|\bsamples?\s+(?:\w+\s+)?(outlines?|speech(es)?|presentations?|reports?|essays?|papers?|letters?|answers?|solutions?|cvs?|resumes?|codes?|projects?|submissions?|transcripts?|outputs?|exams?|questions?)\b"
);
rule!(FORM, r"\bforms?\b");
rule!(
    FORM_STRONG,
    r"\bforms?\s*$|\b(declaration|evaluation|registration|application|submission|consent|feedback|request|enrol?lment|attendance|order)\s+forms?\b"
);

fn is_doc_word(word: &str) -> bool {
    DOC_WORD.is_match(word) || word.chars().any(|c| c.is_ascii_digit())
}

/// Whether "solution", "answers", "sol" or "ans" in the title marks an answer key:
/// it has to sit next to a document word or number ("Sheet 3 solution",
/// "Solution 2", "Sheet Solution 2", "Solutions to Problem Set 2"), not after a
/// topic word ("Pharmaceutical Solutions") or before "of"/"and" ("Solutions of
/// ODEs", "Solutions and Buffers").
fn weak_solution(title: &str) -> bool {
    let lower = title.to_lowercase();
    let segments: Vec<Vec<&str>> = SEGMENT_SPLIT
        .split(&lower)
        .map(|s| WORD.find_iter(s).map(|m| m.as_str()).collect::<Vec<_>>())
        .filter(|words| !words.is_empty())
        .collect();
    for (s, words) in segments.iter().enumerate() {
        for (i, word) in words.iter().enumerate() {
            if !WEAK_SOLUTION_WORD.is_match(word) {
                continue;
            }
            let prev = i.checked_sub(1).map(|j| words[j]);
            let next = words.get(i + 1).copied();
            let found = match (prev, next) {
                // "Solution of Tutorial 5", but not "Solutions of ODEs".
                (_, Some("of")) => words.get(i + 2).is_some_and(|w| DOC_WORD.is_match(w)),
                (_, Some("and")) => false,
                (_, Some("to" | "for")) => words.get(i + 2).is_some_and(|w| is_doc_word(w)),
                (Some("and"), _) => {
                    i >= 2
                        && matches!(
                            words[i - 2],
                            "problem" | "problems" | "exercise" | "exercises"
                        )
                }
                (Some(p), _) => is_doc_word(p),
                (None, Some(n)) => is_doc_word(n),
                // The marker is a whole part of the title: "Sheet 3 - Solution",
                // "Solution - Sheet 3", or just "Answers".
                (None, None) => {
                    segments.len() == 1
                        || (s > 0 && segments[s - 1].last().is_some_and(|w| is_doc_word(w)))
                        || segments.get(s + 1).is_some_and(|n| is_doc_word(n[0]))
                }
            };
            if found {
                return true;
            }
        }
    }
    false
}

/// The folder (inside the course folder) that a file with this title belongs in.
pub(crate) fn category_folder(title: &str, content_type: &ContentType) -> String {
    // Underscores separate words in CMS titles ("HW2_Solution"); they would stop
    // the rules' word boundaries from matching.
    let title = title.replace('_', " ");
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = ANSWER_SHEET.replace_all(&title, " ").trim().to_string();
    let labelled_lecture = matches!(
        content_type,
        ContentType::LectureSlides | ContentType::LectureNotes
    );
    let solution = (SOLUTION_STRONG.is_match(&title)
        && !(labelled_lecture && KEY_ONLY.is_match(&title)))
        || weak_solution(&title);
    let pick = |plain: &'static str, solved: &'static str| if solution { solved } else { plain };
    let lecture_folder = pick(LECTURES, SOLUTIONS);
    // A word that clearly names another kind of file still beats a lecture label,
    // but a subject word that merely looks like one doesn't.
    let by_label = |plain: &Regex, strong: &Regex| {
        if labelled_lecture {
            strong.is_match(&title)
        } else {
            plain.is_match(&title)
        }
    };
    // Other labels say nothing, so weak title words may decide.
    let specific_label = !matches!(content_type, ContentType::Other | ContentType::Unknown(_));

    // "Tutorial on Kalman Filters" (the second form) doesn't count for a file
    // labelled as a lecture.
    let leading = LEADING
        .captures(&title)
        .and_then(|c| c.get(1).or_else(|| c.get(2).filter(|_| !labelled_lecture)))
        .map(|m| m.as_str().to_lowercase());
    let lecture_word = |w: &str| {
        [
            "lecture", "lect", "lec", "topic", "chapter", "ch", "kapitel", "lektion", "l",
        ]
        .iter()
        .any(|l| w.trim_end_matches('s') == *l)
    };
    let by_leading = leading.as_deref().map(|word| {
        if !lecture_word(word) && COURSE_INFO_TAIL.is_match(&title) {
            // "Assignment 4 Grades", "Lab 1 Exam Results".
            COURSE_INFO
        } else if word.starts_with("project") {
            PROJECTS
        } else if EXAM_TAIL.is_match(&title) {
            // "Lab 3 Quiz", "Assignment 2 Quiz".
            pick(EXAMS, EXAM_SOLUTIONS)
        } else if word.starts_with("assignment") || word.starts_with("homework") || word == "hw" {
            pick(ASSIGNMENTS, ASSIGNMENT_SOLUTIONS)
        } else if word.starts_with("lab") {
            pick(LABS, LAB_SOLUTIONS)
        } else if word.starts_with("tut")
            || word.starts_with("sheet")
            || word.starts_with("exercise")
        {
            pick(TUTORIALS, TUTORIAL_SOLUTIONS)
        } else if LEADING_SHEET.is_match(&title) && !NOT_A_SHEET.is_match(&title) {
            // "Lecture 3 Sheet".
            pick(TUTORIALS, TUTORIAL_SOLUTIONS)
        } else if PROBLEMS_TAIL.is_match(&title) {
            // "Chapter 7 Problems".
            pick(TUTORIALS, TUTORIAL_SOLUTIONS)
        } else if SUMMARY.is_match(&title) {
            SUPPLEMENTARY
        } else {
            lecture_folder
        }
    });

    let project = if labelled_lecture {
        PROJECT_STRONG.is_match(&title)
    } else {
        PROJECT.is_match(&title)
    };
    let exam = by_label(&EXAM, &EXAM_STRONG) && !(labelled_lecture && EXAM_TOPIC.is_match(&title));
    let report = REPORT_N.is_match(&title)
        && matches!(
            content_type,
            ContentType::LabManual | ContentType::Unknown(_)
        );
    let weak = |plain: &Regex, strong: &Regex| {
        if specific_label {
            strong.is_match(&title)
        } else {
            plain.is_match(&title)
        }
    };

    let by_name = if by_leading.is_some() {
        by_leading
    } else if by_label(&COURSE_INFO_RE, &COURSE_INFO_STRONG) && !project {
        // "Project Schedule" is project material.
        Some(COURSE_INFO)
    } else if by_label(&FORMULA_SHEET, &FORMULA_SHEET_STRONG) {
        Some(SUPPLEMENTARY)
    } else if labelled_lecture && LECTURE.is_match(&title) {
        // "Midterm Revision Lecture", labelled as lecture slides.
        Some(lecture_folder)
    } else if exam && project {
        // "Midterm Project", "Quiz App Project".
        Some(PROJECTS)
    } else if EXAM_PREP.is_match(&title) {
        Some(EXTRA_PROBLEMS)
    } else if exam {
        Some(pick(EXAMS, EXAM_SOLUTIONS))
    } else if EXTRA_PROBLEMS_RE.is_match(&title) {
        Some(EXTRA_PROBLEMS)
    } else if LAB_ASSIGNMENT.is_match(&title) {
        Some(pick(ASSIGNMENTS, ASSIGNMENT_SOLUTIONS))
    } else if LAB_PROJECT.is_match(&title) {
        Some(PROJECTS)
    } else if by_label(&LAB, &LAB_STRONG) || report {
        Some(pick(LABS, LAB_SOLUTIONS))
    } else if by_label(&TUTORIAL, &TUTORIAL_STRONG) {
        Some(pick(TUTORIALS, TUTORIAL_SOLUTIONS))
    } else if by_label(&ASSIGNMENT, &ASSIGNMENT_STRONG) {
        Some(pick(ASSIGNMENTS, ASSIGNMENT_SOLUTIONS))
    } else if project {
        Some(PROJECTS)
    } else if LECTURE.is_match(&title) {
        Some(lecture_folder)
    } else if weak(&GUIDELINES_RE, &GUIDELINES_STRONG) {
        Some(GUIDELINES)
    } else if weak(&BOOK, &BOOK_STRONG) {
        Some(BOOKS)
    } else if weak(&EXAMPLE, &EXAMPLE_STRONG) {
        Some(EXAMPLES)
    } else if weak(&FORM, &FORM_STRONG) {
        Some(FORMS)
    } else {
        None
    };

    match by_name {
        Some(folder) => folder.to_string(),
        None => label_folder(content_type, solution),
    }
}

/// Folder for a file whose title says nothing useful, based on its CMS label.
fn label_folder(content_type: &ContentType, solution: bool) -> String {
    let pick = |plain: &'static str, solved: &'static str| if solution { solved } else { plain };
    let folder = match content_type {
        ContentType::Exam => pick(EXAMS, EXAM_SOLUTIONS),
        ContentType::ExamSolution => EXAM_SOLUTIONS,
        ContentType::LectureSlides | ContentType::LectureNotes => pick(LECTURES, SOLUTIONS),
        ContentType::TutorialNotes | ContentType::Exercise => pick(TUTORIALS, TUTORIAL_SOLUTIONS),
        ContentType::TutorialSolution | ContentType::ExerciseSolution => TUTORIAL_SOLUTIONS,
        ContentType::SupplementaryNotes => pick(SUPPLEMENTARY, SOLUTIONS),
        ContentType::Assignment => pick(ASSIGNMENTS, ASSIGNMENT_SOLUTIONS),
        ContentType::AssignmentSolution => ASSIGNMENT_SOLUTIONS,
        ContentType::LabManual => pick(LABS, LAB_SOLUTIONS),
        ContentType::Project => PROJECTS,
        ContentType::VoD => VIDEOS,
        ContentType::Other => pick(OTHER, SOLUTIONS),
        // A label that names one of this tool's own folders would mix with it.
        ContentType::Unknown(label)
            if label.eq_ignore_ascii_case(DESCRIPTIONS) || label.eq_ignore_ascii_case(VIDEOS) =>
        {
            pick(OTHER, SOLUTIONS)
        }
        ContentType::Unknown(label) => return label.clone(),
    };
    folder.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ContentType as T;

    fn f(title: &str, t: ContentType) -> String {
        category_folder(title, &t)
    }

    #[test]
    fn title_beats_inconsistent_cms_labels() {
        // Same course, tutorials scattered over three CMS labels.
        assert_eq!(f("Tutorial 4 solution", T::Assignment), TUTORIAL_SOLUTIONS);
        assert_eq!(f("Tutorial 1", T::Exercise), TUTORIALS);
        assert_eq!(f("Tutorial 1", T::TutorialNotes), TUTORIALS);
        assert_eq!(
            f("Tutorial 3 - Concurency Model_JavaScript", T::LabManual),
            TUTORIALS
        );
        // Sheets split between two labels.
        assert_eq!(f("Sheet 3", T::TutorialNotes), TUTORIALS);
        assert_eq!(f("Sheet 9", T::Exercise), TUTORIALS);
        assert_eq!(f("Sheet Solution 2", T::TutorialNotes), TUTORIAL_SOLUTIONS);
        assert_eq!(f("Extra Problems for Sheet 4", T::Exercise), EXTRA_PROBLEMS);
        assert_eq!(f("Extra problem sheet 2", T::Exercise), EXTRA_PROBLEMS);
        // Lectures split between slides and notes.
        assert_eq!(f("Lecture 4", T::LectureNotes), LECTURES);
        assert_eq!(f("Lecture 5 - Database", T::LectureNotes), LECTURES);
        assert_eq!(f("Lecture-2", T::LectureNotes), LECTURES);
        assert_eq!(f("Topic 3 - slides - Turning", T::LectureSlides), LECTURES);
        assert_eq!(f("Topic 3 - notes - Turning", T::LectureNotes), LECTURES);
        assert_eq!(f("Exercise", T::LectureNotes), TUTORIALS);
    }

    #[test]
    fn leading_word_beats_words_later_in_the_title() {
        assert_eq!(
            f("Lecture 7 - Midterm revision", T::LectureSlides),
            LECTURES
        );
        assert_eq!(f("Sheet 4 (quiz preparation)", T::Exercise), TUTORIALS);
        assert_eq!(f("Lab 3 - Exam preparation", T::Other), LABS);
        assert_eq!(f("Lab sheet 3", T::Exercise), LABS);
        assert_eq!(f("Lab 2 solution", T::LabManual), LAB_SOLUTIONS);
        assert_eq!(f("3 - Lecture Notes", T::Other), LECTURES);
        // Only "Lecture 7"-style openings count: this is a worksheet.
        assert_eq!(
            f("Lecture-tutorial Activity Sheet", T::TutorialNotes),
            TUTORIALS
        );
    }

    #[test]
    fn solutions_and_answer_sheets() {
        assert_eq!(f("Quiz 2 answer key", T::Other), EXAM_SOLUTIONS);
        assert_eq!(f("Midterm answer sheet", T::Exam), EXAMS);
        assert_eq!(f("Solved problems", T::Other), SOLUTIONS);
        assert_eq!(f("Übungsblatt 3 Lösung", T::Other), TUTORIAL_SOLUTIONS);
    }

    #[test]
    fn findings_from_the_second_audit() {
        // Underscores no longer hide words.
        assert_eq!(f("HW2_Solution", T::Other), ASSIGNMENT_SOLUTIONS);
        assert_eq!(f("Lecture_5", T::Other), LECTURES);
        assert_eq!(f("Tutorial_3_Solutions", T::Other), TUTORIAL_SOLUTIONS);
        // Bare "sheet"/"exercise" don't make a tutorial.
        assert_eq!(f("Answer Sheet", T::Exam), EXAMS);
        assert_eq!(f("Answer sheet for Sheet 4", T::Exercise), TUTORIALS);
        assert_eq!(f("Attendance sheet", T::Other), OTHER);
        assert_eq!(f("Sheet Metal Forming", T::LectureNotes), LECTURES);
        assert_eq!(f("Exercise Physiology", T::LectureNotes), LECTURES);
        // Solutions of lecture material.
        assert_eq!(f("Chapter 5 Solutions", T::Other), SOLUTIONS);
        assert_eq!(
            f("Lecture 5 exercise solution", T::LectureSlides),
            SOLUTIONS
        );
        assert_eq!(f("Solutions of linear systems", T::LectureNotes), LECTURES);
        // More ways of saying "solution".
        assert_eq!(f("Tut 3 sol", T::Other), TUTORIAL_SOLUTIONS);
        assert_eq!(f("HW2 Sol.", T::Other), ASSIGNMENT_SOLUTIONS);
        assert_eq!(f("Final Exam Key", T::Other), EXAM_SOLUTIONS);
        assert_eq!(
            f("Übungsblatt 2 Musterlösung", T::Other),
            TUTORIAL_SOLUTIONS
        );
        assert_eq!(f("الحلول", T::Other), SOLUTIONS);
        // German compounds and Arabic words with the article.
        assert_eq!(f("Probeklausur", T::Other), EXAMS);
        assert_eq!(f("Tutorium 3", T::Other), TUTORIALS);
        assert_eq!(f("Hausaufgabe 2", T::Other), ASSIGNMENTS);
        assert_eq!(f("Folien Kapitel 1", T::Other), LECTURES);
        assert_eq!(f("الواجب الأول", T::Other), ASSIGNMENTS);
        assert_eq!(f("السكشن 2", T::Other), TUTORIALS);
        assert_eq!(f("الامتحان النهائي", T::Other), EXAMS);
        assert_eq!(f("محاضره 3", T::Other), LECTURES);
        // Rule order.
        assert_eq!(
            f("Lecture 1 - Introduction & Syllabus", T::LectureSlides),
            LECTURES
        );
        assert_eq!(f("Midterm Revision Lecture", T::LectureSlides), LECTURES);
        assert_eq!(f("Chapter 4 - Exam Techniques", T::LectureNotes), LECTURES);
        assert_eq!(f("Formulas for midterm", T::Other), SUPPLEMENTARY);
        assert_eq!(f("Midterm Grades", T::Other), COURSE_INFO);
        // A topic word doesn't override a lecture label.
        assert_eq!(f("Software Project Management", T::LectureNotes), LECTURES);
        assert_eq!(f("Project 2 description", T::LectureNotes), PROJECTS);
        // Smaller gaps.
        assert_eq!(f("Sample Final", T::Other), EXAMS);
        assert_eq!(f("Final 2023", T::Other), EXAMS);
        assert_eq!(f("Frontend Lab", T::Other), LABS);
        assert_eq!(f("Postlab 2", T::Other), LABS);
        assert_eq!(f("Lect 3", T::Other), LECTURES);
        assert_eq!(f("Revision", T::Exercise), EXTRA_PROBLEMS);
        assert_eq!(f("VS Code Installations", T::Other), GUIDELINES);
        assert_eq!(
            f("Course Knowledge Map", T::SupplementaryNotes),
            COURSE_INFO
        );
    }

    #[test]
    fn recognises_other_wordings() {
        assert_eq!(f("Homework 2", T::Other), ASSIGNMENTS);
        assert_eq!(f("HW3", T::Other), ASSIGNMENTS);
        assert_eq!(f("Pre-lab questions", T::Other), LABS);
        assert_eq!(f("Laboratory safety", T::Other), LABS);
        assert_eq!(f("Recitation 5", T::Other), TUTORIALS);
        assert_eq!(f("Discussion Worksheet", T::Other), TUTORIALS);
        assert_eq!(f("Chapter 4 - Thermodynamics", T::Other), LECTURES);
        assert_eq!(f("Course textbook", T::Other), BOOKS);
        assert_eq!(f("Cheat sheet", T::Other), SUPPLEMENTARY);
        assert_eq!(f("Formulae", T::Other), SUPPLEMENTARY);
        assert_eq!(f("Exam schedule", T::Other), COURSE_INFO);
        assert_eq!(f("Project rubric", T::Other), PROJECTS);
        assert_eq!(f("Presentation rubric", T::Other), GUIDELINES);
        assert_eq!(f("Vorlesung 3", T::Other), LECTURES);
        assert_eq!(f("محاضرة 2", T::Other), LECTURES);
    }

    #[test]
    fn course_admin_exams_and_misc() {
        assert_eq!(
            f("BA- GIU -CPS Winter 2026 Course Outli", T::Assignment),
            COURSE_INFO
        );
        assert_eq!(f("Syllabus", T::Other), COURSE_INFO);
        assert_eq!(f("Lecturer Time Table Winter 2026", T::Other), COURSE_INFO);
        assert_eq!(f("Office Hours - Dr. X", T::Other), COURSE_INFO);
        assert_eq!(
            f("Midterm Formula Sheet", T::SupplementaryNotes),
            SUPPLEMENTARY
        );
        assert_eq!(f("Formula-sheet", T::Other), SUPPLEMENTARY);
        assert_eq!(f("CPS Sample Midterm Exam Sheet", T::Other), EXAMS);
        assert_eq!(f("Travelling Final Exam- Winter 2026", T::Other), EXAMS);
        assert_eq!(f("Modeltest G3", T::Other), EXAMS);
        assert_eq!(f("Modeltest with answers", T::Other), EXAM_SOLUTIONS);
        assert_eq!(
            f("In-Class Assignment 1 Solution", T::Assignment),
            ASSIGNMENT_SOLUTIONS
        );
        assert_eq!(
            f(
                "Practice Assignment solution(Database)",
                T::AssignmentSolution
            ),
            ASSIGNMENT_SOLUTIONS
        );
        assert_eq!(f("Materials Lab Assignment 1", T::Assignment), ASSIGNMENTS);
        assert_eq!(f("Lab Report 3", T::LabManual), LABS);
        assert_eq!(f("Report 5", T::LabManual), LABS);
        assert_eq!(f("Materials Lab Project Description", T::Project), PROJECTS);
        assert_eq!(f("Project Group Allocation", T::Assignment), PROJECTS);
        assert_eq!(f("Milestone 2", T::Project), PROJECTS);
        assert_eq!(f("Body of Speech - Book chapter", T::LectureNotes), BOOKS);
        assert_eq!(
            f(
                "[Annotated Transcript- Informative]--No Laughing Matter",
                T::Other
            ),
            EXAMPLES
        );
        assert_eq!(
            f("Sample Persuasive Outline - Too Much", T::LectureNotes),
            EXAMPLES
        );
        assert_eq!(f("New Member evaluation form", T::Other), FORMS);
        assert_eq!(f("CPS Formal Attire Guidelines-GIU", T::Other), GUIDELINES);
        assert_eq!(
            f("Supports for rigid bodies", T::SupplementaryNotes),
            SUPPLEMENTARY
        );
        assert_eq!(f("Wordlists", T::Unknown("Quiz Bank".into())), "Quiz Bank");
    }

    #[test]
    fn solution_as_a_subject_is_not_an_answer_key() {
        assert_eq!(
            f("Lecture 4 - Pharmaceutical Solutions", T::LectureSlides),
            LECTURES
        );
        assert_eq!(
            f(
                "Chapter 6 - Solutions and Colligative Properties",
                T::LectureNotes
            ),
            LECTURES
        );
        assert_eq!(f("Ophthalmic Solutions", T::LectureSlides), LECTURES);
        assert_eq!(f("Solution Architecture", T::LectureSlides), LECTURES);
        assert_eq!(f("Lab 1 - Preparation of Solutions", T::LabManual), LABS);
        assert_eq!(f("Lab 1 - Solutions and Buffers", T::LabManual), LABS);
        assert_eq!(
            f("Tutorial 3 - Solutions of ODEs", T::TutorialNotes),
            TUTORIALS
        );
        assert_eq!(
            f("Sheet 4 - Solution of Linear Systems", T::Exercise),
            TUTORIALS
        );
        // Next to a document word or number it is an answer key.
        assert_eq!(f("Sheet 3 solution", T::Other), TUTORIAL_SOLUTIONS);
        assert_eq!(f("Solution 2", T::Exercise), TUTORIAL_SOLUTIONS);
        assert_eq!(f("Tutorial 1 Solution", T::Other), TUTORIAL_SOLUTIONS);
        assert_eq!(f("Sheet solution 1", T::Other), TUTORIAL_SOLUTIONS);
        assert_eq!(
            f(
                "Practice Assignment solution (Backend)",
                T::AssignmentSolution
            ),
            ASSIGNMENT_SOLUTIONS
        );
        assert_eq!(f("Model Answer", T::Exam), EXAM_SOLUTIONS);
        assert_eq!(f("Sheet 5 (Solved)", T::Exercise), TUTORIAL_SOLUTIONS);
        assert_eq!(
            f("Solutions to Problem Set 2", T::Other),
            TUTORIAL_SOLUTIONS
        );
        assert_eq!(f("Solutions for Tutorial 4", T::Other), TUTORIAL_SOLUTIONS);
        assert_eq!(f("Problems and Solutions", T::Other), SOLUTIONS);
        assert_eq!(f("Answers", T::Exercise), TUTORIAL_SOLUTIONS);
        assert_eq!(f("Solution", T::LectureSlides), SOLUTIONS);
    }

    #[test]
    fn solution_words_need_word_boundaries() {
        assert_eq!(f("ANS Drugs", T::Other), OTHER);
        assert_eq!(
            f("ANS - Autonomic Nervous System", T::LectureNotes),
            LECTURES
        );
        assert_eq!(f("Sol-gel processes", T::LectureSlides), LECTURES);
        assert_eq!(f("FAQ - Questions and Answers", T::Other), OTHER);
        assert_eq!(f("Auflösung", T::Other), OTHER);
        assert_eq!(f("Lösungsmittel", T::LabManual), LABS);
        assert_eq!(f("Answer the following", T::Exercise), TUTORIALS);
        assert_eq!(f("Musterlösung", T::Exercise), TUTORIAL_SOLUTIONS);
        assert_eq!(f("Lösungen Übung 3", T::Other), TUTORIAL_SOLUTIONS);
        assert_eq!(f("Lösung Übung 3", T::Other), TUTORIAL_SOLUTIONS);
        assert_eq!(f("Sheet 4 ans key", T::Other), TUTORIAL_SOLUTIONS);
        assert_eq!(f("Lab 5 ans", T::Other), LAB_SOLUTIONS);
        assert_eq!(f("Ans. Sheet 3", T::Exercise), TUTORIAL_SOLUTIONS);
        assert_eq!(f("الحل الأمثل", T::LectureSlides), LECTURES);
        assert_eq!(f("محلول", T::LabManual), LABS);
    }

    #[test]
    fn stronger_document_words_beat_exam_words() {
        assert_eq!(f("Midterm Project", T::Project), PROJECTS);
        assert_eq!(f("Quiz App Project", T::Project), PROJECTS);
        assert_eq!(f("Tutorial on Exam Topics", T::TutorialNotes), TUTORIALS);
        assert_eq!(f("Exercise 2 - Exam style", T::Exercise), TUTORIALS);
        assert_eq!(f("Assignment on Quiz Material", T::Assignment), ASSIGNMENTS);
        assert_eq!(f("Midterm Revision", T::LectureSlides), EXTRA_PROBLEMS);
        assert_eq!(f("Exam Prep Questions", T::Other), EXTRA_PROBLEMS);
        assert_eq!(f("Exam Techniques", T::LectureSlides), LECTURES);
        assert_eq!(f("Lab 3 Quiz", T::LabManual), EXAMS);
    }

    #[test]
    fn weak_words_do_not_override_specific_labels() {
        assert_eq!(
            f("Instruction Set Architecture", T::LectureSlides),
            LECTURES
        );
        assert_eq!(f("MIPS Instructions", T::LectureSlides), LECTURES);
        assert_eq!(f("Electrical Installations", T::LectureSlides), LECTURES);
        assert_eq!(f("Book Value and Market Value", T::LectureNotes), LECTURES);
        assert_eq!(f("Sample Size Determination", T::LectureNotes), LECTURES);
        assert_eq!(f("Forms of Business Ownership", T::LectureNotes), LECTURES);
        assert_eq!(f("Setup of the experiment", T::LabManual), LABS);
        assert_eq!(f("Samples preparation", T::LabManual), LABS);
        assert_eq!(f("Instructions", T::Exam), EXAMS);
        assert_eq!(f("Rubric", T::Project), PROJECTS);
        assert_eq!(f("Rubric", T::Assignment), ASSIGNMENTS);
        // The user's real files.
        assert_eq!(
            f("Instructions for CPS Informative Presentations", T::Other),
            GUIDELINES
        );
        assert_eq!(
            f("Informative Presentation Guidelines", T::LectureNotes),
            LECTURES
        );
        assert_eq!(
            f("Detailed Delivery Guidelines", T::SupplementaryNotes),
            SUPPLEMENTARY
        );
        assert_eq!(f("AI Declaration Form", T::Other), FORMS);
        assert_eq!(
            f("CPS presentation Evaluation Form", T::LectureNotes),
            FORMS
        );
        assert_eq!(f("Conclusion - Book Chapter", T::LectureNotes), BOOKS);
        assert_eq!(
            f(
                "SE Book - Software-Engineering-9th-Edition",
                T::SupplementaryNotes
            ),
            BOOKS
        );
        assert_eq!(
            f(
                "Sample Persuasive Outline - Are You Being Over-Charged",
                T::LectureNotes
            ),
            EXAMPLES
        );
        assert_eq!(
            f(
                "No Laughing Matter (sample informative presentation)",
                T::LectureNotes
            ),
            EXAMPLES
        );
    }

    #[test]
    fn course_info_wording() {
        assert_eq!(f("CPU Scheduling", T::LectureSlides), LECTURES);
        assert_eq!(
            f("Process Scheduling Algorithms", T::LectureNotes),
            LECTURES
        );
        assert_eq!(f("Project Schedule", T::Project), PROJECTS);
        assert_eq!(f("Midterm Results", T::Other), COURSE_INFO);
        assert_eq!(f("Midterm Marks", T::Other), COURSE_INFO);
        assert_eq!(f("Grade Distribution", T::Other), COURSE_INFO);
        assert_eq!(f("Tutorial Groups", T::Other), COURSE_INFO);
        assert_eq!(f("Lab Groups", T::Other), COURSE_INFO);
        assert_eq!(f("Exam Schedules", T::Other), COURSE_INFO);
    }

    #[test]
    fn more_exam_wordings() {
        assert_eq!(f("Test 1", T::Other), EXAMS);
        assert_eq!(f("Class Test 2", T::Other), EXAMS);
        assert_eq!(f("Class Test 2 Solution", T::Other), EXAM_SOLUTIONS);
        assert_eq!(f("Modelltest 2 Lösungen", T::Other), EXAM_SOLUTIONS);
        assert_eq!(f("Modeltest G3", T::Other), EXAMS);
        assert_eq!(f("كويز 1", T::Other), EXAMS);
        assert_eq!(f("Key", T::Exam), EXAM_SOLUTIONS);
        assert_eq!(f("Marking Scheme Midterm", T::Exam), EXAM_SOLUTIONS);
        assert_eq!(
            f("Lecture 5 Quiz Solution", T::LectureSlides),
            EXAM_SOLUTIONS
        );
        assert_eq!(f("Final Topics", T::Other), EXAMS);
        assert_eq!(f("Topics for the Final", T::Other), EXAMS);
        assert_eq!(f("Hypothesis Testing", T::LectureNotes), LECTURES);
    }

    #[test]
    fn formula_and_data_sheets() {
        assert_eq!(f("Data Sheet - LM741", T::LabManual), LABS);
        assert_eq!(f("Resistor datasheet", T::LabManual), LABS);
        assert_eq!(f("Formula Student Intro", T::Other), OTHER);
        assert_eq!(f("Midterm Formula Sheet", T::Exam), SUPPLEMENTARY);
    }

    #[test]
    fn head_noun_and_leading_words() {
        assert_eq!(f("Lab assignment 2", T::Assignment), ASSIGNMENTS);
        assert_eq!(
            f("Assignment 3 - Lab Report Template", T::Assignment),
            ASSIGNMENTS
        );
        assert_eq!(f("Ch3 Kinematics", T::Other), LECTURES);
        assert_eq!(f("Ch 3", T::Other), LECTURES);
        assert_eq!(f("Kapitel 2", T::Other), LECTURES);
        assert_eq!(f("Lektion 5", T::Other), LECTURES);
        assert_eq!(f("L5", T::Other), LECTURES);
        assert_eq!(f("Lecture 3 Sheet", T::Exercise), TUTORIALS);
        assert_eq!(f("Chapter 3 Summary", T::Other), SUPPLEMENTARY);
    }

    /// Findings of the third audit; every title here is invented.
    #[test]
    fn findings_from_the_third_audit() {
        // Answer keys under other names.
        assert_eq!(f("Quiz 2 Model Solution", T::Exam), EXAM_SOLUTIONS);
        assert_eq!(
            f("Assignment 3 Model Solution", T::Assignment),
            ASSIGNMENT_SOLUTIONS
        );
        assert_eq!(f("Model Solution", T::Exam), EXAM_SOLUTIONS);
        assert_eq!(
            f("Detailed Solution - Sheet 3", T::Exercise),
            TUTORIAL_SOLUTIONS
        );
        assert_eq!(
            f("Full Solution Tutorial 4", T::TutorialNotes),
            TUTORIAL_SOLUTIONS
        );
        assert_eq!(f("Solution of Tutorial 5", T::Other), TUTORIAL_SOLUTIONS);
        assert_eq!(f("Solutions of Sheet 3", T::Exercise), TUTORIAL_SOLUTIONS);
        // Not every sheet is a tutorial sheet.
        assert_eq!(f("Lecture 5 - Balance Sheet", T::LectureNotes), LECTURES);
        assert_eq!(
            f(
                "Lecture 6 - Statement of Cash Flows and Balance Sheet",
                T::LectureNotes
            ),
            LECTURES
        );
        assert_eq!(f("Lecture 11 Sheet Piles", T::LectureSlides), LECTURES);
        assert_eq!(f("Lecture 5 - Sheet 2", T::Exercise), TUTORIALS);
        // Marks and groups are course admin.
        assert_eq!(f("Assignment 4 Grades", T::Assignment), COURSE_INFO);
        assert_eq!(f("Project 1 Grades", T::Project), COURSE_INFO);
        assert_eq!(f("Lab 1 Exam Results", T::LabManual), COURSE_INFO);
        assert_eq!(f("Tutorial 3 Groups", T::Other), COURSE_INFO);
        // Subject words don't override a lecture label.
        for title in [
            "Assignment Problem (Hungarian Method)",
            "Register Assignment in Compilers",
            "HW/SW Co-design",
            "Lab Animal Ethics",
            "Laboratory Medicine Overview",
            "Quiz Show Theory in Media",
            "Midterm Elections",
            "Exam Question Design for Teachers",
            "Tutorial on Kalman Filters",
            "Master Production Schedule",
            "Steel Grades",
            "Chemical Formulas",
            "Examples of Recursion",
            "Answer Set Programming",
            "Keys",
        ] {
            assert_eq!(f(title, T::LectureSlides), LECTURES, "{title}");
        }
        assert_eq!(f("Embedded HW Design", T::Other), OTHER);
        // ...but a numbered one still does.
        assert_eq!(f("Quiz 3", T::LectureSlides), EXAMS);
        assert_eq!(f("Assignment 2", T::LectureNotes), ASSIGNMENTS);
        assert_eq!(f("Lab 4", T::LectureNotes), LABS);
        // Reports are lab reports only for lab material.
        assert_eq!(f("Report 2", T::Assignment), ASSIGNMENTS);
        assert_eq!(f("Report 3", T::Project), PROJECTS);
        // The same order whatever comes first.
        assert_eq!(f("Assignment 2 Quiz", T::Assignment), EXAMS);
        // Gaps.
        assert_eq!(f("Labs", T::Other), LABS);
        assert_eq!(f("Exercises Chapter 2", T::Other), TUTORIALS);
        assert_eq!(f("Exercise Set 1", T::Other), TUTORIALS);
        assert_eq!(f("Booklet of Exercises", T::Other), TUTORIALS);
        assert_eq!(f("Test Bank Chapter 3", T::Other), EXTRA_PROBLEMS);
        assert_eq!(f("Chapter 7 Problems", T::Exercise), TUTORIALS);
        // A CMS label can't take over this tool's own folder.
        assert_eq!(f("Notes", T::Unknown("Descriptions".into())), OTHER);
    }

    #[test]
    fn arabic_and_extra_problems() {
        assert_eq!(f("حل الشيت", T::Other), TUTORIAL_SOLUTIONS);
        assert_eq!(f("الشيت 4", T::Other), TUTORIALS);
        assert_eq!(f("شيت 4", T::Other), TUTORIALS);
        assert_eq!(f("Review Questions", T::Other), EXTRA_PROBLEMS);
        assert_eq!(f("Question Bank", T::Exercise), EXTRA_PROBLEMS);
        assert_eq!(f("MCQ Bank Chapter 1", T::Other), EXTRA_PROBLEMS);
        assert_eq!(f("Extra Sheet", T::Exercise), EXTRA_PROBLEMS);
    }
}
