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
            |statement| (statement.get_start_token(), statement.get_end_token()),
            |statement| Self::alignable_assignment(statement).map(|_| ()),
            |formatter, run| match run {
                [single] => vec![formatter.format_labeled_concurrent_statement(single)],
                _ => formatter.format_aligned_concurrent_assignments(run),
            },
        ))
    }

    /// Unlabeled plain or conditional signal assignments are aligned on `<=`.
    const fn alignable_assignment(
        statement: &LabeledConcurrentStatement,
    ) -> Option<&ConcurrentSignalAssignment> {
        match &statement.statement.item {
            ConcurrentStatement::Assignment(assignment)
                if statement.label.tree.is_none()
                    && !assignment.postponed
                    && !matches!(assignment.assignment.rhs, AssignmentRightHand::Selected(_)) =>
            {
                Some(assignment)
            }
            _ => None,
        }
    }

    fn format_aligned_concurrent_assignments(
        &self,
        run: &[LabeledConcurrentStatement],
    ) -> Vec<Doc<'a>> {
        let assignments: Vec<_> = run.iter().filter_map(Self::alignable_assignment).collect();
        let targets: Vec<_> = assignments
            .iter()
            .map(|assignment| self.format_target(&assignment.assignment.target))
            .map(|target| (self.doc_width(&target), target))
            .collect();
        let target_width = targets.iter().map(|(width, _)| *width).max().unwrap_or(0);
        assignments
            .into_iter()
            .zip(targets)
            .map(|(assignment, (width, target))| {
                let target = target.append(self.pad(width, target_width));
                self.format_concurrent_signal_assignment(assignment, target)
            })
            .collect()
    }

    fn format_labeled_concurrent_statement(
        &self,
        statement: &LabeledConcurrentStatement,
    ) -> Doc<'a> {
        let label = statement.label.tree.as_ref().map(|label| label.item.name_utf8());
        self.optional(label.as_deref(), |label| self.identifier(label).append(self.symbol(": ")))
            .append(self.format_concurrent_statement(&statement.statement, label.as_deref()))
    }

    fn format_concurrent_statement(
        &self,
        statement: &WithTokenSpan<ConcurrentStatement>,
        label: Option<&str>,
    ) -> Doc<'a> {
        match &statement.item {
            ConcurrentStatement::ProcedureCall(call) => self
                .postponed(call.postponed)
                .append(self.format_call_or_indexed(&call.call.item))
                .append(self.symbol(";")),
            ConcurrentStatement::Block(block) => self.format_block_statement(block, label),
            ConcurrentStatement::Process(process) => self.format_process_statement(process, label),
            ConcurrentStatement::Assert(assert) => self
                .postponed(assert.postponed)
                .append(self.keyword("assert"))
                .append(self.space())
                .append(self.format_assert(&assert.statement))
                .append(self.symbol(";")),
            ConcurrentStatement::Assignment(assignment) => self
                .format_concurrent_signal_assignment(
                    assignment,
                    self.format_target(&assignment.assignment.target),
                ),
            ConcurrentStatement::Instance(instance) => self.format_instantiation(instance),
            ConcurrentStatement::ForGenerate(generate) => self.format_for_generate(generate, label),
            ConcurrentStatement::IfGenerate(generate) => {
                self.format_if_generate(generate, statement.get_end_token(), label)
            }
            ConcurrentStatement::CaseGenerate(generate) => {
                self.format_case_generate(generate, label)
            }
        }
    }

    fn postponed(&self, postponed: bool) -> Doc<'a> {
        if postponed {
            self.keyword("postponed").append(self.space())
        } else {
            self.nil()
        }
    }

    /// Signal assignment with an already formatted (possibly padded) target.
    fn format_concurrent_signal_assignment(
        &self,
        concurrent: &ConcurrentSignalAssignment,
        target: Doc<'a>,
    ) -> Doc<'a> {
        let assignment = &concurrent.assignment;
        let guarded = if concurrent.guarded {
            self.space().append(self.keyword("guarded"))
        } else {
            self.nil()
        };
        let operator = self.symbol("<=").append(guarded).append(
            self.optional(assignment.delay_mechanism.as_ref(), |delay| {
                self.space().append(self.format_delay_mechanism(delay))
            }),
        );
        self.postponed(concurrent.postponed).append(self.format_assignment(
            target,
            (operator, assignment.target.get_end_token() + 1),
            &assignment.rhs,
            Self::format_waveform,
        ))
    }

    // -------------------------------------------------------------------------
    // Block and process
    // -------------------------------------------------------------------------

    /// `generic map (…);` / `port map (…);` as a block section.
    fn map_section(&self, keyword: &'static str, map: &MapAspect) -> ListItem<'a> {
        ListItem {
            doc: self.format_named_map_aspect(keyword, map).append(self.symbol(";")),
            start: map.get_start_token(),
            end: map.get_end_token() + 1,
        }
    }

    fn format_block_statement(&self, block: &BlockStatement, label: Option<&str>) -> Doc<'a> {
        let header = &block.header;
        let mut sections = Vec::new();
        sections.extend(
            header
                .generic_clause
                .as_ref()
                .map(|clause| self.interface_clause("generic", clause)),
        );
        sections.extend(header.generic_map.as_ref().map(|map| self.map_section("generic", map)));
        sections.extend(
            header.port_clause.as_ref().map(|clause| self.interface_clause("port", clause)),
        );
        sections.extend(header.port_map.as_ref().map(|map| self.map_section("port", map)));
        sections.extend(self.declarations_section(&block.decl));

        self.keyword("block")
            .append(self.optional(block.guard_condition.as_ref(), |guard| {
                self.parens(self.format_expression(guard.as_ref()))
            }))
            .append(self.optional(block.is_token, |token| {
                self.space().append(self.keyword("is")).append(self.trailing_comment(token))
            }))
            .append(self.block_sections(sections))
            .append(self.break_keyword("begin", Some(block.begin_token)))
            .append(self.format_concurrent_statements(&block.statements))
            .append(self.end_clause(
                Some(block.end_token),
                &["block"],
                label.map(|label| self.identifier(label)),
            ))
    }

    fn format_process_statement(&self, process: &ProcessStatement, label: Option<&str>) -> Doc<'a> {
        let sensitivity = self.optional(process.sensitivity_list.as_ref(), |list| {
            self.parens(match &list.item {
                SensitivityList::Names(names) => self.format_name_list(names),
                SensitivityList::All => self.keyword("all"),
            })
        });
        let is = self.optional(process.is_token, |_| self.space().append(self.keyword("is")));
        // Comments inside the header move to the end of the header line.
        let header_start = process
            .sensitivity_list
            .as_ref()
            .map(HasTokenSpan::get_start_token)
            .or(process.is_token);
        let header_end = process
            .is_token
            .or_else(|| process.sensitivity_list.as_ref().map(HasTokenSpan::get_end_token));
        let header_comments = self.optional(header_start.zip(header_end), |(start, end)| {
            self.trailing_comments_in_span(start, end)
        });

        let end_words: &[&'static str] = if self.is_kind(process.end_token + 1, "postponed") {
            &["postponed", "process"]
        } else {
            &["process"]
        };

        self.postponed(process.postponed)
            .append(self.keyword("process"))
            .append(sensitivity)
            .append(is)
            .append(header_comments)
            .append(self.block_sections(self.declaration_sections(&process.decl)))
            .append(self.break_keyword("begin", Some(process.begin_token)))
            .append(self.format_sequential_statements(&process.statements))
            .append(self.end_clause(
                Some(process.end_token),
                end_words,
                label.map(|label| self.identifier(label)),
            ))
    }

    // -------------------------------------------------------------------------
    // Instantiation
    // -------------------------------------------------------------------------

    fn format_instantiation(&self, instance: &InstantiationStatement) -> Doc<'a> {
        let unit = match &instance.unit {
            InstantiatedUnit::Component(name) => self
                .keyword("component")
                .append(self.space())
                .append(self.format_name(&name.item)),
            InstantiatedUnit::Entity(name, architecture) => self
                .keyword("entity")
                .append(self.space())
                .append(self.format_name(&name.item))
                .append(self.optional(architecture.as_ref(), |architecture| {
                    self.parens(self.identifier(&architecture.item.item.name_utf8()))
                })),
            InstantiatedUnit::Configuration(name) => self
                .keyword("configuration")
                .append(self.space())
                .append(self.format_name(&name.item)),
        };
        // Each map on its own line, keeping the comments around its start.
        let map = |keyword: &'static str, map: Option<&MapAspect>| {
            self.optional(map, |map| {
                let start = map.get_start_token();
                self.trailing_comment(start - 1).append(self.indented(
                    self.leading_comments(start).append(self.format_named_map_aspect(keyword, map)),
                ))
            })
        };
        unit.append(map("generic", instance.generic_map.as_ref()))
            .append(map("port", instance.port_map.as_ref()))
            .append(self.symbol(";"))
    }

    // -------------------------------------------------------------------------
    // Generate statements
    // -------------------------------------------------------------------------

    fn format_for_generate(&self, generate: &ForGenerateStatement, label: Option<&str>) -> Doc<'a> {
        self.keyword("for")
            .append(self.space())
            .append(self.declared_identifier(&generate.index_name))
            .append(self.space())
            .append(self.keyword("in"))
            .append(self.space())
            .append(self.format_discrete_range(&generate.discrete_range))
            .append(self.space())
            .append(self.keyword("generate"))
            .append(self.trailing_comment(generate.generate_token))
            .append(self.format_generate_body(&generate.body))
            .append(self.end_clause(
                Some(generate.end_token),
                &["generate"],
                label.map(|label| self.identifier(label)),
            ))
    }

    /// `alternative_label: ` of a generate alternative.
    fn alternative_label(&self, body: &GenerateBody) -> Doc<'a> {
        self.optional(body.alternative_label.as_ref(), |label| {
            self.declared_identifier(label).append(self.symbol(": "))
        })
    }

    fn format_if_generate(
        &self,
        generate: &IfGenerateStatement,
        last_token: TokenId,
        label: Option<&str>,
    ) -> Doc<'a> {
        let mut doc = self.nil();
        for (position, conditional) in generate.conds.conditionals.iter().enumerate() {
            let head = if position == 0 {
                self.keyword("if")
            } else {
                // `elsif [label:] cond`: the keyword precedes the label.
                let first = conditional.item.alternative_label.as_ref().map_or_else(
                    || conditional.condition.get_start_token(),
                    |label| label.tree.token,
                );
                self.break_keyword("elsif", self.previous_token(first))
            };
            let generate_token = conditional.condition.get_end_token() + 1;
            doc = doc
                .append(head)
                .append(self.space())
                .append(self.alternative_label(&conditional.item))
                .append(self.format_expression(conditional.condition.as_ref()))
                .append(self.space())
                .append(self.keyword("generate"))
                .append(self.trailing_comment(generate_token))
                .append(self.format_generate_body(&conditional.item));
        }
        if let Some((body, else_token)) = &generate.conds.else_item {
            let else_label = self.optional(body.alternative_label.as_ref(), |label| {
                self.space().append(self.declared_identifier(label)).append(self.symbol(":"))
            });
            let generate_token = self.find_kind(*else_token, "generate", 3);
            doc = doc
                .append(self.break_keyword("else", Some(*else_token)))
                .append(else_label)
                .append(self.space())
                .append(self.keyword("generate"))
                .append(self.optional(generate_token, |token| self.trailing_comment(token)))
                .append(self.format_generate_body(body));
        }
        doc.append(self.end_clause(
            self.rfind_kind(last_token, "end", 5),
            &["generate"],
            label.map(|label| self.identifier(label)),
        ))
    }

    fn format_case_generate(
        &self,
        generate: &CaseGenerateStatement,
        label: Option<&str>,
    ) -> Doc<'a> {
        let alternatives = generate
            .sels
            .alternatives
            .iter()
            .map(|alternative| ListItem {
                doc: self
                    .keyword("when")
                    .append(self.space())
                    .append(self.alternative_label(&alternative.item))
                    .append(self.format_choices(&alternative.choices))
                    .append(self.symbol(" =>"))
                    .append(self.format_generate_body(&alternative.item)),
                start: self.when_token(alternative.get_start_token()),
                end: alternative.get_end_token(),
            })
            .collect();
        let generate_token = generate.sels.expression.get_end_token() + 1;
        self.keyword("case")
            .append(self.space())
            .append(self.format_expression(generate.sels.expression.as_ref()))
            .append(self.space())
            .append(self.keyword("generate"))
            .append(self.trailing_comment(generate_token))
            .append(self.block_sections(alternatives))
            .append(self.end_clause(
                Some(generate.end_token),
                &["generate"],
                label.map(|label| self.identifier(label)),
            ))
    }

    /// `[declarations begin] statements [end [alternative_label];]` of a
    /// generate body.
    fn format_generate_body(&self, body: &GenerateBody) -> Doc<'a> {
        let declarations = self.optional(body.decl.as_ref(), |(declarations, begin)| {
            self.block_sections(self.declaration_sections(declarations))
                .append(self.break_keyword("begin", Some(*begin)))
        });
        let end = self.optional(body.end_token, |end| {
            let label = body
                .end_label
                .and_then(|label| self.source_text(label))
                .map(|label| self.identifier(label));
            self.end_clause(Some(end), &[], label)
        });
        declarations
            .append(self.format_concurrent_statements(&body.statements))
            .append(end)
    }
}
