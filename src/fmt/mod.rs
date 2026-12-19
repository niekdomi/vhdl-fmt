// `Formatter` is implemented in one module per syntax area (design units,
// declarations, statements, ...).
#![allow(
    clippy::multiple_inherent_impl,
    reason = "Formatter is implemented across one module per syntax area"
)]

pub mod attr;
pub mod concurrent;
pub mod declaration;
pub mod design;
pub mod expression;
pub mod interface;
pub mod name;
pub mod sequential;
pub mod subprogram;

use std::collections::HashSet;
use std::ops::Range;

use attr::CommentTracker;
use pretty::{Arena, DocAllocator, DocBuilder};
use vhdl_lang::ast::{Designator, Mode, ObjectClass, Operator, SubprogramDesignator};
use vhdl_lang::{HasTokenSpan, Position, Token, TokenAccess, TokenId, kind_str};

use crate::config::FormatConfig;

/// Document type produced by every formatting function.
pub type Doc<'a> = DocBuilder<'a, Arena<'a>>;

/// Width used when rendering a doc "flat" to measure or freeze it.
const FLAT_WIDTH: usize = usize::MAX / 2;

// =============================================================================
// Source text
// =============================================================================

/// The original source text, used to recover the exact spelling of literals.
pub struct SourceText<'a> {
    text: &'a str,
    line_starts: Vec<usize>,
}

impl<'a> SourceText<'a> {
    #[must_use]
    pub fn new(text: &'a str) -> Self {
        // Lines end at `\n`, `\r` or `\r\n`, as in `vhdl_lang`.
        let bytes = text.as_bytes();
        let mut line_starts = vec![0];
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                    i += 1;
                    line_starts.push(i + 1);
                }
                b'\n' | b'\r' => line_starts.push(i + 1),
                _ => {}
            }
            i += 1;
        }
        Self { text, line_starts }
    }

    /// Lines `from..` of the source, without line terminators.
    pub fn lines_from(&self, from: usize) -> impl Iterator<Item = &'a str> + '_ {
        (from..self.line_starts.len()).map(|l| {
            let start = self.line_starts[l];
            let end = self.line_starts.get(l + 1).copied().unwrap_or(self.text.len());
            self.text[start..end].trim_end_matches(['\r', '\n'])
        })
    }

    /// Byte offset of a (line, UTF-16 column) position.
    fn offset(&self, pos: Position) -> Option<usize> {
        let line_start = *self.line_starts.get(pos.line as usize)?;
        let mut units = 0;
        for (off, ch) in self.text[line_start..].char_indices() {
            if units >= pos.character as usize {
                return Some(line_start + off);
            }
            units += ch.len_utf16();
        }
        Some(self.text.len())
    }

    /// The exact source text of `token`.
    #[must_use]
    pub fn token_text(&self, token: &Token) -> Option<&'a str> {
        let start = self.offset(token.pos.start())?;
        let end = self.offset(token.pos.end())?;
        self.text.get(start..end)
    }
}

// =============================================================================
// List items
// =============================================================================

/// One element of a separated list (`a, b, c` or `x : t; y : u`), already
/// formatted, together with the tokens it spans.
pub struct ListItem<'a> {
    pub doc: Doc<'a>,
    pub start: TokenId,
    pub end: TokenId,
}

/// How a separated list may be laid out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ListLayout {
    /// On one line if it fits, otherwise one item per line.
    Fit,
    /// Always one item per line.
    Break,
}

/// Delimiters around a separated list, with their tokens (for comments).
#[derive(Clone, Copy)]
pub struct Delims {
    pub open: TokenId,
    pub close: TokenId,
}

// =============================================================================
// Formatter
// =============================================================================

pub struct Formatter<'a> {
    pub arena: &'a Arena<'a>,
    pub config: &'a FormatConfig,
    /// Tokens of the design unit being formatted.
    pub tokens: &'a [Token],
    pub source: &'a SourceText<'a>,
    /// Pre-computed comment attributes and emission tracking.
    pub attrs: CommentTracker,
    /// Lower-cased names declared with `constant` anywhere in the file.
    pub constants: &'a HashSet<String>,
}

impl<'a> Formatter<'a> {
    pub fn new(
        arena: &'a Arena<'a>,
        config: &'a FormatConfig,
        tokens: &'a [Token],
        source: &'a SourceText<'a>,
        constants: &'a HashSet<String>,
    ) -> Self {
        Self {
            arena,
            config,
            tokens,
            source,
            attrs: CommentTracker::new(tokens),
            constants,
        }
    }

