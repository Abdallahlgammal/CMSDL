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
rule!(
    SOLUTION,
    r"\b(solutions?|solved|answers?|model\s*answers?|answer\s*keys?|sol\.?|ans)\b|\b(exam|quiz|test|midterm|final)\s+key\b|l(ö|oe)sung|\b(?:ال)?(حلول|حل|إجابات|إجابة)\b"
);
// "Solutions of linear systems" is a topic, not a solution.
rule!(SOLUTION_OF, r"\bsolutions?\s+(of|to|for)\b");
// A blank sheet to write answers on, not a solution.
rule!(ANSWER_SHEET, r"\banswer[\s-]*sheets?\b");
rule!(
    COURSE_INFO_RE,
    r"(\bsyllabus|\bcourse\s+(outl|description|policy|policies|info|overview|(knowledge\s+)?map)|\btime\s*-?\s*table|\boffice\s+hours|\bschedule|\bgrading\s+(scheme|policy)|\bgrades\b|\bseating|\bhall\s+allocation|\bcurriculum)"
);
rule!(
    FORMULA_SHEET,
    r"\b(formula(e|s)?([\s-]*sheets?)?|cheat[\s-]*sheets?|data[\s-]*sheets?|equation[\s-]*sheets?|formelsammlung)\b"
);
// What the title starts with says most about it: "Lecture 7 - Midterm revision" is
// a lecture, "Sheet 4 (quiz preparation)" a tutorial sheet.
rule!(
    LEADING,
    r"^\s*(?:\d+\s*[-.]\s*)?(lectures?|lect|lec|topic|chapter|tutorials?|tut|sheets?|labs?)(?:\s*[-:#.]?\s*\d|\s+(?:notes?|slides?)\b)"
);
rule!(
    EXAM,
    r"\b(mid-?\s*terms?|final\s+exams?|exams?|quiz(zes)?|model\s*-?\s*tests?|past\s+papers?|finals?\s*(\d{4}|papers?)|sample\s+finals?)\b|^finals?$|klausur|prüfung|\b(?:ال)?(امتحان|اختبار)"
);
rule!(
    EXTRA_PROBLEMS_RE,
    r"\b(extra|practice|revision|additional)\s+(problems?|exercises?|questions)\b|^revision\b|\b(?:ال)?مراجعة"
);
rule!(
    LAB,
    r"(^lab\b|\blab\s*(reports?|manuals?|sheets?|sessions?|\d+)\b|\w\s+lab$|\blaboratory\b|\b(pre|post)-?\s*labs?\b|^reports?\s*\d|\bexperiment\s*\d|\bpraktikum\b|\b(?:ال)?معمل)"
);
// Bare "sheet" or "exercise" says little ("Attendance sheet", "Sheet Metal Forming",
// "Exercise Physiology"), so they only count with a number or a clear companion.
rule!(
    TUTORIAL,
    r"\b(tutorials?|tutorium|tut\s*\d+|sheets?\s*#?\s*\d+|(problem|exercise|tutorial|work|practice)\s*sheets?|exercises?\s*#?\s*\d+|problem\s+sets?|worksheets?|recitations?|übung(en)?|uebung(en)?|übungsblatt|aufgabenblatt|blatt\s*\d+)\b|^sheets?\s+(solutions?|answers?)|^exercises?$|\b(?:ال)?(تمارين|تمرين|سكشن)"
);
rule!(
    ASSIGNMENT,
    r"\b(assignments?|homeworks?|hw\s*\d+|hw|hausaufgaben?)\b|\b(?:ال)?واجب"
);
rule!(PROJECT, r"\b(projects?|milestones?)\b|projekt|\b(?:ال)?مشروع");
// For files the CMS labels as lectures, "project" must clearly mean a project
// ("Software Project Management" is a lecture).
rule!(
    PROJECT_STRONG,
    r"\bprojects?\s*(#?\d|description|report|proposal|submission|groups?|allocation|deliverables?|guidelines|template|phase|rubric)|\bmilestones?\b|projekt|\b(?:ال)?مشروع"
);
rule!(
    LECTURE,
    r"(\blectures?\b|^topic\s*\d|^chapter\s*\d|\bslides\b|\bvorlesung\b|folien|\bskript\b|(?:ال)?محاضر(ة|ه))"
);
rule!(
    GUIDELINES_RE,
    r"\b(guidelines?|instructions?|rubrics?|regulations|installations?|install(ing)?|setup|set-up|how\s+to)\b"
);
rule!(BOOK, r"\b(e-?books?|text\s*books?|books?|lehrbuch)\b");
rule!(EXAMPLE, r"(\bannotated\s+transcript|\bsamples?\b|\bexamples?\b)");
rule!(FORM, r"\bforms?\b");

