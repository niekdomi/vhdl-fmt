use vhdl_lang::ast::token_range::WithTokenSpan;
use vhdl_lang::ast::{
    Allocator, Choice, ConditionalExpression, Direction, DiscreteRange, ElementAssociation,
    ElementResolution, Expression, Literal, Operator, PhysicalLiteral, QualifiedExpression, Range,
    ResolutionIndication, SubtypeConstraint, SubtypeIndication,
};
use vhdl_lang::{HasTokenSpan, TokenId};

use crate::fmt::{Delimiters, Doc, Formatter, ListItem, ListLayout, operator_symbol};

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
            ConditionalExpression::Simple(simple) => {
                self.format_expression(WithTokenSpan::new(simple, expr.span))
            }
            ConditionalExpression::Conditional(conditionals) => self.format_conditionals(
                conditionals,
                &|formatter: &Self, value: &WithTokenSpan<Expression>| {
                    formatter.format_expression(value.as_ref())
                },
            ),
        }
    }

    /// ` <doc>` after the operator token `operator` (`<=`, `:=`, ...), where
    /// `doc` starts at the token after it.  A comment after the operator or
    /// in front of `doc` puts `doc` on its own, indented line.
    ///
    /// `doc` is built only after those comments are taken, so that nothing
    /// inside it claims them.
    #[must_use]
    pub fn after_token<F: FnOnce() -> Doc<'a>>(&self, operator: TokenId, doc: F) -> Doc<'a> {
        let next = operator + 1;
        if !self.has_trailing_comment(operator) && !self.has_leading_comments(next) {
            return self.space().append(doc());
        }
        let comments = self
            .trailing_comment(operator)
            .append(self.hardline())
            .append(self.leading_comments(next));
        self.nest(comments.append(doc()))
    }

    #[must_use]
    pub fn format_expression(&self, expr: WithTokenSpan<&Expression>) -> Doc<'a> {
        match expr.item {
            Expression::Binary(operator, _, _) => {
                self.format_binary_chain(operator.item.item, expr)
            }
            Expression::Unary(operator, operand) => {
                let operator_doc = self.keyword(operator_symbol(operator.item.item));
                let operand_doc = self.format_expression((**operand).as_ref());
                match operator.item.item {
                    // These bind tightly: no space after the operator.
                    Operator::Minus | Operator::Plus | Operator::QueQue => {
                        operator_doc.append(operand_doc)
                    }
                    _ => operator_doc.append(self.space()).append(operand_doc),
                }
            }
            Expression::Aggregate(associations) => {
                self.format_aggregate(associations, expr.span.start_token, expr.span.end_token)
            }
            Expression::Qualified(qualified) => self.format_qualified_expression(qualified),
            Expression::Name(name) => self.format_name(name),
            Expression::Literal(literal) => self.format_literal(literal, expr.span.start_token),
            Expression::New(allocator) => {
                let allocated = match &allocator.item {
                    Allocator::Qualified(qualified) => self.format_qualified_expression(qualified),
                    Allocator::Subtype(subtype) => self.format_subtype_indication(subtype),
                };
                self.keyword("new").append(self.space()).append(allocated)
            }
            Expression::Parenthesized(inner) => self
                .symbol("(")
                .append(
                    self.trailing_comment_or(expr.span.start_token, self.nil())
                        .append(self.leading_comments(inner.get_start_token()))
                        .append(self.format_conditional_expression((**inner).as_ref()))
                        .align(),
                )
                .append(self.symbol(")")),
        }
    }

    /// A chain of the same binary operator (`a or b or c`).  It breaks
    /// uniformly: all on one line, or one operand per line.
    fn format_binary_chain(&self, operator: Operator, expr: WithTokenSpan<&Expression>) -> Doc<'a> {
        let mut operands = Vec::new();
        let mut operator_tokens = Vec::new();
        self.collect_binary_chain(operator, expr, &mut operands, &mut operator_tokens);
        let operator_doc = self.keyword(operator_symbol(operator));
        // With just two operands, the right one stays on the operator's line
        // when it fits, even if the left one is broken: `(a or b) = '0'`.
        let single_operator = operator_tokens.len() == 1;
        let mut operands = operands.into_iter();
        let first = operands.next().map_or_else(|| self.nil(), |(doc, _)| doc);
        // The operator ends its line.  A comment after the left operand or
        // the operator goes after the operator; comments on lines of their
        // own (in front of the operator or the right operand) go in front of
        // the right operand.
        operands
            .zip(operator_tokens)
            .fold(first, |doc, ((operand, operand_start), operator_token)| {
                let comments = self.take_trailing_comments(operator_token - 1, operator_token);
                let right = self
                    .leading_comments(operator_token)
                    .append(self.leading_comments(operand_start))
                    .append(operand);
                let right = if !comments.is_empty() {
                    self.end_of_line_comments(comments).append(self.hardline()).append(right)
                } else if single_operator {
                    self.line().append(right).group()
                } else {
                    self.line().append(right)
                };
                doc.append(self.space()).append(operator_doc.clone()).append(right)
            })
            .align()
            .group()
    }

    /// Flatten a left-associative chain of `target` (`((a or b) or c)`) into
    /// operands `[a, b, c]` (with their first tokens) and the operator tokens
    /// between them.
    fn collect_binary_chain(
        &self,
        target: Operator,
        expr: WithTokenSpan<&Expression>,
        operands: &mut Vec<(Doc<'a>, TokenId)>,
        operator_tokens: &mut Vec<TokenId>,
    ) {
        if let Expression::Binary(operator, left, right) = expr.item
            && operator.item.item == target
        {
            self.collect_binary_chain(target, (**left).as_ref(), operands, operator_tokens);
            operator_tokens.push(operator.token);
            operands.push((self.format_expression((**right).as_ref()), right.get_start_token()));
            return;
        }
        operands.push((self.format_expression(expr), expr.span.start_token));
    }

    fn format_aggregate(
        &self,
        associations: &[WithTokenSpan<ElementAssociation>],
        open: TokenId,
        close: TokenId,
    ) -> Doc<'a> {
        let items = associations
            .iter()
            .map(|association| {
                ListItem::for_node(association, self.format_element_association(association))
            })
            .collect();
        let separators: Vec<_> =
            associations.iter().map(|association| association.get_end_token() + 1).collect();
        let delimiters = (self.is_kind(open, "(") && self.is_kind(close, ")"))
            .then_some(Delimiters { open, close });
        let doc = self.separated_list(items, &separators, ",", delimiters, ListLayout::Fit);
        if delimiters.is_none() { self.parens(doc) } else { doc }
    }

    /// A literal, spelled as in the source (keeps `1.0`, `16#FF#`, `x"0F"`,
    /// `1_000`, ...).  `token` is the literal's first token.
    fn format_literal(&self, literal: &Literal, token: TokenId) -> Doc<'a> {
        let source = || self.source_text(token).map(|text| self.text(text));
        match literal {
            Literal::Null => self.keyword("null"),
            Literal::Physical(physical) => self.format_physical_literal(token, physical),
            Literal::AbstractLiteral(abstract_literal) => {
                source().unwrap_or_else(|| self.text(abstract_literal.to_string()))
            }
            Literal::BitString(bit_string) => {
                source().unwrap_or_else(|| self.text(bit_string.to_string()))
            }
            Literal::Character(character) => {
                source().unwrap_or_else(|| self.text(format!("'{}'", *character as char)))
            }
            Literal::String(string) => source().unwrap_or_else(|| {
                let body: String = string.bytes.iter().map(|byte| *byte as char).collect();
                self.text(format!("\"{}\"", body.replace('"', "\"\"")))
            }),
        }
    }

    /// `<value> <unit>`; `token` is the value's token (if the value was
    /// written: a bare unit name is also a physical literal).
    pub fn format_physical_literal(&self, token: TokenId, physical: &PhysicalLiteral) -> Doc<'a> {
        let unit = self.identifier(&physical.unit.item.item.name_utf8());
        if token == physical.unit.item.token {
            return unit;
        }
        let value = self
            .source_text(token)
            .map_or_else(|| self.text(physical.value.to_string()), |text| self.text(text));
        value.append(self.space()).append(unit)
    }

    pub fn format_qualified_expression(&self, expr: &QualifiedExpression) -> Doc<'a> {
        self.format_name(&expr.type_mark.item)
            .append(self.symbol("'"))
            .append(self.format_expression(expr.expr.as_ref()))
    }

    pub fn format_element_association(
        &self,
        association: &WithTokenSpan<ElementAssociation>,
    ) -> Doc<'a> {
        match &association.item {
            ElementAssociation::Positional(expr) => self.format_expression(expr.as_ref()),
            ElementAssociation::Named(choices, expr) => self
                .format_choices(choices)
                .append(self.symbol(" =>"))
                .append(self.after_operator(expr)),
        }
    }

    pub fn format_choice(&self, choice: &WithTokenSpan<Choice>) -> Doc<'a> {
        match &choice.item {
            Choice::Expression(expr) => {
                self.format_expression(WithTokenSpan::new(expr, choice.span))
            }
            Choice::DiscreteRange(range) => self.format_discrete_range(range),
            Choice::Others => self.keyword("others"),
        }
    }

    /// `a | b | c`; when too long (or commented), one choice per line:
    ///
    /// ```vhdl
    /// when a |  -- comment
    ///      b |
    ///      c =>
    /// ```
    pub fn format_choices(&self, choices: &[WithTokenSpan<Choice>]) -> Doc<'a> {
        let mut doc = self.nil();
        for (position, choice) in choices.iter().enumerate() {
            if position > 0 {
                let bar = choice.get_start_token() - 1;
                let comments = self.take_trailing_comments(bar - 1, bar);
                let after_bar = if comments.is_empty() {
                    self.line()
                } else {
                    self.end_of_line_comments(comments).append(self.hardline())
                };
                doc = doc
                    .append(self.symbol(" |"))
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
        self.optional(indication.resolution.as_ref(), |resolution| {
            self.format_resolution_indication(resolution).append(self.space())
        })
        .append(self.format_name(&indication.type_mark.item))
        .append(self.optional(indication.constraint.as_ref(), |constraint| {
            self.format_subtype_constraint(constraint)
        }))
    }

    fn format_resolution_indication(&self, resolution: &ResolutionIndication) -> Doc<'a> {
        match resolution {
            ResolutionIndication::FunctionName(name) => self.format_name(&name.item),
            ResolutionIndication::Element(element) => match &element.item {
                ElementResolution::Array(inner) => {
                    self.parens(self.format_resolution_indication(inner))
                }
                ElementResolution::Record(record) => {
                    let items = record.iter().map(|element| {
                        self.identifier(&element.ident.item.name_utf8())
                            .append(self.space())
                            .append(self.format_resolution_indication(&element.resolution))
                    });
                    self.parens(self.intersperse(items, self.symbol(", ")))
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
                .append(self.keyword("range"))
                .append(self.space())
                .append(self.format_range(range)),
            SubtypeConstraint::Array(ranges, element) => {
                // An empty index list is the VHDL-2008 `(open)` constraint.
                let ranges = if ranges.is_empty() {
                    self.keyword("open")
                } else {
                    self.intersperse(
                        ranges.iter().map(|range| self.format_discrete_range(&range.item)),
                        self.symbol(", "),
                    )
                };
                self.parens(ranges).append(
                    self.optional(element.as_ref(), |element| {
                        self.format_subtype_constraint(element)
                    }),
                )
            }
            SubtypeConstraint::Record(elements) => {
                let items = elements.iter().map(|element| {
                    self.identifier(&element.ident.item.name_utf8())
                        .append(self.format_subtype_constraint(&element.constraint))
                });
                self.parens(self.intersperse(items, self.symbol(", ")))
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
                let direction = match constraint.direction {
                    Direction::Ascending => "to",
                    Direction::Descending => "downto",
                };
                self.format_expression((*constraint.left_expr).as_ref())
                    .append(self.space())
                    .append(self.keyword(direction))
                    .append(self.space())
                    .append(self.format_expression((*constraint.right_expr).as_ref()))
            }
            Range::Attribute(attribute) => self.format_attribute_name(attribute),
        }
    }

    pub fn format_discrete_range(&self, range: &DiscreteRange) -> Doc<'a> {
        match range {
            DiscreteRange::Discrete(type_mark, constraint) => self
                .format_name(&type_mark.item)
                .append(self.optional(constraint.as_ref(), |range| {
                    self.space()
                        .append(self.keyword("range"))
                        .append(self.space())
                        .append(self.format_range(range))
                })),
            DiscreteRange::Range(range) => self.format_range(range),
        }
    }
}
