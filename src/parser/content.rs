use std::sync::LazyLock;

use scraper::{ElementRef, Node};

use super::{
    AuthenticatedClient, Content, ContentBuilder, ContentType, Course, GetHtmlExt, Regex,
    Selector, collapse_ws, error::Error,
};

/// The CMS numbers cards "3 - Title"; a title like "10-15 Minute Talk" keeps its
/// numbers because the dash has no spaces around it.
static NUMBER_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\d+\s*-(?:\s+|$)").expect("valid prefix regex"));

/// `Title (Type)` when the markup has no `<strong>` around the title.
static TRAILING_TYPE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+?)\s*\(([^()]*)\)\s*$").expect("valid title regex"));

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
    card: Selector,
    title: Selector,
    description: Selector,
    download: Selector,
    download_fallback: Selector,
    vod_button: Selector,
    /// Every item title in the week containers, whatever card it sits in.
    any_title: Selector,
    strong: Selector,
}

/// Item titles have ids `content<number>`; other `content…` ids (`contentModal`)
/// are not items.
fn is_item_title(el: &ElementRef<'_>) -> bool {
    el.value()
        .id()
        .and_then(|id| id.strip_prefix("content"))
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

static SELECTORS: LazyLock<Selectors> = LazyLock::new(|| {
    let sel = |s: &str| Selector::parse(s).expect("valid css selector");
    Selectors {
        container: sel(".card.weeksdata"),
        card: sel(".card.weeksdata .card.mb-4"),
        title: sel(".card-body > div[id^=\"content\"]"),
        description: sel(".card-body > div[id^=\"content\"] + div"),
        download: sel("a#download[href]"),
        download_fallback: sel("a.contentbtn[href]"),
        vod_button: sel("input.vodbutton[data-url]"),
        any_title: sel(".card.weeksdata div[id^=\"content\"]"),
        strong: sel("strong"),
    }
});

/// Parses every content card of a course page.
///
/// Returns [`Error::ContentContainerNotFound`] when the page has no week
/// container at all; a page with week containers but no cards is a valid,
/// empty course.
pub fn parse_content(document: &scraper::Html) -> Result<ContentPage, Error> {
    let s = &*SELECTORS;

    if document.select(&s.container).next().is_none() {
        return Err(Error::ContentContainerNotFound);
    }

    let mut page = ContentPage::default();
    let mut seen_titles = std::collections::HashSet::new();
    for card in document.select(&s.card) {
        let Some(title_div) = card.select(&s.title).find(is_item_title) else {
            // Not an item (a nested box), unless it offers a download: then it is
            // an item whose markup changed.
            if card.select(&s.download).next().is_some() {
                page.skipped_cards += 1;
            }
            continue;
        };
        if !seen_titles.insert(title_div.id()) {
            continue; // a card nested in another card that was already read
        }
        match parse_card(card, title_div, s) {
            Some(content) => page.items.push(content),
            None => page.skipped_cards += 1,
        }
    }

    // Items whose card markup changed (e.g. a renamed class) would otherwise vanish
    // without a word: count them as skipped so the student is warned.
    page.skipped_cards += document
        .select(&s.any_title)
        .filter(is_item_title)
        .filter(|t| !seen_titles.contains(&t.id()))
        .count();

    Ok(page)
}

/// Title and CMS type of an item. The CMS writes `<strong>3 - Title</strong> (Type)`:
/// the title is the bold part, the type the first bracket after it. Anything after
/// that (a "new" badge) is ignored, and a title without a type is still an item.
fn title_and_type(title_div: ElementRef<'_>, s: &Selectors) -> Option<(String, String)> {
    let (title, raw_type) = match title_div.select(&s.strong).next() {
        Some(strong) => {
            let title = collapse_ws(&text_with_breaks(strong, " "));
            let all = collapse_ws(&text_with_breaks(title_div, " "));
            let rest = all.find(&title).map_or("", |i| &all[i + title.len()..]);
            (title, first_bracket(rest).unwrap_or_default())
        }
        None => {
            let all = collapse_ws(&text_with_breaks(title_div, " "));
            match TRAILING_TYPE_RE.captures(&all) {
                // Only a known type is split off: "Lecture 3 (Part 1)" keeps its bracket.
                Some(c) if !matches!(ContentType::from(&c[2]), ContentType::Unknown(_)) => {
                    (c[1].to_string(), c[2].to_string())
                }
                _ => (all, String::new()),
            }
        }
    };
    let title = NUMBER_PREFIX_RE.replace(&title, "").trim().to_string();
    (!title.is_empty()).then_some((title, raw_type))
}

/// The text inside the first bracket pair of `text`, without nested brackets:
/// `" (Other (old)) new"` -> `"Other"`.
fn first_bracket(text: &str) -> Option<String> {
    let start = text.find('(')?;
    let mut depth = 0;
    let mut inner = String::new();
    for c in text[start..].chars() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ if depth == 1 => inner.push(c),
            _ => {}
        }
    }
    Some(collapse_ws(&inner))
}

fn parse_card(card: ElementRef<'_>, title_div: ElementRef<'_>, s: &Selectors) -> Option<Content> {
    let (title, raw_type) = title_and_type(title_div, s)?;

    let mut builder = ContentBuilder::new(title, raw_type.as_str().into());

    if let Some(description) = card
        .select(&s.description)
        .next()
        .and_then(description_text)
    {
        builder.description(description);
    }

    let link = card
        .select(&s.download)
        .chain(card.select(&s.download_fallback))
        .filter_map(|a| a.attr("href"))
        .chain(
            card.select(&s.vod_button)
                .filter_map(|i| i.attr("data-url")),
        )
        .map(str::trim)
        .find(|href| is_real_link(href));
    if let Some(link) = link {
        builder.download_link(link.to_string());
    }

    Some(builder.build())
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
