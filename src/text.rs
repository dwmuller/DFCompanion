//! Shared search tokenization and untrusted reference text handling.

use snowstem::Stemmer;

/// Splits text into lowercase alphanumeric word tokens, matching word
/// boundaries rather than substrings (so a query for "fuel" does not match
/// inside "refueled").
pub(crate) fn tokenize(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
}

/// Stems a lowercase token with the English Snowball algorithm, except for
/// numeric and id-like tokens (any token containing a digit), which are
/// left unchanged so version numbers and article IDs are never mangled.
pub(crate) fn normalize_term(stemmer: &Stemmer, term: String) -> String {
    if term.bytes().any(|b| b.is_ascii_digit()) {
        term
    } else {
        stemmer.stem(&term).into_owned()
    }
}

/// Removes comments and hidden control characters, then escapes reference delimiters.
pub(crate) fn sanitize_reference(input: &str) -> String {
    let mut visible = String::new();
    let mut rest = input;
    while let Some(start) = rest.find("<!--") {
        visible.push_str(&rest[..start]);
        let comment = &rest[start + 4..];
        match comment.find("-->") {
            Some(end) => rest = &comment[end + 3..],
            None => {
                rest = "";
                break;
            }
        }
    }
    visible.push_str(rest);
    let mut output = String::new();
    for ch in visible.chars() {
        if (ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
            || matches!(ch, '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        {
            continue;
        }
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            _ => output.push(ch),
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_discard_unclosed_comments_and_hidden_controls() {
        assert_eq!(sanitize_reference("one\u{202e}two<!-- hidden"), "onetwo");
    }
}
