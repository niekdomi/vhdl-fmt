// `Formatter` is implemented in one module per syntax area (design units,
// declarations, statements, ...).
#![allow(
    clippy::multiple_inherent_impl,
    reason = "Formatter is implemented across one module per syntax area"
)]

pub mod comment_tracker;
pub mod concurrent;
pub mod declaration;
pub mod design;
pub mod expression;
pub mod interface;
pub mod name;
pub mod sequential;
pub mod subprogram;

use std::collections::HashSet;
use std::fmt::Write;
use std::ops::Range;

use comment_tracker::CommentTracker;
use pretty::{Arena, DocAllocator, DocBuilder};
use vhdl_lang::ast::{
    Designator, Ident, Mode, ObjectClass, Operator, SubprogramDesignator, WithDecl,
};
use vhdl_lang::{HasTokenSpan, Position, Token, TokenAccess, TokenId, kind_str};

use crate::config::{CasingMode, FormatConfig};

/// Document type produced by every formatting function.
pub type Doc<'a> = DocBuilder<'a, Arena<'a>>;

/// Width used when rendering a doc "flat" to measure it.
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
        let mut position = 0;
        while position < bytes.len() {
            match bytes[position] {
                b'\r' if bytes.get(position + 1) == Some(&b'\n') => {
                    position += 1;
                    line_starts.push(position + 1);
                }
                b'\n' | b'\r' => line_starts.push(position + 1),
                _ => {}
            }
            position += 1;
        }
        Self { text, line_starts }
    }

    /// The whole source text.
    #[must_use]
    pub const fn as_str(&self) -> &'a str {
        self.text
    }

    /// Lines `first_line..` of the source, without line terminators.
    pub fn lines_from(&self, first_line: usize) -> impl Iterator<Item = &'a str> + '_ {
        (first_line..self.line_starts.len()).map(|line| {
            let start = self.line_starts[line];
            let end = self.line_starts.get(line + 1).copied().unwrap_or(self.text.len());
            self.text[start..end].trim_end_matches(['\r', '\n'])
        })
    }

    /// Byte offset of a (line, UTF-16 column) position.
    fn byte_offset(&self, position: Position) -> Option<usize> {
        let line_start = *self.line_starts.get(position.line as usize)?;
        let mut utf16_column = 0;
        for (offset, character) in self.text[line_start..].char_indices() {
            if utf16_column >= position.character as usize {
                return Some(line_start + offset);
            }
            utf16_column += character.len_utf16();
        }
        Some(self.text.len())
    }

    /// The byte range of `token` in the source.
    #[must_use]
    pub fn token_range(&self, token: &Token) -> Option<Range<usize>> {
        Some(self.byte_offset(token.pos.start())?..self.byte_offset(token.pos.end())?)
    }

    /// The exact source text of `token`.
    #[must_use]
    pub fn token_text(&self, token: &Token) -> Option<&'a str> {
        self.text.get(self.token_range(token)?)
    }
}

// =============================================================================
// List items
// =============================================================================

/// One element of a list (`a, b, c`, `x : t; y : u`, the sections of a
/// block, ...), already formatted, together with the tokens it spans.
pub struct ListItem<'a> {
    pub doc: Doc<'a>,
    pub start: TokenId,
    pub end: TokenId,
}

impl<'a> ListItem<'a> {
    /// The formatted `doc` of `node`, spanning the node's tokens.
    pub fn for_node<T: HasTokenSpan>(node: &T, doc: Doc<'a>) -> Self {
        Self {
            doc,
            start: node.get_start_token(),
            end: node.get_end_token(),
        }
    }
}

/// How a separated list may be laid out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ListLayout {
    /// On one line if it fits, otherwise one item per line.
    Fit,
    /// Always one item per line.
    Break,
}

/// The parentheses around a separated list, with their tokens (for comments).
#[derive(Clone, Copy)]
pub struct Delimiters {
    pub open: TokenId,
    pub close: TokenId,
}

/// Counts the characters written to it (measures a doc without rendering it
/// into a `String`).
struct WidthCounter(usize);

impl Write for WidthCounter {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.0 += text.chars().count();
        Ok(())
    }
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
    /// Which comments exist and which were emitted already.
    pub comments: CommentTracker,
    /// Lower-cased names declared with `constant` anywhere in the file.
    pub constant_names: &'a HashSet<String>,
}

