use std::{collections::HashSet, sync::LazyLock};

use ego_tree::NodeId;
use scraper::{ElementRef, Node};

use super::{
    AuthenticatedClient, Content, ContentBuilder, ContentType, Course, GetHtmlExt, Regex, Selector,
    collapse_ws, error::Error,
};

/// The CMS numbers cards "3 - Title". The dash may be a hyphen or an en/em dash; it
/// needs a space before or after it, so "10-15 Minute Talk" keeps its numbers.
static NUMBER_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*\d+(?:\s+[-–—]\s*|\s*[-–—](?:\s+|$))").expect("valid prefix regex")
});

/// `Title (Type)` when the markup has no `<strong>` around the title.
static TRAILING_TYPE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.*?)\s*\(([^()]*)\)\s*$").expect("valid title regex"));

/// Title of the note that collects each week's description and announcement.
pub const WEEKLY_NOTES_TITLE: &str = "Weekly notes";

/// The content of one course page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContentPage {
    /// Every content card that could be parsed, in page order.
    pub items: Vec<Content>,
    /// Cards that looked like content but couldn't be parsed (unexpected
    /// markup); the caller should warn the student that something was skipped.
    pub skipped_cards: usize,
}

impl Course {
    /// Fetches this course's page and parses it, keeping the count of cards that
    /// couldn't be read so the caller can warn about them.
    pub fn parse_page(&self, client: &mut AuthenticatedClient) -> Result<ContentPage, Error> {
        let document = self.get_html(client)?;
        parse_content(&document)
    }
}

struct Selectors {
    container: Selector,
    /// Marks a course page (even one with nothing posted yet), as opposed to a login
    /// or error page.
    course_page: Selector,
    /// Every element that may be an item title, inside the week containers.
    any_title: Selector,
    download: Selector,
    download_fallback: Selector,
    vod_button: Selector,
    strong: Selector,
    week_heading: Selector,
    week_notes: Selector,
}

static SELECTORS: LazyLock<Selectors> = LazyLock::new(|| {
    let sel = |s: &str| Selector::parse(s).expect("valid css selector");
    Selectors {
        container: sel(".card.weeksdata"),
        course_page: sel(
            "form[action*=\"CourseViewStn\"], [id$=\"ContentPlaceHoldercontent_LabelCourseName\"]",
        ),
        any_title: sel(".card.weeksdata div[id^=\"content\"]"),
        download: sel("a#download[href]"),
        download_fallback: sel("a.contentbtn[href]"),
        vod_button: sel("input.vodbutton[data-url]"),
        strong: sel("strong"),
        week_heading: sel(".card-header h2"),
        week_notes: sel(".p-3 > div"),
    }
});

/// Item titles have ids `content<number>`; other `content…` ids (`contentModal`)
/// are not items. Returns the number.
fn item_id(el: &ElementRef<'_>) -> Option<u64> {
    el.value()
        .id()
        .and_then(|id| id.strip_prefix("content"))
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .and_then(|n| n.parse().ok())
}

fn has_class(el: &ElementRef<'_>, class: &str) -> bool {
    el.value().classes().any(|c| c == class)
}

/// The nearest `.card` around `el` (not the week container itself).
fn card_of<'a>(el: &ElementRef<'a>) -> Option<ElementRef<'a>> {
    el.ancestors()
        .filter_map(ElementRef::wrap)
        .find(|a| has_class(a, "card") && !has_class(a, "weeksdata"))
}

/// The item a link belongs to: the nearest surrounding card that has an item title.
/// A nested box without a title of its own belongs to the item around it, and a
/// nested item keeps its own links.
fn owner_of(el: &ElementRef<'_>, item_cards: &HashSet<NodeId>) -> Option<NodeId> {
    el.ancestors()
        .map(|a| a.id())
        .find(|id| item_cards.contains(id))
}

