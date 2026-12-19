use vhdl_lang::ast::token_range::WithTokenSpan;
use vhdl_lang::ast::{
    Allocator, Choice, ConditionalExpression, Direction, DiscreteRange, ElementAssociation,
    ElementResolution, Expression, Literal, Operator, PhysicalLiteral, QualifiedExpression, Range,
    ResolutionIndication, SubtypeConstraint, SubtypeIndication,
};
use vhdl_lang::{HasTokenSpan, TokenId};

use crate::fmt::{Delims, Doc, Formatter, ListItem, ListLayout};

impl<'a> Formatter<'a> {
    // -------------------------------------------------------------------------
    // Expressions
    // -------------------------------------------------------------------------

    /// ` <expr>` after an operator token such as `:=` or `=>` (the token in
    /// front of `expr`); see [`Self::after_token`].
    #[must_use]
    pub fn after_operator(&self, expr: &WithTokenSpan<Expression>) -> Doc<'a> {
        self.after_token(expr.get_start_token() - 1, || self.format_expression(expr.as_ref()))
    }

    /// A VHDL-2019 conditional expression (`a when c else b`), or a plain
    /// expression.
    #[must_use]
    pub fn format_conditional_expression(
        &self,
        expr: WithTokenSpan<&ConditionalExpression>,
    ) -> Doc<'a> {
        match expr.item {
            ConditionalExpression::Simple(e) => {
                self.format_expression(WithTokenSpan::new(e, expr.span))
            }
            ConditionalExpression::Conditional(conds) => self
                .format_conditionals(conds, &|f: &Self, e: &WithTokenSpan<Expression>| {
                    f.format_expression(e.as_ref())
                }),
        }
    }

    /// ` <doc>` after the operator token `op` (`<=`, `:=`, ...), where `doc`
    /// starts at the token after `op`.  A comment after the operator or in
    /// front of `doc` puts `doc` on its own, indented line.
    #[must_use]
    ///
    /// `doc` is built only after those comments are taken, so that nothing
    /// inside it claims them.
    pub fn after_token<F: FnOnce() -> Doc<'a>>(&self, op: TokenId, doc: F) -> Doc<'a> {
        let next = op + 1;
        if !self.has_trailing_comment(op) && !self.has_leading_comments(next) {
            return self.space().append(doc());
        }
        let comments = self
            .trailing_comment(op)
            .append(self.hardline())
            .append(self.leading_comments(next));
        self.nest(comments.append(doc()))
    }

    #[must_use]
    pub fn format_expression(&self, expr: WithTokenSpan<&Expression>) -> Doc<'a> {
        match expr.item {
            Expression::Binary(op, _, _) => {
                // A chain of the same operator (`a or b or c`) breaks
                // uniformly: all on one line, or one operand per line.
                let mut operands = Vec::new();
                let mut op_tokens = Vec::new();
                self.collect_binary_chain(op.item.item, expr, &mut operands, &mut op_tokens);
                let op_doc = self.kw(&op.item.item.to_string().to_lowercase());
                let mut operands = operands.into_iter();
                let first = operands.next();
                let first = first.map_or_else(|| self.nil(), |(doc, _)| doc);
                // The operator ends its line.  A comment after the left
                // operand or the operator goes after the operator; comments
                // on lines of their own (in front of the operator or the
                // right operand) go in front of the right operand.
                //
                // With just two operands, the right one stays on the
                // operator's line when it fits, even if the left one is
                // broken: `(a or b) = '0'`.
                let single = op_tokens.len() == 1;
                operands
                    .zip(op_tokens)
                    .fold(first, |doc, ((operand, start), tok)| {
                        let comments = self.take_trailing(tok - 1, tok);
                        let rest = self
                            .leading_comments(tok)
                            .append(self.leading_comments(start))
                            .append(operand);
                        let rest = if !comments.is_empty() {
                            self.comments_doc(comments).append(self.hardline()).append(rest)
                        } else if single {
                            self.line().append(rest).group()
                        } else {
                            self.line().append(rest)
                        };
                        doc.append(self.space()).append(op_doc.clone()).append(rest)
                    })
                    .align()
                    .group()
            }
            Expression::Unary(op, rhs) => {
                let op_doc = self.kw(&op.item.item.to_string().to_lowercase());
                let rhs_doc = self.format_expression((**rhs).as_ref());
                match op.item.item {
                    // These bind tightly: no space after the operator.
                    Operator::Minus | Operator::Plus | Operator::QueQue => op_doc.append(rhs_doc),
                    _ => op_doc.append(self.space()).append(rhs_doc),
                }
            }
            Expression::Aggregate(assocs) => {
                self.format_aggregate(assocs, expr.span.start_token, expr.span.end_token)
            }
            Expression::Qualified(qualified) => self.format_qualified_expression(qualified),
            Expression::Name(name) => self.format_name(name),
            Expression::Literal(literal) => self.format_literal(literal, expr.span.start_token),
            Expression::New(allocator) => {
                let inner = match &allocator.item {
                    Allocator::Qualified(q) => self.format_qualified_expression(q),
                    Allocator::Subtype(s) => self.format_subtype_indication(s),
                };
                self.kw("new").append(self.space()).append(inner)
            }
            Expression::Parenthesized(inner) => self
                .punct("(")
                .append(
                    self.trailing_then(expr.span.start_token, self.nil())
                        .append(self.leading_comments(inner.get_start_token()))
                        .append(self.format_conditional_expression((**inner).as_ref()))
                        .align(),
                )
                .append(self.punct(")")),
        }
    }

    /// Flatten a left-associative chain of `target` (`((a or b) or c)`) into
    /// operands `[a, b, c]` and the operator tokens between them.
    fn collect_binary_chain(
        &self,
        target: Operator,
        expr: WithTokenSpan<&Expression>,
        operands: &mut Vec<(Doc<'a>, TokenId)>,
        op_tokens: &mut Vec<TokenId>,
    ) {
        if let Expression::Binary(op, lhs, rhs) = expr.item
            && op.item.item == target
        {
            self.collect_binary_chain(target, (**lhs).as_ref(), operands, op_tokens);
            op_tokens.push(op.token);
            // The operator's comments come first (see `format_expression`).
            let doc = self.format_expression((**rhs).as_ref());
            operands.push((doc, rhs.get_start_token()));
            return;
        }
        let start = expr.span.start_token;
        operands.push((self.format_expression(expr), start));
    }

    fn format_aggregate(
        &self,
        assocs: &[WithTokenSpan<ElementAssociation>],
        open: TokenId,
        close: TokenId,
    ) -> Doc<'a> {
        let items = assocs
            .iter()
            .map(|a| ListItem {
                doc: self.format_element_association(a),
                start: a.get_start_token(),
                end: a.get_end_token(),
            })
            .collect();
        let seps: Vec<_> = assocs.iter().map(|a| a.get_end_token() + 1).collect();
        let delims =
            (self.is_kind(open, "(") && self.is_kind(close, ")")).then_some(Delims { open, close });
        let doc = self.separated_list(items, &seps, ",", delims, ListLayout::Fit);
        if delims.is_none() { self.parens(doc) } else { doc }
    }

    /// A literal, spelled as in the source (keeps `1.0`, `16#FF#`, `x"0F"`,
    /// `1_000`, ...).  `token` is the literal's first token.
    fn format_literal(&self, literal: &Literal, token: TokenId) -> Doc<'a> {
        let source = || self.source_text(token).map(|s| self.text(s));
        match literal {
            Literal::Null => self.kw("null"),
            Literal::Physical(phys) => self.format_physical_literal(token, phys),
            Literal::AbstractLiteral(al) => source().unwrap_or_else(|| self.text(al.to_string())),
            Literal::BitString(bs) => source().unwrap_or_else(|| self.text(bs.to_string())),
            Literal::Character(c) => {
                source().unwrap_or_else(|| self.text(format!("'{}'", *c as char)))
            }
            Literal::String(s) => source().unwrap_or_else(|| {
                let body: String = s.bytes.iter().map(|b| *b as char).collect();
                self.text(format!("\"{}\"", body.replace('"', "\"\"")))
            }),
        }
    }

    /// `<value> <unit>`; `token` is the value's token (if the value was
    /// written: a bare unit name is also a physical literal).
    pub fn format_physical_literal(&self, token: TokenId, phys: &PhysicalLiteral) -> Doc<'a> {
        let unit = self.ident(&phys.unit.item.item.name_utf8());
        if token == phys.unit.item.token {
            return unit;
        }
        let value = self
            .source_text(token)
            .map_or_else(|| self.text(phys.value.to_string()), |s| self.text(s));
        value.append(self.space()).append(unit)
    }

    pub fn format_qualified_expression(&self, expr: &QualifiedExpression) -> Doc<'a> {
        self.format_name(&expr.type_mark.item)
            .append(self.punct("'"))
            .append(self.format_expression(expr.expr.as_ref()))
    }

    pub fn format_element_association(&self, assoc: &WithTokenSpan<ElementAssociation>) -> Doc<'a> {
        match &assoc.item {
            ElementAssociation::Positional(expr) => self.format_expression(expr.as_ref()),
            ElementAssociation::Named(choices, expr) => self
                .format_choices(choices)
                .append(self.punct(" =>"))
                .append(self.after_operator(expr)),
        }
    }

    pub fn format_choice(&self, choice: &WithTokenSpan<Choice>) -> Doc<'a> {
        match &choice.item {
            Choice::Expression(expr) => {
                self.format_expression(WithTokenSpan::new(expr, choice.span))
            }
            Choice::DiscreteRange(range) => self.format_discrete_range(range),
            Choice::Others => self.kw("others"),
        }
    }

    /// `a | b | c`.
    /// `a | b | c`; when too long (or commented), one choice per line:
    ///
    /// ```vhdl
    /// when a |  -- comment
    ///      b |
    ///      c =>
    /// ```
    pub fn format_choices(&self, choices: &[WithTokenSpan<Choice>]) -> Doc<'a> {
        let mut doc = self.nil();
        for (i, choice) in choices.iter().enumerate() {
            if i > 0 {
                let bar = choice.get_start_token() - 1;
                let comments = self.take_trailing(bar - 1, bar);
                let after_bar = if comments.is_empty() {
                    self.line()
                } else {
                    self.comments_doc(comments).append(self.hardline())
                };
                doc = doc
                    .append(self.punct(" |"))
                    .append(after_bar)
                    .append(self.leading_comments(choice.get_start_token()));
            }
            doc = doc.append(self.format_choice(choice));
        }
        doc.align().group()
    }

    // -------------------------------------------------------------------------
    // Subtype indications and constraints
    // -------------------------------------------------------------------------

    pub fn format_subtype_indication(&self, indication: &SubtypeIndication) -> Doc<'a> {
        self.opt(indication.resolution.as_ref(), |r| {
            self.format_resolution_indication(r).append(self.space())
        })
        .append(self.format_name(&indication.type_mark.item))
        .append(self.opt(indication.constraint.as_ref(), |c| self.format_subtype_constraint(c)))
    }

    fn format_resolution_indication(&self, res: &ResolutionIndication) -> Doc<'a> {
        match res {
            ResolutionIndication::FunctionName(name) => self.format_name(&name.item),
            ResolutionIndication::Element(element) => match &element.item {
                ElementResolution::Array(inner) => {
                    self.parens(self.format_resolution_indication(inner))
                }
                ElementResolution::Record(record) => {
                    let items = record.iter().map(|elem| {
                        self.ident(&elem.ident.item.name_utf8())
                            .append(self.space())
                            .append(self.format_resolution_indication(&elem.resolution))
                    });
                    self.parens(self.intersperse(items, self.text(", ")))
                }
            },
        }
    }

    #[must_use]
    pub fn format_subtype_constraint(
        &self,
        constraint: &WithTokenSpan<SubtypeConstraint>,
    ) -> Doc<'a> {
        match &constraint.item {
            SubtypeConstraint::Range(range) => self
                .space()
                .append(self.kw("range"))
                .append(self.space())
                .append(self.format_range(range)),
            SubtypeConstraint::Array(ranges, element) => {
                // An empty index list is the VHDL-2008 `(open)` constraint.
                let ranges = if ranges.is_empty() {
                    self.kw("open")
                } else {
                    self.intersperse(
                        ranges.iter().map(|r| self.format_discrete_range(&r.item)),
                        self.text(", "),
                    )
                };
                self.parens(ranges)
                    .append(self.opt(element.as_ref(), |e| self.format_subtype_constraint(e)))
            }
            SubtypeConstraint::Record(elements) => {
                let items = elements.iter().map(|e| {
                    self.ident(&e.ident.item.name_utf8())
                        .append(self.format_subtype_constraint(&e.constraint))
                });
                self.parens(self.intersperse(items, self.text(", ")))
            }
        }
    }

    // -------------------------------------------------------------------------
    // Ranges
    // -------------------------------------------------------------------------

    #[must_use]
    pub fn format_range(&self, range: &Range) -> Doc<'a> {
        match range {
            Range::Range(constraint) => {
                let dir = match constraint.direction {
                    Direction::Ascending => "to",
                    Direction::Descending => "downto",
                };
                self.format_expression((*constraint.left_expr).as_ref())
                    .append(self.space())
                    .append(self.kw(dir))
                    .append(self.space())
                    .append(self.format_expression((*constraint.right_expr).as_ref()))
            }
            Range::Attribute(attr) => self.format_attribute_name(attr),
        }
    }

    pub fn format_discrete_range(&self, range: &DiscreteRange) -> Doc<'a> {
        match range {
            DiscreteRange::Discrete(type_mark, constraint) => {
                self.format_name(&type_mark.item).append(self.opt(constraint.as_ref(), |r| {
                    self.space()
                        .append(self.kw("range"))
                        .append(self.space())
                        .append(self.format_range(r))
                }))
            }
            DiscreteRange::Range(range) => self.format_range(range),
        }
    }
}
