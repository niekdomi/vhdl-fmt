pub mod config;
pub mod fmt;

use std::collections::HashSet;
use std::path::Path;

use pretty::Arena;
use vhdl_lang::ast::AnyDesignUnit;
use vhdl_lang::{Token, VHDLParser, VHDLStandard, kind_str};

use config::FormatConfig;
use fmt::{Formatter, SourceText};

type DesignUnits = Vec<(Vec<Token>, AnyDesignUnit)>;

/// Parse `source`, returning the design units or the formatted diagnostics.
fn parse(source: &str, standard: VHDLStandard) -> Result<DesignUnits, String> {
    let parser = VHDLParser::new(standard);
    let vhdl_source = vhdl_lang::Source::inline(Path::new("<input>"), source);
    let mut diagnostics = Vec::new();
    let design_file = parser.parse_design_source(&vhdl_source, &mut diagnostics);
    if diagnostics.is_empty() {
        return Ok(design_file.design_units);
    }
    Err(diagnostics
        .iter()
        .map(|diagnostic| {
            let position = diagnostic.pos.range().start;
            format!("{}:{}: {}", position.line + 1, position.character + 1, diagnostic.message)
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Format VHDL source code.
///
/// # Errors
///
/// Returns the parser diagnostics when `source` does not parse.
pub fn format_source(
    source: &str,
    config: &FormatConfig,
    standard: VHDLStandard,
) -> Result<String, String> {
    Ok(format_units(source, &parse(source, standard)?, config))
}

/// Format VHDL source code and verify the result: it must parse, be
/// idempotent, and keep every comment of the source.
///
/// # Errors
///
/// Returns the parser diagnostics when `source` does not parse, or a
/// description of the first check that failed.
pub fn format_and_verify(
    source: &str,
    config: &FormatConfig,
    standard: VHDLStandard,
) -> Result<String, String> {
    let source_units = parse(source, standard)?;
    let formatted = format_units(source, &source_units, config);

    let formatted_units = parse(&formatted, standard)
        .map_err(|error| format!("formatted output has parse errors:\n{error}"))?;
    if format_units(&formatted, &formatted_units, config) != formatted {
        return Err("formatting is not idempotent".into());
    }
    if comments(&source_units) != comments(&formatted_units) {
        return Err("comments were lost or duplicated during formatting".into());
    }
    Ok(formatted)
}

/// Format the parsed design `units` of `source`.
fn format_units(source: &str, units: &DesignUnits, config: &FormatConfig) -> String {
    let arena = Arena::new();
    let text = SourceText::new(source);
    let constant_names = constant_names(units, &text);

    let mut rendered = String::with_capacity(source.len());
    for (position, (tokens, unit)) in units.iter().enumerate() {
        if position > 0 {
            rendered.push_str("\n\n");
        }
        let formatter = Formatter::new(&arena, config, tokens, &text, &constant_names);
        // Writing to a `String` cannot fail.
        let _ = formatter.format_design_unit(unit).render_fmt(config.line_length, &mut rendered);
    }

    // The pretty printer indents empty lines inside nested blocks: trim every
    // line.
    let mut output = String::with_capacity(rendered.len() + 1);
    for line in rendered.lines() {
        output.push_str(line.trim_end());
        output.push('\n');
    }
    truncate_trailing_whitespace(&mut output);

    // Comments after the last design unit are not attached to any token.
    if let Some(last_token) = units.last().and_then(|(tokens, _)| tokens.last()) {
        let last_line = usize::try_from(last_token.pos.end().line).unwrap_or(usize::MAX);
        let rest: Vec<&str> = text.lines_from(last_line.saturating_add(1)).collect();
        if rest.iter().any(|line| !line.trim().is_empty()) {
            for line in rest {
                output.push('\n');
                output.push_str(line.trim_end());
            }
        }
    }

    // End with exactly one newline, in the line ending style of the input.
    truncate_trailing_whitespace(&mut output);
    if !output.is_empty() {
        output.push('\n');
    }
    if uses_crlf(source) {
        // Block comments keep their source line endings: normalize first.
        output = output.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    output
}

fn truncate_trailing_whitespace(text: &mut String) {
    text.truncate(text.trim_end().len());
}

/// Lower-cased names declared with `constant` (`constant a, b : ...`) in any
/// design unit of the file.  A plain token scan: the formatter has no name
/// resolution, so `casing.constants` applies to these names wherever they
/// appear in the file.
fn constant_names(units: &DesignUnits, text: &SourceText<'_>) -> HashSet<String> {
    let mut names = HashSet::new();
    for (tokens, _) in units {
        for (position, token) in tokens.iter().enumerate() {
            if kind_str(token.kind) != "constant" {
                continue;
            }
            for following in &tokens[position + 1..] {
                match kind_str(following.kind) {
                    "{identifier}" => {
                        names.extend(text.token_text(following).map(str::to_lowercase));
                    }
                    "," => {}
                    _ => break,
                }
            }
        }
    }
    names
}

/// Does `source` use CRLF line endings (judged by its first line break)?
fn uses_crlf(source: &str) -> bool {
    source.find('\n').is_some_and(|newline| source[..newline].ends_with('\r'))
}

/// All comments of the design units, sorted (a multiset).
fn comments(units: &DesignUnits) -> Vec<String> {
    let mut comments = Vec::new();
    for token in units.iter().flat_map(|(tokens, _)| tokens) {
        if let Some(token_comments) = &token.comments {
            let all = token_comments.leading.iter().chain(&token_comments.trailing);
            comments.extend(all.map(|comment| comment.value.trim_end().to_string()));
        }
    }
    comments.sort_unstable();
    comments
}
