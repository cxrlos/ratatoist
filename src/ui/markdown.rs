//! Markdown into styled terminal lines, as Todoist shows a description or
//! a comment: CommonMark plus strikethrough, a single newline kept as a line
//! break, wrapped to a width in terminal cells so a wide character such as
//! CJK takes two and is never split. Images become a placeholder with their
//! URL, and a link shows its URL after its text. Task lists and tables stay
//! plain text.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::text;
use super::theme::Theme;

// Never wikilinks: pulldown-cmark before 0.13.6 parses them in exponential
// time (RUSTSEC-2026-0414, RUSTSEC-2026-0433).
const OPTIONS: Options = Options::ENABLE_STRIKETHROUGH;

/// `markdown` as lines no wider than `width` cells.
pub fn render(markdown: &str, width: u16, theme: &Theme) -> Vec<Line<'static>> {
    let mut renderer = Renderer::new(usize::from(width), theme);
    for event in Parser::new_ext(markdown, OPTIONS) {
        renderer.event(event);
    }
    renderer.flush();
    renderer
        .lines
        .into_iter()
        .map(|line| text::fit_line(line, usize::from(width)))
        .collect()
}

/// Inline content waiting to be wrapped.
enum Segment {
    Text(String, Style),
    Break,
}

/// A block that indents or marks the lines inside it.
enum Container {
    Quote,
    /// The number of the next item, for an ordered list.
    List(Option<u64>),
    /// A list item. Its marker goes on its first line only; later lines are
    /// indented by `indent` cells.
    Item {
        marker: Option<String>,
        indent: usize,
    },
}

struct Link {
    url: String,
    text: String,
}

struct Renderer<'t> {
    width: usize,
    theme: &'t Theme,
    lines: Vec<Line<'static>>,
    inline: Vec<Segment>,
    styles: Vec<Style>,
    containers: Vec<Container>,
    /// A block ended, so the next one starts after a blank line.
    gap: bool,
    link: Option<Link>,
    /// An image's URL and the alt text read so far.
    image: Option<(String, String)>,
    /// The text of the code block being read.
    code: Option<String>,
}