    // -------------------------------------------------------------------------
    // Tokens
    // -------------------------------------------------------------------------

    fn index(&self, id: TokenId) -> Option<usize> {
        CommentTracker::index_of(self.tokens, id)
    }

    fn token(&self, id: TokenId) -> Option<&'a Token> {
        self.tokens.get_token(id)
    }

    /// Is the token at `id` the keyword (or symbol) `kw`?
    #[must_use]
    pub fn is_kind(&self, id: TokenId, kw: &str) -> bool {
        self.token(id).is_some_and(|t| kind_str(t.kind).eq_ignore_ascii_case(kw))
    }

    /// First token of kind `kw` in `from..=from + limit`.
    #[must_use]
    pub fn find_kind(&self, from: TokenId, kw: &str, limit: usize) -> Option<TokenId> {
        (0..=limit)
            .map(|k| from + k)
            .take_while(|id| self.token(*id).is_some())
            .find(|id| self.is_kind(*id, kw))
    }

    /// Last token of kind `kw` in `to - limit..=to`.
    #[must_use]
    pub fn rfind_kind(&self, to: TokenId, kw: &str, limit: usize) -> Option<TokenId> {
        let idx = self.index(to)?;
        (0..=limit.min(idx)).map(|k| to - k).find(|id| self.is_kind(*id, kw))
    }

    /// The `when` keyword in front of a case alternative starting at `start`
    /// (the alternative's span begins at its choices).
    #[must_use]
    pub fn when_token(&self, start: TokenId) -> TokenId {
        self.prev_token(start).filter(|t| self.is_kind(*t, "when")).unwrap_or(start)
    }

    /// The token immediately before `id`, if any.
    #[must_use]
    pub fn prev_token(&self, id: TokenId) -> Option<TokenId> {
        (self.index(id)? > 0).then(|| id - 1)
    }

    /// Exact source spelling of the token at `id`.
    #[must_use]
    pub fn source_text(&self, id: TokenId) -> Option<&'a str> {
        self.source.token_text(self.token(id)?)
    }

    // -------------------------------------------------------------------------
    // Primitive docs
    // -------------------------------------------------------------------------

    /// A keyword, with the configured keyword casing.
    #[must_use]
    pub fn kw(&self, s: &str) -> Doc<'a> {
        self.arena.text(self.config.casing.keywords.apply(s))
    }

    /// Several keywords separated by single spaces (`end package body`).
    #[must_use]
    pub fn kws(&self, words: &[&str]) -> Doc<'a> {
        self.intersperse(words.iter().map(|w| self.kw(w)), self.space())
    }

    /// An identifier, with the configured identifier casing.  Extended
    /// identifiers (`\Foo\`) are case-sensitive and keep their spelling;
    /// a backslash inside one is written doubled.
    #[must_use]
    pub fn ident(&self, s: &str) -> Doc<'a> {
        match s.strip_prefix('\\').and_then(|r| r.strip_suffix('\\')) {
            Some(inner) if s.len() >= 2 => {
                self.text(format!("\\{}\\", inner.replace('\\', "\\\\")))
            }
            _ => {
                let casing = &self.config.casing;
                let mode = casing
                    .constants
                    .as_ref()
                    .filter(|_| self.constants.contains(&s.to_lowercase()))
                    .unwrap_or(&casing.identifiers);
                self.arena.text(mode.apply(s))
            }
        }
    }

    /// `a, b, c` from identifier names.
    pub fn ident_list<I: IntoIterator<Item = String>>(&self, names: I) -> Doc<'a> {
        self.intersperse(names.into_iter().map(|n| self.ident(&n)), self.text(", "))
    }

    /// Fixed punctuation, emitted verbatim.
    #[must_use]
    pub fn punct(&self, s: &'static str) -> Doc<'a> {
        self.arena.text(s)
    }

    /// Arbitrary owned text.
    pub fn text<S: Into<String>>(&self, s: S) -> Doc<'a> {
        self.arena.text(s.into())
    }

    #[must_use]
    pub fn line(&self) -> Doc<'a> {
        self.arena.line()
    }

    #[must_use]
    pub fn line_(&self) -> Doc<'a> {
        self.arena.line_()
    }

    #[must_use]
    pub fn hardline(&self) -> Doc<'a> {
        self.arena.hardline()
    }

    #[must_use]
    pub fn nil(&self) -> Doc<'a> {
        self.arena.nil()
    }

    #[must_use]
    pub fn space(&self) -> Doc<'a> {
        self.arena.text(" ")
    }

    /// `doc` indented by one level.
    #[must_use]
    pub fn nest(&self, doc: Doc<'a>) -> Doc<'a> {
        doc.nest(isize::try_from(self.config.indentation.size).unwrap_or(4))
    }

    /// `doc` on a new line, indented by one level.
    #[must_use]
    pub fn indented(&self, doc: Doc<'a>) -> Doc<'a> {
        self.nest(self.hardline().append(doc))
    }

    pub fn intersperse<I: IntoIterator<Item = Doc<'a>>>(&self, items: I, sep: Doc<'a>) -> Doc<'a> {
        self.arena.intersperse(items, sep)
    }

    pub fn join_hardline<I: IntoIterator<Item = Doc<'a>>>(&self, items: I) -> Doc<'a> {
        self.intersperse(items, self.hardline())
    }

    /// `f(x)` for `Some(x)`, nothing for `None`.
    pub fn opt<T, F: FnOnce(T) -> Doc<'a>>(&self, value: Option<T>, f: F) -> Doc<'a> {
        value.map_or_else(|| self.nil(), f)
    }

    /// `(doc)`.
    #[must_use]
    pub fn parens(&self, doc: Doc<'a>) -> Doc<'a> {
        self.punct("(").append(doc).append(self.punct(")"))
    }

    /// ` <label>` after an end keyword, or nothing.
    #[must_use]
    pub fn end_label(&self, label: Option<&str>) -> Doc<'a> {
        self.opt(label, |l| self.space().append(self.ident(l)))
    }

    /// Spaces that pad a doc of width `width` up to `target`.
    #[must_use]
    pub fn pad(&self, width: usize, target: usize) -> Doc<'a> {
        if target > width { self.text(" ".repeat(target - width)) } else { self.nil() }
    }

    // -------------------------------------------------------------------------
    // Designators and keyword tables
    // -------------------------------------------------------------------------

    #[must_use]
    pub fn designator(&self, d: &Designator) -> Doc<'a> {
        match d {
            Designator::Identifier(sym) => self.ident(&sym.name_utf8()),
            Designator::OperatorSymbol(op) => self.text(format!("\"{}\"", operator_str(*op))),
            Designator::Character(c) => self.text(format!("'{}'", *c as char)),
            Designator::Anonymous(_) => self.nil(),
        }
    }

    #[must_use]
    pub fn subprogram_designator(&self, d: &SubprogramDesignator) -> Doc<'a> {
        match d {
            SubprogramDesignator::Identifier(sym) => self.ident(&sym.name_utf8()),
            SubprogramDesignator::OperatorSymbol(op) => {
                self.text(format!("\"{}\"", operator_str(*op)))
            }
        }
    }

    #[must_use]
    pub fn object_class_kw(&self, class: ObjectClass) -> Doc<'a> {
        match class {
            ObjectClass::Signal => self.kw("signal"),
            ObjectClass::Variable => self.kw("variable"),
            ObjectClass::Constant => self.kw("constant"),
            ObjectClass::SharedVariable => self.kws(&["shared", "variable"]),
        }
    }

    // -------------------------------------------------------------------------
    // Comments
    // -------------------------------------------------------------------------

    /// Take (mark emitted) the remaining leading comments of `id`, each with
    /// the number of line breaks that follow it (1, or 2 when the source had
    /// a blank line after it).
    fn take_leading(&self, id: TokenId) -> Vec<(String, usize)> {
        let (Some(token), Some(idx)) = (self.token(id), self.index(id)) else {
            return Vec::new();
        };
        let Some(comments) = token.comments.as_ref() else {
            return Vec::new();
        };
        let start = self.attrs.leading_emitted(idx);
        self.attrs.advance_leading(idx, comments.leading.len().saturating_sub(start));
        comments
            .leading
            .iter()
            .enumerate()
            .skip(start)
            .map(|(i, c)| {
                let next_line = comments
                    .leading
                    .get(i + 1)
                    .map_or_else(|| token.pos.start().line, |next| next.range.start.line);
                let breaks = next_line.saturating_sub(c.range.end.line).clamp(1, 2) as usize;
                (comment_text(&c.value, c.multi_line), breaks)
            })
            .collect()
    }

    /// Emit the not-yet-emitted leading comments of `id`, each followed by
    /// its line break(s).
    #[must_use]
    pub fn leading_comments(&self, id: TokenId) -> Doc<'a> {
        self.concat(self.take_leading(id).into_iter().map(|(text, breaks)| {
            let doc = self.comment(text).append(self.hardline());
            if breaks > 1 { doc.append(self.hardline()) } else { doc }
        }))
    }

    /// Emit the leading comments of `id` that sit on the same source line as
    /// the previous token (they visually trail it) as ` comment` texts.
    ///
    /// A `--` comment emitted here must be followed by a line break; callers
    /// only use this right before a hard line break.
    #[must_use]
    pub fn inline_leading_comments(&self, id: TokenId) -> Doc<'a> {
        let (Some(token), Some(idx)) = (self.token(id), self.index(id)) else {
            return self.nil();
        };
        let Some(comments) = token.comments.as_ref() else {
            return self.nil();
        };
        let Some(prev) = idx.checked_sub(1).and_then(|i| self.tokens.get(i)) else {
            return self.nil();
        };
        let start = self.attrs.leading_emitted(idx);
        let prev_line = prev.pos.end().line;
        let same_line: Vec<_> = comments
            .leading
            .iter()
            .skip(start)
            .take_while(|c| c.range.start.line == prev_line)
            .collect();
        self.attrs.advance_leading(idx, same_line.len());
        self.concat(
            same_line
                .iter()
                .map(|c| self.space().append(self.comment(comment_text(&c.value, c.multi_line)))),
        )
    }

    /// Leading comments of `id` placed at the end of the preceding block,
    /// each on its own line: `\n-- a\n-- b`.  Used for comments in front of
    /// `begin` / `else` / `end`, which belong to the block above them.
    fn dangling_comments(&self, id: TokenId, prev_end: Option<TokenId>) -> Doc<'a> {
        let blank = prev_end.is_some_and(|p| self.has_blank_before(p, id));
        let comments = self.take_leading(id);
        let n = comments.len();
        let mut doc = if blank && n > 0 { self.hardline() } else { self.nil() };
        for (i, (text, breaks)) in comments.into_iter().enumerate() {
            doc = doc.append(self.hardline()).append(self.comment(text));
            if breaks > 1 && i + 1 < n {
                doc = doc.append(self.hardline());
            }
        }
        doc
    }

    /// Take (mark emitted) the trailing comments of all tokens in `start..=end`.
    fn take_trailing(&self, start: TokenId, end: TokenId) -> Vec<String> {
        let (Some(s), Some(e)) = (self.index(start), self.index(end)) else {
            return Vec::new();
        };
        self.tokens[s..=e.min(self.tokens.len() - 1)]
            .iter()
            .enumerate()
            .filter(|(k, _)| self.attrs.take_trailing(s + k))
            .filter_map(|(_, t)| t.comments.as_ref()?.trailing.as_ref())
            .map(|c| comment_text(&c.value, c.multi_line))
            .collect()
    }

    /// Take (mark emitted) every comment inside `start..=end` that was not
    /// emitted yet: trailing comments of all tokens and leading comments of
    /// all tokens but the first (whose leading comments belong in front of
    /// the node), in source order.  This is the safety net that keeps
    /// comments the structural code did not place.
    fn take_leftovers(&self, start: TokenId, end: TokenId) -> Vec<String> {
        let (Some(s), Some(e)) = (self.index(start), self.index(end)) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for idx in s..=e.min(self.tokens.len() - 1) {
            let Some(comments) = self.tokens[idx].comments.as_ref() else {
                continue;
            };
            if idx > s {
                let done = self.attrs.leading_emitted(idx);
                self.attrs.advance_leading(idx, comments.leading.len().saturating_sub(done));
                out.extend(
                    comments
                        .leading
                        .iter()
                        .skip(done)
                        .map(|c| comment_text(&c.value, c.multi_line)),
                );
            }
            if self.attrs.take_trailing(idx)
                && let Some(c) = &comments.trailing
            {
                out.push(comment_text(&c.value, c.multi_line));
            }
        }
        out
    }

    /// Comments at the end of a line: the first after a space, any further
    /// ones each on a line of their own (two `--` comments on one line would
    /// merge into one).
    fn comments_doc(&self, texts: Vec<String>) -> Doc<'a> {
        let mut doc = self.nil();
        for (i, text) in texts.into_iter().enumerate() {
            doc = doc
                .append(if i == 0 { self.space() } else { self.hardline() })
                .append(self.comment(text));
        }
        doc
    }

    /// A comment's text.  It is given zero width so that comments never
    /// influence line-fitting decisions: a comment cannot be wrapped, and
    /// it always ends its line.
    fn comment(&self, text: String) -> Doc<'a> {
        // Not `arena.text`: that already wraps non-ASCII text in a
        // `RenderLen`, which must not be nested.
        let inner = self.arena.alloc(pretty::Doc::OwnedText(text.into_boxed_str()));
        DocBuilder(self.arena, pretty::Doc::RenderLen(0, inner).into())
    }

    /// ` comment` for the trailing comment of `id`, if not emitted yet.
    /// Only use where a line break follows anyway.
    #[must_use]
    pub fn trailing_comment(&self, id: TokenId) -> Doc<'a> {
        self.comments_doc(self.take_trailing(id, id))
    }

    /// The trailing comments of `start..=end`.  Only use where a line break
    /// follows anyway.
    #[must_use]
    pub fn trailing_comments_in_span(&self, start: TokenId, end: TokenId) -> Doc<'a> {
        self.comments_doc(self.take_trailing(start, end))
    }

    /// The trailing comment of `id` followed by a forced line break, or
    /// `otherwise` when there is none.  Use in the middle of a line.
    #[must_use]
    pub fn trailing_then(&self, id: TokenId, otherwise: Doc<'a>) -> Doc<'a> {
        let texts = self.take_trailing(id, id);
        if texts.is_empty() {
            otherwise
        } else {
            self.comments_doc(texts).append(self.hardline())
        }
    }

    /// A structural keyword on its own line: comments in front of it go to
    /// the end of the block above (indented), then a line break, the
    /// keyword, and its trailing comment.
    #[must_use]
    pub fn break_kw(&self, kw: &str, token: Option<TokenId>) -> Doc<'a> {
        let Some(tok) = token else {
            return self.hardline().append(self.kw(kw));
        };
        self.break_before(tok).append(self.kw(kw)).append(self.trailing_comment(tok))
    }

    /// The line break in front of a token that starts a new line, preceded
    /// by its leading comments (at the end of the block above).
    #[must_use]
    pub fn break_before(&self, tok: TokenId) -> Doc<'a> {
        self.inline_leading_comments(tok)
            .append(self.nest(self.dangling_comments(tok, self.prev_token(tok))))
            .append(self.hardline())
    }

    /// `end <words> [name];` on its own line (see [`Self::break_kw`]).
    #[must_use]
    pub fn end_clause(
        &self,
        end: Option<TokenId>,
        words: &[&str],
        name: Option<Doc<'a>>,
    ) -> Doc<'a> {
        let words_doc =
            if words.is_empty() { self.nil() } else { self.space().append(self.kws(words)) };
        self.break_kw("end", end)
            .append(words_doc)
            .append(self.opt(name, |n| self.space().append(n)))
            .append(self.punct(";"))
    }

    /// A keyword token preceded by its leading comments and followed by its
    /// trailing comment.  Only use where a line break follows.
    #[must_use]
    pub fn kw_tok(&self, s: &str, token: TokenId) -> Doc<'a> {
        self.leading_comments(token)
            .append(self.kw(s))
            .append(self.trailing_comment(token))
    }

    #[must_use]
    pub fn has_leading_comments(&self, id: TokenId) -> bool {
        self.index(id).is_some_and(|i| self.attrs.has_leading(i))
    }

    /// Does `id` have leading comments that were not emitted yet?
    #[must_use]
    pub fn has_pending_leading_comments(&self, id: TokenId) -> bool {
        self.token(id)
            .and_then(|t| t.comments.as_ref())
            .zip(self.index(id))
            .is_some_and(|(c, i)| self.attrs.leading_emitted(i) < c.leading.len())
    }

    #[must_use]
    pub fn has_trailing_comment(&self, id: TokenId) -> bool {
        self.index(id).is_some_and(|i| self.attrs.has_trailing(i))
    }

    /// Does any token in `start..=end` carry a trailing comment?
    #[must_use]
    pub fn has_trailing_comment_between(&self, start: TokenId, end: TokenId) -> bool {
        match (self.index(start), self.index(end)) {
            (Some(s), Some(e)) => self.attrs.has_trailing_in_range(s, e),
            _ => false,
        }
    }

    /// Does any token in `start..=end` carry any comment?
    #[must_use]
    pub fn has_comments_in_span(&self, start: TokenId, end: TokenId) -> bool {
        match (self.index(start), self.index(end)) {
            (Some(s), Some(e)) => self.attrs.has_comments_in_range(s, e),
            _ => false,
        }
    }

    /// Was there a blank line between `prev` and `next` (counting `next`'s
    /// first leading comment as its start)?
    #[must_use]
    pub fn has_blank_before(&self, prev: TokenId, next: TokenId) -> bool {
        let (Some(prev), Some(next)) = (self.token(prev), self.token(next)) else {
            return false;
        };
        let next_line = next
            .comments
            .as_ref()
            .and_then(|c| c.leading.first())
            .map_or_else(|| next.pos.start().line, |c| c.range.start.line);
        next_line.saturating_sub(prev.pos.end().line) >= 2
    }

    /// A blank line (if the source had one between the nodes) followed by the
    /// leading comments of `this_start`.  The caller emits the line break
    /// that separates the two nodes.
    #[must_use]
    pub fn node_trivia(&self, prev_end: TokenId, this_start: TokenId) -> Doc<'a> {
        let blank = if self.has_blank_before(prev_end, this_start) {
            self.hardline()
        } else {
            self.nil()
        };
        blank.append(self.leading_comments(this_start))
    }

    /// Append the comments of `start..=end` that were not emitted yet (see
    /// [`Self::take_leftovers`]) to `doc`, the node's formatted text.  When
    /// the node's last token had its comment printed already, `doc` ends in
    /// a comment, and the leftovers each go on a line of their own.
    #[must_use]
    pub fn attach_leftovers(&self, doc: Doc<'a>, start: TokenId, end: TokenId) -> Doc<'a> {
        let ends_in_comment = self.index(end).is_some_and(|e| self.attrs.trailing_emitted(e));
        let (block, comments): (Vec<String>, Vec<String>) =
            self.take_leftovers(start, end).into_iter().partition(|c| c.starts_with("/*"));
        // `vhdl_lang` only reads `--` comments as trailing; a `/* */` comment
        // at the end of a line becomes a leading comment of the next token.
        // So put block comments in front of the node right away.
        let doc = self
            .concat(block.into_iter().map(|c| self.comment(c).append(self.hardline())))
            .append(doc);
        if ends_in_comment {
            doc.append(
                self.concat(comments.into_iter().map(|c| self.hardline().append(self.comment(c)))),
            )
        } else {
            doc.append(self.comments_doc(comments))
        }
    }

    /// [`Self::attach_leftovers`] for `node`'s token span.
    pub fn with_trailing_comments<T: HasTokenSpan>(&self, node: &T, doc: Doc<'a>) -> Doc<'a> {
        self.attach_leftovers(doc, node.get_start_token(), node.get_end_token())
    }

    // -------------------------------------------------------------------------
    // Measuring
    // -------------------------------------------------------------------------

    fn render(doc: &Doc<'a>) -> String {
        let mut out = String::new();
        if doc.render_fmt(FLAT_WIDTH, &mut out).is_err() {
            out.clear();
        }
        out
    }

    /// Flat (single-line) width of a document.
    #[must_use]
    pub fn doc_width(&self, doc: &Doc<'a>) -> usize {
        Self::render(doc).chars().count()
    }

    fn concat<I: IntoIterator<Item = Doc<'a>>>(&self, docs: I) -> Doc<'a> {
        docs.into_iter().fold(self.nil(), DocBuilder::append)
    }

    // -------------------------------------------------------------------------
    // Item lists (declarations, statements, context items)
    // -------------------------------------------------------------------------

    /// The comments inside a node that end up after it: all but its first
    /// token's leading comments.  From the second one on they are printed on
    /// lines of their own (see [`Self::take_leftovers`]), where the next
    /// pass sees them as leading comments of the following node.  So a node
    /// with two or more must end its alignment run, for idempotency.
    fn comment_count(&self, (start, end): (TokenId, TokenId)) -> usize {
        let (Some(s), Some(e)) = (self.index(start), self.index(end)) else {
            return 0;
        };
        self.tokens[s..=e.min(self.tokens.len() - 1)]
            .iter()
            .enumerate()
            .filter_map(|(k, t)| t.comments.as_ref().map(|c| (k, c)))
            .map(|(k, c)| {
                usize::from(c.trailing.is_some()) + if k > 0 { c.leading.len() } else { 0 }
            })
            .sum::<usize>()
            // A list separator's comment is taken with its item.
            + self.tokens.get(e + 1).map_or(0, |t| {
                let is_sep = matches!(kind_str(t.kind), ";" | ",");
                usize::from(is_sep && t.comments.as_ref().is_some_and(|c| c.trailing.is_some()))
            })
    }

    /// Split `0..spans.len()` into runs of consecutive items with the same
    /// `Some` key and no blank line or comment between them.  Items with key
    /// `None` form runs of one.
    pub fn runs<K: PartialEq>(
        &self,
        spans: &[(TokenId, TokenId)],
        keys: &[Option<K>],
    ) -> Vec<Range<usize>> {
        let mut runs = Vec::new();
        let mut i = 0;
        while i < spans.len() {
            let mut j = i + 1;
            if keys[i].is_some() {
                while j < spans.len()
                    && keys[j] == keys[i]
                    && !self.has_blank_before(spans[j - 1].1, spans[j].0)
                    && !self.has_leading_comments(spans[j].0)
                    && self.comment_count(spans[j - 1]) < 2
                {
                    j += 1;
                }
            }
            runs.push(i..j);
            i = j;
        }
        runs
    }

    /// Lay out a list of items one per line, preserving blank lines and
    /// comments between them.
    ///
    /// * `span` gives each item's `(start, end)` tokens.
    /// * `key` groups consecutive items for column alignment (`None`: never).
    /// * `format_run` formats a run of items (one doc per item); a run of one
    ///   is the ordinary unaligned case.
    pub fn format_item_list<T, K, S, G, F>(
        &self,
        items: &[T],
        span: S,
        key: G,
        format_run: F,
    ) -> Doc<'a>
    where
        K: PartialEq,
        S: Fn(&T) -> (TokenId, TokenId),
        G: Fn(&T) -> Option<K>,
        F: Fn(&Self, &[T]) -> Vec<Doc<'a>>,
    {
        let spans: Vec<_> = items.iter().map(&span).collect();
        let keys: Vec<_> = items.iter().map(key).collect();
        let mut body = self.nil();
        for run in self.runs(&spans, &keys) {
            // Leading trivia first, so comments in front of the item are not
            // claimed by the item's own formatting.
            let trivia: Vec<Doc<'a>> = run
                .clone()
                .map(|i| match i {
                    0 => self.leading_comments(spans[0].0),
                    _ => self.node_trivia(spans[i - 1].1, spans[i].0),
                })
                .collect();
            let docs = format_run(self, &items[run.clone()]);
            for ((i, doc), trivia) in run.zip(docs).zip(trivia) {
                if i > 0 {
                    body = body.append(self.hardline());
                }
                let (start, end) = spans[i];
                let doc = self.attach_leftovers(doc, start, end);
                body = body.append(trivia).append(doc);
            }
        }
        body
    }

    /// The parts of a block body (generic clause, port clause, declarations,
    /// ...), each on its own line and indented one level.  Comments in front
    /// of a part are kept; blank lines are kept between parts.
    #[must_use]
    pub fn block_sections(&self, parts: Vec<ListItem<'a>>) -> Doc<'a> {
        if parts.is_empty() {
            return self.nil();
        }
        let mut body = self.nil();
        let mut prev_end: Option<TokenId> = None;
        for part in parts {
            let trivia = match prev_end {
                Some(p) => self.hardline().append(self.node_trivia(p, part.start)),
                None => self.leading_comments(part.start),
            };
            let doc = self.attach_leftovers(part.doc, part.start, part.end);
            body = body.append(trivia).append(doc);
            prev_end = Some(part.end);
        }
        self.indented(body)
    }

    // -------------------------------------------------------------------------
    // Separated lists (`a, b, c` / `x : t; y : u`)
    // -------------------------------------------------------------------------

    /// Does a list contain comments or blank lines (which force one item per
    /// line)?
    #[must_use]
    pub fn list_has_trivia(&self, spans: &[(TokenId, TokenId)], delims: Option<Delims>) -> bool {
        let Some((first, last)) = spans.first().zip(spans.last()) else {
            return false;
        };
        let (start, end) = delims.map_or((first.0, last.1), |d| (d.open, d.close));
        // Comments strictly inside: trailing comments up to (not on) the last
        // token, leading comments after (not on) the first token.
        let inside = match (self.index(start), self.index(end)) {
            (Some(s), Some(e)) if s < e => {
                self.attrs.has_trailing_in_range(s, e - 1)
                    || self.attrs.has_leading_in_range(s + 1, e)
            }
            _ => false,
        };
        inside || spans.windows(2).any(|w| self.has_blank_before(w[0].1, w[1].0))
    }

    /// Lay out a separated list.  When the list contains comments or blank
    /// lines (or `layout` is `Break`) it is always one item per line, with
    /// comments and blank lines preserved; otherwise it is grouped so it
    /// stays on one line if it fits.
    ///
    /// `seps[i]` is the separator token after item `i` (if known).
    #[must_use]
    pub fn separated_list(
        &self,
        items: Vec<ListItem<'a>>,
        seps: &[TokenId],
        sep: &'static str,
        delims: Option<Delims>,
        layout: ListLayout,
    ) -> Doc<'a> {
        if items.is_empty() {
            return delims.map_or_else(|| self.nil(), |_| self.punct("()"));
        }
        let spans: Vec<_> = items.iter().map(|it| (it.start, it.end)).collect();
        // Comments in front of `(` (`port map -- c` + newline + `(`) are
        // moved inside the list.
        let open_comments = delims.is_some_and(|d| self.has_pending_leading_comments(d.open));
        let has_trivia = open_comments || self.list_has_trivia(&spans, delims);

        if layout == ListLayout::Fit && !has_trivia {
            let inner = self.intersperse(
                items.into_iter().map(|it| it.doc),
                self.punct(sep).append(self.line()),
            );
            return match delims {
                Some(_) => self
                    .punct("(")
                    .append(self.nest(self.line_().append(inner)))
                    .append(self.line_())
                    .append(self.punct(")"))
                    .group(),
                None => inner.align().group(),
            };
        }

        let n = items.len();
        let mut inner =
            self.opt(delims.filter(|_| open_comments), |d| self.leading_comments(d.open));
        let mut prev_end: Option<TokenId> = None;
        for (i, item) in items.into_iter().enumerate() {
            if let Some(p) = prev_end {
                inner = inner.append(self.hardline());
                if self.has_blank_before(p, item.start) {
                    inner = inner.append(self.hardline());
                }
            }
            inner = inner.append(self.leading_comments(item.start));
            let sep_tok = seps.get(i).copied().filter(|_| i + 1 < n);
            // Without a closing delimiter, whatever follows the last item
            // (`;`, `then`, ...) shares its line: leave its comments to the
            // enclosing construct.
            let doc = if i + 1 < n { item.doc.append(self.punct(sep)) } else { item.doc };
            let doc = if i + 1 == n && delims.is_none() {
                doc
            } else {
                self.attach_leftovers(doc, item.start, sep_tok.unwrap_or(item.end))
            };
            inner = inner.append(doc);
            // Measured from the item, not the separator, matching `runs`
            // (the separator may start the next line: `; next`).
            prev_end = Some(item.end);
        }

        match delims {
            Some(d) => {
                let open_tc = self.trailing_comment(d.open);
                // Not the `)`'s trailing comment: code may follow on its line.
                let close = self.break_before(d.close).append(self.punct(")"));
                self.punct("(").append(open_tc).append(self.indented(inner)).append(close)
            }
            None if n > 1 => inner.align(),
            None => inner,
        }
    }
}

// -----------------------------------------------------------------------------
// Keyword tables
// -----------------------------------------------------------------------------

#[must_use]
pub const fn mode_str(mode: Mode) -> &'static str {
    match mode {
        Mode::In => "in",
        Mode::Out => "out",
        Mode::InOut => "inout",
        Mode::Buffer => "buffer",
        Mode::Linkage => "linkage",
    }
}

