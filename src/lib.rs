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
        .map(|d| {
            let pos = d.pos.range().start;
            format!("{}:{}: {}", pos.line + 1, pos.character + 1, d.message)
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
    let units = parse(source, standard)?;
    let arena = Arena::new();
    let text = SourceText::new(source);

    let constants = constant_names(&units, &text);

    let mut output = String::new();
    for (i, (tokens, unit)) in units.iter().enumerate() {
        if i > 0 {
            output.push_str("\n\n");
        }
        let formatter = Formatter::new(&arena, config, tokens, &text, &constants);
        let doc = formatter.format_design_unit(unit);
        doc.render_fmt(config.line_length, &mut output).map_err(|e| e.to_string())?;
    }

    // The pretty printer indents empty lines inside nested blocks.
    let mut output: String = output
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_string();

    // Comments after the last design unit are not attached to any token.
    if let Some(last_token) = units.last().and_then(|(tokens, _)| tokens.last()) {
        let last_line = usize::try_from(last_token.pos.end().line).unwrap_or(usize::MAX);
        let rest: Vec<&str> = text.lines_from(last_line.saturating_add(1)).collect();
        if rest.iter().any(|l| !l.trim().is_empty()) {
            for line in rest {
                output.push('\n');
                output.push_str(line.trim_end());
            }
        }
    }

    // End with exactly one newline, in the line ending style of the input.
    let mut output = output.trim_end().to_string();
    if !output.is_empty() {
        output.push('\n');
    }
    if uses_crlf(source) {
        // Block comments keep their source line endings: normalize first.
        output = output.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    Ok(output)
}

/// Lower-cased names declared with `constant` (`constant a, b : ...`) in any
/// design unit of the file.  A plain token scan: the formatter has no name
/// resolution, so `casing.constants` applies to these names wherever they
/// appear in the file.
fn constant_names(units: &DesignUnits, text: &SourceText<'_>) -> HashSet<String> {
    let mut names = HashSet::new();
    for (tokens, _) in units {
        for (i, token) in tokens.iter().enumerate() {
            if kind_str(token.kind) != "constant" {
                continue;
            }
            for t in &tokens[i + 1..] {
                match kind_str(t.kind) {
                    "{identifier}" => {
                        names.extend(text.token_text(t).map(str::to_lowercase));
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
    source.find('\n').is_some_and(|i| source[..i].ends_with('\r'))
}

/// Verify a formatting result: it must parse, be idempotent, and keep every
/// comment of the source.  Returns the (stable) formatted text.
///
/// # Errors
///
/// Returns a description of the first check that failed.
pub fn verify_formatting(
    source: &str,
    formatted: &str,
    config: &FormatConfig,
    standard: VHDLStandard,
) -> Result<String, String> {
    let out_units = parse(formatted, standard)
        .map_err(|e| format!("formatted output has parse errors:\n{e}"))?;

    let reformatted =
        format_source(formatted, config, standard).map_err(|e| format!("re-format failed: {e}"))?;
    if reformatted != formatted {
        return Err("formatting is not idempotent".into());
    }

    let in_units = parse(source, standard)?;
    if comments(&in_units) != comments(&out_units) {
        return Err("comments were lost or duplicated during formatting".into());
    }

    Ok(reformatted)
}

/// All comments of the design units, sorted (a multiset).
fn comments(units: &DesignUnits) -> Vec<String> {
    let mut out = Vec::new();
    for token in units.iter().flat_map(|(tokens, _)| tokens) {
        if let Some(tc) = &token.comments {
            out.extend(tc.leading.iter().map(|c| c.value.trim_end().to_string()));
            out.extend(tc.trailing.iter().map(|c| c.value.trim_end().to_string()));
        }
    }
    out.sort();
    out
}
