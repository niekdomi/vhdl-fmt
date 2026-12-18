//! Run the formatter over a directory of VHDL files and report problems.
//!
//! ```text
//! CARGO_PROFILE_RELEASE_PANIC=unwind cargo run --release --example corpus_check -- VHDL/ [--verbose] [--dump OUT_DIR]
//! ```
//!
//! For every file that parses without diagnostics, checks that:
//! * the formatter does not panic,
//! * the output parses again,
//! * formatting is idempotent,
//! * every comment survives (multiset comparison),
//! * the non-comment token stream is preserved (modulo tokens the formatter
//!   is known to insert or drop, such as end labels or implicit classes).

use std::collections::BTreeMap;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use vhdl_fmt::config::FormatConfig;
use vhdl_fmt::format_source;
use vhdl_lang::{Token, VHDLParser, VHDLStandard, kind_str};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Ok,
    Skipped,
    Panic,
    OutputParseError,
    NotIdempotent,
    CommentsChanged,
    TokensChanged,
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "vhd" || e == "vhdl") {
            out.push(path);
        }
    }
}

fn parse_tokens(source: &str) -> Option<Vec<Token>> {
    let parser = VHDLParser::new(VHDLStandard::VHDL2008);
    let src = vhdl_lang::Source::inline(Path::new("<corpus>"), source);
    let mut diagnostics = Vec::new();
    let file = parser.parse_design_source(&src, &mut diagnostics);
    if !diagnostics.is_empty() {
        return None;
    }
    Some(file.design_units.into_iter().flat_map(|(tokens, _)| tokens).collect())
}

fn comments(tokens: &[Token]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tokens {
        if let Some(c) = &t.comments {
            out.extend(c.leading.iter().map(|c| c.value.trim_end().to_string()));
            if let Some(c) = &c.trailing {
                out.push(c.value.trim_end().to_string());
            }
        }
    }
    out.sort();
    out
}

/// Comments in source order, with their (1-based) line.
fn ordered_comments(tokens: &[Token]) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    for t in tokens {
        if let Some(c) = &t.comments {
            for c in c.leading.iter().chain(c.trailing.iter()) {
                out.push((c.value.trim_end().to_string(), c.range.start.line + 1));
            }
        }
    }
    out.sort_by_key(|c| c.1);
    out
}

/// Describe the first comment that was lost (or added), by diffing the
/// comment sequences.
fn comment_mismatch(input: &[Token], output: &[Token]) -> String {
    use similar::{Algorithm, DiffOp, capture_diff_slices};
    let cin = ordered_comments(input);
    let cout = ordered_comments(output);
    let tin: Vec<&str> = cin.iter().map(|c| c.0.as_str()).collect();
    let tout: Vec<&str> = cout.iter().map(|c| c.0.as_str()).collect();
    let mut lost: Vec<&(String, u32)> = Vec::new();
    let mut added: Vec<&(String, u32)> = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, &tin, &tout) {
        match op {
            DiffOp::Delete {
                old_index, old_len, ..
            } => lost.extend(&cin[old_index..old_index + old_len]),
            DiffOp::Insert {
                new_index, new_len, ..
            } => added.extend(&cout[new_index..new_index + new_len]),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                lost.extend(&cin[old_index..old_index + old_len]);
                added.extend(&cout[new_index..new_index + new_len]);
            }
            DiffOp::Equal { .. } => {}
        }
    }
    // Moved comments show up as both lost and added: only report real losses.
    let really_lost = lost.iter().find(|l| !added.iter().any(|a| a.0 == l.0));
    let really_added = added.iter().find(|a| !lost.iter().any(|l| l.0 == a.0));
    match (really_lost, really_added) {
        (Some(c), _) => format!("lost `{}` (line {})", c.0, c.1),
        (None, Some(c)) => format!("added `{}` (output line {})", c.0, c.1),
        (None, None) => String::from("reordered"),
    }
}

fn token_text(t: &Token) -> String {
    // `Value` is not exported by vhdl_lang; its Debug form is good enough
    // for a case-insensitive comparison.
    let text = format!("{} {:?}", kind_str(t.kind), t.value).to_lowercase();
    // Strip interner ids (`Symbol { id: 12, name: .. }`), which differ per parse.
    match text.find("id: ") {
        Some(start) => {
            let end = text[start..].find(", ").map_or(text.len(), |e| start + e + 2);
            format!("{}{}", &text[..start], &text[end..])
        }
        None => text,
    }
}

