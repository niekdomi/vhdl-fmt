use std::cell::Cell;

use vhdl_lang::{Token, TokenAccess, TokenId};

/// Per-token comment flags plus emission tracking.
///
/// Built in a single pass before formatting begins so that look-ahead queries
/// such as "does this span contain any comments?" are cheap.  The emission
/// state lives in `Cell`s so it can be updated through `&self` while docs are
/// being built.
pub struct CommentTracker {
    /// Token index → has a trailing comment.
    has_trailing: Vec<bool>,
    /// Token index → has leading comment(s).
    has_leading: Vec<bool>,
    /// Token index → trailing comment already emitted.
    trailing_emitted: Vec<Cell<bool>>,
    /// Token index → number of leading comments already emitted.
    leading_emitted: Vec<Cell<usize>>,
}

impl CommentTracker {
    /// Build the tracker for one design unit's tokens.
    #[must_use]
    pub fn new(tokens: &[Token]) -> Self {
        let has_trailing = tokens
            .iter()
            .map(|token| token.comments.as_ref().is_some_and(|c| c.trailing.is_some()))
            .collect();
        let has_leading = tokens
            .iter()
            .map(|token| token.comments.as_ref().is_some_and(|c| !c.leading.is_empty()))
            .collect();
        Self {
            has_trailing,
            has_leading,
            trailing_emitted: vec![Cell::new(false); tokens.len()],
            leading_emitted: vec![Cell::new(0); tokens.len()],
        }
    }

    /// Resolve a `TokenId` to its index in `tokens`.
    ///
    /// `TokenId`'s index is private in `vhdl_lang`, so derive it from the
    /// address of the token inside the slice.
    #[must_use]
    pub fn index_of(tokens: &[Token], id: TokenId) -> Option<usize> {
        let token = tokens.get_token(id)?;
        let byte_offset = std::ptr::from_ref(token) as usize - tokens.as_ptr() as usize;
        Some(byte_offset / std::mem::size_of::<Token>())
    }

    #[must_use]
    pub fn has_trailing(&self, token_index: usize) -> bool {
        self.has_trailing.get(token_index).copied().unwrap_or(false)
    }

    #[must_use]
    pub fn has_leading(&self, token_index: usize) -> bool {
        self.has_leading.get(token_index).copied().unwrap_or(false)
    }

    /// Does any token in `start..=end` carry a trailing comment?
    #[must_use]
    pub fn has_trailing_in_range(&self, start: usize, end: usize) -> bool {
        (start..=end).any(|index| self.has_trailing(index))
    }

    /// Does any token in `start..=end` carry a leading comment?
    #[must_use]
    pub fn has_leading_in_range(&self, start: usize, end: usize) -> bool {
        (start..=end).any(|index| self.has_leading(index))
    }

    /// Does any token in `start..=end` carry any comment?
    #[must_use]
    pub fn has_comments_in_range(&self, start: usize, end: usize) -> bool {
        (start..=end).any(|index| self.has_trailing(index) || self.has_leading(index))
    }

    /// Mark the trailing comment of a token as emitted.  Returns `true` when
    /// it had not been emitted before (i.e. the caller should emit it now).
    #[must_use]
    pub fn take_trailing(&self, token_index: usize) -> bool {
        self.trailing_emitted
            .get(token_index)
            .is_some_and(|emitted| !emitted.replace(true))
    }

    /// Was the trailing comment of a token (if any) emitted already?
    pub fn trailing_emitted(&self, token_index: usize) -> bool {
        self.has_trailing(token_index)
            && self.trailing_emitted.get(token_index).is_some_and(Cell::get)
    }

    /// Number of leading comments of a token that were already emitted.
    pub fn leading_emitted(&self, token_index: usize) -> usize {
        self.leading_emitted.get(token_index).map_or(0, Cell::get)
    }

    /// Record that `count` more leading comments of a token were emitted.
    pub fn mark_leading_emitted(&self, token_index: usize, count: usize) {
        if let Some(emitted) = self.leading_emitted.get(token_index) {
            emitted.set(emitted.get() + count);
        }
    }
}
