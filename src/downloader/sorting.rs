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
pub(crate) const PROJECTS: &str = "Projects";
pub(crate) const EXAMS: &str = "Exams";
pub(crate) const EXAM_SOLUTIONS: &str = "Exam Solutions";
pub(crate) const BOOKS: &str = "Books";
pub(crate) const EXAMPLES: &str = "Examples";
pub(crate) const FORMS: &str = "Forms";
pub(crate) const SUPPLEMENTARY: &str = "Supplementary Notes";
pub(crate) const OTHER: &str = "Other";

fn re(pattern: &str) -> Regex {
    Regex::new(&format!("(?i){pattern}")).expect("invalid sorting regex")
}

macro_rules! rule {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| re($pattern));
    };
}

rule!(SOLUTION, r"\b(solutions?|answers?|model\s*answer)\b");
rule!(COURSE_INFO_RE, r"\b(syllabus|course\s+outl|time\s*-?\s*table|office\s+hours)");
rule!(FORMULA_SHEET, r"\bformula[\s_-]*sheets?\b");
rule!(EXAM, r"\b(mid-?\s*terms?|final\s+exams?|exams?|quiz(zes)?|model\s*-?\s*tests?)\b");
rule!(EXTRA_PROBLEMS_RE, r"\bextra\s+problems?\b");
rule!(TUTORIAL, r"\b(tutorials?|sheets?|exercises?|problem\s+sets?)\b");
rule!(ASSIGNMENT, r"\bassignments?\b");
rule!(LAB, r"(^lab\b|\blab\s*reports?\b|^reports?\s*\d)");
rule!(PROJECT, r"\b(projects?|milestones?)\b");
rule!(LECTURE, r"(\blectures?\b|^topic\s*\d|\bslides\b)");
rule!(BOOK, r"\bbook\b");
rule!(EXAMPLE, r"(\bannotated\s+transcript|\bsamples?\b)");
rule!(FORM, r"\bforms?\b");

/// The folder (inside the course folder) that a file with this title belongs in.
pub(crate) fn category_folder(title: &str, content_type: &ContentType) -> String {
    let title = title.trim();
    let solution = SOLUTION.is_match(title);

    let by_name = if COURSE_INFO_RE.is_match(title) {
        Some(COURSE_INFO)
    } else if FORMULA_SHEET.is_match(title) {
        Some(SUPPLEMENTARY)
    } else if EXAM.is_match(title) {
        Some(if solution { EXAM_SOLUTIONS } else { EXAMS })
    } else if EXTRA_PROBLEMS_RE.is_match(title) {
        Some(EXTRA_PROBLEMS)
    } else if TUTORIAL.is_match(title) {
        Some(if solution { TUTORIAL_SOLUTIONS } else { TUTORIALS })
    } else if ASSIGNMENT.is_match(title) {
        Some(if solution { ASSIGNMENT_SOLUTIONS } else { ASSIGNMENTS })
    } else if LAB.is_match(title) {
        Some(LABS)
    } else if PROJECT.is_match(title) {
        Some(PROJECTS)
    } else if LECTURE.is_match(title) {
        Some(LECTURES)
    } else if BOOK.is_match(title) {
        Some(BOOKS)
    } else if EXAMPLE.is_match(title) {
        Some(EXAMPLES)
    } else if FORM.is_match(title) {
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
    let folder = match content_type {
        ContentType::Exam if solution => EXAM_SOLUTIONS,
        ContentType::Exam => EXAMS,
        ContentType::ExamSolution => EXAM_SOLUTIONS,
        ContentType::LectureSlides | ContentType::LectureNotes => LECTURES,
        ContentType::TutorialNotes | ContentType::Exercise if solution => TUTORIAL_SOLUTIONS,
        ContentType::TutorialNotes | ContentType::Exercise => TUTORIALS,
        ContentType::TutorialSolution | ContentType::ExerciseSolution => TUTORIAL_SOLUTIONS,
        ContentType::SupplementaryNotes => SUPPLEMENTARY,
        ContentType::Assignment if solution => ASSIGNMENT_SOLUTIONS,
        ContentType::Assignment => ASSIGNMENTS,
        ContentType::AssignmentSolution => ASSIGNMENT_SOLUTIONS,
        ContentType::LabManual => LABS,
        ContentType::Project => PROJECTS,
        ContentType::VoD => "Videos",
        ContentType::Other => OTHER,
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
    fn course_admin_exams_and_misc() {
        assert_eq!(
            f("BA- GIU -CPS Winter 2026 Course Outli", T::Assignment),
            COURSE_INFO
        );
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
        assert_eq!(f("CPS Formal Attire Guidelines-GIU", T::Other), OTHER);
        assert_eq!(f("Discussion Worksheet", T::Other), OTHER);
        assert_eq!(f("Supports for rigid bodies", T::SupplementaryNotes), SUPPLEMENTARY);
        assert_eq!(f("Wordlists", T::Unknown("Quiz Bank".into())), "Quiz Bank");
    }
}

