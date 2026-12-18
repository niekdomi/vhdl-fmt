use vhdl_lang::ast::token_range::WithTokenSpan;
use vhdl_lang::ast::{
    AliasDeclaration, ArrayIndex, Attribute, AttributeDeclaration, AttributeSpecification,
    BindingIndication, ComponentDeclaration, ComponentSpecification, ConditionalExpression,
    ConfigurationSpecification, Declaration, ElementDeclaration, EntityAspect, EntityClass,
    EntityName, EnumerationLiteral, FileDeclaration, InstantiationList, LibraryClause,
    ModeViewDeclaration, ObjectDeclaration, PackageInstantiation, PhysicalTypeDeclaration,
    ProtectedTypeBody, ProtectedTypeDeclaration, ProtectedTypeDeclarativeItem, SubtypeIndication,
    TypeDeclaration, TypeDefinition, UseClause, VUnitBindingIndication,
};
use vhdl_lang::{HasTokenSpan, TokenId};

use crate::fmt::{Delims, Doc, Formatter, ListItem, ListLayout};

impl<'a> Formatter<'a> {
    // -------------------------------------------------------------------------
    // Declaration lists
    // -------------------------------------------------------------------------

    pub fn format_declarations(&self, decls: &[WithTokenSpan<Declaration>]) -> Doc<'a> {
        // `vhdl_lang` splits `attribute a of x, y : c is v;` into one
        // specification per name, all with the same span: put them back
        // together.
        let mut items: Vec<&[WithTokenSpan<Declaration>]> = Vec::new();
        let mut i = 0;
        while i < decls.len() {
            let span = decls[i].span;
            let len = decls[i..].iter().take_while(|d| d.span == span).count();
            items.push(&decls[i..i + len]);
            i += len;
        }
        self.format_item_list(
            &items,
            |d| (d[0].get_start_token(), d[0].get_end_token()),
            |d| matches!(d[0].item, Declaration::Object(_)).then_some(()),
            |f, run| {
                let objects: Vec<&ObjectDeclaration> = run
                    .iter()
                    .filter_map(|d| match &d[0].item {
                        Declaration::Object(obj) => Some(obj),
                        _ => None,
                    })
                    .collect();
                if objects.len() == run.len() {
                    f.format_object_declarations(&objects)
                } else {
                    run.iter().map(|d| f.format_declaration_group(d)).collect()
                }
            },
        )
    }

    /// Declarations that share one source span (see `format_declarations`).
    fn format_declaration_group(&self, group: &[WithTokenSpan<Declaration>]) -> Doc<'a> {
        let specs: Vec<&AttributeSpecification> = group
            .iter()
            .filter_map(|d| match &d.item {
                Declaration::Attribute(Attribute::Specification(spec)) => Some(spec),
                _ => None,
            })
            .collect();
        match specs.as_slice() {
            [first, _, ..] if specs.len() == group.len() => {
                self.format_attribute_specification(first, &specs)
            }
            _ => self.format_declaration(&group[0]),
        }
    }

    /// Declarations as one block section (`None` when there are none).
    pub fn declarations_section(
        &self,
        decls: &[WithTokenSpan<Declaration>],
    ) -> Option<ListItem<'a>> {
        let (first, last) = decls.first().zip(decls.last())?;
        Some(ListItem {
            doc: self.format_declarations(decls),
            start: first.get_start_token(),
            end: last.get_end_token(),
        })
    }

    pub fn format_declaration(&self, decl: &WithTokenSpan<Declaration>) -> Doc<'a> {
        match &decl.item {
            Declaration::Object(obj) => self.format_object_declarations(&[obj]).remove(0),
            Declaration::File(file) => self.format_file_declaration(file),
            Declaration::Type(type_decl) => self.format_type_declaration(type_decl),
            Declaration::Component(comp) => self.format_component_declaration(comp),
            Declaration::Attribute(Attribute::Declaration(decl)) => {
                self.format_attribute_declaration(decl)
            }
            Declaration::Attribute(Attribute::Specification(spec)) => {
                self.format_attribute_specification(spec, &[spec])
            }
            Declaration::Alias(alias) => self.format_alias_declaration(alias),
            Declaration::SubprogramDeclaration(sub) => self.format_subprogram_declaration(sub),
            Declaration::SubprogramInstantiation(inst) => {
                self.format_subprogram_instantiation(inst)
            }
            Declaration::SubprogramBody(body) => self.format_subprogram_body(body),
            Declaration::Use(use_clause) => self.format_use_clause(use_clause),
            Declaration::Package(pkg) => self.format_package_instantiation(pkg),
            Declaration::Configuration(config) => self.format_configuration_specification(config),
            Declaration::View(view) => self.format_view_declaration(view),
        }
    }

    // -------------------------------------------------------------------------
    // Object declarations (signal, variable, constant, shared variable)
    // -------------------------------------------------------------------------

    /// Format consecutive object declarations with aligned `:` and `:=`.
    /// A single declaration is simply a group of one.
    fn format_object_declarations(&self, objs: &[&ObjectDeclaration]) -> Vec<Doc<'a>> {
        let rows: Vec<_> =
            objs.iter()
                .map(|obj| {
                    let prefix = self.object_class_kw(obj.class).append(self.space()).append(
                        self.ident_list(obj.idents.iter().map(|id| id.tree.item.name_utf8())),
                    );
                    let subtype = self.format_subtype_indication(&obj.subtype_indication);
                    let default = obj.expression.as_ref().map(|e| self.format_default(e));
                    (self.doc_width(&prefix), prefix, self.doc_width(&subtype), subtype, default)
                })
                .collect();

        let max_prefix = rows.iter().map(|r| r.0).max().unwrap_or(0);
        let max_subtype = rows.iter().filter(|r| r.4.is_some()).map(|r| r.2).max().unwrap_or(0);

        rows.into_iter()
            .map(|(pw, prefix, sw, subtype, default)| {
                let default = self.opt(default, |d| self.pad(sw, max_subtype).append(d));
                prefix
                    .append(self.pad(pw, max_prefix))
                    .append(self.punct(" : "))
                    .append(subtype)
                    .append(default)
                    .append(self.punct(";"))
            })
            .collect()
    }

    /// ` := <expr>` for a default value.  Comments after `:=` or in front of
    /// the expression push the expression onto its own (indented) line.
    pub fn format_default(&self, expr: &WithTokenSpan<ConditionalExpression>) -> Doc<'a> {
        self.punct(" :=").append(self.after_token(expr.get_start_token() - 1, || {
            self.format_conditional_expression(expr.as_ref())
        }))
    }

    // -------------------------------------------------------------------------
    // File declarations
    // -------------------------------------------------------------------------

    fn format_file_declaration(&self, file: &FileDeclaration) -> Doc<'a> {
        let open_info = self.opt(file.open_info.as_ref(), |(_, expr)| {
            self.space()
                .append(self.kw("open"))
                .append(self.space())
                .append(self.format_expression(expr.as_ref()))
        });
        let file_name = self.opt(file.file_name.as_ref(), |(_, expr)| {
            self.space()
                .append(self.kw("is"))
                .append(self.space())
                .append(self.format_expression(expr.as_ref()))
        });
        self.kw("file")
            .append(self.space())
            .append(self.ident_list(file.idents.iter().map(|id| id.tree.item.name_utf8())))
            .append(self.punct(": "))
            .append(self.format_subtype_indication(&file.subtype_indication))
            .append(open_info)
            .append(file_name)
            .append(self.punct(";"))
    }

    // -------------------------------------------------------------------------
    // Type declarations
    // -------------------------------------------------------------------------

    pub fn format_type_declaration(&self, decl: &TypeDeclaration) -> Doc<'a> {
        let name_str = decl.ident.tree.item.name_utf8();
        let name = self.ident(&name_str);
        let end = || self.rfind_kind(decl.get_end_token(), "end", 5);
        let keyword = match &decl.def {
            TypeDefinition::Incomplete(_) => {
                return self.kw("type").append(self.space()).append(name).append(self.punct(";"));
            }
            TypeDefinition::Subtype(_) => "subtype",
            _ => "type",
        };
        // Built after the comments around `is` are taken (see `after_token`).
        let def = || match &decl.def {
            TypeDefinition::Incomplete(_) => self.nil(),
            TypeDefinition::Subtype(subtype) => self.format_subtype_indication(subtype),
            TypeDefinition::Enumeration(_) => self.format_enumeration(decl),
            TypeDefinition::Numeric(range) => {
                self.kw("range").append(self.space()).append(self.format_range(range))
            }
            TypeDefinition::Physical(phys) => self.format_physical_type(phys, &name_str, end()),
            TypeDefinition::Array(indices, _, subtype) => self.format_array_type(indices, subtype),
            TypeDefinition::Record(elements) => {
                let record_token = self.find_kind(decl.ident.tree.token, "record", 2);
                self.format_record_type(elements, &name_str, record_token, end())
            }
            TypeDefinition::Access(subtype) => self
                .kw("access")
                .append(self.space())
                .append(self.format_subtype_indication(subtype)),
            TypeDefinition::File(name) => self
                .kws(&["file", "of"])
                .append(self.space())
                .append(self.format_name(&name.item)),
            TypeDefinition::Protected(prot) => {
                self.format_protected_type_declaration(prot, &name_str, end())
            }
            TypeDefinition::ProtectedBody(body) => {
                self.format_protected_type_body(body, &name_str, end())
            }
        };
        self.kw(keyword)
            .append(self.space())
            .append(name)
            .append(self.space())
            .append(self.kw("is"))
            .append(self.after_token(decl.ident.tree.token + 1, def))
            .append(self.punct(";"))
    }

    fn format_enumeration(&self, decl: &TypeDeclaration) -> Doc<'a> {
        let TypeDefinition::Enumeration(literals) = &decl.def else {
            return self.nil();
        };
        let items: Vec<ListItem<'a>> = literals
            .iter()
            .map(|l| ListItem {
                doc: match &l.tree.item {
                    EnumerationLiteral::Identifier(sym) => self.ident(&sym.name_utf8()),
                    EnumerationLiteral::Character(c) => self.text(format!("'{}'", *c as char)),
                },
                start: l.tree.token,
                end: l.tree.token,
            })
            .collect();
        let seps: Vec<TokenId> = literals.iter().map(|l| l.tree.token + 1).collect();
        let delims = self
            .find_kind(decl.ident.tree.token, "(", 2)
            .zip(literals.last().map(|l| l.tree.token + 1))
            .map(|(open, close)| Delims { open, close });
        self.separated_list(items, &seps, ",", delims, ListLayout::Fit)
    }

    fn format_physical_type(
        &self,
        phys: &PhysicalTypeDeclaration,
        type_name: &str,
        end: Option<TokenId>,
    ) -> Doc<'a> {
        let primary = self
            .ident(&phys.primary_unit.tree.item.name_utf8())
            .append(self.punct(";"))
            .append(self.trailing_comment(phys.primary_unit.tree.token + 1));
        let secondary = phys.secondary_units.iter().map(|(ident, literal)| {
            self.leading_comments(ident.tree.token)
                .append(self.ident(&ident.tree.item.name_utf8()))
                .append(self.punct(" = "))
                .append(self.format_physical_literal(literal.get_start_token(), &literal.item))
                .append(self.punct(";"))
                .append(self.trailing_comment(literal.get_end_token() + 1))
        });
        let units = std::iter::once(primary).chain(secondary);

        self.kw("range")
            .append(self.space())
            .append(self.format_range(&phys.range))
            .append(self.break_kw("units", Some(phys.units_token)))
            .append(self.nest(self.hardline().append(self.join_hardline(units))))
            .append(self.break_kw("end", end))
            .append(self.space())
            .append(self.kw("units"))
            .append(self.space())
            .append(self.ident(type_name))
    }

    fn format_array_type(&self, indices: &[ArrayIndex], subtype: &SubtypeIndication) -> Doc<'a> {
        let index_docs = indices.iter().map(|idx| match idx {
            ArrayIndex::IndexSubtypeDefintion(name) => self
                .format_name(&name.item)
                .append(self.space())
                .append(self.kw("range"))
                .append(self.punct(" <>")),
            ArrayIndex::Discrete(range) => self.format_discrete_range(&range.item),
        });
        self.kw("array")
            .append(self.space())
            .append(self.parens(self.intersperse(index_docs, self.text(", "))))
            .append(
                self.nest(
                    self.line()
                        .append(self.kw("of"))
                        .append(self.space())
                        .append(self.format_subtype_indication(subtype)),
                ),
            )
            .group()
    }

    fn format_record_type(
        &self,
        elements: &[ElementDeclaration],
        type_name: &str,
        record_token: Option<TokenId>,
        end: Option<TokenId>,
    ) -> Doc<'a> {
        let body = self.format_item_list(
            elements,
            |e| (e.get_start_token(), e.get_end_token()),
            |_| Some(()),
            super::Formatter::format_element_declarations,
        );
        let body = if elements.is_empty() { self.nil() } else { self.indented(body) };
        self.kw("record")
            .append(self.opt(record_token, |t| self.trailing_comment(t)))
            .append(body)
            .append(self.break_kw("end", end))
            .append(self.space())
            .append(self.kw("record"))
            .append(self.space())
            .append(self.ident(type_name))
    }

    /// Record elements with aligned `:` (a single element is a group of one).
    fn format_element_declarations(&self, elements: &[ElementDeclaration]) -> Vec<Doc<'a>> {
        let rows: Vec<_> = elements
            .iter()
            .map(|e| {
                let idents = self.ident_list(e.idents.iter().map(|id| id.tree.item.name_utf8()));
                (self.doc_width(&idents), idents, self.format_subtype_indication(&e.subtype))
            })
            .collect();
        let max = rows.iter().map(|r| r.0).max().unwrap_or(0);
        rows.into_iter()
            .map(|(w, idents, subtype)| {
                idents
                    .append(self.pad(w, max))
                    .append(self.punct(" : "))
                    .append(subtype)
                    .append(self.punct(";"))
            })
            .collect()
    }

    fn format_protected_type_declaration(
        &self,
        prot: &ProtectedTypeDeclaration,
        type_name: &str,
        end: Option<TokenId>,
    ) -> Doc<'a> {
        let body = self.format_item_list(
            &prot.items,
            |item| match item {
                ProtectedTypeDeclarativeItem::Subprogram(sub) => {
                    (sub.get_start_token(), sub.get_end_token())
                }
            },
            |_| None::<()>,
            |f, run| {
                run.iter()
                    .map(|item| match item {
                        ProtectedTypeDeclarativeItem::Subprogram(sub) => {
                            f.format_subprogram_declaration(sub)
                        }
                    })
                    .collect()
            },
        );
        let body = if prot.items.is_empty() { self.nil() } else { self.indented(body) };
        self.kw("protected")
            .append(body)
            .append(self.break_kw("end", end))
            .append(self.space())
            .append(self.kw("protected"))
            .append(self.space())
            .append(self.ident(type_name))
    }

    fn format_protected_type_body(
        &self,
        body: &ProtectedTypeBody,
        type_name: &str,
        end: Option<TokenId>,
    ) -> Doc<'a> {
        self.kws(&["protected", "body"])
            .append(
                self.block_sections(self.declarations_section(&body.decl).into_iter().collect()),
            )
            .append(self.break_kw("end", end))
            .append(self.space())
            .append(self.kws(&["protected", "body"]))
            .append(self.space())
            .append(self.ident(type_name))
    }

    // -------------------------------------------------------------------------
    // Component declarations
    // -------------------------------------------------------------------------

    fn format_component_declaration(&self, comp: &ComponentDeclaration) -> Doc<'a> {
        let name = || self.ident(&comp.ident.tree.item.name_utf8());
        let mut sections = Vec::new();
        sections.extend(comp.generic_list.as_ref().map(|g| self.interface_clause("generic", g)));
        sections.extend(comp.port_list.as_ref().map(|p| self.interface_clause("port", p)));
        self.kw("component")
            .append(self.space())
            .append(name())
            .append(self.space())
            .append(self.kw("is"))
            .append(self.opt(comp.is_token, |t| self.trailing_comment(t)))
            .append(self.block_sections(sections))
            .append(self.end_clause(Some(comp.end_token), &["component"], Some(name())))
    }

    // -------------------------------------------------------------------------
    // Attribute declarations and specifications
    // -------------------------------------------------------------------------

    fn format_attribute_declaration(&self, decl: &AttributeDeclaration) -> Doc<'a> {
        self.kw("attribute")
            .append(self.space())
            .append(self.ident(&decl.ident.tree.item.name_utf8()))
            .append(self.punct(": "))
            .append(self.format_name(&decl.type_mark.item))
            .append(self.punct(";"))
    }

    /// `attribute a of <names> : class is value;`, where `names` are the
    /// entity names of all specifications in `group`.
    fn format_attribute_specification(
        &self,
        spec: &AttributeSpecification,
        group: &[&AttributeSpecification],
    ) -> Doc<'a> {
        let names = group.iter().map(|s| match &s.entity_name {
            EntityName::Name(name) => self
                .designator(&name.designator.item.item)
                .append(self.opt(name.signature.as_ref(), |sig| self.format_signature(sig))),
            EntityName::All => self.kw("all"),
            EntityName::Others => self.kw("others"),
        });
        let entity_name = self.intersperse(names, self.text(", "));
        self.kw("attribute")
            .append(self.space())
            .append(self.ident(&spec.ident.item.item.name_utf8()))
            .append(self.space())
            .append(self.kw("of"))
            .append(self.space())
            .append(entity_name)
            .append(self.punct(": "))
            .append(self.kw(entity_class_str(spec.entity_class)))
            .append(self.space())
            .append(self.kw("is"))
            .append(self.space())
            .append(self.format_conditional_expression(spec.expr.as_ref()))
            .append(self.punct(";"))
    }

    // -------------------------------------------------------------------------
    // Alias declarations
    // -------------------------------------------------------------------------

    fn format_alias_declaration(&self, alias: &AliasDeclaration) -> Doc<'a> {
        let subtype = self.opt(alias.subtype_indication.as_ref(), |s| {
            self.punct(" : ").append(self.format_subtype_indication(s))
        });
        self.kw("alias")
            .append(self.space())
            .append(self.designator(&alias.designator.tree.item))
            .append(subtype)
            .append(self.space())
            .append(self.kw("is"))
            .append(self.space())
            .append(self.format_name(&alias.name.item))
            .append(self.opt(alias.signature.as_ref(), |sig| self.format_signature(sig)))
            .append(self.punct(";"))
    }

    // -------------------------------------------------------------------------
    // Use / library clauses
    // -------------------------------------------------------------------------

    #[must_use]
    pub fn format_use_clause(&self, clause: &UseClause) -> Doc<'a> {
        self.kw("use")
            .append(self.space())
            .append(self.format_name_list(&clause.name_list))
            .append(self.punct(";"))
    }

    #[must_use]
    pub fn format_library_clause(&self, clause: &LibraryClause) -> Doc<'a> {
        self.kw("library")
            .append(self.space())
            .append(self.ident_list(clause.name_list.iter().map(|id| id.item.item.name_utf8())))
            .append(self.punct(";"))
    }

    // -------------------------------------------------------------------------
    // Package instantiation
    // -------------------------------------------------------------------------

    pub fn format_package_instantiation(&self, pkg: &PackageInstantiation) -> Doc<'a> {
        self.kw("package")
            .append(self.space())
            .append(self.ident(&pkg.ident.tree.item.name_utf8()))
            .append(self.space())
            .append(self.kws(&["is", "new"]))
            .append(self.space())
            .append(self.format_name(&pkg.package_name.item))
            .append(self.opt(pkg.generic_map.as_ref(), |gm| {
                self.space().append(self.format_named_map_aspect("generic", gm))
            }))
            .append(self.punct(";"))
    }

    // -------------------------------------------------------------------------
    // Configuration specification (`for … use …`)
    // -------------------------------------------------------------------------

    fn format_configuration_specification(&self, config: &ConfigurationSpecification) -> Doc<'a> {
        let mut body = vec![self.format_binding_indication(&config.bind_ind)];
        body.extend(config.vunit_bind_inds.iter().map(|v| self.format_vunit_binding_indication(v)));
        let end_for = self.opt(config.end_token, |end| self.end_clause(Some(end), &["for"], None));
        self.kw("for")
            .append(self.space())
            .append(self.format_component_specification(&config.spec))
            .append(self.indented(self.join_hardline(body)))
            .append(end_for)
    }

    pub fn format_component_specification(&self, spec: &ComponentSpecification) -> Doc<'a> {
        let list = match &spec.instantiation_list {
            InstantiationList::Labels(labels) => {
                self.ident_list(labels.iter().map(|l| l.item.name_utf8()))
            }
            InstantiationList::Others => self.kw("others"),
            InstantiationList::All => self.kw("all"),
        };
        list.append(self.punct(": "))
            .append(self.format_name(&spec.component_name.item))
    }

    pub fn format_binding_indication(&self, bind: &BindingIndication) -> Doc<'a> {
        let aspect = self.opt(bind.entity_aspect.as_ref(), |aspect| {
            let aspect_doc = match aspect {
                EntityAspect::Entity(name, arch) => self
                    .kw("entity")
                    .append(self.space())
                    .append(self.format_name(&name.item))
                    .append(
                        self.opt(arch.as_ref(), |a| self.parens(self.ident(&a.item.name_utf8()))),
                    ),
                EntityAspect::Configuration(name) => self
                    .kw("configuration")
                    .append(self.space())
                    .append(self.format_name(&name.item)),
                EntityAspect::Open => self.kw("open"),
            };
            self.kw("use").append(self.space()).append(aspect_doc)
        });
        let maps: Vec<Doc<'a>> = [("generic", &bind.generic_map), ("port", &bind.port_map)]
            .into_iter()
            .filter_map(|(kw, map)| map.as_ref().map(|m| self.format_named_map_aspect(kw, m)))
            .collect();
        // The `;` ends the whole binding indication.
        let has_aspect = bind.entity_aspect.is_some();
        let maps = if maps.is_empty() {
            self.nil()
        } else if has_aspect {
            self.indented(self.join_hardline(maps))
        } else {
            self.join_hardline(maps)
        };
        aspect.append(maps).append(self.punct(";"))
    }

    #[must_use]
    pub fn format_vunit_binding_indication(&self, vunit: &VUnitBindingIndication) -> Doc<'a> {
        self.kws(&["use", "vunit"])
            .append(self.space())
            .append(self.format_name_list(&vunit.vunit_list))
            .append(self.punct(";"))
    }

    // -------------------------------------------------------------------------
    // Mode view declarations
    // -------------------------------------------------------------------------

    fn format_view_declaration(&self, view: &ModeViewDeclaration) -> Doc<'a> {
        let name = || self.ident(&view.ident.tree.item.name_utf8());
        let elements = view.elements.iter().map(|e| self.format_mode_view_element(e));
        let body = if view.elements.is_empty() {
            self.nil()
        } else {
            self.indented(self.join_hardline(elements))
        };
        self.kw("view")
            .append(self.space())
            .append(name())
            .append(self.space())
            .append(self.kw("of"))
            .append(self.space())
            .append(self.format_subtype_indication(&view.typ))
            .append(self.space())
            .append(self.kw("is"))
            .append(self.trailing_comment(view.is_token))
            .append(body)
            .append(self.end_clause(Some(view.end_token), &["view"], Some(name())))
    }
}

const fn entity_class_str(class: EntityClass) -> &'static str {
    match class {
        EntityClass::Entity => "entity",
        EntityClass::Architecture => "architecture",
        EntityClass::Configuration => "configuration",
        EntityClass::Procedure => "procedure",
        EntityClass::Function => "function",
        EntityClass::Package => "package",
        EntityClass::Type => "type",
        EntityClass::Subtype => "subtype",
        EntityClass::Constant => "constant",
        EntityClass::Signal => "signal",
        EntityClass::Variable => "variable",
        EntityClass::Component => "component",
        EntityClass::Label => "label",
        EntityClass::Literal => "literal",
        EntityClass::Units => "units",
        EntityClass::File => "file",
    }
}