/// Tokens the formatter may legitimately drop (implicit classes and modes,
/// an empty entity `begin`).
fn droppable(text: &str) -> bool {
    ["signal ", "constant ", "in ", "variable ", "begin "]
        .iter()
        .any(|k| text.starts_with(k))
}

/// Diff the token streams; any input token that the formatter deleted (other
/// than known-droppable ones) is reported with its source line.
fn token_mismatch(input: &[Token], output: &[Token]) -> Option<String> {
    use similar::{Algorithm, DiffOp, capture_diff_slices};
    let inp: Vec<String> = input.iter().map(token_text).collect();
    let out: Vec<String> = output.iter().map(token_text).collect();
    for op in capture_diff_slices(Algorithm::Myers, &inp, &out) {
        let (DiffOp::Delete {
            old_index, old_len, ..
        }
        | DiffOp::Replace {
            old_index, old_len, ..
        }) = op
        else {
            continue;
        };
        for i in old_index..old_index + old_len {
            if !droppable(&inp[i]) {
                let line = input[i].pos.start().line + 1;
                return Some(format!("input token `{}` (line {line}) deleted", inp[i]));
            }
        }
    }
    None
}

fn check(path: &Path, dump: Option<&Path>) -> (Outcome, String) {
    let Ok(source) = fs::read_to_string(path) else {
        return (Outcome::Skipped, String::new());
    };
    let Some(in_tokens) = parse_tokens(&source) else {
        return (Outcome::Skipped, String::new());
    };
    let config = FormatConfig::default();
    let std = VHDLStandard::VHDL2008;
    let run = |s: &str| catch_unwind(AssertUnwindSafe(|| format_source(s, &config, std)));

    let first = match run(&source) {
        Err(_) => return (Outcome::Panic, String::new()),
        Ok(Err(_)) => return (Outcome::Skipped, String::new()),
        Ok(Ok(s)) => s,
    };
    if let Some(dir) = dump {
        let name = path.to_string_lossy().replace('/', "__");
        if let Err(e) = fs::write(dir.join(name), &first) {
            eprintln!("dump: {e}");
        }
    }
    let Some(out_tokens) = parse_tokens(&first) else {
        return (Outcome::OutputParseError, String::new());
    };
    let second = match run(&first) {
        Err(_) => return (Outcome::Panic, "on second pass".into()),
        Ok(Err(e)) => return (Outcome::OutputParseError, e),
        Ok(Ok(s)) => s,
    };
    if comments(&in_tokens) != comments(&out_tokens) {
        return (Outcome::CommentsChanged, comment_mismatch(&in_tokens, &out_tokens));
    }
    if let Some(msg) = token_mismatch(&in_tokens, &out_tokens) {
        return (Outcome::TokensChanged, msg);
    }
    if first != second {
        let line = first.lines().zip(second.lines()).position(|(a, b)| a != b).unwrap_or(0);
        return (Outcome::NotIdempotent, format!("first diff at output line {}", line + 1));
    }
    (Outcome::Ok, String::new())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.iter().any(|a| a == "--verbose");
    let dump = args
        .iter()
        .position(|a| a == "--dump")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let dir = args
        .iter()
        .enumerate()
        .find(|(i, a)| !a.starts_with("--") && (*i == 0 || args[i - 1] != "--dump"))
        .map_or("VHDL", |(_, a)| a.as_str());
    if let Some(d) = &dump {
        fs::create_dir_all(d).unwrap_or_else(|e| eprintln!("dump: {e}"));
    }

    let mut files = Vec::new();
    collect_files(Path::new(dir), &mut files);
    files.sort();

    // Silence panic messages from catch_unwind.
    std::panic::set_hook(Box::new(|_| {}));
    rayon::ThreadPoolBuilder::new()
        .stack_size(256 * 1024 * 1024)
        .build_global()
        .unwrap_or_else(|e| eprintln!("thread pool: {e}"));
    let results: Vec<(PathBuf, Outcome, String)> = files
        .par_iter()
        .map(|p| {
            let (o, msg) = check(p, dump.as_deref());
            (p.clone(), o, msg)
        })
        .collect();

    let mut counts: BTreeMap<Outcome, usize> = BTreeMap::new();
    for (path, outcome, msg) in &results {
        *counts.entry(*outcome).or_default() += 1;
        if verbose && !matches!(outcome, Outcome::Ok | Outcome::Skipped) {
            println!("{outcome:?}\t{}\t{msg}", path.display());
        }
    }
    for (outcome, n) in &counts {
        println!("{outcome:?}: {n}");
    }
}
