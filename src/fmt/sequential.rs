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
enum AssignKind {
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
            |s| (s.get_start_token(), s.get_end_token()),
            Self::assign_kind,
            |f, run| match run {
                [single] => vec![f.format_labeled_sequential_statement(single)],
                _ => f.format_aligned_assignments(run),
            },
        ))
    }

    const fn assign_kind(stmt: &LabeledSequentialStatement) -> Option<AssignKind> {
        if stmt.label.tree.is_some() {
            return None;
        }
        match &stmt.statement.item {
            SequentialStatement::SignalAssignment(a)
                if matches!(a.rhs, AssignmentRightHand::Simple(_)) =>
            {
                Some(AssignKind::Signal)
            }
            SequentialStatement::VariableAssignment(a)
                if matches!(a.rhs, AssignmentRightHand::Simple(_)) =>
            {
                Some(AssignKind::Variable)
            }
            _ => None,
        }
    }

    /// A run of simple assignments of one kind, aligned on the operator.
    fn format_aligned_assignments(&self, run: &[LabeledSequentialStatement]) -> Vec<Doc<'a>> {
        let targets: Vec<_> = run
            .iter()
            .map(|s| match &s.statement.item {
                SequentialStatement::SignalAssignment(a) => self.format_target(&a.target),
                SequentialStatement::VariableAssignment(a) => self.format_target(&a.target),
                _ => self.nil(),
            })
            .map(|t| (self.doc_width(&t), t))
            .collect();
        let max = targets.iter().map(|t| t.0).max().unwrap_or(0);
        run.iter()
            .zip(targets)
            .map(|(s, (w, target))| {
                self.format_statement_with_target(&s.statement, target.append(self.pad(w, max)))
            })
            .collect()
    }

    fn format_labeled_sequential_statement(&self, stmt: &LabeledSequentialStatement) -> Doc<'a> {
        let label = stmt.label.tree.as_ref().map(|l| l.item.name_utf8());
        self.opt(label.as_deref(), |l| self.ident(l).append(self.punct(": ")))
            .append(self.format_sequential_statement(&stmt.statement, label.as_deref()))
    }

    fn format_sequential_statement(
        &self,
        stmt: &WithTokenSpan<SequentialStatement>,
        label: Option<&str>,
    ) -> Doc<'a> {
        match &stmt.item {
            SequentialStatement::Wait(w) => self.format_wait_statement(w),
            SequentialStatement::Assert(a) => self
                .kw("assert")
                .append(self.space())
                .append(self.format_assert(a))
                .append(self.punct(";")),
            SequentialStatement::Report(r) => self
                .kw("report")
                .append(self.space())
                .append(self.format_expression(r.report.as_ref()))
                .append(self.format_severity(r.severity.as_ref()))
                .append(self.punct(";")),
            SequentialStatement::VariableAssignment(a) => {
                self.format_statement_with_target(stmt, self.format_target(&a.target))
            }
            SequentialStatement::SignalAssignment(a) => {
                self.format_statement_with_target(stmt, self.format_target(&a.target))
            }
            SequentialStatement::SignalForceAssignment(a) => {
                self.format_statement_with_target(stmt, self.format_target(&a.target))
            }
            SequentialStatement::SignalReleaseAssignment(a) => self
                .format_target(&a.target)
                .append(self.punct(" <= "))
                .append(self.kw("release"))
                .append(self.force_mode(a.force_mode.as_ref()))
                .append(self.punct(";")),
            SequentialStatement::ProcedureCall(call) => {
                self.format_call_or_indexed(&call.item).append(self.punct(";"))
            }
            SequentialStatement::If(s) => self.format_if_statement(s, stmt.get_end_token(), label),
            SequentialStatement::Case(s) => self.format_case_statement(s, label),
            SequentialStatement::Loop(s) => self.format_loop_statement(s, label),
            SequentialStatement::Next(s) => self.format_loop_control(
                "next",
                s.loop_label.as_ref().map(|l| l.item.item.name_utf8()).as_deref(),
                s.condition.as_ref(),
            ),
            SequentialStatement::Exit(s) => self.format_loop_control(
                "exit",
                s.loop_label.as_ref().map(|l| l.item.item.name_utf8()).as_deref(),
                s.condition.as_ref(),
            ),
            SequentialStatement::Return(r) => self
                .kw("return")
                .append(self.opt(r.expression.as_ref(), |e| {
                    self.space().append(self.format_expression(e.as_ref()))
                }))
                .append(self.punct(";")),
            SequentialStatement::Null => self.kw("null").append(self.punct(";")),
        }
    }

    /// Variable / signal / force assignment with an already formatted
    /// (possibly padded) target.
    fn format_statement_with_target(
        &self,
        stmt: &WithTokenSpan<SequentialStatement>,
        target: Doc<'a>,
    ) -> Doc<'a> {
        match &stmt.item {
            SequentialStatement::VariableAssignment(a) => {
                let op = (self.punct(":="), a.target.get_end_token() + 1);
                self.format_assignment(target, op, &a.rhs, |f, e| f.format_expression(e.as_ref()))
            }
            SequentialStatement::SignalAssignment(a) => {
                let op = self.punct("<=").append(self.opt(a.delay_mechanism.as_ref(), |d| {
                    self.space().append(self.format_delay_mechanism(d))
                }));
                let op = (op, a.target.get_end_token() + 1);
                self.format_assignment(target, op, &a.rhs, Self::format_waveform)
            }
            SequentialStatement::SignalForceAssignment(a) => {
                let op = self
                    .punct("<= ")
                    .append(self.kw("force"))
                    .append(self.force_mode(a.force_mode.as_ref()));
                let op = (op, a.target.get_end_token() + 1);
                self.format_assignment(target, op, &a.rhs, |f, e| f.format_expression(e.as_ref()))
            }
            _ => self.nil(),
        }
    }

    fn force_mode(&self, mode: Option<&ForceMode>) -> Doc<'a> {
        self.opt(mode, |m| {
            self.space().append(self.kw(match m {
                ForceMode::In => "in",
                ForceMode::Out => "out",
            }))
        })
    }

    // -------------------------------------------------------------------------
    // Assignments (shared with concurrent signal assignments)
    // -------------------------------------------------------------------------

    /// `target op rhs;`, or `with e select target op alternatives;` for a
    /// selected right-hand side.
    /// `target op rhs;`, where `op_tok` is the operator's (first) token.
    pub fn format_assignment<T, F>(
        &self,
        target: Doc<'a>,
        (op, op_tok): (Doc<'a>, TokenId),
        rhs: &AssignmentRightHand<T>,
        value: F,
    ) -> Doc<'a>
    where
        F: Fn(&Self, &T) -> Doc<'a>,
    {
        let doc = match rhs {
            AssignmentRightHand::Simple(v) => target
                .append(self.space())
                .append(op)
                .append(self.after_token(op_tok, || value(self, v))),
            AssignmentRightHand::Conditional(conds) => target
                .append(self.space())
                .append(op)
                .append(self.after_token(op_tok, || self.format_conditionals(conds, &value))),
            AssignmentRightHand::Selected(sel) => {
                let items: Vec<ListItem<'a>> = sel
                    .alternatives
                    .iter()
                    .map(|alt| ListItem {
                        doc: value(self, &alt.item)
                            .append(self.space())
                            .append(self.kw("when"))
                            .append(self.space())
                            .append(self.format_choices(&alt.choices)),
                        start: alt.get_start_token(),
                        end: alt.get_end_token(),
                    })
                    .collect();
                let seps: Vec<_> = sel.alternatives.iter().map(|a| a.get_end_token() + 1).collect();
                let alternatives = self.separated_list(items, &seps, ",", None, ListLayout::Break);
                // Comments between `select` and the first alternative go to
                // the end of the `with` line.
                let select_tok = sel.expression.get_end_token() + 1;
                let select_end =
                    sel.alternatives.first().map_or(select_tok, |a| a.get_start_token() - 1);
                self.kw("with")
                    .append(self.space())
                    .append(self.format_expression(sel.expression.as_ref()))
                    .append(self.space())
                    .append(self.kw("select"))
                    .append(if sel.is_matching { self.punct("?") } else { self.nil() })
                    .append(self.space())
                    .append(target)
                    .append(self.space())
                    .append(op)
                    .append(self.trailing_comments_in_span(select_tok, select_end))
                    .append(self.indented(alternatives))
            }
        };
        doc.append(self.punct(";"))
    }

    /// `a when c1 else b when c2 else c`, aligned under the first value when
    /// it does not fit on one line.
    pub fn format_conditionals<T, F>(&self, conds: &Conditionals<T>, value: &F) -> Doc<'a>
    where
        F: Fn(&Self, &T) -> Doc<'a>,
    {
        // `a when c else b`: `b` stays on the `else` line when it fits, even
        // if the condition is broken.
        if let ([cond], Some((item, _))) = (conds.conditionals.as_slice(), &conds.else_item) {
            let else_tok = cond.condition.get_end_token() + 1;
            if !self.has_trailing_comment(else_tok) {
                return value(self, &cond.item)
                    .append(self.space())
                    .append(self.kw("when"))
                    .append(self.space())
                    .append(self.format_expression(cond.condition.as_ref()))
                    .append(self.space())
                    .append(self.kw("else"))
                    .append(self.line().append(value(self, item)).group())
                    .align();
            }
        }
        let mut doc = self.nil();
        for (i, cond) in conds.conditionals.iter().enumerate() {
            doc = doc
                .append(value(self, &cond.item))
                .append(self.space())
                .append(self.kw("when"))
                .append(self.space())
                .append(self.format_expression(cond.condition.as_ref()));
            let else_tok = cond.condition.get_end_token() + 1;
            if i + 1 < conds.conditionals.len() || conds.else_item.is_some() {
                doc = doc
                    .append(self.space())
                    .append(self.kw("else"))
                    .append(self.trailing_then(else_tok, self.line()));
            }
        }
        if let Some((item, _)) = &conds.else_item {
            doc = doc.append(value(self, item));
        }
        doc.align().group()
    }

    pub fn format_target(&self, target: &WithTokenSpan<Target>) -> Doc<'a> {
        match &target.item {
            Target::Name(name) => self.format_name(name),
            Target::Aggregate(assocs) => {
                let items = assocs.iter().map(|a| self.format_element_association(a));
                self.parens(self.intersperse(items, self.text(", ")))
            }
        }
    }

    pub fn format_delay_mechanism(&self, delay: &WithTokenSpan<DelayMechanism>) -> Doc<'a> {
        match &delay.item {
            DelayMechanism::Transport => self.kw("transport"),
            DelayMechanism::Inertial { reject: None } => self.kw("inertial"),
            DelayMechanism::Inertial { reject: Some(expr) } => self
                .kw("reject")
                .append(self.space())
                .append(self.format_expression(expr.as_ref()))
                .append(self.space())
                .append(self.kw("inertial")),
        }
    }

    #[must_use]
    pub fn format_waveform(&self, waveform: &Waveform) -> Doc<'a> {
        let Waveform::Elements(elements) = waveform else {
            return self.kw("unaffected");
        };
        let items = elements
            .iter()
            .map(|e| ListItem {
                doc: self.format_waveform_element(e),
                start: e.get_start_token(),
                end: e.get_end_token(),
            })
            .collect();
        let seps: Vec<TokenId> = elements.iter().map(|e| e.get_end_token() + 1).collect();
        self.separated_list(items, &seps, ",", None, ListLayout::Fit)
    }

    fn format_waveform_element(&self, elem: &WaveformElement) -> Doc<'a> {
        self.format_expression(elem.value.as_ref())
            .append(self.opt(elem.after.as_ref(), |after| {
                self.space()
                    .append(self.kw("after"))
                    .append(self.space())
                    .append(self.format_expression(after.as_ref()))
            }))
    }

    // -------------------------------------------------------------------------
    // Wait / assert / report / next / exit
    // -------------------------------------------------------------------------

    fn format_wait_statement(&self, stmt: &WaitStatement) -> Doc<'a> {
        let clause = |kw: &str, doc: Doc<'a>| {
            self.space().append(self.kw(kw)).append(self.space()).append(doc)
        };
        self.kw("wait")
            .append(self.opt(stmt.sensitivity_clause.as_ref(), |names| {
                clause("on", self.format_name_list(names))
            }))
            .append(self.opt(stmt.condition_clause.as_ref(), |c| {
                clause("until", self.format_expression(c.as_ref()))
            }))
            .append(self.opt(stmt.timeout_clause.as_ref(), |t| {
                clause("for", self.format_expression(t.as_ref()))
            }))
            .append(self.punct(";"))
    }

    /// `condition [report expr] [severity expr]`.
    pub fn format_assert(&self, stmt: &AssertStatement) -> Doc<'a> {
        self.format_expression(stmt.condition.as_ref())
            .append(self.opt(stmt.report.as_ref(), |r| {
                self.space()
                    .append(self.kw("report"))
                    .append(self.space())
                    .append(self.format_expression(r.as_ref()))
            }))
            .append(self.format_severity(stmt.severity.as_ref()))
    }

    fn format_severity(&self, severity: Option<&WithTokenSpan<Expression>>) -> Doc<'a> {
        self.opt(severity, |s| {
            self.space()
                .append(self.kw("severity"))
                .append(self.space())
                .append(self.format_expression(s.as_ref()))
        })
    }

    /// `next` / `exit` `[label] [when condition];`.
    fn format_loop_control(
        &self,
        kw: &str,
        label: Option<&str>,
        condition: Option<&WithTokenSpan<Expression>>,
    ) -> Doc<'a> {
        self.kw(kw)
            .append(self.end_label(label))
            .append(self.opt(condition, |c| {
                self.space()
                    .append(self.kw("when"))
                    .append(self.space())
                    .append(self.format_expression(c.as_ref()))
            }))
            .append(self.punct(";"))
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
        stmt: &IfStatement,
        last: TokenId,
        label: Option<&str>,
    ) -> Doc<'a> {
        let mut doc = self.nil();
        for (i, cond) in stmt.conds.conditionals.iter().enumerate() {
            let cond_start = cond.condition.get_start_token();
            let then_tok = cond.condition.get_end_token() + 1;
            let head = if i == 0 {
                self.kw("if")
            } else {
                self.break_kw("elsif", self.prev_token(cond_start))
            };
            let cond_then = self
                .format_expression(cond.condition.as_ref())
                .align()
                .group()
                .append(self.line())
                .append(self.kw("then"))
                .group();
            doc = doc
                .append(head)
                .append(self.space())
                .append(cond_then)
                // Also a comment after the condition (`then` on the next
                // line).
                .append(self.trailing_comments_in_span(then_tok - 1, then_tok))
                .append(self.format_sequential_statements(&cond.item));
        }
        if let Some((stmts, else_tok)) = &stmt.conds.else_item {
            doc = doc
                .append(self.break_kw("else", Some(*else_tok)))
                .append(self.format_sequential_statements(stmts));
        }
        doc.append(self.end_clause(
            self.rfind_kind(last, "end", 5),
            &["if"],
            label.map(|l| self.ident(l)),
        ))
    }

    // -------------------------------------------------------------------------
    // Case statement
    // -------------------------------------------------------------------------

    fn format_case_statement(&self, stmt: &CaseStatement, label: Option<&str>) -> Doc<'a> {
        let matching = || if stmt.is_matching { self.punct("?") } else { self.nil() };

        // `when <choices> =>`, with `=>` aligned when every alternative is a
        // single statement that goes on the same line.
        let rows: Vec<_> = stmt
            .alternatives
            .iter()
            .map(|alt| {
                let choices = self.format_choices(&alt.choices);
                // Long or commented choice lists go on lines of their own.
                let simple_choices =
                    alt.choices.first().zip(alt.choices.last()).is_some_and(|(first, last)| {
                        !self
                            .has_comments_in_span(first.get_start_token(), last.get_end_token() + 1)
                    }) && self.doc_width(&choices) <= self.config.line_length / 2;
                let one_liner = alt.item.len() == 1
                    && simple_choices
                    && !self.has_leading_comments(alt.item[0].get_start_token());
                (self.doc_width(&choices), choices, alt, one_liner)
            })
            .collect();
        let all_one_liners = rows.iter().all(|r| r.3);
        let max = if all_one_liners { rows.iter().map(|r| r.0).max().unwrap_or(0) } else { 0 };

        let alternatives: Vec<ListItem<'a>> = rows
            .into_iter()
            .map(|(w, choices, alt, one_liner)| {
                let arrow = alt.choices.last().map(|c| c.get_end_token() + 1);
                let head = self
                    .kw("when")
                    .append(self.space())
                    .append(choices)
                    .append(self.pad(w, max))
                    .append(self.punct(" =>"));
                let doc = if one_liner && !arrow.is_some_and(|t| self.has_trailing_comment(t)) {
                    let stmt = &alt.item[0];
                    let body = self.format_labeled_sequential_statement(stmt);
                    self.attach_leftovers(
                        head.append(self.nest(self.line().append(body))).group(),
                        stmt.get_start_token(),
                        stmt.get_end_token(),
                    )
                } else {
                    head.append(self.opt(arrow, |t| self.trailing_comment(t)))
                        .append(self.format_sequential_statements(&alt.item))
                };
                ListItem {
                    doc,
                    start: self.when_token(alt.get_start_token()),
                    end: alt.get_end_token(),
                }
            })
            .collect();

        let is_tok = stmt.expression.get_end_token() + 1;
        self.kw("case")
            .append(matching())
            .append(self.space())
            .append(self.format_expression(stmt.expression.as_ref()))
            .append(self.space())
            .append(self.kw("is"))
            .append(self.trailing_comment(is_tok))
            .append(self.block_sections(alternatives))
            .append(
                self.break_kw("end", Some(stmt.end_token))
                    .append(self.space())
                    .append(self.kw("case"))
                    .append(matching())
                    .append(self.end_label(label))
                    .append(self.punct(";")),
            )
    }

    // -------------------------------------------------------------------------
    // Loop statement
    // -------------------------------------------------------------------------

    fn format_loop_statement(&self, stmt: &LoopStatement, label: Option<&str>) -> Doc<'a> {
        let scheme = self.opt(stmt.iteration_scheme.as_ref(), |scheme| {
            match scheme {
                IterationScheme::While(cond) => self
                    .kw("while")
                    .append(self.space())
                    .append(self.format_expression(cond.as_ref())),
                IterationScheme::For(ident, range) => self
                    .kw("for")
                    .append(self.space())
                    .append(self.ident(&ident.tree.item.name_utf8()))
                    .append(self.space())
                    .append(self.kw("in"))
                    .append(self.space())
                    .append(self.format_discrete_range(range)),
            }
            .append(self.space())
        });
        scheme
            .append(self.kw("loop"))
            .append(self.trailing_comment(stmt.loop_token))
            .append(self.format_sequential_statements(&stmt.statements))
            .append(self.end_clause(Some(stmt.end_token), &["loop"], label.map(|l| self.ident(l))))
    }
}