/// The folder (inside the course folder) that a file with this title belongs in.
pub(crate) fn category_folder(title: &str, content_type: &ContentType) -> String {
    // Underscores separate words in CMS titles ("HW2_Solution"); they would stop
    // the rules' word boundaries from matching.
    let title = title.replace('_', " ");
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = ANSWER_SHEET.replace_all(&title, " ").trim().to_string();
    let solution = SOLUTION.is_match(&title);
    let pick = |plain: &'static str, solved: &'static str| if solution { solved } else { plain };
    let lecture_folder = if solution && !SOLUTION_OF.is_match(&title) {
        SOLUTIONS
    } else {
        LECTURES
    };
    let labelled_lecture = matches!(
        content_type,
        ContentType::LectureSlides | ContentType::LectureNotes
    );

    let leading = LEADING.captures(&title).map(|c| c[1].to_lowercase());
    let by_leading = leading.as_deref().map(|word| {
        if word.starts_with("lab") {
            pick(LABS, LAB_SOLUTIONS)
        } else if word.starts_with("tut") || word.starts_with("sheet") {
            pick(TUTORIALS, TUTORIAL_SOLUTIONS)
        } else {
            lecture_folder
        }
    });

    let project = if labelled_lecture {
        PROJECT_STRONG.is_match(&title)
    } else {
        PROJECT.is_match(&title)
    };

    let by_name = if by_leading.is_some() {
        by_leading
    } else if COURSE_INFO_RE.is_match(&title) {
        Some(COURSE_INFO)
    } else if FORMULA_SHEET.is_match(&title) {
        Some(SUPPLEMENTARY)
    } else if labelled_lecture && LECTURE.is_match(&title) {
        // "Midterm Revision Lecture", labelled as lecture slides.
        Some(lecture_folder)
    } else if EXAM.is_match(&title) {
        Some(pick(EXAMS, EXAM_SOLUTIONS))
    } else if EXTRA_PROBLEMS_RE.is_match(&title) {
        Some(EXTRA_PROBLEMS)
    } else if LAB.is_match(&title) {
        Some(pick(LABS, LAB_SOLUTIONS))
    } else if TUTORIAL.is_match(&title) {
        Some(pick(TUTORIALS, TUTORIAL_SOLUTIONS))
    } else if ASSIGNMENT.is_match(&title) {
        Some(pick(ASSIGNMENTS, ASSIGNMENT_SOLUTIONS))
    } else if project {
        Some(PROJECTS)
    } else if LECTURE.is_match(&title) {
        Some(lecture_folder)
    } else if GUIDELINES_RE.is_match(&title) {
        Some(GUIDELINES)
    } else if BOOK.is_match(&title) {
        Some(BOOKS)
    } else if EXAMPLE.is_match(&title) {
        Some(EXAMPLES)
    } else if FORM.is_match(&title) {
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
        ContentType::LectureSlides | ContentType::LectureNotes => LECTURES,
        ContentType::TutorialNotes | ContentType::Exercise => pick(TUTORIALS, TUTORIAL_SOLUTIONS),
        ContentType::TutorialSolution | ContentType::ExerciseSolution => TUTORIAL_SOLUTIONS,
        ContentType::SupplementaryNotes => SUPPLEMENTARY,
        ContentType::Assignment => pick(ASSIGNMENTS, ASSIGNMENT_SOLUTIONS),
        ContentType::AssignmentSolution => ASSIGNMENT_SOLUTIONS,
        ContentType::LabManual => pick(LABS, LAB_SOLUTIONS),
        ContentType::Project => PROJECTS,
        ContentType::VoD => VIDEOS,
        ContentType::Other => pick(OTHER, SOLUTIONS),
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
        assert_eq!(f("Tutorial 3 - Concurency Model_JavaScript", T::LabManual), TUTORIALS);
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
        assert_eq!(f("Lecture 7 - Midterm revision", T::LectureSlides), LECTURES);
        assert_eq!(f("Sheet 4 (quiz preparation)", T::Exercise), TUTORIALS);
        assert_eq!(f("Lab 3 - Exam preparation", T::Other), LABS);
        assert_eq!(f("Lab sheet 3", T::Exercise), LABS);
        assert_eq!(f("Lab 2 solution", T::LabManual), LAB_SOLUTIONS);
        assert_eq!(f("3 - Lecture Notes", T::Other), LECTURES);
        // Only "Lecture 7"-style openings count: this is a worksheet.
        assert_eq!(f("Lecture-tutorial Activity Sheet", T::TutorialNotes), TUTORIALS);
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
        assert_eq!(f("Lecture 5 exercise solution", T::LectureSlides), SOLUTIONS);
        assert_eq!(f("Solutions of linear systems", T::LectureNotes), LECTURES);
        // More ways of saying "solution".
        assert_eq!(f("Tut 3 sol", T::Other), TUTORIAL_SOLUTIONS);
        assert_eq!(f("HW2 Sol.", T::Other), ASSIGNMENT_SOLUTIONS);
        assert_eq!(f("Final Exam Key", T::Other), EXAM_SOLUTIONS);
        assert_eq!(f("Übungsblatt 2 Musterlösung", T::Other), TUTORIAL_SOLUTIONS);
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
        assert_eq!(f("Lecture 1 - Introduction & Syllabus", T::LectureSlides), LECTURES);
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
        assert_eq!(f("Course Knowledge Map", T::SupplementaryNotes), COURSE_INFO);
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
        assert_eq!(f("BA- GIU -CPS Winter 2026 Course Outli", T::Assignment), COURSE_INFO);
        assert_eq!(f("Syllabus", T::Other), COURSE_INFO);
        assert_eq!(f("Lecturer Time Table Winter 2026", T::Other), COURSE_INFO);
        assert_eq!(f("Office Hours - Dr. X", T::Other), COURSE_INFO);
        assert_eq!(f("Midterm Formula Sheet", T::SupplementaryNotes), SUPPLEMENTARY);
        assert_eq!(f("Formula-sheet", T::Other), SUPPLEMENTARY);
        assert_eq!(f("CPS Sample Midterm Exam Sheet", T::Other), EXAMS);
        assert_eq!(f("Travelling Final Exam- Winter 2026", T::Other), EXAMS);
        assert_eq!(f("Modeltest G3", T::Other), EXAMS);
        assert_eq!(f("Modeltest with answers", T::Other), EXAM_SOLUTIONS);
        assert_eq!(f("In-Class Assignment 1 Solution", T::Assignment), ASSIGNMENT_SOLUTIONS);
        assert_eq!(f("Practice Assignment solution(Database)", T::AssignmentSolution), ASSIGNMENT_SOLUTIONS);
        assert_eq!(f("Materials Lab Assignment 1", T::Assignment), ASSIGNMENTS);
        assert_eq!(f("Lab Report 3", T::LabManual), LABS);
        assert_eq!(f("Report 5", T::LabManual), LABS);
        assert_eq!(f("Materials Lab Project Description", T::Project), PROJECTS);
        assert_eq!(f("Project Group Allocation", T::Assignment), PROJECTS);
        assert_eq!(f("Milestone 2", T::Project), PROJECTS);
        assert_eq!(f("Body of Speech - Book chapter", T::LectureNotes), BOOKS);
        assert_eq!(f("[Annotated Transcript- Informative]--No Laughing Matter", T::Other), EXAMPLES);
        assert_eq!(f("Sample Persuasive Outline - Too Much", T::LectureNotes), EXAMPLES);
        assert_eq!(f("New Member evaluation form", T::Other), FORMS);
        assert_eq!(f("CPS Formal Attire Guidelines-GIU", T::Other), GUIDELINES);
        assert_eq!(f("Supports for rigid bodies", T::SupplementaryNotes), SUPPLEMENTARY);
        assert_eq!(f("Wordlists", T::Unknown("Quiz Bank".into())), "Quiz Bank");
    }
}
