use vhdl_lang::ast::{
    AnyDesignUnit, AnyPrimaryUnit, AnySecondaryUnit, ArchitectureBody, BlockConfiguration,
    ComponentConfiguration, ConfigurationDeclaration, ConfigurationItem, ContextDeclaration,
    ContextItem, ContextReference, EntityDeclaration, PackageBody, PackageDeclaration,
};
use vhdl_lang::{HasTokenSpan, TokenId};

use crate::fmt::{Doc, Formatter, ListItem};

impl<'a> Formatter<'a> {
    // -------------------------------------------------------------------------
    // Entry point
    // -------------------------------------------------------------------------

    pub fn format_design_unit(&self, unit: &AnyDesignUnit) -> Doc<'a> {
        let doc = match unit {
            AnyDesignUnit::Primary(primary) => match primary {
                AnyPrimaryUnit::Entity(entity) => self.format_entity(entity),
                AnyPrimaryUnit::Configuration(configuration) => {
                    self.format_configuration(configuration)
                }
                AnyPrimaryUnit::Package(package) => self.format_package(package),
                AnyPrimaryUnit::PackageInstance(instance) => self
                    .format_context_clause(&instance.context_clause, instance.get_start_token())
                    .append(self.leading_comments(instance.get_start_token()))
                    .append(self.format_package_instantiation(instance)),
                AnyPrimaryUnit::Context(context) => self.format_context(context),
            },
            AnyDesignUnit::Secondary(secondary) => match secondary {
                AnySecondaryUnit::Architecture(architecture) => {
                    self.format_architecture(architecture)
                }
                AnySecondaryUnit::PackageBody(body) => self.format_package_body(body),
            },
        };
        self.with_leftover_comments(unit, doc)
    }

    /// `<context clause><leading comments><header> is<comment>`: the opening
    /// line shared by all design units.
    fn unit_header(
        &self,
        context: &[ContextItem],
        start: TokenId,
        header: Doc<'a>,
        is_token: Option<TokenId>,
    ) -> Doc<'a> {
        self.format_context_clause(context, start)
            .append(self.leading_comments(start))
            .append(header)
            .append(self.space())
            .append(self.keyword("is"))
            .append(self.optional(is_token, |token| self.trailing_comment(token)))
    }

    // -------------------------------------------------------------------------
    // Context clause (library / use / context items before a unit)
    // -------------------------------------------------------------------------

    /// The context clause followed by a line break (and a blank line when
    /// the source had one before the unit keyword `unit_start`).
    fn format_context_clause(&self, clause: &[ContextItem], unit_start: TokenId) -> Doc<'a> {
        let Some(last) = clause.last() else {
            return self.nil();
        };
        let blank_line = if self.has_blank_line_between(last.get_end_token(), unit_start) {
            self.hardline()
        } else {
            self.nil()
        };
        self.format_context_items(clause).append(self.hardline()).append(blank_line)
    }

    fn format_context_items(&self, items: &[ContextItem]) -> Doc<'a> {
        self.format_item_list(
            items,
            |item| (item.get_start_token(), item.get_end_token()),
            |_| None::<()>,
            |formatter, run| run.iter().map(|item| formatter.format_context_item(item)).collect(),
        )
    }

    fn format_context_item(&self, item: &ContextItem) -> Doc<'a> {
        match item {
            ContextItem::Library(library) => self.format_library_clause(library),
            ContextItem::Use(use_clause) => self.format_use_clause(use_clause),
            ContextItem::Context(context) => self.format_context_reference(context),
        }
    }

    fn format_context_reference(&self, reference: &ContextReference) -> Doc<'a> {
        self.keyword("context")
            .append(self.space())
            .append(self.format_name_list(&reference.name_list))
            .append(self.symbol(";"))
    }

    // -------------------------------------------------------------------------
    // Entity
    // -------------------------------------------------------------------------

    fn format_entity(&self, entity: &EntityDeclaration) -> Doc<'a> {
        let name = || self.declared_identifier(&entity.ident);
        let mut sections = Vec::new();
        sections.extend(
            entity
                .generic_clause
                .as_ref()
                .map(|clause| self.interface_clause("generic", clause)),
        );
        sections.extend(
            entity.port_clause.as_ref().map(|clause| self.interface_clause("port", clause)),
        );
        sections.extend(self.declarations_section(&entity.decl));

        // An empty statement part is dropped, unless `begin` carries comments.
        let keep_begin = !entity.statements.is_empty()
            || entity.begin_token.is_some_and(|token| self.has_comments_in_span(token, token));
        let statements = if keep_begin {
            self.break_keyword("begin", entity.begin_token)
                .append(self.format_concurrent_statements(&entity.statements))
        } else {
            self.nil()
        };

        let header = self.keyword("entity").append(self.space()).append(name());
        self.unit_header(
            &entity.context_clause,
            entity.get_start_token(),
            header,
            Some(entity.is_token()),
        )
        .append(self.block_sections(sections))
        .append(statements)
        .append(self.end_clause(Some(entity.end_token), &["entity"], Some(name())))
    }

    // -------------------------------------------------------------------------
    // Architecture
    // -------------------------------------------------------------------------

    fn format_architecture(&self, architecture: &ArchitectureBody) -> Doc<'a> {
        let name = || self.declared_identifier(&architecture.ident);
        let header = self
            .keyword("architecture")
            .append(self.space())
            .append(name())
            .append(self.space())
            .append(self.keyword("of"))
            .append(self.space())
            .append(self.identifier(&architecture.entity_name.item.item.name_utf8()));
        self.unit_header(
            &architecture.context_clause,
            architecture.get_start_token(),
            header,
            Some(architecture.is_token()),
        )
        .append(self.block_sections(self.declaration_sections(&architecture.decl)))
        .append(self.break_keyword("begin", Some(architecture.begin_token)))
        .append(self.format_concurrent_statements(&architecture.statements))
        .append(self.end_clause(
            Some(architecture.end_token),
            &["architecture"],
            Some(name()),
        ))
    }

    // -------------------------------------------------------------------------
    // Packages
    // -------------------------------------------------------------------------

    fn format_package(&self, package: &PackageDeclaration) -> Doc<'a> {
        let name = || self.declared_identifier(&package.ident);
        let mut sections = Vec::new();
        sections.extend(
            package
                .generic_clause
                .as_ref()
                .map(|clause| self.interface_clause("generic", clause)),
        );
        sections.extend(self.declarations_section(&package.decl));

        let start = package.get_start_token();
        let header = self.keyword("package").append(self.space()).append(name());
        self.unit_header(&package.context_clause, start, header, self.find_kind(start, "is", 3))
            .append(self.block_sections(sections))
            .append(self.end_clause(Some(package.end_token), &["package"], Some(name())))
    }

    fn format_package_body(&self, body: &PackageBody) -> Doc<'a> {
        let name = || self.declared_identifier(&body.ident);
        let start = body.get_start_token();
        let header = self.keywords(&["package", "body"]).append(self.space()).append(name());
        self.unit_header(&body.context_clause, start, header, self.find_kind(start, "is", 4))
            .append(self.block_sections(self.declaration_sections(&body.decl)))
            .append(self.end_clause(Some(body.end_token), &["package", "body"], Some(name())))
    }

    // -------------------------------------------------------------------------
    // Context declaration
    // -------------------------------------------------------------------------

    fn format_context(&self, context: &ContextDeclaration) -> Doc<'a> {
        let name = || self.declared_identifier(&context.ident);
        let items = context.items.first().zip(context.items.last()).map(|(first, last)| ListItem {
            doc: self.format_context_items(&context.items),
            start: first.get_start_token(),
            end: last.get_end_token(),
        });
        let header = self.keyword("context").append(self.space()).append(name());
        self.unit_header(
            &[],
            context.get_start_token(),
            header,
            self.find_kind(context.ident.tree.token, "is", 1),
        )
        .append(self.block_sections(items.into_iter().collect()))
        .append(self.end_clause(Some(context.end_token), &["context"], Some(name())))
    }

    // -------------------------------------------------------------------------
    // Configuration declaration
    // -------------------------------------------------------------------------

    fn format_configuration(&self, configuration: &ConfigurationDeclaration) -> Doc<'a> {
        let name = || self.declared_identifier(&configuration.ident);
        let mut sections = Vec::new();
        sections.extend(self.declarations_section(&configuration.decl));
        sections.extend(
            configuration.vunit_bind_inds.iter().map(|vunit| {
                ListItem::for_node(vunit, self.format_vunit_binding_indication(vunit))
            }),
        );
        sections.push(ListItem::for_node(
            &configuration.block_config,
            self.format_block_configuration(&configuration.block_config),
        ));

        let header = self
            .keyword("configuration")
            .append(self.space())
            .append(name())
            .append(self.space())
            .append(self.keyword("of"))
            .append(self.space())
            .append(self.format_name(&configuration.entity_name.item));
        let is_token = self.find_kind(configuration.entity_name.get_end_token(), "is", 1);
        self.unit_header(
            &configuration.context_clause,
            configuration.get_start_token(),
            header,
            is_token,
        )
        .append(self.block_sections(sections))
        .append(self.end_clause(
            Some(configuration.end_token),
            &["configuration"],
            Some(name()),
        ))
    }

    fn format_block_configuration(&self, block: &BlockConfiguration) -> Doc<'a> {
        let mut sections: Vec<ListItem<'a>> = block
            .use_clauses
            .iter()
            .map(|use_clause| ListItem::for_node(use_clause, self.format_use_clause(use_clause)))
            .collect();
        sections.extend(block.items.iter().map(|item| match item {
            ConfigurationItem::Block(inner) => {
                ListItem::for_node(inner, self.format_block_configuration(inner))
            }
            ConfigurationItem::Component(component) => {
                ListItem::for_node(component, self.format_component_configuration(component))
            }
        }));

        self.keyword("for")
            .append(self.space())
            .append(self.format_name(&block.block_spec.item))
            .append(self.trailing_comment(block.block_spec.get_end_token()))
            .append(self.block_sections(sections))
            .append(self.end_clause(
                self.rfind_kind(block.get_end_token(), "end", 5),
                &["for"],
                None,
            ))
    }

    fn format_component_configuration(&self, component: &ComponentConfiguration) -> Doc<'a> {
        let mut sections = Vec::new();
        sections.extend(
            component.bind_ind.as_ref().map(|binding| {
                ListItem::for_node(binding, self.format_binding_indication(binding))
            }),
        );
        sections.extend(
            component.vunit_bind_inds.iter().map(|vunit| {
                ListItem::for_node(vunit, self.format_vunit_binding_indication(vunit))
            }),
        );
        sections.extend(
            component
                .block_config
                .as_ref()
                .map(|block| ListItem::for_node(block, self.format_block_configuration(block))),
        );

        self.keyword("for")
            .append(self.space())
            .append(self.format_component_specification(&component.spec))
            .append(self.block_sections(sections))
            .append(self.end_clause(
                self.rfind_kind(component.get_end_token(), "end", 5),
                &["for"],
                None,
            ))
    }
}
