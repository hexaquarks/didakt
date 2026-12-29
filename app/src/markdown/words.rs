use pulldown_cmark::{Event, LinkType, Parser, Tag, TagEnd};
use unicode_segmentation::UnicodeSegmentation;

fn before_url(token: &str) -> &str {
    // Bare URLs can share a whitespace-delimited token with prose, as in See(https://…).
    let prefix = match token.split_once("://") {
        Some((scheme, _)) => scheme
            .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')),
        None => token,
    };

    if let Some((before, _)) = prefix.split_once("www.")
        && !before.ends_with(char::is_alphanumeric)
    {
        return before;
    }

    prefix
}

fn token_words(mut token: &str) -> usize {
    let mut count = 0;
    while !token.is_empty() {
        let prose = before_url(token);
        count += prose.unicode_words().count();
        if prose.len() == token.len() {
            break;
        }

        // Resume after an enclosing delimiter, ignoring balanced pairs in the URL itself.
        let (open, close) = match prose.chars().next_back() {
            Some('(') => ('(', ')'),
            Some('[') => ('[', ']'),
            Some('{') => ('{', '}'),
            Some('‘') => ('‘', '’'),
            Some('“') => ('“', '”'),
            Some('"') => ('"', '"'),
            _ => break,
        };
        let url = &token[prose.len()..];
        let mut depth = 1;
        let end = url.find(|c| {
            if c == close {
                depth -= 1;
            } else if c == open {
                depth += 1;
            }
            depth == 0
        });
        let Some(end) = end else {
            break;
        };
        token = &url[end + close.len_utf8()..];
    }

    count
}

pub(crate) fn word_count(markdown: &str) -> usize {
    // Join inline formatting fragments before splitting words (e.g. astro**physics**).
    let mut visible = String::new();
    let mut autolink = false;
    for event in Parser::new_ext(markdown, super::parser_options()) {
        match event {
            Event::Start(Tag::Link {
                link_type: LinkType::Autolink,
                ..
            }) => {
                autolink = true;
                visible.push(' ');
            }
            Event::End(TagEnd::Link) => autolink = false,
            Event::Text(_) if autolink => {}
            Event::Text(text)
            | Event::Code(text)
            | Event::InlineMath(text)
            | Event::DisplayMath(text) => {
                visible.push_str(&text);
            }
            Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::Item
                | TagEnd::CodeBlock
                | TagEnd::TableCell,
            ) => {
                visible.push(' ');
            }
            _ => {}
        }
    }

    visible.split_whitespace().map(token_words).sum()
}