/// Parses every content card of a course page.
///
/// Returns [`Error::ContentContainerNotFound`] when the page is not a course page
/// at all (a login or error page). A course page with nothing posted yet is a
/// valid, empty course.
pub fn parse_content(document: &scraper::Html) -> Result<ContentPage, Error> {
    let s = &*SELECTORS;

    if document.select(&s.container).next().is_none() {
        return if document.select(&s.course_page).next().is_some() {
            Ok(ContentPage::default())
        } else {
            Err(Error::ContentContainerNotFound)
        };
    }

    // Each item title and the card it sits in. A card with two titles is one item.
    let mut items: Vec<(ElementRef<'_>, ElementRef<'_>, u64)> = Vec::new();
    let mut item_cards = HashSet::new();
    let mut page = ContentPage::default();
    for title in document.select(&s.any_title) {
        let Some(id) = item_id(&title) else { continue };
        match card_of(&title) {
            Some(card) => {
                if item_cards.insert(card.id()) {
                    items.push((card, title, id));
                }
            }
            None => page.skipped_cards += 1,
        }
    }

    // Links whose card has no item title: an item whose markup changed.
    let mut orphan_cards = HashSet::new();
    for container in document.select(&s.container) {
        for link in container
            .select(&s.download)
            .chain(container.select(&s.download_fallback))
            .chain(container.select(&s.vod_button))
        {
            if owner_of(&link, &item_cards).is_none()
                && let Some(card) = card_of(&link)
                && orphan_cards.insert(card.id())
            {
                page.skipped_cards += 1;
            }
        }
    }

    for (card, title, id) in items {
        match parse_card(card, title, id, &item_cards, s) {
            Some(mut contents) => page.items.append(&mut contents),
            None => page.skipped_cards += 1,
        }
    }

    if let Some(notes) = weekly_notes(document, s) {
        page.items.push(notes);
    }

    Ok(page)
}

/// Title and CMS type of an item. The CMS writes `<strong>3 - Title</strong> (Type)`:
/// the title is the bold part, the type the first bracket after it. Anything after
/// that (a "new" badge) is ignored, and a title without a type is still an item.
fn title_and_type(title_div: ElementRef<'_>, s: &Selectors) -> Option<(String, String)> {
    let bold = collapse_ws(
        &title_div
            .select(&s.strong)
            .map(|el| text_with_breaks(el, " "))
            .collect::<Vec<_>>()
            .join(" "),
    );
    let bold_title = NUMBER_PREFIX_RE.replace(&bold, "").trim().to_string();
    // "<strong>2</strong> - Title" or an empty <strong>: the bold part is not the title.
    let bold_is_title = !bold_title.is_empty() && !bold_title.chars().all(|c| c.is_ascii_digit());

    let (title, raw_type) = if bold_is_title {
        let rest = collapse_ws(&text_outside_strong(title_div, s));
        (bold_title, bracket_type(&rest).unwrap_or_default())
    } else {
        let all = collapse_ws(&text_with_breaks(title_div, " "));
        let all = NUMBER_PREFIX_RE.replace(&all, "").trim().to_string();
        match TRAILING_TYPE_RE.captures(&all) {
            // Only a known type is split off: "Lecture 3 (Part 1)" keeps its bracket.
            Some(c) if !matches!(ContentType::from(&c[2]), ContentType::Unknown(_)) => {
                (c[1].to_string(), c[2].to_string())
            }
            _ => (all, String::new()),
        }
    };
    let title = NUMBER_PREFIX_RE.replace(&title, "").trim().to_string();
    (!title.is_empty()).then_some((title, raw_type))
}

/// Text of `title_div` that comes after its first `<strong>` and is not inside any
/// `<strong>`.
fn text_outside_strong(title_div: ElementRef<'_>, s: &Selectors) -> String {
    let strong_ids: HashSet<NodeId> = title_div.select(&s.strong).map(|e| e.id()).collect();
    let mut seen_strong = false;
    let mut out = String::new();
    for node in title_div.descendants() {
        if strong_ids.contains(&node.id()) {
            seen_strong = true;
            continue;
        }
        if let Node::Text(text) = node.value()
            && seen_strong
            && !node.ancestors().any(|a| strong_ids.contains(&a.id()))
        {
            out.push_str(text);
        }
    }
    out
}

/// The type in the first bracket of `text`. "(Exam (Solution))" is read whole first
/// ("Exam Solution"), then by its outer part ("Exam").
fn bracket_type(text: &str) -> Option<String> {
    let start = text.find('(')?;
    let mut depth = 0;
    let (mut outer, mut whole) = (String::new(), String::new());
    for c in text[start..].chars() {
        match c {
            '(' => {
                depth += 1;
                if depth > 1 {
                    whole.push(' ');
                }
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                whole.push(' ');
            }
            _ if depth == 1 => {
                outer.push(c);
                whole.push(c);
            }
            _ => whole.push(c),
        }
    }
    let (outer, whole) = (collapse_ws(&outer), collapse_ws(&whole));
    if whole != outer && !matches!(ContentType::from(whole.as_str()), ContentType::Unknown(_)) {
        Some(whole)
    } else {
        Some(outer)
    }
}

