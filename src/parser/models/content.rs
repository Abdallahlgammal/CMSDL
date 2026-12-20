use std::fmt;

#[derive(Debug, Clone, Default, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum ContentType {
    Exam,
    ExamSolution,

    LectureSlides,
    LectureNotes,
    TutorialNotes,
    TutorialSolution,
    Exercise,
    ExerciseSolution,
    SupplementaryNotes,

    Assignment,
    AssignmentSolution,

    LabManual,
    Project,

    VoD,

    #[default]
    Other,

    /// A type label the CMS uses that this tool doesn't know yet; kept verbatim
    /// so those files still get their own folder instead of landing in "Other".
    Unknown(String),
}
impl fmt::Display for ContentType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ContentType::Exam => write!(f, "Exam"),
            ContentType::ExamSolution => write!(f, "Exam Solution"),
            ContentType::LectureSlides => write!(f, "Lecture Slides"),
            ContentType::LectureNotes => write!(f, "Lecture Notes"),
            ContentType::TutorialNotes => write!(f, "Tutorial Notes"),
            ContentType::TutorialSolution => write!(f, "Tutorial Solution"),
            ContentType::Exercise => write!(f, "Exercise"),
            ContentType::ExerciseSolution => write!(f, "Exercise Solution"),
            ContentType::SupplementaryNotes => write!(f, "Supplementary Notes"),
            ContentType::Assignment => write!(f, "Assignment"),
            ContentType::AssignmentSolution => write!(f, "Assignment Solution"),
            ContentType::LabManual => write!(f, "Lab Manual"),
            ContentType::Project => write!(f, "Project"),
            ContentType::VoD => write!(f, "VoD"),
            ContentType::Other => write!(f, "Other"),
            ContentType::Unknown(label) => write!(f, "{label}"),
        }
    }
}

impl From<&str> for ContentType {
    fn from(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "exam" => Self::Exam,
            "exam solution" => Self::ExamSolution,
            "lecture slides" => Self::LectureSlides,
            "lecture notes" => Self::LectureNotes,
            "tutorial notes" => Self::TutorialNotes,
            "tutorial solution" | "tutorial solutions" => Self::TutorialSolution,
            "exercise" | "exercises" => Self::Exercise,
            "exercise solution" | "exercise solutions" => Self::ExerciseSolution,
            "supplementary notes" => Self::SupplementaryNotes,
            "assignment" => Self::Assignment,
            "assignment solution" => Self::AssignmentSolution,
            "lab manual" => Self::LabManual,
            "project" => Self::Project,
            "vod" => Self::VoD,
            "other" | "" => Self::Other,
            _ => Self::Unknown(title_case(s.trim())),
        }
    }
}

fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(first) => first
                    .to_uppercase()
                    .chain(c.flat_map(char::to_lowercase))
                    .collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<String>>()
        .join(" ")
}

#[derive(Debug, Clone, Default, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct Content {
    pub title: String,
    pub content_type: ContentType,

    pub description: Option<String>,
    pub download_link: Option<String>,
    /// The CMS's own number for the item (`content<number>` on the page), when known.
    /// Identifies a note without a file even when two notes share a title.
    pub content_id: Option<u64>,
}

pub struct ContentBuilder {
    title: String,
    content_type: ContentType,
    description: Option<String>,
    download_link: Option<String>,
    content_id: Option<u64>,
}

impl ContentBuilder {
    pub fn new(title: String, content_type: ContentType) -> Self {
        ContentBuilder {
            title,
            content_type,
            description: None,
            download_link: None,
            content_id: None,
        }
    }

    pub fn description(&mut self, description: String) -> &mut Self {
        self.description = Some(description);
        self
    }

    pub fn download_link(&mut self, download_link: String) -> &mut Self {
        self.download_link = Some(download_link);
        self
    }

    pub fn content_id(&mut self, id: u64) -> &mut Self {
        self.content_id = Some(id);
        self
    }

    pub fn build(self) -> Content {
        Content {
            title: self.title,
            content_type: self.content_type,
            description: self.description,
            download_link: self.download_link,
            content_id: self.content_id,
        }
    }
}