#[must_use]
pub const fn operator_str(op: Operator) -> &'static str {
    match op {
        Operator::And => "and",
        Operator::Or => "or",
        Operator::Nand => "nand",
        Operator::Nor => "nor",
        Operator::Xor => "xor",
        Operator::Xnor => "xnor",
        Operator::Abs => "abs",
        Operator::Not => "not",
        Operator::Minus => "-",
        Operator::Plus => "+",
        Operator::QueQue => "??",
        Operator::EQ => "=",
        Operator::NE => "/=",
        Operator::LT => "<",
        Operator::LTE => "<=",
        Operator::GT => ">",
        Operator::GTE => ">=",
        Operator::QueEQ => "?=",
        Operator::QueNE => "?/=",
        Operator::QueLT => "?<",
        Operator::QueLTE => "?<=",
        Operator::QueGT => "?>",
        Operator::QueGTE => "?>=",
        Operator::SLL => "sll",
        Operator::SRL => "srl",
        Operator::SLA => "sla",
        Operator::SRA => "sra",
        Operator::ROL => "rol",
        Operator::ROR => "ror",
        Operator::Concat => "&",
        Operator::Times => "*",
        Operator::Div => "/",
        Operator::Mod => "mod",
        Operator::Rem => "rem",
        Operator::Pow => "**",
    }
}

/// The source text of a comment (we take the fields directly because the
/// `Comment` type is not exported by `vhdl_lang`).
fn comment_text(value: &str, multi_line: bool) -> String {
    if multi_line { format!("/*{value}*/") } else { format!("--{value}") }
}
