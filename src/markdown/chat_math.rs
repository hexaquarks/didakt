use std::borrow::Cow;

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

use super::parser_options;
use crate::math;

// CommonMark can consume the start of the next price or equation as
// the closing dollar in "$5–$10" or "$5+$x_i$". Escape the price only in
// the parser input. Code, link destinations and original replies stay intact.
pub(super) fn escape_prices(source: &str) -> Cow<'_, str> {
    if !source
        .as_bytes()
        .windows(2)
        .any(|pair| pair[0] == b'$' && pair[1].is_ascii_digit())
    {
        return Cow::Borrowed(source);
    }

    let mut escaped = String::new();
    let mut copied = 0;
    for (event, range) in Parser::new_ext(source, parser_options()).into_offset_iter() {
        if !matches!(event, Event::InlineMath(_)) || range.start < copied {
            continue;
        }

        let mut start = range.start;
        loop {
            let next = price_before_dollar(&source[start..]);
            let final_price = start != range.start && starts_with_amount(&source[start + 1..]);
            if next.is_none() && !final_price {
                break;
            }

            escaped.push_str(&source[copied..start]);
            escaped.push_str(r"\$");
            copied = start + 1;

            let Some(next) = next else {
                break;
            };
            start += next;
        }
    }

    if copied == 0 {
        return Cow::Borrowed(source);
    }

    escaped.push_str(&source[copied..]);
    Cow::Owned(escaped)
}

fn starts_with_amount(after_dollar: &str) -> bool {
    if !after_dollar.starts_with(|ch: char| ch.is_ascii_digit()) {
        return false;
    }

    let rest = after_dollar.trim_start_matches(|ch: char| ch.is_ascii_digit() || ch == '.');
    rest.is_empty()
        || rest.starts_with(char::is_whitespace)
        || rest.starts_with([',', '!', '?', ')', ']', ';', ':'])
}

fn price_before_dollar(source: &str) -> Option<usize> {
    let body = source.strip_prefix('$')?;
    let (amount, following) = body.split_once('$')?;
    let price = amount.strip_suffix(['-', '–', '—', '+', '/', '='])?;
    if !price.starts_with(|ch: char| ch.is_ascii_digit())
        || !price
            .chars()
            .all(|ch| ch.is_ascii_digit() || matches!(ch, '.' | ','))
        || following.is_empty()
        || following.starts_with(char::is_whitespace)
    {
        return None;
    }

    Some(amount.len() + 1)
}

// While streaming, a multiplication sign or index inside an open formula
// must not become Markdown emphasis. Keep the surrounding prose styled.
pub(super) fn protect_unfinished(source: &str) -> Cow<'_, str> {
    let Some((start, marker @ ("$" | "$$" | r"\(" | r"\["))) = math::tex_markers(source).last()
    else {
        return Cow::Borrowed(source);
    };

    let body_start = start + marker.len();
    let tail = &source[body_start..];
    if tail.contains("\n\n")
        || tail.contains('`')
        || tail.contains("](")
        || (marker == "$" && tail.starts_with(char::is_whitespace))
    {
        return Cow::Borrowed(source);
    }

    // A numeric opener can be a price with arbitrary units. Protect operators
    // in the number's own token ($2*a*b), never later prose ($5/kg for **two**).
    let (formula, prose) = if marker == "$" && tail.starts_with(char::is_numeric) {
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        tail.split_at(end)
    } else {
        (tail, "")
    };

    if !formula.contains(['*', '_', '~']) || !in_prose(source, body_start - 1) {
        return Cow::Borrowed(source);
    }

    let mut literal = source[..body_start].to_owned();
    for ch in formula.chars() {
        if matches!(ch, '*' | '_' | '~') {
            literal.push('\\');
        }
        literal.push(ch);
    }
    literal.push_str(prose);
    Cow::Owned(literal)
}

fn in_prose(source: &str, offset: usize) -> bool {
    let mut code = false;
    for (event, range) in Parser::new_ext(source, parser_options()).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_)) => code = true,
            Event::End(TagEnd::CodeBlock) => code = false,
            Event::Text(_) if range.contains(&offset) => return !code,
            _ => {}
        }
    }
    false
}
