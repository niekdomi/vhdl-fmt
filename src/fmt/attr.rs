use std::cell::Cell;

use vhdl_lang::{Token, TokenAccess, TokenId};

/// Pre-computed per-token comment attributes plus emission tracking.
///
/// Built in a single pass before formatting begins so that look-ahead queries
/// such as "does this span contain any comments?" are cheap.  The emission
/// state lives in `Cell`s so it can be updated through `&self` while docs are
/// being built.
pub struct CommentTracker {
    /// Token index → has a trailing comment.
    trailing: Vec<bool>,
    /// Token index → has leading comment(s).
    leading: Vec<bool>,
    /// Token index → trailing comment already emitted.
    emitted_trailing: Vec<Cell<bool>>,
    /// Token index → number of leading comments already emitted.
    emitted_leading: Vec<Cell<usize>>,
}

impl CommentTracker {
    /// Build the store from one design unit's tokens.
    #[must_use]
    pub fn new(tokens: &[Token]) -> Self {
        let trailing = tokens
            .iter()
            .map(|t| t.comments.as_ref().is_some_and(|c| c.trailing.is_some()))
            .collect();
        let leading = tokens
            .iter()
            .map(|t| t.comments.as_ref().is_some_and(|c| !c.leading.is_empty()))
            .collect();
        Self {
            trailing,
            leading,
            emitted_trailing: vec![Cell::new(false); tokens.len()],
            emitted_leading: vec![Cell::new(0); tokens.len()],
        }
    }

    /// Resolve a `TokenId` to its index in `tokens`.
    ///
    /// `TokenId`'s index is private in `vhdl_lang`, so derive it from the
    /// address of the token inside the slice.
    #[must_use]
    pub fn index_of(tokens: &[Token], id: TokenId) -> Option<usize> {
        let token = tokens.get_token(id)?;
        let offset = std::ptr::from_ref(token) as usize - tokens.as_ptr() as usize;
        Some(offset / std::mem::size_of::<Token>())
    }

    #[must_use]
    pub fn has_trailing(&self, idx: usize) -> bool {
        self.trailing.get(idx).copied().unwrap_or(false)
    }

    #[must_use]
    pub fn has_leading(&self, idx: usize) -> bool {
        self.leading.get(idx).copied().unwrap_or(false)
    }

    /// Does any token in `start..=end` carry a trailing comment?
    #[must_use]
    pub fn has_trailing_in_range(&self, start: usize, end: usize) -> bool {
        (start..=end).any(|i| self.has_trailing(i))
    }

    /// Does any token in `start..=end` carry a leading comment?
    #[must_use]
    pub fn has_leading_in_range(&self, start: usize, end: usize) -> bool {
        (start..=end).any(|i| self.has_leading(i))
    }

    /// Does any token in `start..=end` carry any comment?
    #[must_use]
    pub fn has_comments_in_range(&self, start: usize, end: usize) -> bool {
        (start..=end).any(|i| self.has_trailing(i) || self.has_leading(i))
    }

    /// Mark the trailing comment at `idx` as emitted.  Returns `true` when it
    /// had not been emitted before (i.e. the caller should emit it now).
    #[must_use]
    pub fn take_trailing(&self, idx: usize) -> bool {
        self.emitted_trailing.get(idx).is_some_and(|cell| !cell.replace(true))
    }

    /// Was the trailing comment at `idx` (if any) emitted already?
    pub fn trailing_emitted(&self, idx: usize) -> bool {
        self.trailing.get(idx).copied().unwrap_or(false)
            && self.emitted_trailing.get(idx).is_some_and(Cell::get)
    }

    /// Number of leading comments of `idx` that were already emitted.
    pub fn leading_emitted(&self, idx: usize) -> usize {
        self.emitted_leading.get(idx).map_or(0, Cell::get)
    }

    /// Record that `n` more leading comments of `idx` were emitted.
    pub fn advance_leading(&self, idx: usize, n: usize) {
        if let Some(cell) = self.emitted_leading.get(idx) {
            cell.set(cell.get() + n);
        }
    }
}
