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
            AnyDesignUnit::Primary(p) => match p {
                AnyPrimaryUnit::Entity(e) => self.format_entity(e),
                AnyPrimaryUnit::Configuration(c) => self.format_configuration(c),
                AnyPrimaryUnit::Package(p) => self.format_package(p),
                AnyPrimaryUnit::PackageInstance(p) => self
                    .format_context_clause(&p.context_clause, p.get_start_token())
                    .append(self.leading_comments(p.get_start_token()))
                    .append(self.format_package_instantiation(p)),
                AnyPrimaryUnit::Context(c) => self.format_context(c),
            },
            AnyDesignUnit::Secondary(s) => match s {
                AnySecondaryUnit::Architecture(a) => self.format_architecture(a),
                AnySecondaryUnit::PackageBody(b) => self.format_package_body(b),
            },
        };
        self.with_trailing_comments(unit, doc)
    }

    /// `<context clause><leading comments><words> is<comment>`: the opening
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
            .append(self.kw("is"))
            .append(self.opt(is_token, |t| self.trailing_comment(t)))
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
        let blank = if self.has_blank_before(last.get_end_token(), unit_start) {
            self.hardline()
        } else {
            self.nil()
        };
        self.format_context_items(clause).append(self.hardline()).append(blank)
    }

    fn format_context_items(&self, items: &[ContextItem]) -> Doc<'a> {
        self.format_item_list(
            items,
            |item| (item.get_start_token(), item.get_end_token()),
            |_| None::<()>,
            |f, run| run.iter().map(|item| f.format_context_item(item)).collect(),
        )
    }

    fn format_context_item(&self, item: &ContextItem) -> Doc<'a> {
        match item {
            ContextItem::Library(lib) => self.format_library_clause(lib),
            ContextItem::Use(use_clause) => self.format_use_clause(use_clause),
            ContextItem::Context(ctx) => self.format_context_reference(ctx),
        }
    }

    fn format_context_reference(&self, ctx: &ContextReference) -> Doc<'a> {
        self.kw("context")
            .append(self.space())
            .append(self.format_name_list(&ctx.name_list))
            .append(self.punct(";"))
    }

    // -------------------------------------------------------------------------
    // Entity
    // -------------------------------------------------------------------------

    fn format_entity(&self, entity: &EntityDeclaration) -> Doc<'a> {
        let name = || self.ident(&entity.ident.tree.item.name_utf8());
        let mut sections = Vec::new();
        sections
            .extend(entity.generic_clause.as_ref().map(|g| self.interface_clause("generic", g)));
        sections.extend(entity.port_clause.as_ref().map(|p| self.interface_clause("port", p)));
        sections.extend(self.declarations_section(&entity.decl));

        // An empty statement part is dropped, unless `begin` carries comments.
        let keep_begin = !entity.statements.is_empty()
            || entity.begin_token.is_some_and(|t| self.has_comments_in_span(t, t));
        let statements = if keep_begin {
            self.break_kw("begin", entity.begin_token)
                .append(self.format_concurrent_statements(&entity.statements))
        } else {
            self.nil()
        };

        let header = self.kw("entity").append(self.space()).append(name());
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

    fn format_architecture(&self, arch: &ArchitectureBody) -> Doc<'a> {
        let name = || self.ident(&arch.ident.tree.item.name_utf8());
        let header = self
            .kw("architecture")
            .append(self.space())
            .append(name())
            .append(self.space())
            .append(self.kw("of"))
            .append(self.space())
            .append(self.ident(&arch.entity_name.item.item.name_utf8()));
        self.unit_header(
            &arch.context_clause,
            arch.get_start_token(),
            header,
            Some(arch.is_token()),
        )
        .append(self.block_sections(self.declarations_section(&arch.decl).into_iter().collect()))
        .append(self.break_kw("begin", Some(arch.begin_token)))
        .append(self.format_concurrent_statements(&arch.statements))
        .append(self.end_clause(Some(arch.end_token), &["architecture"], Some(name())))
    }

    // -------------------------------------------------------------------------
    // Packages
    // -------------------------------------------------------------------------

    fn format_package(&self, pkg: &PackageDeclaration) -> Doc<'a> {
        let name = || self.ident(&pkg.ident.tree.item.name_utf8());
        let mut sections = Vec::new();
        sections.extend(pkg.generic_clause.as_ref().map(|g| self.interface_clause("generic", g)));
        sections.extend(self.declarations_section(&pkg.decl));

        let start = pkg.get_start_token();
        let header = self.kw("package").append(self.space()).append(name());
        self.unit_header(&pkg.context_clause, start, header, self.find_kind(start, "is", 3))
            .append(self.block_sections(sections))
            .append(self.end_clause(Some(pkg.end_token), &["package"], Some(name())))
    }

    fn format_package_body(&self, body: &PackageBody) -> Doc<'a> {
        let name = || self.ident(&body.ident.tree.item.name_utf8());
        let start = body.get_start_token();
        let header = self.kws(&["package", "body"]).append(self.space()).append(name());
        self.unit_header(&body.context_clause, start, header, self.find_kind(start, "is", 4))
            .append(
                self.block_sections(self.declarations_section(&body.decl).into_iter().collect()),
            )
            .append(self.end_clause(Some(body.end_token), &["package", "body"], Some(name())))
    }

    // -------------------------------------------------------------------------
    // Context declaration
    // -------------------------------------------------------------------------

    fn format_context(&self, ctx: &ContextDeclaration) -> Doc<'a> {
        let name = || self.ident(&ctx.ident.tree.item.name_utf8());
        let items = ctx.items.first().zip(ctx.items.last()).map(|(first, last)| ListItem {
            doc: self.format_context_items(&ctx.items),
            start: first.get_start_token(),
            end: last.get_end_token(),
        });
        let header = self.kw("context").append(self.space()).append(name());
        self.unit_header(
            &[],
            ctx.get_start_token(),
            header,
            self.find_kind(ctx.ident.tree.token, "is", 1),
        )
        .append(self.block_sections(items.into_iter().collect()))
        .append(self.end_clause(Some(ctx.end_token), &["context"], Some(name())))
    }

    // -------------------------------------------------------------------------
    // Configuration declaration
    // -------------------------------------------------------------------------

    fn format_configuration(&self, config: &ConfigurationDeclaration) -> Doc<'a> {
        let name = || self.ident(&config.ident.tree.item.name_utf8());
        let mut sections = Vec::new();
        sections.extend(self.declarations_section(&config.decl));
        sections.extend(config.vunit_bind_inds.iter().map(|v| ListItem {
            doc: self.format_vunit_binding_indication(v),
            start: v.get_start_token(),
            end: v.get_end_token(),
        }));
        sections.push(ListItem {
            doc: self.format_block_configuration(&config.block_config),
            start: config.block_config.get_start_token(),
            end: config.block_config.get_end_token(),
        });

        let header = self
            .kw("configuration")
            .append(self.space())
            .append(name())
            .append(self.space())
            .append(self.kw("of"))
            .append(self.space())
            .append(self.format_name(&config.entity_name.item));
        let is_token = self.find_kind(config.entity_name.get_end_token(), "is", 1);
        self.unit_header(&config.context_clause, config.get_start_token(), header, is_token)
            .append(self.block_sections(sections))
            .append(self.end_clause(Some(config.end_token), &["configuration"], Some(name())))
    }

    fn format_block_configuration(&self, block: &BlockConfiguration) -> Doc<'a> {
        let mut sections: Vec<ListItem<'a>> = block
            .use_clauses
            .iter()
            .map(|u| ListItem {
                doc: self.format_use_clause(u),
                start: u.get_start_token(),
                end: u.get_end_token(),
            })
            .collect();
        sections.extend(block.items.iter().map(|item| {
            let (doc, start, end) = match item {
                ConfigurationItem::Block(b) => {
                    (self.format_block_configuration(b), b.get_start_token(), b.get_end_token())
                }
                ConfigurationItem::Component(c) => {
                    (self.format_component_configuration(c), c.get_start_token(), c.get_end_token())
                }
            };
            ListItem { doc, start, end }
        }));

        self.kw("for")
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

    fn format_component_configuration(&self, comp: &ComponentConfiguration) -> Doc<'a> {
        let mut sections = Vec::new();
        sections.extend(comp.bind_ind.as_ref().map(|b| ListItem {
            doc: self.format_binding_indication(b),
            start: b.get_start_token(),
            end: b.get_end_token(),
        }));
        sections.extend(comp.vunit_bind_inds.iter().map(|v| ListItem {
            doc: self.format_vunit_binding_indication(v),
            start: v.get_start_token(),
            end: v.get_end_token(),
        }));
        sections.extend(comp.block_config.as_ref().map(|b| ListItem {
            doc: self.format_block_configuration(b),
            start: b.get_start_token(),
            end: b.get_end_token(),
        }));

        self.kw("for")
            .append(self.space())
            .append(self.format_component_specification(&comp.spec))
            .append(self.block_sections(sections))
            .append(self.end_clause(
                self.rfind_kind(comp.get_end_token(), "end", 5),
                &["for"],
                None,
            ))
    }
}