impl<'a> Formatter<'a> {
    pub fn new(
        arena: &'a Arena<'a>,
        config: &'a FormatConfig,
        tokens: &'a [Token],
        source: &'a SourceText<'a>,
        constant_names: &'a HashSet<String>,
    ) -> Self {
        Self {
            arena,
            config,
            tokens,
            source,
            comments: CommentTracker::new(tokens),
            constant_names,
        }
    }

    // -------------------------------------------------------------------------
    // Tokens
    // -------------------------------------------------------------------------

    fn token_index(&self, id: TokenId) -> Option<usize> {
        CommentTracker::index_of(self.tokens, id)
    }

    fn token(&self, id: TokenId) -> Option<&'a Token> {
        self.tokens.get_token(id)
    }

    /// Is the token at `id` of kind `kind` (a keyword or symbol)?
    #[must_use]
    pub fn is_kind(&self, id: TokenId, kind: &str) -> bool {
        self.token(id)
            .is_some_and(|token| kind_str(token.kind).eq_ignore_ascii_case(kind))
    }

    /// First token of kind `kind` in `from..=from + max_distance`.
    #[must_use]
    pub fn find_kind(&self, from: TokenId, kind: &str, max_distance: usize) -> Option<TokenId> {
        (0..=max_distance)
            .map(|distance| from + distance)
            .take_while(|id| self.token(*id).is_some())
            .find(|id| self.is_kind(*id, kind))
    }

    /// Last token of kind `kind` in `to - max_distance..=to`.
    #[must_use]
    pub fn rfind_kind(&self, to: TokenId, kind: &str, max_distance: usize) -> Option<TokenId> {
        let index = self.token_index(to)?;
        (0..=max_distance.min(index))
            .map(|distance| to - distance)
            .find(|id| self.is_kind(*id, kind))
    }

    /// The `when` keyword in front of a case alternative starting at `start`
    /// (the alternative's span begins at its choices).
    #[must_use]
    pub fn when_token(&self, start: TokenId) -> TokenId {
        self.previous_token(start)
            .filter(|id| self.is_kind(*id, "when"))
            .unwrap_or(start)
    }

    /// The token immediately before `id`, if any.
    #[must_use]
    pub fn previous_token(&self, id: TokenId) -> Option<TokenId> {
        (self.token_index(id)? > 0).then(|| id - 1)
    }

    /// Exact source spelling of the token at `id`.
    #[must_use]
    pub fn source_text(&self, id: TokenId) -> Option<&'a str> {
        self.source.token_text(self.token(id)?)
    }

    // -------------------------------------------------------------------------
    // Primitive docs
    // -------------------------------------------------------------------------

    /// A keyword (written in lower case), with the configured keyword casing.
    /// With `preserve` it stays in lower case here; the source spelling is
    /// restored on the rendered text (see `keyword_spelling`).
    #[must_use]
    pub fn keyword(&self, word: &'static str) -> Doc<'a> {
        match self.config.casing.keywords {
            CasingMode::UpperCase => self.arena.text(word.to_uppercase()),
            CasingMode::Preserve | CasingMode::LowerCase => self.arena.text(word),
        }
    }

    /// Several keywords separated by single spaces (`end package body`).
    #[must_use]
    pub fn keywords(&self, words: &[&'static str]) -> Doc<'a> {
        self.intersperse(words.iter().map(|word| self.keyword(word)), self.space())
    }

    /// An identifier, with the configured identifier casing (or constant
    /// casing for constant names).  Extended identifiers (`\Foo\`) are
    /// case-sensitive and keep their spelling; a backslash inside one is
    /// written doubled.
    #[must_use]
    pub fn identifier(&self, name: &str) -> Doc<'a> {
        if let Some(inner) = name.strip_prefix('\\').and_then(|rest| rest.strip_suffix('\\')) {
            return self.text(format!("\\{}\\", inner.replace('\\', "\\\\")));
        }
        let casing = &self.config.casing;
        let mode = casing
            .constants
            .as_ref()
            .filter(|_| self.constant_names.contains(&name.to_lowercase()))
            .unwrap_or(&casing.identifiers);
        self.arena.text(mode.apply(name))
    }

    /// `a, b, c` from identifier names.
    pub fn identifier_list<I: IntoIterator<Item = String>>(&self, names: I) -> Doc<'a> {
        self.intersperse(names.into_iter().map(|name| self.identifier(&name)), self.symbol(", "))
    }

    /// The name of a declared identifier.
    #[must_use]
    pub fn declared_identifier(&self, ident: &WithDecl<Ident>) -> Doc<'a> {
        self.identifier(&ident.tree.item.name_utf8())
    }

    /// `a, b, c` from declared identifiers.
    #[must_use]
    pub fn declared_identifiers(&self, idents: &[WithDecl<Ident>]) -> Doc<'a> {
        self.intersperse(
            idents.iter().map(|ident| self.declared_identifier(ident)),
            self.symbol(", "),
        )
    }

    /// Fixed punctuation, emitted verbatim.
    #[must_use]
    pub fn symbol(&self, text: &'static str) -> Doc<'a> {
        self.arena.text(text)
    }

    /// Arbitrary owned text.
    pub fn text<S: Into<String>>(&self, text: S) -> Doc<'a> {
        self.arena.text(text.into())
    }

    /// A space, or a line break when the enclosing group does not fit.
    #[must_use]
    pub fn line(&self) -> Doc<'a> {
        self.arena.line()
    }

    /// Nothing, or a line break when the enclosing group does not fit.
    #[must_use]
    pub fn line_or_empty(&self) -> Doc<'a> {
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

    pub fn intersperse<I: IntoIterator<Item = Doc<'a>>>(
        &self,
        items: I,
        separator: Doc<'a>,
    ) -> Doc<'a> {
        self.arena.intersperse(items, separator)
    }

    /// The docs on lines of their own.
    pub fn join_lines<I: IntoIterator<Item = Doc<'a>>>(&self, items: I) -> Doc<'a> {
        self.intersperse(items, self.hardline())
    }

    fn concat<I: IntoIterator<Item = Doc<'a>>>(&self, docs: I) -> Doc<'a> {
        docs.into_iter().fold(self.nil(), DocBuilder::append)
    }

    /// `format(value)` for `Some(value)`, nothing for `None`.
    pub fn optional<T, F: FnOnce(T) -> Doc<'a>>(&self, value: Option<T>, format: F) -> Doc<'a> {
        value.map_or_else(|| self.nil(), format)
    }

    /// `(doc)`.
    #[must_use]
    pub fn parens(&self, doc: Doc<'a>) -> Doc<'a> {
        self.symbol("(").append(doc).append(self.symbol(")"))
    }

    /// ` <label>` after an end keyword, or nothing.
    #[must_use]
    pub fn end_label(&self, label: Option<&str>) -> Doc<'a> {
        self.optional(label, |label| self.space().append(self.identifier(label)))
    }

    /// Spaces that pad a doc of width `width` up to `target_width`.
    #[must_use]
    pub fn pad(&self, width: usize, target_width: usize) -> Doc<'a> {
        if target_width > width {
            self.text(" ".repeat(target_width - width))
        } else {
            self.nil()
        }
    }

    /// Flat (single-line) width of a document.
    #[must_use]
    pub fn doc_width(&self, doc: &Doc<'a>) -> usize {
        let mut counter = WidthCounter(0);
        if doc.render_fmt(FLAT_WIDTH, &mut counter).is_err() {
            return 0;
        }
        counter.0
    }

    // -------------------------------------------------------------------------
    // Designators and keyword tables
    // -------------------------------------------------------------------------

    #[must_use]
    pub fn designator(&self, designator: &Designator) -> Doc<'a> {
        match designator {
            Designator::Identifier(symbol) => self.identifier(&symbol.name_utf8()),
            Designator::OperatorSymbol(operator) => {
                self.text(format!("\"{}\"", operator_symbol(*operator)))
            }
            Designator::Character(character) => self.text(format!("'{}'", *character as char)),
            Designator::Anonymous(_) => self.nil(),
        }
    }

    #[must_use]
    pub fn subprogram_designator(&self, designator: &SubprogramDesignator) -> Doc<'a> {
        match designator {
            SubprogramDesignator::Identifier(symbol) => self.identifier(&symbol.name_utf8()),
            SubprogramDesignator::OperatorSymbol(operator) => {
                self.text(format!("\"{}\"", operator_symbol(*operator)))
            }
        }
    }

    #[must_use]
    pub fn object_class_keyword(&self, class: ObjectClass) -> Doc<'a> {
        match class {
            ObjectClass::Signal => self.keyword("signal"),
            ObjectClass::Variable => self.keyword("variable"),
            ObjectClass::Constant => self.keyword("constant"),
            ObjectClass::SharedVariable => self.keywords(&["shared", "variable"]),
        }
    }

    // -------------------------------------------------------------------------
    // Comments
    // -------------------------------------------------------------------------

    /// Take (mark emitted) the remaining leading comments of `id`, each with
    /// the number of line breaks that follow it (1, or 2 when the source had
    /// a blank line after it).
    fn take_leading_comments(&self, id: TokenId) -> Vec<(String, usize)> {
        let (Some(token), Some(index)) = (self.token(id), self.token_index(id)) else {
            return Vec::new();
        };
        let Some(comments) = token.comments.as_ref() else {
            return Vec::new();
        };
        let already_emitted = self.comments.leading_emitted(index);
        self.comments
            .mark_leading_emitted(index, comments.leading.len().saturating_sub(already_emitted));
        comments
            .leading
            .iter()
            .enumerate()
            .skip(already_emitted)
            .map(|(position, comment)| {
                let next_line = comments
                    .leading
                    .get(position + 1)
                    .map_or_else(|| token.pos.start().line, |next| next.range.start.line);
                let line_breaks =
                    next_line.saturating_sub(comment.range.end.line).clamp(1, 2) as usize;
                (comment_text(&comment.value, comment.multi_line), line_breaks)
            })
            .collect()
    }

    /// Emit the not-yet-emitted leading comments of `id`, each followed by
    /// its line break(s).
    #[must_use]
    pub fn leading_comments(&self, id: TokenId) -> Doc<'a> {
        self.concat(self.take_leading_comments(id).into_iter().map(|(text, line_breaks)| {
            let doc = self.comment(text).append(self.hardline());
            if line_breaks > 1 { doc.append(self.hardline()) } else { doc }
        }))
    }

    /// Emit the leading comments of `id` that sit on the same source line as
    /// the previous token (they visually trail it) as ` comment` texts.
    ///
    /// A `--` comment emitted here must be followed by a line break; callers
    /// only use this right before a hard line break.
    #[must_use]
    pub fn inline_leading_comments(&self, id: TokenId) -> Doc<'a> {
        let (Some(token), Some(index)) = (self.token(id), self.token_index(id)) else {
            return self.nil();
        };
        let Some(comments) = token.comments.as_ref() else {
            return self.nil();
        };
        let Some(previous) = index.checked_sub(1).and_then(|previous| self.tokens.get(previous))
        else {
            return self.nil();
        };
        let previous_line = previous.pos.end().line;
        let same_line: Vec<_> = comments
            .leading
            .iter()
            .skip(self.comments.leading_emitted(index))
            .take_while(|comment| comment.range.start.line == previous_line)
            .collect();
        self.comments.mark_leading_emitted(index, same_line.len());
        self.concat(same_line.iter().map(|comment| {
            self.space()
                .append(self.comment(comment_text(&comment.value, comment.multi_line)))
        }))
    }

    /// Leading comments of `id` placed at the end of the preceding block,
    /// each on its own line: `\n-- a\n-- b`.  Used for comments in front of
    /// `begin` / `else` / `end`, which belong to the block above them.
    fn dangling_comments(&self, id: TokenId, previous_end: Option<TokenId>) -> Doc<'a> {
        let blank_line = previous_end.is_some_and(|end| self.has_blank_line_between(end, id));
        let comments = self.take_leading_comments(id);
        let count = comments.len();
        let mut doc = if blank_line && count > 0 { self.hardline() } else { self.nil() };
        for (position, (text, line_breaks)) in comments.into_iter().enumerate() {
            doc = doc.append(self.hardline()).append(self.comment(text));
            if line_breaks > 1 && position + 1 < count {
                doc = doc.append(self.hardline());
            }
        }
        doc
    }

    /// Take (mark emitted) the trailing comments of all tokens in
    /// `start..=end`.
    fn take_trailing_comments(&self, start: TokenId, end: TokenId) -> Vec<String> {
        let (Some(start_index), Some(end_index)) = (self.token_index(start), self.token_index(end))
        else {
            return Vec::new();
        };
        let end_index = end_index.min(self.tokens.len() - 1);
        (start_index..=end_index)
            .filter(|index| self.comments.take_trailing(*index))
            .filter_map(|index| self.tokens[index].comments.as_ref()?.trailing.as_ref())
            .map(|comment| comment_text(&comment.value, comment.multi_line))
            .collect()
    }

    /// Take (mark emitted) every comment inside `start..=end` that was not
    /// emitted yet: trailing comments of all tokens and leading comments of
    /// all tokens but the first (whose leading comments belong in front of
    /// the node), in source order.  This is the safety net that keeps
    /// comments the structural code did not place.
    fn take_leftover_comments(&self, start: TokenId, end: TokenId) -> Vec<String> {
        let (Some(start_index), Some(end_index)) = (self.token_index(start), self.token_index(end))
        else {
            return Vec::new();
        };
        let mut leftovers = Vec::new();
        for index in start_index..=end_index.min(self.tokens.len() - 1) {
            let Some(comments) = self.tokens[index].comments.as_ref() else {
                continue;
            };
            if index > start_index {
                let already_emitted = self.comments.leading_emitted(index);
                self.comments.mark_leading_emitted(
                    index,
                    comments.leading.len().saturating_sub(already_emitted),
                );
                leftovers.extend(
                    comments
                        .leading
                        .iter()
                        .skip(already_emitted)
                        .map(|comment| comment_text(&comment.value, comment.multi_line)),
                );
            }
            if self.comments.take_trailing(index)
                && let Some(comment) = &comments.trailing
            {
                leftovers.push(comment_text(&comment.value, comment.multi_line));
            }
        }
        leftovers
    }

    /// Comments at the end of a line: the first after a space, any further
    /// ones each on a line of their own (two `--` comments on one line would
    /// merge into one).
    fn end_of_line_comments(&self, texts: Vec<String>) -> Doc<'a> {
        let mut doc = self.nil();
        for (position, text) in texts.into_iter().enumerate() {
            let separator = if position == 0 { self.space() } else { self.hardline() };
            doc = doc.append(separator).append(self.comment(text));
        }
        doc
    }

    /// A comment's text.  It is given zero width so that comments never
    /// influence line-fitting decisions: a comment cannot be wrapped, and
    /// it always ends its line.
    fn comment(&self, text: String) -> Doc<'a> {
        // Not `arena.text`: that already wraps non-ASCII text in a
        // `RenderLen`, which must not be nested.
        let text = self.arena.alloc(pretty::Doc::OwnedText(text.into_boxed_str()));
        DocBuilder(self.arena, pretty::Doc::RenderLen(0, text).into())
    }

    /// ` comment` for the trailing comment of `id`, if not emitted yet.
    /// Only use where a line break follows anyway.
    #[must_use]
    pub fn trailing_comment(&self, id: TokenId) -> Doc<'a> {
        self.end_of_line_comments(self.take_trailing_comments(id, id))
    }

    /// The trailing comments of `start..=end`.  Only use where a line break
    /// follows anyway.
    #[must_use]
    pub fn trailing_comments_in_span(&self, start: TokenId, end: TokenId) -> Doc<'a> {
        self.end_of_line_comments(self.take_trailing_comments(start, end))
    }

    /// The trailing comment of `id` followed by a forced line break, or
    /// `otherwise` when there is none.  Use in the middle of a line.
    #[must_use]
    pub fn trailing_comment_or(&self, id: TokenId, otherwise: Doc<'a>) -> Doc<'a> {
        let texts = self.take_trailing_comments(id, id);
        if texts.is_empty() {
            otherwise
        } else {
            self.end_of_line_comments(texts).append(self.hardline())
        }
    }

    /// A structural keyword on its own line: comments in front of it go to
    /// the end of the block above (indented), then a line break, the
    /// keyword, and its trailing comment.
    #[must_use]
    pub fn break_keyword(&self, word: &'static str, token: Option<TokenId>) -> Doc<'a> {
        let Some(token) = token else {
            return self.hardline().append(self.keyword(word));
        };
        self.break_before(token)
            .append(self.keyword(word))
            .append(self.trailing_comment(token))
    }

    /// The line break in front of a token that starts a new line, preceded
    /// by its leading comments (at the end of the block above).
    #[must_use]
    pub fn break_before(&self, token: TokenId) -> Doc<'a> {
        self.inline_leading_comments(token)
            .append(self.nest(self.dangling_comments(token, self.previous_token(token))))
            .append(self.hardline())
    }

    /// `end <words> [name];` on its own line (see [`Self::break_keyword`]).
    #[must_use]
    pub fn end_clause(
        &self,
        end: Option<TokenId>,
        words: &[&'static str],
        name: Option<Doc<'a>>,
    ) -> Doc<'a> {
        let words = if words.is_empty() {
            self.nil()
        } else {
            self.space().append(self.keywords(words))
        };
        self.break_keyword("end", end)
            .append(words)
            .append(self.optional(name, |name| self.space().append(name)))
            .append(self.symbol(";"))
    }

    #[must_use]
    pub fn has_leading_comments(&self, id: TokenId) -> bool {
        self.token_index(id).is_some_and(|index| self.comments.has_leading(index))
    }

    /// Does `id` have leading comments that were not emitted yet?
    #[must_use]
    pub fn has_pending_leading_comments(&self, id: TokenId) -> bool {
        self.token(id)
            .and_then(|token| token.comments.as_ref())
            .zip(self.token_index(id))
            .is_some_and(|(comments, index)| {
                self.comments.leading_emitted(index) < comments.leading.len()
            })
    }

    #[must_use]
    pub fn has_trailing_comment(&self, id: TokenId) -> bool {
        self.token_index(id).is_some_and(|index| self.comments.has_trailing(index))
    }

    /// Does any token in `start..=end` carry any comment?
    #[must_use]
    pub fn has_comments_in_span(&self, start: TokenId, end: TokenId) -> bool {
        match (self.token_index(start), self.token_index(end)) {
            (Some(start), Some(end)) => self.comments.has_comments_in_range(start, end),
            _ => false,
        }
    }

    /// Was there a blank line between `previous` and `next` (counting
    /// `next`'s first leading comment as its start)?
    #[must_use]
    pub fn has_blank_line_between(&self, previous: TokenId, next: TokenId) -> bool {
        let (Some(previous), Some(next)) = (self.token(previous), self.token(next)) else {
            return false;
        };
        let next_line = next
            .comments
            .as_ref()
            .and_then(|comments| comments.leading.first())
            .map_or_else(|| next.pos.start().line, |comment| comment.range.start.line);
        next_line.saturating_sub(previous.pos.end().line) >= 2
    }

    /// A blank line (if the source had one between the nodes) followed by the
    /// leading comments of `start`.  The caller emits the line break that
    /// separates the two nodes.
    #[must_use]
    pub fn blank_line_and_comments(&self, previous_end: TokenId, start: TokenId) -> Doc<'a> {
        let blank_line = if self.has_blank_line_between(previous_end, start) {
            self.hardline()
        } else {
            self.nil()
        };
        blank_line.append(self.leading_comments(start))
    }

    /// Append the comments of `start..=end` that were not emitted yet (see
    /// [`Self::take_leftover_comments`]) to `doc`, the node's formatted text.
    /// When the node's last token had its comment printed already, `doc` ends
    /// in a comment, and the leftovers each go on a line of their own.
    #[must_use]
    pub fn attach_leftover_comments(&self, doc: Doc<'a>, start: TokenId, end: TokenId) -> Doc<'a> {
        let ends_in_comment =
            self.token_index(end).is_some_and(|index| self.comments.trailing_emitted(index));
        let (block_comments, line_comments): (Vec<String>, Vec<String>) = self
            .take_leftover_comments(start, end)
            .into_iter()
            .partition(|comment| comment.starts_with("/*"));
        // `vhdl_lang` only reads `--` comments as trailing; a `/* */` comment
        // at the end of a line becomes a leading comment of the next token.
        // So put block comments in front of the node right away.
        let doc = self
            .concat(block_comments.into_iter().map(|c| self.comment(c).append(self.hardline())))
            .append(doc);
        if ends_in_comment {
            doc.append(
                self.concat(
                    line_comments.into_iter().map(|c| self.hardline().append(self.comment(c))),
                ),
            )
        } else {
            doc.append(self.end_of_line_comments(line_comments))
        }
    }

    /// [`Self::attach_leftover_comments`] for `node`'s token span.
    pub fn with_leftover_comments<T: HasTokenSpan>(&self, node: &T, doc: Doc<'a>) -> Doc<'a> {
        self.attach_leftover_comments(doc, node.get_start_token(), node.get_end_token())
    }

    // -------------------------------------------------------------------------
    // Item lists (declarations, statements, context items)
    // -------------------------------------------------------------------------

    /// The comments inside a node that end up after it: all but its first
    /// token's leading comments.  From the second one on they are printed on
    /// lines of their own (see [`Self::take_leftover_comments`]), where the
    /// next pass sees them as leading comments of the following node.  So a
    /// node with two or more must end its alignment run, for idempotency.
    fn comment_count(&self, (start, end): (TokenId, TokenId)) -> usize {
        let (Some(start_index), Some(end_index)) = (self.token_index(start), self.token_index(end))
        else {
            return 0;
        };
        let inside: usize = self.tokens[start_index..=end_index.min(self.tokens.len() - 1)]
            .iter()
            .enumerate()
            .filter_map(|(offset, token)| Some((offset, token.comments.as_ref()?)))
            .map(|(offset, comments)| {
                let leading = if offset > 0 { comments.leading.len() } else { 0 };
                usize::from(comments.trailing.is_some()) + leading
            })
            .sum();
        // A list separator's comment is taken with its item.
        let separator = self.tokens.get(end_index + 1).is_some_and(|token| {
            matches!(kind_str(token.kind), ";" | ",")
                && token.comments.as_ref().is_some_and(|comments| comments.trailing.is_some())
        });
        inside + usize::from(separator)
    }

    /// Split `0..spans.len()` into runs of consecutive items with the same
    /// `Some` key and no blank line or comment between them; such a run is
    /// aligned in columns.  Items with key `None` form runs of one.
    pub fn alignment_runs<K: PartialEq>(
        &self,
        spans: &[(TokenId, TokenId)],
        keys: &[Option<K>],
    ) -> Vec<Range<usize>> {
        let mut runs = Vec::new();
        let mut run_start = 0;
        while run_start < spans.len() {
            let mut run_end = run_start + 1;
            if keys[run_start].is_some() {
                while run_end < spans.len()
                    && keys[run_end] == keys[run_start]
                    && !self.has_blank_line_between(spans[run_end - 1].1, spans[run_end].0)
                    && !self.has_leading_comments(spans[run_end].0)
                    && self.comment_count(spans[run_end - 1]) < 2
                {
                    run_end += 1;
                }
            }
            runs.push(run_start..run_end);
            run_start = run_end;
        }
        runs
    }

    /// Lay out a list of items one per line, preserving blank lines and
    /// comments between them.
    ///
    /// * `span` gives each item's `(start, end)` tokens.
    /// * `alignment_key` groups consecutive items for column alignment
    ///   (`None`: never).
    /// * `format_run` formats a run of items (one doc per item); a run of one
    ///   is the ordinary unaligned case.
    pub fn format_item_list<T, K, S, G, F>(
        &self,
        items: &[T],
        span: S,
        alignment_key: G,
        format_run: F,
    ) -> Doc<'a>
    where
        K: PartialEq,
        S: Fn(&T) -> (TokenId, TokenId),
        G: Fn(&T) -> Option<K>,
        F: Fn(&Self, &[T]) -> Vec<Doc<'a>>,
    {
        let spans: Vec<_> = items.iter().map(&span).collect();
        let keys: Vec<_> = items.iter().map(alignment_key).collect();
        let mut body = self.nil();
        for run in self.alignment_runs(&spans, &keys) {
            // Blank lines and comments in front of each item first, so they
            // are not claimed by the item's own formatting.
            let separations: Vec<Doc<'a>> = run
                .clone()
                .map(|index| match index {
                    0 => self.leading_comments(spans[0].0),
                    _ => self.blank_line_and_comments(spans[index - 1].1, spans[index].0),
                })
                .collect();
            let docs = format_run(self, &items[run.clone()]);
            for ((index, doc), separation) in run.zip(docs).zip(separations) {
                if index > 0 {
                    body = body.append(self.hardline());
                }
                let (start, end) = spans[index];
                body =
                    body.append(separation).append(self.attach_leftover_comments(doc, start, end));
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
        let mut previous_end: Option<TokenId> = None;
        for part in parts {
            let separation = match previous_end {
                Some(end) => self.hardline().append(self.blank_line_and_comments(end, part.start)),
                None => self.leading_comments(part.start),
            };
            let doc = self.attach_leftover_comments(part.doc, part.start, part.end);
            body = body.append(separation).append(doc);
            previous_end = Some(part.end);
        }
        self.indented(body)
    }

    // -------------------------------------------------------------------------
    // Separated lists (`a, b, c` / `x : t; y : u`)
    // -------------------------------------------------------------------------

    /// Does a list contain comments or blank lines (which force one item per
    /// line)?
    #[must_use]
    pub fn list_has_trivia(
        &self,
        spans: &[(TokenId, TokenId)],
        delimiters: Option<Delimiters>,
    ) -> bool {
        let Some((first, last)) = spans.first().zip(spans.last()) else {
            return false;
        };
        let (start, end) = delimiters.map_or((first.0, last.1), |d| (d.open, d.close));
        // Comments strictly inside: trailing comments up to (not on) the last
        // token, leading comments after (not on) the first token.
        let has_comments = match (self.token_index(start), self.token_index(end)) {
            (Some(start), Some(end)) if start < end => {
                self.comments.has_trailing_in_range(start, end - 1)
                    || self.comments.has_leading_in_range(start + 1, end)
            }
            _ => false,
        };
        has_comments
            || spans.windows(2).any(|pair| self.has_blank_line_between(pair[0].1, pair[1].0))
    }

    /// Lay out a separated list.  When the list contains comments or blank
    /// lines (or `layout` is `Break`) it is always one item per line, with
    /// comments and blank lines preserved; otherwise it is grouped so it
    /// stays on one line if it fits.
    ///
    /// `separator_tokens[i]` is the separator token after item `i` (if
    /// known).
    #[must_use]
    pub fn separated_list(
        &self,
        items: Vec<ListItem<'a>>,
        separator_tokens: &[TokenId],
        separator: &'static str,
        delimiters: Option<Delimiters>,
        layout: ListLayout,
    ) -> Doc<'a> {
        if items.is_empty() {
            return delimiters.map_or_else(|| self.nil(), |_| self.symbol("()"));
        }
        let spans: Vec<_> = items.iter().map(|item| (item.start, item.end)).collect();
        // Comments in front of `(` (`port map -- c` + newline + `(`) are
        // moved inside the list.
        let open_comments = delimiters.is_some_and(|d| self.has_pending_leading_comments(d.open));
        let has_trivia = open_comments || self.list_has_trivia(&spans, delimiters);

        if layout == ListLayout::Fit && !has_trivia {
            let inner = self.intersperse(
                items.into_iter().map(|item| item.doc),
                self.symbol(separator).append(self.line()),
            );
            return match delimiters {
                Some(_) => self
                    .symbol("(")
                    .append(self.nest(self.line_or_empty().append(inner)))
                    .append(self.line_or_empty())
                    .append(self.symbol(")"))
                    .group(),
                None => inner.align().group(),
            };
        }

        let count = items.len();
        let mut inner =
            self.optional(delimiters.filter(|_| open_comments), |d| self.leading_comments(d.open));
        let mut previous_end: Option<TokenId> = None;
        for (index, item) in items.into_iter().enumerate() {
            let is_last = index + 1 == count;
            if let Some(end) = previous_end {
                inner = inner.append(self.hardline());
                if self.has_blank_line_between(end, item.start) {
                    inner = inner.append(self.hardline());
                }
            }
            inner = inner.append(self.leading_comments(item.start));
            let doc = if is_last { item.doc } else { item.doc.append(self.symbol(separator)) };
            // Without a closing delimiter, whatever follows the last item
            // (`;`, `then`, ...) shares its line: leave its comments to the
            // enclosing construct.
            let doc = if is_last && delimiters.is_none() {
                doc
            } else {
                let separator_token = separator_tokens.get(index).copied().filter(|_| !is_last);
                self.attach_leftover_comments(doc, item.start, separator_token.unwrap_or(item.end))
            };
            inner = inner.append(doc);
            // Measured from the item, not the separator, matching
            // `alignment_runs` (the separator may start the next line:
            // `; next`).
            previous_end = Some(item.end);
        }

        match delimiters {
            Some(d) => {
                let open_comment = self.trailing_comment(d.open);
                // Not the `)`'s trailing comment: code may follow on its line.
                let close = self.break_before(d.close).append(self.symbol(")"));
                self.symbol("(").append(open_comment).append(self.indented(inner)).append(close)
            }
            None if count > 1 => inner.align(),
            None => inner,
        }
    }
}

// -----------------------------------------------------------------------------
// Keyword tables
// -----------------------------------------------------------------------------

#[must_use]
pub const fn mode_keyword(mode: Mode) -> &'static str {
    match mode {
        Mode::In => "in",
        Mode::Out => "out",
        Mode::InOut => "inout",
        Mode::Buffer => "buffer",
        Mode::Linkage => "linkage",
    }
}

#[must_use]
pub const fn operator_symbol(operator: Operator) -> &'static str {
    match operator {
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

/// The source text of a comment (from its fields: `vhdl_lang` does not export
/// the `Comment` type).
fn comment_text(value: &str, multi_line: bool) -> String {
    if multi_line { format!("/*{value}*/") } else { format!("--{value}") }
}
