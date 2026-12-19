use vhdl_lang::ast::token_range::WithTokenSpan;
use vhdl_lang::ast::{
    AssertStatement, AssignmentRightHand, CaseStatement, Conditionals, DelayMechanism, Expression,
    ForceMode, IfStatement, IterationScheme, LabeledSequentialStatement, LoopStatement,
    SequentialStatement, Target, WaitStatement, Waveform, WaveformElement,
};
use vhdl_lang::{HasTokenSpan, TokenId};

use crate::fmt::{Doc, Formatter, ListItem, ListLayout};

/// Unlabeled simple assignments of the same kind are aligned on `<=` / `:=`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AssignmentKind {
    Signal,
    Variable,
}

impl<'a> Formatter<'a> {
    // -------------------------------------------------------------------------
    // Statement lists
    // -------------------------------------------------------------------------

    /// The statements of a block, indented on new lines (nothing if empty).
    pub fn format_sequential_statements(
        &self,
        statements: &[LabeledSequentialStatement],
    ) -> Doc<'a> {
        if statements.is_empty() {
            return self.nil();
        }
        self.indented(self.format_item_list(
            statements,
            |statement| (statement.get_start_token(), statement.get_end_token()),
            Self::assignment_kind,
            |formatter, run| match run {
                [single] => vec![formatter.format_labeled_sequential_statement(single)],
                _ => formatter.format_aligned_assignments(run),
            },
        ))
    }

    const fn assignment_kind(statement: &LabeledSequentialStatement) -> Option<AssignmentKind> {
        if statement.label.tree.is_some() {
            return None;
        }
        match &statement.statement.item {
            SequentialStatement::SignalAssignment(assignment)
                if matches!(assignment.rhs, AssignmentRightHand::Simple(_)) =>
            {
                Some(AssignmentKind::Signal)
            }
            SequentialStatement::VariableAssignment(assignment)
                if matches!(assignment.rhs, AssignmentRightHand::Simple(_)) =>
            {
                Some(AssignmentKind::Variable)
            }
            _ => None,
        }
    }

    /// A run of simple assignments of one kind, aligned on the operator.
    fn format_aligned_assignments(&self, run: &[LabeledSequentialStatement]) -> Vec<Doc<'a>> {
        let targets: Vec<_> = run
            .iter()
            .map(|statement| match &statement.statement.item {
                SequentialStatement::SignalAssignment(assignment) => {
                    self.format_target(&assignment.target)
                }
                SequentialStatement::VariableAssignment(assignment) => {
                    self.format_target(&assignment.target)
                }
                _ => self.nil(),
            })
            .map(|target| (self.doc_width(&target), target))
            .collect();
        let target_width = targets.iter().map(|(width, _)| *width).max().unwrap_or(0);
        run.iter()
            .zip(targets)
            .map(|(statement, (width, target))| {
                let target = target.append(self.pad(width, target_width));
                self.format_statement_with_target(&statement.statement, target)
            })
            .collect()
    }

    fn format_labeled_sequential_statement(
        &self,
        statement: &LabeledSequentialStatement,
    ) -> Doc<'a> {
        let label = statement.label.tree.as_ref().map(|label| label.item.name_utf8());
        self.optional(label.as_deref(), |label| self.identifier(label).append(self.symbol(": ")))
            .append(self.format_sequential_statement(&statement.statement, label.as_deref()))
    }

    fn format_sequential_statement(
        &self,
        statement: &WithTokenSpan<SequentialStatement>,
        label: Option<&str>,
    ) -> Doc<'a> {
        match &statement.item {
            SequentialStatement::Wait(wait) => self.format_wait_statement(wait),
            SequentialStatement::Assert(assert) => self
                .keyword("assert")
                .append(self.space())
                .append(self.format_assert(assert))
                .append(self.symbol(";")),
            SequentialStatement::Report(report) => self
                .keyword("report")
                .append(self.space())
                .append(self.format_expression(report.report.as_ref()))
                .append(self.format_severity(report.severity.as_ref()))
                .append(self.symbol(";")),
            SequentialStatement::VariableAssignment(assignment) => {
                self.format_statement_with_target(statement, self.format_target(&assignment.target))
            }
            SequentialStatement::SignalAssignment(assignment) => {
                self.format_statement_with_target(statement, self.format_target(&assignment.target))
            }
            SequentialStatement::SignalForceAssignment(assignment) => {
                self.format_statement_with_target(statement, self.format_target(&assignment.target))
            }
            SequentialStatement::SignalReleaseAssignment(release) => self
                .format_target(&release.target)
                .append(self.symbol(" <= "))
                .append(self.keyword("release"))
                .append(self.force_mode(release.force_mode.as_ref()))
                .append(self.symbol(";")),
            SequentialStatement::ProcedureCall(call) => {
                self.format_call_or_indexed(&call.item).append(self.symbol(";"))
            }
            SequentialStatement::If(if_statement) => {
                self.format_if_statement(if_statement, statement.get_end_token(), label)
            }
            SequentialStatement::Case(case) => self.format_case_statement(case, label),
            SequentialStatement::Loop(loop_statement) => {
                self.format_loop_statement(loop_statement, label)
            }
            SequentialStatement::Next(next) => self.format_loop_control(
                "next",
                next.loop_label.as_ref().map(|label| label.item.item.name_utf8()).as_deref(),
                next.condition.as_ref(),
            ),
            SequentialStatement::Exit(exit) => self.format_loop_control(
                "exit",
                exit.loop_label.as_ref().map(|label| label.item.item.name_utf8()).as_deref(),
                exit.condition.as_ref(),
            ),
            SequentialStatement::Return(return_statement) => self
                .keyword("return")
                .append(self.optional(return_statement.expression.as_ref(), |value| {
                    self.space().append(self.format_expression(value.as_ref()))
                }))
                .append(self.symbol(";")),
            SequentialStatement::Null => self.keyword("null").append(self.symbol(";")),
        }
    }

    /// Variable / signal / force assignment with an already formatted
    /// (possibly padded) target.
    fn format_statement_with_target(
        &self,
        statement: &WithTokenSpan<SequentialStatement>,
        target: Doc<'a>,
    ) -> Doc<'a> {
        let format_expression = |formatter: &Self, value: &WithTokenSpan<Expression>| {
            formatter.format_expression(value.as_ref())
        };
        match &statement.item {
            SequentialStatement::VariableAssignment(assignment) => {
                let operator = (self.symbol(":="), assignment.target.get_end_token() + 1);
                self.format_assignment(target, operator, &assignment.rhs, format_expression)
            }
            SequentialStatement::SignalAssignment(assignment) => {
                let operator = self.symbol("<=").append(
                    self.optional(assignment.delay_mechanism.as_ref(), |delay| {
                        self.space().append(self.format_delay_mechanism(delay))
                    }),
                );
                let operator = (operator, assignment.target.get_end_token() + 1);
                self.format_assignment(target, operator, &assignment.rhs, Self::format_waveform)
            }
            SequentialStatement::SignalForceAssignment(assignment) => {
                let operator = self
                    .symbol("<= ")
                    .append(self.keyword("force"))
                    .append(self.force_mode(assignment.force_mode.as_ref()));
                let operator = (operator, assignment.target.get_end_token() + 1);
                self.format_assignment(target, operator, &assignment.rhs, format_expression)
            }
            _ => self.nil(),
        }
    }

    fn force_mode(&self, mode: Option<&ForceMode>) -> Doc<'a> {
        self.optional(mode, |mode| {
            self.space().append(self.keyword(match mode {
                ForceMode::In => "in",
                ForceMode::Out => "out",
            }))
        })
    }

    // -------------------------------------------------------------------------
    // Assignments (shared with concurrent signal assignments)
    // -------------------------------------------------------------------------

    /// `target operator rhs;`, or `with e select target operator
    /// alternatives;` for a selected right-hand side.  `operator_token` is
    /// the operator's (first) token.
    pub fn format_assignment<T, F>(
        &self,
        target: Doc<'a>,
        (operator, operator_token): (Doc<'a>, TokenId),
        rhs: &AssignmentRightHand<T>,
        format_value: F,
    ) -> Doc<'a>
    where
        F: Fn(&Self, &T) -> Doc<'a>,
    {
        let doc = match rhs {
            AssignmentRightHand::Simple(value) => target
                .append(self.space())
                .append(operator)
                .append(self.after_token(operator_token, || format_value(self, value))),
            AssignmentRightHand::Conditional(conditionals) => target
                .append(self.space())
                .append(operator)
                .append(self.after_token(operator_token, || {
                    self.format_conditionals(conditionals, &format_value)
                })),
            AssignmentRightHand::Selected(selection) => {
                let items: Vec<ListItem<'a>> = selection
                    .alternatives
                    .iter()
                    .map(|alternative| {
                        let doc = format_value(self, &alternative.item)
                            .append(self.space())
                            .append(self.keyword("when"))
                            .append(self.space())
                            .append(self.format_choices(&alternative.choices));
                        ListItem::for_node(alternative, doc)
                    })
                    .collect();
                let separators: Vec<_> = selection
                    .alternatives
                    .iter()
                    .map(|alternative| alternative.get_end_token() + 1)
                    .collect();
                let alternatives =
                    self.separated_list(items, &separators, ",", None, ListLayout::Break);
                // Comments between `select` and the first alternative go to
                // the end of the `with` line.
                let select_token = selection.expression.get_end_token() + 1;
                let header_end = selection
                    .alternatives
                    .first()
                    .map_or(select_token, |alternative| alternative.get_start_token() - 1);
                self.keyword("with")
                    .append(self.space())
                    .append(self.format_expression(selection.expression.as_ref()))
                    .append(self.space())
                    .append(self.keyword("select"))
                    .append(if selection.is_matching { self.symbol("?") } else { self.nil() })
                    .append(self.space())
                    .append(target)
                    .append(self.space())
                    .append(operator)
                    .append(self.trailing_comments_in_span(select_token, header_end))
                    .append(self.indented(alternatives))
            }
        };
        doc.append(self.symbol(";"))
    }

    /// `a when c1 else b when c2 else c`, aligned under the first value when
    /// it does not fit on one line.
    pub fn format_conditionals<T, F>(
        &self,
        conditionals: &Conditionals<T>,
        format_value: &F,
    ) -> Doc<'a>
    where
        F: Fn(&Self, &T) -> Doc<'a>,
    {
        // `a when c else b`: `b` stays on the `else` line when it fits, even
        // if the condition is broken.
        if let ([conditional], Some((else_value, _))) =
            (conditionals.conditionals.as_slice(), &conditionals.else_item)
        {
            let else_token = conditional.condition.get_end_token() + 1;
            if !self.has_trailing_comment(else_token) {
                return format_value(self, &conditional.item)
                    .append(self.space())
                    .append(self.keyword("when"))
                    .append(self.space())
                    .append(self.format_expression(conditional.condition.as_ref()))
                    .append(self.space())
                    .append(self.keyword("else"))
                    .append(self.line().append(format_value(self, else_value)).group())
                    .align();
            }
        }
        let count = conditionals.conditionals.len();
        let mut doc = self.nil();
        for (position, conditional) in conditionals.conditionals.iter().enumerate() {
            doc = doc
                .append(format_value(self, &conditional.item))
                .append(self.space())
                .append(self.keyword("when"))
                .append(self.space())
                .append(self.format_expression(conditional.condition.as_ref()));
            if position + 1 < count || conditionals.else_item.is_some() {
                let else_token = conditional.condition.get_end_token() + 1;
                doc = doc
                    .append(self.space())
                    .append(self.keyword("else"))
                    .append(self.trailing_comment_or(else_token, self.line()));
            }
        }
        if let Some((else_value, _)) = &conditionals.else_item {
            doc = doc.append(format_value(self, else_value));
        }
        doc.align().group()
    }

    pub fn format_target(&self, target: &WithTokenSpan<Target>) -> Doc<'a> {
        match &target.item {
            Target::Name(name) => self.format_name(name),
            Target::Aggregate(associations) => {
                let items = associations
                    .iter()
                    .map(|association| self.format_element_association(association));
                self.parens(self.intersperse(items, self.symbol(", ")))
            }
        }
    }

    pub fn format_delay_mechanism(&self, delay: &WithTokenSpan<DelayMechanism>) -> Doc<'a> {
        match &delay.item {
            DelayMechanism::Transport => self.keyword("transport"),
            DelayMechanism::Inertial { reject: None } => self.keyword("inertial"),
            DelayMechanism::Inertial {
                reject: Some(reject),
            } => self
                .keyword("reject")
                .append(self.space())
                .append(self.format_expression(reject.as_ref()))
                .append(self.space())
                .append(self.keyword("inertial")),
        }
    }

    #[must_use]
    pub fn format_waveform(&self, waveform: &Waveform) -> Doc<'a> {
        let Waveform::Elements(elements) = waveform else {
            return self.keyword("unaffected");
        };
        let items = elements
            .iter()
            .map(|element| ListItem::for_node(element, self.format_waveform_element(element)))
            .collect();
        let separators: Vec<TokenId> =
            elements.iter().map(|element| element.get_end_token() + 1).collect();
        self.separated_list(items, &separators, ",", None, ListLayout::Fit)
    }

    fn format_waveform_element(&self, element: &WaveformElement) -> Doc<'a> {
        self.format_expression(element.value.as_ref()).append(self.optional(
            element.after.as_ref(),
            |after| {
                self.space()
                    .append(self.keyword("after"))
                    .append(self.space())
                    .append(self.format_expression(after.as_ref()))
            },
        ))
    }

    // -------------------------------------------------------------------------
    // Wait / assert / report / next / exit
    // -------------------------------------------------------------------------

    fn format_wait_statement(&self, statement: &WaitStatement) -> Doc<'a> {
        let clause = |keyword: &'static str, doc: Doc<'a>| {
            self.space().append(self.keyword(keyword)).append(self.space()).append(doc)
        };
        self.keyword("wait")
            .append(self.optional(statement.sensitivity_clause.as_ref(), |names| {
                clause("on", self.format_name_list(names))
            }))
            .append(self.optional(statement.condition_clause.as_ref(), |condition| {
                clause("until", self.format_expression(condition.as_ref()))
            }))
            .append(self.optional(statement.timeout_clause.as_ref(), |timeout| {
                clause("for", self.format_expression(timeout.as_ref()))
            }))
            .append(self.symbol(";"))
    }

    /// `condition [report expr] [severity expr]`.
    pub fn format_assert(&self, statement: &AssertStatement) -> Doc<'a> {
        self.format_expression(statement.condition.as_ref())
            .append(self.optional(statement.report.as_ref(), |report| {
                self.space()
                    .append(self.keyword("report"))
                    .append(self.space())
                    .append(self.format_expression(report.as_ref()))
            }))
            .append(self.format_severity(statement.severity.as_ref()))
    }

    fn format_severity(&self, severity: Option<&WithTokenSpan<Expression>>) -> Doc<'a> {
        self.optional(severity, |severity| {
            self.space()
                .append(self.keyword("severity"))
                .append(self.space())
                .append(self.format_expression(severity.as_ref()))
        })
    }

    /// `next` / `exit` `[label] [when condition];`.
    fn format_loop_control(
        &self,
        keyword: &'static str,
        label: Option<&str>,
        condition: Option<&WithTokenSpan<Expression>>,
    ) -> Doc<'a> {
        self.keyword(keyword)
            .append(self.end_label(label))
            .append(self.optional(condition, |condition| {
                self.space()
                    .append(self.keyword("when"))
                    .append(self.space())
                    .append(self.format_expression(condition.as_ref()))
            }))
            .append(self.symbol(";"))
    }

    // -------------------------------------------------------------------------
    // If statement
    // -------------------------------------------------------------------------

    /// ```text
    /// if <cond> then          if (a = '1') and
    ///     ...                    (b = '1')
    /// end if;                 then
    ///                             ...
    /// ```
    /// A condition that does not fit breaks at its operators (aligned to the
    /// first operand) and `then` moves to its own line.
    fn format_if_statement(
        &self,
        statement: &IfStatement,
        last_token: TokenId,
        label: Option<&str>,
    ) -> Doc<'a> {
        let mut doc = self.nil();
        for (position, conditional) in statement.conds.conditionals.iter().enumerate() {
            let condition_start = conditional.condition.get_start_token();
            let then_token = conditional.condition.get_end_token() + 1;
            let head = if position == 0 {
                self.keyword("if")
            } else {
                self.break_keyword("elsif", self.previous_token(condition_start))
            };
            let condition_then = self
                .format_expression(conditional.condition.as_ref())
                .align()
                .group()
                .append(self.line())
                .append(self.keyword("then"))
                .group();
            doc = doc
                .append(head)
                .append(self.space())
                .append(condition_then)
                // Also a comment after the condition (`then` on the next
                // line).
                .append(self.trailing_comments_in_span(then_token - 1, then_token))
                .append(self.format_sequential_statements(&conditional.item));
        }
        if let Some((statements, else_token)) = &statement.conds.else_item {
            doc = doc
                .append(self.break_keyword("else", Some(*else_token)))
                .append(self.format_sequential_statements(statements));
        }
        doc.append(self.end_clause(
            self.rfind_kind(last_token, "end", 5),
            &["if"],
            label.map(|label| self.identifier(label)),
        ))
    }

    // -------------------------------------------------------------------------
    // Case statement
    // -------------------------------------------------------------------------

    fn format_case_statement(&self, statement: &CaseStatement, label: Option<&str>) -> Doc<'a> {
        let matching = || if statement.is_matching { self.symbol("?") } else { self.nil() };

        // `when <choices> =>`, with `=>` aligned when every alternative is a
        // single statement that goes on the same line.
        let rows: Vec<_> = statement
            .alternatives
            .iter()
            .map(|alternative| {
                let choices = self.format_choices(&alternative.choices);
                let choices_width = self.doc_width(&choices);
                // Long or commented choice lists go on lines of their own.
                let simple_choices = alternative
                    .choices
                    .first()
                    .zip(alternative.choices.last())
                    .is_some_and(|(first, last)| {
                        !self
                            .has_comments_in_span(first.get_start_token(), last.get_end_token() + 1)
                    })
                    && choices_width <= self.config.line_length / 2;
                let one_liner = alternative.item.len() == 1
                    && simple_choices
                    && !self.has_leading_comments(alternative.item[0].get_start_token());
                (choices_width, choices, alternative, one_liner)
            })
            .collect();
        let all_one_liners = rows.iter().all(|row| row.3);
        let choices_column =
            if all_one_liners { rows.iter().map(|row| row.0).max().unwrap_or(0) } else { 0 };

        let alternatives: Vec<ListItem<'a>> = rows
            .into_iter()
            .map(|(choices_width, choices, alternative, one_liner)| {
                let arrow = alternative.choices.last().map(|choice| choice.get_end_token() + 1);
                let head = self
                    .keyword("when")
                    .append(self.space())
                    .append(choices)
                    .append(self.pad(choices_width, choices_column))
                    .append(self.symbol(" =>"));
                let arrow_comment = arrow.is_some_and(|token| self.has_trailing_comment(token));
                let doc = if one_liner && !arrow_comment {
                    let body = &alternative.item[0];
                    self.with_leftover_comments(
                        body,
                        head.append(self.nest(
                            self.line().append(self.format_labeled_sequential_statement(body)),
                        ))
                        .group(),
                    )
                } else {
                    head.append(self.optional(arrow, |token| self.trailing_comment(token)))
                        .append(self.format_sequential_statements(&alternative.item))
                };
                ListItem {
                    doc,
                    start: self.when_token(alternative.get_start_token()),
                    end: alternative.get_end_token(),
                }
            })
            .collect();

        let is_token = statement.expression.get_end_token() + 1;
        self.keyword("case")
            .append(matching())
            .append(self.space())
            .append(self.format_expression(statement.expression.as_ref()))
            .append(self.space())
            .append(self.keyword("is"))
            .append(self.trailing_comment(is_token))
            .append(self.block_sections(alternatives))
            .append(
                self.break_keyword("end", Some(statement.end_token))
                    .append(self.space())
                    .append(self.keyword("case"))
                    .append(matching())
                    .append(self.end_label(label))
                    .append(self.symbol(";")),
            )
    }

    // -------------------------------------------------------------------------
    // Loop statement
    // -------------------------------------------------------------------------

    fn format_loop_statement(&self, statement: &LoopStatement, label: Option<&str>) -> Doc<'a> {
        let scheme = self.optional(statement.iteration_scheme.as_ref(), |scheme| {
            match scheme {
                IterationScheme::While(condition) => self
                    .keyword("while")
                    .append(self.space())
                    .append(self.format_expression(condition.as_ref())),
                IterationScheme::For(index, range) => self
                    .keyword("for")
                    .append(self.space())
                    .append(self.declared_identifier(index))
                    .append(self.space())
                    .append(self.keyword("in"))
                    .append(self.space())
                    .append(self.format_discrete_range(range)),
            }
            .append(self.space())
        });
        scheme
            .append(self.keyword("loop"))
            .append(self.trailing_comment(statement.loop_token))
            .append(self.format_sequential_statements(&statement.statements))
            .append(self.end_clause(
                Some(statement.end_token),
                &["loop"],
                label.map(|label| self.identifier(label)),
            ))
    }
}
