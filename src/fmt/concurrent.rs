use vhdl_lang::ast::token_range::WithTokenSpan;
use vhdl_lang::ast::{
    AssignmentRightHand, BlockStatement, CaseGenerateStatement, ConcurrentSignalAssignment,
    ConcurrentStatement, ForGenerateStatement, GenerateBody, IfGenerateStatement, InstantiatedUnit,
    InstantiationStatement, LabeledConcurrentStatement, MapAspect, ProcessStatement,
    SensitivityList,
};
use vhdl_lang::{HasTokenSpan, TokenId};

use crate::fmt::{Doc, Formatter, ListItem};

impl<'a> Formatter<'a> {
    // -------------------------------------------------------------------------
    // Statement lists
    // -------------------------------------------------------------------------

    /// The statements of a block, indented on new lines (nothing if empty).
    pub fn format_concurrent_statements(
        &self,
        statements: &[LabeledConcurrentStatement],
    ) -> Doc<'a> {
        if statements.is_empty() {
            return self.nil();
        }
        self.indented(self.format_item_list(
            statements,
            |s| (s.get_start_token(), s.get_end_token()),
            |s| Self::alignable_assignment(s).map(|_| ()),
            |f, run| match run {
                [single] => vec![f.format_labeled_concurrent_statement(single)],
                _ => f.format_aligned_concurrent_assignments(run),
            },
        ))
    }

    /// Unlabeled plain or conditional signal assignments are aligned on `<=`.
    const fn alignable_assignment(
        stmt: &LabeledConcurrentStatement,
    ) -> Option<&ConcurrentSignalAssignment> {
        match &stmt.statement.item {
            ConcurrentStatement::Assignment(a)
                if stmt.label.tree.is_none()
                    && !a.postponed
                    && !matches!(a.assignment.rhs, AssignmentRightHand::Selected(_)) =>
            {
                Some(a)
            }
            _ => None,
        }
    }

    fn format_aligned_concurrent_assignments(
        &self,
        run: &[LabeledConcurrentStatement],
    ) -> Vec<Doc<'a>> {
        let assigns: Vec<_> = run.iter().filter_map(Self::alignable_assignment).collect();
        let targets: Vec<_> = assigns
            .iter()
            .map(|a| self.format_target(&a.assignment.target))
            .map(|t| (self.doc_width(&t), t))
            .collect();
        let max = targets.iter().map(|t| t.0).max().unwrap_or(0);
        assigns
            .into_iter()
            .zip(targets)
            .map(|(a, (w, target))| {
                self.format_concurrent_signal_assignment(a, target.append(self.pad(w, max)))
            })
            .collect()
    }

    fn format_labeled_concurrent_statement(&self, stmt: &LabeledConcurrentStatement) -> Doc<'a> {
        let label = stmt.label.tree.as_ref().map(|l| l.item.name_utf8());
        self.opt(label.as_deref(), |l| self.ident(l).append(self.punct(": ")))
            .append(self.format_concurrent_statement(&stmt.statement, label.as_deref()))
    }

    fn format_concurrent_statement(
        &self,
        stmt: &WithTokenSpan<ConcurrentStatement>,
        label: Option<&str>,
    ) -> Doc<'a> {
        let last = stmt.get_end_token();
        match &stmt.item {
            ConcurrentStatement::ProcedureCall(call) => self
                .postponed(call.postponed)
                .append(self.format_call_or_indexed(&call.call.item))
                .append(self.punct(";")),
            ConcurrentStatement::Block(block) => self.format_block_statement(block, label),
            ConcurrentStatement::Process(process) => self.format_process_statement(process, label),
            ConcurrentStatement::Assert(assert) => self
                .postponed(assert.postponed)
                .append(self.kw("assert"))
                .append(self.space())
                .append(self.format_assert(&assert.statement))
                .append(self.punct(";")),
            ConcurrentStatement::Assignment(a) => self
                .format_concurrent_signal_assignment(a, self.format_target(&a.assignment.target)),
            ConcurrentStatement::Instance(inst) => self.format_instantiation(inst),
            ConcurrentStatement::ForGenerate(s) => self.format_for_generate(s, label),
            ConcurrentStatement::IfGenerate(s) => self.format_if_generate(s, last, label),
            ConcurrentStatement::CaseGenerate(s) => self.format_case_generate(s, label),
        }
    }

    fn postponed(&self, postponed: bool) -> Doc<'a> {
        if postponed { self.kw("postponed").append(self.space()) } else { self.nil() }
    }

    /// Signal assignment with an already formatted (possibly padded) target.
    fn format_concurrent_signal_assignment(
        &self,
        assign: &ConcurrentSignalAssignment,
        target: Doc<'a>,
    ) -> Doc<'a> {
        let a = &assign.assignment;
        let mut op = self.punct("<=");
        if assign.guarded {
            op = op.append(self.space()).append(self.kw("guarded"));
        }
        let op = op.append(self.opt(a.delay_mechanism.as_ref(), |d| {
            self.space().append(self.format_delay_mechanism(d))
        }));
        self.postponed(assign.postponed).append(self.format_assignment(
            target,
            (op, a.target.get_end_token() + 1),
            &a.rhs,
            Self::format_waveform,
        ))
    }

    // -------------------------------------------------------------------------
    // Block and process
    // -------------------------------------------------------------------------

    /// `generic map (…);` / `port map (…);` as a block section.
    fn map_section(&self, keyword: &str, map: &MapAspect) -> ListItem<'a> {
        ListItem {
            doc: self.format_named_map_aspect(keyword, map).append(self.punct(";")),
            start: map.get_start_token(),
            end: map.get_end_token() + 1,
        }
    }

    fn format_block_statement(&self, block: &BlockStatement, label: Option<&str>) -> Doc<'a> {
        let header = &block.header;
        let mut sections = Vec::new();
        sections
            .extend(header.generic_clause.as_ref().map(|g| self.interface_clause("generic", g)));
        sections.extend(header.generic_map.as_ref().map(|m| self.map_section("generic", m)));
        sections.extend(header.port_clause.as_ref().map(|p| self.interface_clause("port", p)));
        sections.extend(header.port_map.as_ref().map(|m| self.map_section("port", m)));
        sections.extend(self.declarations_section(&block.decl));

        self.kw("block")
            .append(self.opt(block.guard_condition.as_ref(), |g| {
                self.parens(self.format_expression(g.as_ref()))
            }))
            .append(self.opt(block.is_token, |t| {
                self.space().append(self.kw("is")).append(self.trailing_comment(t))
            }))
            .append(self.block_sections(sections))
            .append(self.break_kw("begin", Some(block.begin_token)))
            .append(self.format_concurrent_statements(&block.statements))
            .append(self.end_clause(
                Some(block.end_token),
                &["block"],
                label.map(|l| self.ident(l)),
            ))
    }

    fn format_process_statement(&self, process: &ProcessStatement, label: Option<&str>) -> Doc<'a> {
        let sensitivity = self.opt(process.sensitivity_list.as_ref(), |s| {
            let names = match &s.item {
                SensitivityList::Names(names) => self.format_name_list(names),
                SensitivityList::All => self.kw("all"),
            };
            self.parens(names)
        });
        let is = self.opt(process.is_token, |_| self.space().append(self.kw("is")));
        // Comments inside the header move to the end of the header line.
        let sens_span = process
            .sensitivity_list
            .as_ref()
            .map(|s| (s.get_start_token(), s.get_end_token()));
        let header_span = match (sens_span, process.is_token) {
            (Some((start, _)), Some(is)) => Some((start, is)),
            (Some(span), None) => Some(span),
            (None, Some(is)) => Some((is, is)),
            (None, None) => None,
        };
        let header_tc =
            self.opt(header_span, |(start, end)| self.trailing_comments_in_span(start, end));

        let end_words: &[&str] = if self.is_kind(process.end_token + 1, "postponed") {
            &["postponed", "process"]
        } else {
            &["process"]
        };

        self.postponed(process.postponed)
            .append(self.kw("process"))
            .append(sensitivity)
            .append(is)
            .append(header_tc)
            .append(
                self.block_sections(self.declarations_section(&process.decl).into_iter().collect()),
            )
            .append(self.break_kw("begin", Some(process.begin_token)))
            .append(self.format_sequential_statements(&process.statements))
            .append(self.end_clause(
                Some(process.end_token),
                end_words,
                label.map(|l| self.ident(l)),
            ))
    }

    // -------------------------------------------------------------------------
    // Instantiation
    // -------------------------------------------------------------------------

    fn format_instantiation(&self, inst: &InstantiationStatement) -> Doc<'a> {
        let unit = match &inst.unit {
            InstantiatedUnit::Component(name) => {
                self.kw("component").append(self.space()).append(self.format_name(&name.item))
            }
            InstantiatedUnit::Entity(name, arch) => self
                .kw("entity")
                .append(self.space())
                .append(self.format_name(&name.item))
                .append(
                    self.opt(arch.as_ref(), |a| self.parens(self.ident(&a.item.item.name_utf8()))),
                ),
            InstantiatedUnit::Configuration(name) => self
                .kw("configuration")
                .append(self.space())
                .append(self.format_name(&name.item)),
        };
        // Each map on its own line, keeping the comments around its start.
        let map = |kw: &str, m: &Option<MapAspect>| {
            self.opt(m.as_ref(), |m| {
                let start = m.get_start_token();
                self.trailing_comment(start - 1).append(self.indented(
                    self.leading_comments(start).append(self.format_named_map_aspect(kw, m)),
                ))
            })
        };
        unit.append(map("generic", &inst.generic_map))
            .append(map("port", &inst.port_map))
            .append(self.punct(";"))
    }

    // -------------------------------------------------------------------------
    // Generate statements
    // -------------------------------------------------------------------------

    fn format_for_generate(&self, stmt: &ForGenerateStatement, label: Option<&str>) -> Doc<'a> {
        self.kw("for")
            .append(self.space())
            .append(self.ident(&stmt.index_name.tree.item.name_utf8()))
            .append(self.space())
            .append(self.kw("in"))
            .append(self.space())
            .append(self.format_discrete_range(&stmt.discrete_range))
            .append(self.space())
            .append(self.kw("generate"))
            .append(self.trailing_comment(stmt.generate_token))
            .append(self.format_generate_body(&stmt.body))
            .append(self.end_clause(
                Some(stmt.end_token),
                &["generate"],
                label.map(|l| self.ident(l)),
            ))
    }

    /// `alt_label: ` of a generate alternative.
    fn alternative_label(&self, body: &GenerateBody) -> Doc<'a> {
        self.opt(body.alternative_label.as_ref(), |l| {
            self.ident(&l.tree.item.name_utf8()).append(self.punct(": "))
        })
    }

    fn format_if_generate(
        &self,
        stmt: &IfGenerateStatement,
        last: TokenId,
        label: Option<&str>,
    ) -> Doc<'a> {
        let mut doc = self.nil();
        for (i, cond) in stmt.conds.conditionals.iter().enumerate() {
            let head = if i == 0 {
                self.kw("if")
            } else {
                // `elsif [label:] cond`: the keyword precedes the label.
                let first = cond
                    .item
                    .alternative_label
                    .as_ref()
                    .map_or_else(|| cond.condition.get_start_token(), |l| l.tree.token);
                self.break_kw("elsif", self.prev_token(first))
            };
            let generate_tok = cond.condition.get_end_token() + 1;
            doc = doc
                .append(head)
                .append(self.space())
                .append(self.alternative_label(&cond.item))
                .append(self.format_expression(cond.condition.as_ref()))
                .append(self.space())
                .append(self.kw("generate"))
                .append(self.trailing_comment(generate_tok))
                .append(self.format_generate_body(&cond.item));
        }
        if let Some((body, else_tok)) = &stmt.conds.else_item {
            let label = self.opt(body.alternative_label.as_ref(), |l| {
                self.space()
                    .append(self.ident(&l.tree.item.name_utf8()))
                    .append(self.punct(":"))
            });
            let generate_tok = self.find_kind(*else_tok, "generate", 3);
            doc = doc
                .append(self.break_kw("else", Some(*else_tok)))
                .append(label)
                .append(self.space())
                .append(self.kw("generate"))
                .append(self.opt(generate_tok, |t| self.trailing_comment(t)))
                .append(self.format_generate_body(body));
        }
        doc.append(self.end_clause(
            self.rfind_kind(last, "end", 5),
            &["generate"],
            label.map(|l| self.ident(l)),
        ))
    }

    fn format_case_generate(&self, stmt: &CaseGenerateStatement, label: Option<&str>) -> Doc<'a> {
        let alternatives = stmt
            .sels
            .alternatives
            .iter()
            .map(|alt| ListItem {
                doc: self
                    .kw("when")
                    .append(self.space())
                    .append(self.alternative_label(&alt.item))
                    .append(self.format_choices(&alt.choices))
                    .append(self.punct(" =>"))
                    .append(self.format_generate_body(&alt.item)),
                start: self.when_token(alt.get_start_token()),
                end: alt.get_end_token(),
            })
            .collect();
        let generate_tok = stmt.sels.expression.get_end_token() + 1;
        self.kw("case")
            .append(self.space())
            .append(self.format_expression(stmt.sels.expression.as_ref()))
            .append(self.space())
            .append(self.kw("generate"))
            .append(self.trailing_comment(generate_tok))
            .append(self.block_sections(alternatives))
            .append(self.end_clause(
                Some(stmt.end_token),
                &["generate"],
                label.map(|l| self.ident(l)),
            ))
    }

    /// `[decls begin] statements [end [alt_label];]` of a generate body.
    fn format_generate_body(&self, body: &GenerateBody) -> Doc<'a> {
        let decls = self.opt(body.decl.as_ref(), |(decls, begin)| {
            self.block_sections(self.declarations_section(decls).into_iter().collect())
                .append(self.break_kw("begin", Some(*begin)))
        });
        let end = self.opt(body.end_token, |end| {
            let label = body.end_label.and_then(|l| self.source_text(l)).map(|l| self.ident(l));
            self.end_clause(Some(end), &[], label)
        });
        decls.append(self.format_concurrent_statements(&body.statements)).append(end)
    }
}
