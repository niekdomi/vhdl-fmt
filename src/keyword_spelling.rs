//! `casing.keywords = "preserve"`: every keyword keeps its source spelling.
//!
//! The formatter writes keywords in lower case.  Afterwards the keywords of
//! the output are matched, in order, with those of the source, and each
//! matched keyword takes its source spelling.  The formatter adds a few
//! keywords (`end;` becomes `end entity a;`) and drops a few (`signal` in a
//! port); an added keyword follows the style of the keyword before it.
//! Changing case keeps the length of a keyword, so the output is rewritten
//! in place.

use std::ops::Range;

use vhdl_lang::{Token, kind_str};

use crate::fmt::SourceText;

/// How many keywords to skip at most, on either side, to find the next
/// keyword that the output and the source share.
const SYNC_WINDOW: usize = 8;

/// A keyword token: its kind (the keyword in lower case) and where it is.
struct Keyword<'a> {
    kind: &'static str,
    range: Range<usize>,
    spelling: &'a str,
}

/// The keywords among `tokens` of `text`, in order.
fn keywords<'a, 't, I: Iterator<Item = &'t Token>>(
    tokens: I,
    text: &SourceText<'a>,
) -> Vec<Keyword<'a>> {
    tokens
        .filter_map(|token| {
            let kind = kind_str(token.kind);
            // Other kinds are symbols (`;`) or classes (`{identifier}`).
            if !kind.bytes().all(|byte| byte.is_ascii_alphabetic()) {
                return None;
            }
            Some(Keyword {
                kind,
                range: text.token_range(token)?,
                spelling: text.token_text(token)?,
            })
        })
        .collect()
}

/// Does any keyword among `tokens` of `text` contain an upper-case letter?
/// If not, the lower-case keywords of the formatter are the source spelling.
pub fn has_upper_case<'t, I: Iterator<Item = &'t Token>>(tokens: I, text: &SourceText<'_>) -> bool {
    keywords(tokens, text)
        .iter()
        .any(|keyword| keyword.spelling.bytes().any(|byte| byte.is_ascii_uppercase()))
}

/// Rewrite the keywords of `output` (whose tokens are `output_tokens`), the
/// formatted text of `source` (whose tokens are `source_tokens`), in their
/// source spelling.
pub fn restore<'t, O, S>(
    output: String,
    output_tokens: O,
    source_tokens: S,
    source: &SourceText<'_>,
) -> String
where
    O: Iterator<Item = &'t Token>,
    S: Iterator<Item = &'t Token>,
{
    let source_keywords = keywords(source_tokens, source);
    let replacements = {
        let output_text = SourceText::new(&output);
        let output_keywords = keywords(output_tokens, &output_text);
        let matches = align(&output_keywords, &source_keywords);

        // An added keyword is written like the last matched one before it
        // (or the first one, at the start).
        let mut style = matches
            .iter()
            .flatten()
            .next()
            .map_or("", |&index| source_keywords[index].spelling);
        let mut replacements = Vec::new();
        for (keyword, matched) in output_keywords.into_iter().zip(matches) {
            let spelling = match matched {
                Some(index) => {
                    style = source_keywords[index].spelling;
                    style.to_owned()
                }
                None => in_style_of(keyword.spelling, style),
            };
            // Also guards against tokens that do not belong to `output`.
            if spelling != keyword.spelling && spelling.eq_ignore_ascii_case(keyword.spelling) {
                replacements.push((keyword.range, spelling));
            }
        }
        replacements
    };
    // Same-length replacements: the ranges stay valid.
    let mut output = output;
    for (range, spelling) in replacements {
        output.replace_range(range, &spelling);
    }
    output
}

/// `word` (in lower case) written like `example`: `WORD` for `EXAMPLE`,
/// `Word` for `Example`, else unchanged.
fn in_style_of(word: &str, example: &str) -> String {
    let mut letters = example.chars();
    let first_upper = letters.next().is_some_and(|letter| letter.is_ascii_uppercase());
    let rest_upper = letters.clone().any(|letter| letter.is_ascii_uppercase());
    let rest_lower = letters.any(|letter| letter.is_ascii_lowercase());
    if first_upper && (rest_upper || example.len() == 1) && !rest_lower {
        word.to_ascii_uppercase()
    } else if first_upper && !rest_upper {
        let mut capitalized = word.to_owned();
        if let Some(first) = capitalized.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        capitalized
    } else {
        word.to_owned()
    }
}

/// For each output keyword, the index of the source keyword it corresponds
/// to (`None` for keywords the formatter added).
///
/// Walks both sequences in step; where they differ, skips the fewest
/// keywords (on either side) needed to reach a pair of equal ones.
fn align(output: &[Keyword<'_>], source: &[Keyword<'_>]) -> Vec<Option<usize>> {
    let mut matches = vec![None; output.len()];
    let (mut output_index, mut source_index) = (0, 0);
    while output_index < output.len() && source_index < source.len() {
        if output[output_index].kind == source[source_index].kind {
            matches[output_index] = Some(source_index);
            output_index += 1;
            source_index += 1;
            continue;
        }
        let same = |output_skip: usize, source_skip: usize| match (
            output.get(output_index + output_skip),
            source.get(source_index + source_skip),
        ) {
            (Some(output_keyword), Some(source_keyword)) => {
                output_keyword.kind == source_keyword.kind
            }
            _ => false,
        };
        let skip = (1..=2 * SYNC_WINDOW).find_map(|total| {
            (0..=total.min(SYNC_WINDOW))
                .filter(|output_skip| total - output_skip <= SYNC_WINDOW)
                .find(|&output_skip| same(output_skip, total - output_skip))
                .map(|output_skip| (output_skip, total - output_skip))
        });
        match skip {
            Some((output_skip, source_skip)) => {
                output_index += output_skip;
                source_index += source_skip;
            }
            None => output_index += 1,
        }
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::in_style_of;

    #[test]
    fn follows_the_style_of_an_example() {
        assert_eq!(in_style_of("entity", "END"), "ENTITY");
        assert_eq!(in_style_of("entity", "End"), "Entity");
        assert_eq!(in_style_of("entity", "end"), "entity");
        assert_eq!(in_style_of("entity", "eNd"), "entity");
        assert_eq!(in_style_of("entity", "A"), "ENTITY");
        assert_eq!(in_style_of("entity", ""), "entity");
    }
}