/// The item's content: one per distinct file it links to (most have one).
fn parse_card(
    card: ElementRef<'_>,
    title_div: ElementRef<'_>,
    id: u64,
    item_cards: &HashSet<NodeId>,
    s: &Selectors,
) -> Option<Vec<Content>> {
    let (title, raw_type) = title_and_type(title_div, s)?;
    let content_type: ContentType = raw_type.as_str().into();

    // The description follows the title; when there is none, the button row does.
    let description = title_div
        .next_siblings()
        .find_map(ElementRef::wrap)
        .filter(|div| !is_button_row(div, s))
        .and_then(description_text);

    // The card's own links, in order of preference; a nested item's links are its own.
    let own = |el: &ElementRef<'_>| owner_of(el, item_cards) == Some(card.id());
    let mut links: Vec<String> = Vec::new();
    for href in card
        .select(&s.download)
        .chain(card.select(&s.download_fallback))
        .filter(own)
        .filter_map(|a| a.attr("href"))
        .chain(
            card.select(&s.vod_button)
                .filter(own)
                .filter_map(|i| i.attr("data-url")),
        )
        .map(str::trim)
        .filter(|href| is_real_link(href))
    {
        if !links.iter().any(|l| l == href) {
            links.push(href.to_string());
        }
    }

    let build = |title: String, link: Option<&String>, description: Option<String>| {
        let mut builder = ContentBuilder::new(title, content_type.clone());
        builder.content_id(id);
        if let Some(d) = description {
            builder.description(d);
        }
        if let Some(l) = link {
            builder.download_link(l.clone());
        }
        builder.build()
    };

    let mut contents = vec![build(title.clone(), links.first(), description)];
    // A second file in the same card gets its own item instead of being dropped.
    for (n, link) in links.iter().enumerate().skip(1) {
        contents.push(build(format!("{title} (file {})", n + 1), Some(link), None));
    }
    Some(contents)
}

/// The row of download and view buttons.
fn is_button_row(div: &ElementRef<'_>, s: &Selectors) -> bool {
    div.select(&s.download).next().is_some()
        || div.select(&s.download_fallback).next().is_some()
        || div.select(&s.vod_button).next().is_some()
}

/// Every week's description and announcement, in page order, as one note.
fn weekly_notes(document: &scraper::Html, s: &Selectors) -> Option<Content> {
    let mut text = String::new();
    for week in document.select(&s.container) {
        let heading = week
            .select(&s.week_heading)
            .next()
            .map(|h| collapse_ws(&h.text().collect::<String>()))
            .unwrap_or_default();
        let mut notes = Vec::new();
        for block in week.select(&s.week_notes) {
            // A note is a bold label followed by a paragraph; the block holding the
            // content cards is not one.
            if block.select(&s.any_title).next().is_some() {
                continue;
            }
            let children: Vec<ElementRef<'_>> =
                block.children().filter_map(ElementRef::wrap).collect();
            let [label, body] = children.as_slice() else {
                continue;
            };
            if body.value().name() != "p" {
                continue;
            }
            let Some(body) = description_text(*body) else {
                continue;
            };
            let label = collapse_ws(&label.text().collect::<String>());
            notes.push(if label.is_empty() {
                body
            } else {
                format!("{label}:\n{body}")
            });
        }
        if !notes.is_empty() {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            if !heading.is_empty() {
                text.push_str(&heading);
                text.push('\n');
            }
            text.push_str(&notes.join("\n\n"));
        }
    }
    (!text.is_empty()).then(|| {
        let mut builder = ContentBuilder::new(WEEKLY_NOTES_TITLE.to_string(), ContentType::Other);
        builder.description(text);
        builder.build()
    })
}

/// A link that leads to a file: not empty, not a page anchor or script.
fn is_real_link(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    !lower.is_empty()
        && !lower.starts_with('#')
        && !lower.starts_with("javascript:")
        && !lower.starts_with("mailto:")
        && !lower.starts_with("data:")
}

/// All text inside `el`, with each `<br>` replaced by `br`.
fn text_with_breaks(el: ElementRef<'_>, br: &str) -> String {
    let mut raw = String::new();
    for node in el.descendants() {
        match node.value() {
            Node::Text(text) => raw.push_str(text),
            Node::Element(e) if e.name().eq_ignore_ascii_case("br") => raw.push_str(br),
            _ => {}
        }
    }
    raw
}

/// All text of the description div, with `<br>` turned into newlines and each
/// line trimmed. `None` when there's no text.
fn description_text(div: ElementRef<'_>) -> Option<String> {
    let raw = text_with_breaks(div, "\n");

    let text = raw
        .lines()
        .map(collapse_ws)
        .filter(|line| !line.is_empty())
        .collect::<Vec<String>>()
        .join("\n");

    (!text.is_empty()).then_some(text)
}