impl<'t> Renderer<'t> {
    fn new(width: usize, theme: &'t Theme) -> Self {
        Self {
            width,
            theme,
            lines: Vec::new(),
            inline: Vec::new(),
            styles: Vec::new(),
            containers: Vec::new(),
            gap: false,
            link: None,
            image: None,
            code: None,
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => self.text(&text),
            Event::Code(code) => {
                if let Some((_, alt)) = &mut self.image {
                    alt.push_str(&code);
                    return;
                }
                if let Some(link) = &mut self.link {
                    link.text.push_str(&code);
                }
                let style = self.style().patch(self.theme.markdown_code());
                self.inline.push(Segment::Text(code.into_string(), style));
            }
            Event::SoftBreak | Event::HardBreak => self.inline.push(Segment::Break),
            Event::Rule => {
                self.start_block();
                let prefix = self.prefix(true);
                let used: usize = prefix.iter().map(|(text, _)| text::width(text)).sum();
                let rule = "─".repeat(self.width.saturating_sub(used).max(1));
                let mut spans = to_spans(prefix);
                spans.push(Span::styled(rule, self.theme.markdown_marker()));
                self.lines.push(Line::from(spans));
                self.gap = true;
            }
            Event::Html(html) | Event::InlineHtml(html) => self.text(&html),
            Event::FootnoteReference(text) | Event::InlineMath(text) | Event::DisplayMath(text) => {
                self.text(&text);
            }
            Event::TaskListMarker(_) => {}
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.start_block(),
            Tag::Heading { level, .. } => {
                self.start_block();
                self.styles.push(self.theme.markdown_heading(depth(level)));
            }
            Tag::BlockQuote(_) => {
                self.start_block();
                self.containers.push(Container::Quote);
            }
            Tag::CodeBlock(_) => {
                self.start_block();
                self.code = Some(String::new());
            }
            Tag::List(first) => {
                if self.in_item() {
                    self.flush();
                } else {
                    self.start_block();
                }
                self.containers.push(Container::List(first));
            }
            Tag::Item => {
                self.flush();
                let depth = self
                    .containers
                    .iter()
                    .filter(|container| matches!(container, Container::List(_)))
                    .count();
                let marker = match self.containers.last_mut() {
                    Some(Container::List(Some(next))) => {
                        let marker = format!("{next}. ");
                        *next += 1;
                        marker
                    }
                    _ => match depth.saturating_sub(1) % 3 {
                        0 => "• ",
                        1 => "◦ ",
                        _ => "▪ ",
                    }
                    .to_owned(),
                };
                let indent = text::width(&marker);
                self.containers.push(Container::Item {
                    marker: Some(marker),
                    indent,
                });
            }
            Tag::Emphasis => self.styles.push(self.theme.markdown_emphasis()),
            Tag::Strong => self.styles.push(self.theme.markdown_strong()),
            Tag::Strikethrough => self.styles.push(self.theme.markdown_strikethrough()),
            Tag::Link { dest_url, .. } => {
                self.styles.push(self.theme.markdown_link());
                self.link = Some(Link {
                    url: dest_url.into_string(),
                    text: String::new(),
                });
            }
            Tag::Image { dest_url, .. } => {
                self.image = Some((dest_url.into_string(), String::new()));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock => {
                self.flush();
                self.gap = true;
            }
            TagEnd::Heading(_) => {
                self.flush();
                self.styles.pop();
                self.gap = true;
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.containers.pop();
                self.gap = true;
            }
            TagEnd::CodeBlock => {
                let code = self.code.take().unwrap_or_default();
                self.code_block(&code);
                self.gap = true;
            }
            TagEnd::List(_) => {
                self.flush();
                self.containers.pop();
                if !self.in_item() {
                    self.gap = true;
                }
            }
            TagEnd::Item => {
                self.flush();
                if matches!(
                    self.containers.last(),
                    Some(Container::Item {
                        marker: Some(_),
                        ..
                    })
                ) {
                    let mut prefix = self.prefix(true);
                    if let Some((marker, _)) = prefix.last_mut() {
                        marker.truncate(marker.trim_end().len());
                    }
                    self.lines.push(Line::from(to_spans(prefix)));
                }
                self.containers.pop();
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.styles.pop();
            }
            TagEnd::Link => {
                self.styles.pop();
                if let Some(link) = self.link.take() {
                    let shown = link.url.strip_prefix("mailto:").unwrap_or(&link.url);
                    if !link.url.is_empty() && link.text != shown {
                        let style = self.style().patch(self.theme.markdown_url());
                        self.inline
                            .push(Segment::Text(format!(" ({})", link.url), style));
                    }
                }
            }
            TagEnd::Image => {
                if let Some((url, alt)) = self.image.take() {
                    let label = if alt.trim().is_empty() {
                        "[image]".to_owned()
                    } else {
                        format!("[image: {}]", alt.trim())
                    };
                    let style = self.style().patch(self.theme.markdown_url());
                    self.inline.push(Segment::Text(label, style));
                    if !url.is_empty() {
                        self.inline.push(Segment::Text(format!(" {url}"), style));
                    }
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, text: &str) {
        if let Some(code) = &mut self.code {
            code.push_str(text);
        } else if let Some((_, alt)) = &mut self.image {
            alt.push_str(text);
        } else {
            if let Some(link) = &mut self.link {
                link.text.push_str(text);
            }
            self.inline
                .push(Segment::Text(text.to_owned(), self.style()));
        }
    }

    /// Ends the inline content before a block, and leaves a blank line after
    /// the block before it.
    fn start_block(&mut self) {
        self.flush();
        if self.gap && !self.lines.is_empty() {
            let bars: Vec<(String, Style)> = self
                .containers
                .iter()
                .filter(|container| matches!(container, Container::Quote))
                .map(|_| ("│".to_owned(), self.theme.markdown_marker()))
                .collect();
            self.lines.push(Line::from(to_spans(bars)));
        }
        self.gap = false;
    }

    /// Wraps the inline content read so far into lines.
    fn flush(&mut self) {
        if self.inline.is_empty() {
            return;
        }
        let first = self.prefix(true);
        let rest = self.prefix(false);
        let segments = std::mem::take(&mut self.inline);
        let lines = layout(&segments, self.width, first, &rest);
        self.lines.extend(lines);
    }

    fn code_block(&mut self, code: &str) {
        let style = self.theme.markdown_code();
        let mut first = self.prefix(true);
        first.push(("  ".to_owned(), Style::new()));
        let mut rest = self.prefix(false);
        rest.push(("  ".to_owned(), Style::new()));
        for (index, line) in code.trim_end_matches('\n').split('\n').enumerate() {
            let prefix = if index == 0 {
                first.clone()
            } else {
                rest.clone()
            };
            if line.is_empty() {
                self.lines.push(Line::from(to_spans(prefix)));
                continue;
            }
            let mut out = Output::new(self.width, prefix, &rest);
            for unit in text::clusters(&expand_tabs(line)) {
                out.push(unit, style);
            }
            self.lines.extend(out.finish());
        }
    }

    /// What starts a line in the current containers. The first line of an
    /// item carries its marker, once.
    fn prefix(&mut self, first: bool) -> Vec<(String, Style)> {
        let marked = self.theme.markdown_marker();
        let mut prefix = Vec::new();
        for container in &mut self.containers {
            match container {
                Container::Quote => prefix.push(("│ ".to_owned(), marked)),
                Container::List(_) => {}
                Container::Item { marker, indent } => {
                    let text = match marker.take() {
                        Some(marker) if first => marker,
                        taken => {
                            *marker = taken;
                            " ".repeat(*indent)
                        }
                    };
                    prefix.push((text, marked));
                }
            }
        }
        prefix
    }

    fn in_item(&self) -> bool {
        self.containers
            .iter()
            .any(|container| matches!(container, Container::Item { .. }))
    }

    fn style(&self) -> Style {
        self.styles
            .iter()
            .fold(Style::new(), |style, patch| style.patch(*patch))
    }
}

fn depth(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Cells between tab stops in a code block.
const TAB_STOP: usize = 4;

/// `line` with each tab replaced by spaces up to the next tab stop. A tab has
/// no display width and the terminal would drop it, losing the indentation.
fn expand_tabs(line: &str) -> String {
    let mut expanded = String::with_capacity(line.len());
    let mut column = 0;
    for unit in text::clusters(line) {
        if let Some(after) = unit.strip_prefix('\t') {
            let spaces = TAB_STOP - column % TAB_STOP;
            expanded.extend(std::iter::repeat_n(' ', spaces));
            expanded.push_str(after);
            column += spaces;
        } else {
            expanded.push_str(unit);
            column += text::width(unit);
        }
    }
    expanded
}

fn to_spans(pieces: Vec<(String, Style)>) -> Vec<Span<'static>> {
    pieces
        .into_iter()
        .map(|(text, style)| Span::styled(text, style))
        .collect()
}

/// A word, a run of spaces or a line break, as the wrapper sees it, in the
/// units `text::clusters` gives.
enum Token<'s> {
    Word(Vec<(&'s str, Style)>),
    Space(Vec<(&'s str, Style)>),
    Break,
}

/// Splits `segments` into words and spaces. Each wide unit is a word of its
/// own, since CJK text breaks between any two characters.
fn tokens(segments: &[Segment]) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    for segment in segments {
        let (text, style) = match segment {
            Segment::Break => {
                tokens.push(Token::Break);
                continue;
            }
            Segment::Text(text, style) => (text, *style),
        };
        for unit in text::clusters(text) {
            if unit.starts_with('\n') {
                tokens.push(Token::Break);
            } else if unit.starts_with(char::is_whitespace) {
                match tokens.last_mut() {
                    Some(Token::Space(units)) => units.push((" ", style)),
                    _ => tokens.push(Token::Space(vec![(" ", style)])),
                }
            } else if text::width(unit) > 1 {
                tokens.push(Token::Word(vec![(unit, style)]));
            } else {
                match tokens.last_mut() {
                    Some(Token::Word(units)) if !is_wide(units) => units.push((unit, style)),
                    _ => tokens.push(Token::Word(vec![(unit, style)])),
                }
            }
        }
    }
    while matches!(tokens.last(), Some(Token::Break | Token::Space(_))) {
        tokens.pop();
    }
    tokens
}

fn is_wide(units: &[(&str, Style)]) -> bool {
    units.first().is_some_and(|(unit, _)| text::width(unit) > 1)
}

fn units_width(units: &[(&str, Style)]) -> usize {
    units.iter().map(|(unit, _)| text::width(unit)).sum()
}

fn layout(
    segments: &[Segment],
    width: usize,
    first: Vec<(String, Style)>,
    rest: &[(String, Style)],
) -> Vec<Line<'static>> {
    let mut out = Output::new(width, first, rest);
    let mut space: Vec<(&str, Style)> = Vec::new();
    for token in tokens(segments) {
        match token {
            Token::Break => {
                out.new_line();
                space.clear();
            }
            Token::Space(units) => {
                if !out.at_start {
                    space = units;
                }
            }
            Token::Word(units) => {
                let word = units_width(&units);
                let gap = units_width(&space);
                if !out.at_start && out.used + gap + word > width {
                    out.new_line();
                } else if !out.at_start {
                    for (unit, style) in space.drain(..) {
                        out.push(unit, style);
                    }
                }
                space.clear();
                for (unit, style) in units {
                    out.push(unit, style);
                }
            }
        }
    }
    out.finish()
}

/// Lines being filled left to right.
struct Output<'r> {
    width: usize,
    rest: &'r [(String, Style)],
    lines: Vec<Line<'static>>,
    line: Vec<(String, Style)>,
    used: usize,
    /// Nothing but the prefix is on the line yet.
    at_start: bool,
}

impl<'r> Output<'r> {
    fn new(width: usize, first: Vec<(String, Style)>, rest: &'r [(String, Style)]) -> Self {
        let used = first.iter().map(|(text, _)| text::width(text)).sum();
        Self {
            width,
            rest,
            lines: Vec::new(),
            line: first,
            used,
            at_start: true,
        }
    }

    fn new_line(&mut self) {
        let line = std::mem::replace(&mut self.line, self.rest.to_vec());
        self.lines.push(Line::from(to_spans(line)));
        self.used = self.rest.iter().map(|(text, _)| text::width(text)).sum();
        self.at_start = true;
    }

    /// Adds `unit`, one of `text::clusters`, starting a new line first if it
    /// does not fit. A line holds at least one unit, however narrow the width.
    fn push(&mut self, unit: &str, style: Style) {
        let width = text::width(unit);
        if !self.at_start && self.used + width > self.width {
            self.new_line();
        }
        match self.line.last_mut() {
            Some((text, last)) if *last == style && !self.at_start => text.push_str(unit),
            _ => self.line.push((unit.to_owned(), style)),
        }
        self.used += width;
        self.at_start = false;
    }

    fn finish(mut self) -> Vec<Line<'static>> {
        if !self.at_start {
            let line = std::mem::take(&mut self.line);
            self.lines.push(Line::from(to_spans(line)));
        }
        self.lines
    }
}

#[cfg(test)]
mod tests {
    use ratatui::style::Modifier;

    use super::*;

    fn text(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect()
    }

    fn rendered(markdown: &str, width: u16) -> Vec<String> {
        text(&render(markdown, width, &Theme::default()))
    }

    #[test]
    fn paragraphs_wrap_at_word_boundaries_with_a_blank_line_between() {
        let lines = rendered("The cellar is cold and damp.\n\nAge it longer.", 12);

        assert_eq!(
            lines,
            [
                "The cellar",
                "is cold and",
                "damp.",
                "",
                "Age it",
                "longer."
            ]
        );
    }

    #[test]
    fn a_single_newline_is_a_line_break() {
        let lines = rendered("Ask the plumber.\nThursday works.", 40);

        assert_eq!(lines, ["Ask the plumber.", "Thursday works."]);
    }

    #[test]
    fn a_cjk_line_breaks_between_characters_and_never_overflows() {
        let lines = rendered("チーズの熟成を確認する", 9);

        assert_eq!(lines, ["チーズの", "熟成を確", "認する"]);
        for line in &lines {
            assert!(text::width(line) <= 9, "{line:?}");
        }
    }

    #[test]
    fn wide_characters_in_bold_in_a_list_item_wrap_whole_under_the_marker() {
        let theme = Theme::default();
        let lines = render("- **熟成チーズ🧀を確認**", 9, &theme);

        assert_eq!(text(&lines), ["• 熟成チ", "  ーズ🧀", "  を確認"]);
        for line in &lines {
            assert!(text::line_width(line) <= 9, "{line:?}");
        }
        assert_eq!(style_of(&lines, "熟成チ"), theme.markdown_strong());
    }

    #[test]
    fn a_wide_character_wider_than_the_width_never_overflows() {
        let lines = rendered("**チ**", 1);

        assert!(lines.iter().all(|line| text::width(line) <= 1), "{lines:?}");
    }

    #[test]
    fn a_word_longer_than_the_width_is_cut() {
        let lines = rendered("see https://example.com/a/very/long/path", 10);

        assert_eq!(
            lines,
            ["see", "https://ex", "ample.com/", "a/very/lon", "g/path"]
        );
    }

    #[test]
    fn list_items_hang_under_their_marker() {
        let lines = rendered("- one two three\n- four\n  1. five\n  2. six", 10);

        assert_eq!(
            lines,
            ["• one two", "  three", "• four", "  1. five", "  2. six"]
        );
    }

    #[test]
    fn task_lists_and_tables_stay_plain_text() {
        let lines = rendered("- [x] Ship it\n\n| a | b |\n| - | - |\n| 1 | 2 |", 40);

        assert_eq!(
            lines,
            ["• [x] Ship it", "", "| a | b |", "| - | - |", "| 1 | 2 |"]
        );
    }

    #[test]
    fn a_link_shows_its_url_unless_it_is_the_text() {
        let lines = rendered(
            "[runbook](https://wiki.example/runbook) and <https://example.com>",
            80,
        );

        assert_eq!(
            lines,
            ["runbook (https://wiki.example/runbook) and https://example.com"]
        );
    }

    #[test]
    fn an_image_becomes_a_placeholder_with_its_url() {
        let lines = rendered("![Rind photo](https://uploads.example/rind.png)", 80);

        assert_eq!(
            lines,
            ["[image: Rind photo] https://uploads.example/rind.png"]
        );
    }

    #[test]
    fn a_code_block_keeps_its_lines_and_spaces() {
        let lines = rendered("```\nfn main() {\n    age();\n}\n```", 40);

        assert_eq!(lines, ["  fn main() {", "      age();", "  }"]);
    }

    #[test]
    fn tabs_in_a_code_block_become_spaces_to_the_next_stop() {
        let lines = rendered("```\n\tif x {\n\t\ty();\n\t}\nab\tc\n```", 40);

        assert_eq!(
            lines,
            ["      if x {", "          y();", "      }", "  ab  c"]
        );
    }

    /// The style of the first span of `lines` whose text is `text`.
    fn style_of(lines: &[Line], text: &str) -> Style {
        lines
            .iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.content == text)
            .map(|span| span.style)
            .unwrap_or_else(|| panic!("no span {text:?} in {lines:?}"))
    }

    #[test]
    fn headings_and_emphasis_take_their_theme_roles() {
        let theme = Theme::default();
        let lines = render(
            "# Big\n\n## Mid\n\n### Small\n\n*it* **bo** ~~st~~ `co` [li](https://x.example)",
            80,
            &theme,
        );

        let bold = Style::new().add_modifier(Modifier::BOLD);
        assert_eq!(
            style_of(&lines, "Big"),
            bold.fg(theme.accent).add_modifier(Modifier::UNDERLINED)
        );
        assert_eq!(style_of(&lines, "Mid"), bold.fg(theme.accent));
        assert_eq!(style_of(&lines, "Small"), bold);
        assert_eq!(style_of(&lines, "it"), theme.markdown_emphasis());
        assert_eq!(style_of(&lines, "bo"), bold);
        assert_eq!(style_of(&lines, "st"), theme.markdown_strikethrough());
        assert_eq!(style_of(&lines, "co"), Style::new().fg(theme.code));
        assert_eq!(style_of(&lines, "li"), theme.markdown_link());
        assert_eq!(
            style_of(&lines, " (https://x.example)"),
            theme.markdown_url()
        );
    }

    #[test]
    fn an_emoji_with_a_variation_selector_wraps_whole_and_is_never_cut() {
        assert_eq!(rendered("aaaa ☺️", 6), ["aaaa", "☺️"]);
        assert_eq!(rendered("aaaa ☺️ bb", 6), ["aaaa", "☺️ bb"]);
        assert_eq!(rendered("aaaa ❤️ bb", 6), ["aaaa", "❤️ bb"]);
        assert_eq!(rendered("✔️✔️✔️", 4), ["✔️✔️", "✔️"]);
        assert_eq!(rendered("```\nab✔️\n```", 5), ["  ab", "  ✔️"]);
    }

    #[test]
    fn a_wrapped_code_line_keeps_its_space_at_the_start_of_the_next_part() {
        assert_eq!(rendered("```\nab cd\n```", 4), ["  ab", "   c", "  d"]);
    }

    #[test]
    fn inline_code_in_image_alt_text_joins_the_alt() {
        assert_eq!(rendered("![a `b` c](u)", 80), ["[image: a b c] u"]);
    }

    #[test]
    fn an_empty_list_item_keeps_its_marker() {
        assert_eq!(rendered("- a\n-\n- c", 20), ["• a", "•", "• c"]);
        assert_eq!(rendered("1. a\n2.\n3. c", 20), ["1. a", "2.", "3. c"]);
    }

    #[test]
    fn a_quote_marks_each_line() {
        let lines = rendered("> one two three\n>\n> four", 10);

        assert_eq!(lines, ["│ one two", "│ three", "│", "│ four"]);
    }
}
