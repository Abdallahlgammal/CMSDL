use std::sync::LazyLock;

use scraper::{ElementRef, Node};

use super::{
    AuthenticatedClient, Content, ContentBuilder, Course, GetHtmlExt, Parsable, Regex, Selector,
    collapse_ws, error::Error,
};

/// `N - Title (Type)` or `Title (Type)` -> title, type.
static TITLE_RE: LazyLock<Regex> = LazyLock::new(|| {
    // The CMS numbers cards "3 - Title"; a title like "10-15 Minute Talk" keeps its
    // numbers because the dash has no spaces around it.
    Regex::new(r"^\s*(?:\d+\s+-\s+)?(.+?)\s*\(([^()]*)\)\s*$").expect("valid title regex")
});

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

impl Parsable<Vec<Content>> for Course
where
    Course: GetHtmlExt,
{
    /// Like [`Course::parse_page`], but returns only the items and prints a
    /// warning to stderr when some cards had to be skipped.
    fn parse(&self, client: &mut AuthenticatedClient) -> Result<Vec<Content>, Error> {
        let page = self.parse_page(client)?;
        if page.skipped_cards > 0 {
            eprintln!(
                "warning: {} item(s) on the page of {} could not be read and were skipped \
                 (the CMS page layout may have changed)",
                page.skipped_cards, self.title
            );
        }
        Ok(page.items)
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
    let mut cards = 0;
    for card in document.select(&s.card) {
        cards += 1;
        match parse_card(card, s) {
            Some(content) => page.items.push(content),
            None => page.skipped_cards += 1,
        }
    }

    // Items whose card markup changed (e.g. a renamed class) would otherwise vanish
    // without a word: count them as skipped so the student is warned.
    let titles = document.select(&s.any_title).count();
    page.skipped_cards += titles.saturating_sub(cards);

    Ok(page)
}

fn parse_card(card: ElementRef<'_>, s: &Selectors) -> Option<Content> {
    let title_div = card.select(&s.title).next()?;
    let full_text = collapse_ws(&text_with_breaks(title_div, " "));

    let caps = TITLE_RE.captures(&full_text)?;
    let title = caps.get(1)?.as_str().trim();
    if title.is_empty() {
        return None;
    }
    let raw_type = caps.get(2).map_or("", |m| m.as_str());

    let mut builder = ContentBuilder::new(title.to_string(), raw_type.into());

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
