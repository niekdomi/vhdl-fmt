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

use crate::fmt::{Delimiters, Doc, Formatter, ListItem, ListLayout};

impl<'a> Formatter<'a> {
    // -------------------------------------------------------------------------
    // Declaration lists
    // -------------------------------------------------------------------------

    pub fn format_declarations(&self, declarations: &[WithTokenSpan<Declaration>]) -> Doc<'a> {
        // `vhdl_lang` splits `attribute a of x, y : c is v;` into one
        // specification per name, all with the same span: put them back
        // together.
        let groups: Vec<&[WithTokenSpan<Declaration>]> =
            declarations.chunk_by(|first, second| first.span == second.span).collect();
        self.format_item_list(
            &groups,
            |group| (group[0].get_start_token(), group[0].get_end_token()),
            |group| matches!(group[0].item, Declaration::Object(_)).then_some(()),
            |formatter, run| {
                let objects: Vec<&ObjectDeclaration> = run
                    .iter()
                    .filter_map(|group| match &group[0].item {
                        Declaration::Object(object) => Some(object),
                        _ => None,
                    })
                    .collect();
                if objects.len() == run.len() {
                    formatter.format_object_declarations(&objects)
                } else {
                    run.iter().map(|group| formatter.format_declaration_group(group)).collect()
                }
            },
        )
    }

    /// Declarations that share one source span (see `format_declarations`).
    fn format_declaration_group(&self, group: &[WithTokenSpan<Declaration>]) -> Doc<'a> {
        let specifications: Vec<&AttributeSpecification> = group
            .iter()
            .filter_map(|declaration| match &declaration.item {
                Declaration::Attribute(Attribute::Specification(specification)) => {
                    Some(specification)
                }
                _ => None,
            })
            .collect();
        match specifications.as_slice() {
            [first, _, ..] if specifications.len() == group.len() => {
                self.format_attribute_specification(first, &specifications)
            }
            _ => self.format_declaration(&group[0]),
        }
    }

    /// Declarations as one block section (`None` when there are none).
    pub fn declarations_section(
        &self,
        declarations: &[WithTokenSpan<Declaration>],
    ) -> Option<ListItem<'a>> {
        let (first, last) = declarations.first().zip(declarations.last())?;
        Some(ListItem {
            doc: self.format_declarations(declarations),
            start: first.get_start_token(),
            end: last.get_end_token(),
        })
    }

    /// [`Self::declarations_section`] as the list of sections of a block.
    pub fn declaration_sections(
        &self,
        declarations: &[WithTokenSpan<Declaration>],
    ) -> Vec<ListItem<'a>> {
        self.declarations_section(declarations).into_iter().collect()
    }

    pub fn format_declaration(&self, declaration: &WithTokenSpan<Declaration>) -> Doc<'a> {
        match &declaration.item {
            Declaration::Object(object) => self.format_object_declarations(&[object]).remove(0),
            Declaration::File(file) => self.format_file_declaration(file),
            Declaration::Type(type_declaration) => self.format_type_declaration(type_declaration),
            Declaration::Component(component) => self.format_component_declaration(component),
            Declaration::Attribute(Attribute::Declaration(attribute)) => {
                self.format_attribute_declaration(attribute)
            }
            Declaration::Attribute(Attribute::Specification(specification)) => {
                self.format_attribute_specification(specification, &[specification])
            }
            Declaration::Alias(alias) => self.format_alias_declaration(alias),
            Declaration::SubprogramDeclaration(subprogram) => {
                self.format_subprogram_declaration(subprogram)
            }
            Declaration::SubprogramInstantiation(instantiation) => {
                self.format_subprogram_instantiation(instantiation)
            }
            Declaration::SubprogramBody(body) => self.format_subprogram_body(body),
            Declaration::Use(use_clause) => self.format_use_clause(use_clause),
            Declaration::Package(package) => self.format_package_instantiation(package),
            Declaration::Configuration(configuration) => {
                self.format_configuration_specification(configuration)
            }
            Declaration::View(view) => self.format_view_declaration(view),
        }
    }

    // -------------------------------------------------------------------------
    // Object declarations (signal, variable, constant, shared variable)
    // -------------------------------------------------------------------------

    /// Format consecutive object declarations with aligned `:` and `:=`.
    /// A single declaration is simply a group of one.
    fn format_object_declarations(&self, objects: &[&ObjectDeclaration]) -> Vec<Doc<'a>> {
        struct Row<'a> {
            prefix: Doc<'a>,
            prefix_width: usize,
            subtype: Doc<'a>,
            subtype_width: usize,
            default: Option<Doc<'a>>,
        }
        let rows: Vec<Row<'a>> = objects
            .iter()
            .map(|object| {
                let prefix = self
                    .object_class_keyword(object.class)
                    .append(self.space())
                    .append(self.declared_identifiers(&object.idents));
                let subtype = self.format_subtype_indication(&object.subtype_indication);
                Row {
                    prefix_width: self.doc_width(&prefix),
                    prefix,
                    subtype_width: self.doc_width(&subtype),
                    subtype,
                    default: object.expression.as_ref().map(|value| self.format_default(value)),
                }
            })
            .collect();

        let prefix_column = rows.iter().map(|row| row.prefix_width).max().unwrap_or(0);
        let subtype_column = rows
            .iter()
            .filter(|row| row.default.is_some())
            .map(|row| row.subtype_width)
            .max()
            .unwrap_or(0);

        rows.into_iter()
            .map(|row| {
                let default = self.optional(row.default, |default| {
                    self.pad(row.subtype_width, subtype_column).append(default)
                });
                row.prefix
                    .append(self.pad(row.prefix_width, prefix_column))
                    .append(self.symbol(" : "))
                    .append(row.subtype)
                    .append(default)
                    .append(self.symbol(";"))
            })
            .collect()
    }

    /// ` := <expr>` for a default value.  Comments after `:=` or in front of
    /// the expression push the expression onto its own (indented) line.
    pub fn format_default(&self, value: &WithTokenSpan<ConditionalExpression>) -> Doc<'a> {
        self.symbol(" :=").append(self.after_token(value.get_start_token() - 1, || {
            self.format_conditional_expression(value.as_ref())
        }))
    }

    // -------------------------------------------------------------------------
    // File declarations
    // -------------------------------------------------------------------------

    fn format_file_declaration(&self, file: &FileDeclaration) -> Doc<'a> {
        let open_kind = self.optional(file.open_info.as_ref(), |(_, kind)| {
            self.space()
                .append(self.keyword("open"))
                .append(self.space())
                .append(self.format_expression(kind.as_ref()))
        });
        let file_name = self.optional(file.file_name.as_ref(), |(_, name)| {
            self.space()
                .append(self.keyword("is"))
                .append(self.space())
                .append(self.format_expression(name.as_ref()))
        });
        self.keyword("file")
            .append(self.space())
            .append(self.declared_identifiers(&file.idents))
            .append(self.symbol(": "))
            .append(self.format_subtype_indication(&file.subtype_indication))
            .append(open_kind)
            .append(file_name)
            .append(self.symbol(";"))
    }

    // -------------------------------------------------------------------------
    // Type declarations
    // -------------------------------------------------------------------------

    pub fn format_type_declaration(&self, declaration: &TypeDeclaration) -> Doc<'a> {
        let name = || self.declared_identifier(&declaration.ident);
        let end = || self.rfind_kind(declaration.get_end_token(), "end", 5);
        let keyword = match &declaration.def {
            TypeDefinition::Incomplete(_) => {
                return self
                    .keyword("type")
                    .append(self.space())
                    .append(name())
                    .append(self.symbol(";"));
            }
            TypeDefinition::Subtype(_) => "subtype",
            _ => "type",
        };
        // Built after the comments around `is` are taken (see `after_token`).
        let definition = || match &declaration.def {
            TypeDefinition::Incomplete(_) => self.nil(),
            TypeDefinition::Subtype(subtype) => self.format_subtype_indication(subtype),
            TypeDefinition::Enumeration(_) => self.format_enumeration(declaration),
            TypeDefinition::Numeric(range) => {
                self.keyword("range").append(self.space()).append(self.format_range(range))
            }
            TypeDefinition::Physical(physical) => {
                self.format_physical_type(physical, name(), end())
            }
            TypeDefinition::Array(indices, _, subtype) => self.format_array_type(indices, subtype),
            TypeDefinition::Record(elements) => {
                let record_token = self.find_kind(declaration.ident.tree.token, "record", 2);
                self.format_record_type(elements, name(), record_token, end())
            }
            TypeDefinition::Access(subtype) => self
                .keyword("access")
                .append(self.space())
                .append(self.format_subtype_indication(subtype)),
            TypeDefinition::File(type_mark) => self
                .keywords(&["file", "of"])
                .append(self.space())
                .append(self.format_name(&type_mark.item)),
            TypeDefinition::Protected(protected) => {
                self.format_protected_type_declaration(protected, name(), end())
            }
            TypeDefinition::ProtectedBody(body) => {
                self.format_protected_type_body(body, name(), end())
            }
        };
        self.keyword(keyword)
            .append(self.space())
            .append(name())
            .append(self.space())
            .append(self.keyword("is"))
            .append(self.after_token(declaration.ident.tree.token + 1, definition))
            .append(self.symbol(";"))
    }

    fn format_enumeration(&self, declaration: &TypeDeclaration) -> Doc<'a> {
        let TypeDefinition::Enumeration(literals) = &declaration.def else {
            return self.nil();
        };
        let items: Vec<ListItem<'a>> = literals
            .iter()
            .map(|literal| ListItem {
                doc: match &literal.tree.item {
                    EnumerationLiteral::Identifier(symbol) => self.identifier(&symbol.name_utf8()),
                    EnumerationLiteral::Character(character) => {
                        self.text(format!("'{}'", *character as char))
                    }
                },
                start: literal.tree.token,
                end: literal.tree.token,
            })
            .collect();
        let separators: Vec<TokenId> =
            literals.iter().map(|literal| literal.tree.token + 1).collect();
        let delimiters = self
            .find_kind(declaration.ident.tree.token, "(", 2)
            .zip(literals.last().map(|literal| literal.tree.token + 1))
            .map(|(open, close)| Delimiters { open, close });
        self.separated_list(items, &separators, ",", delimiters, ListLayout::Fit)
    }

    fn format_physical_type(
        &self,
        physical: &PhysicalTypeDeclaration,
        type_name: Doc<'a>,
        end: Option<TokenId>,
    ) -> Doc<'a> {
        let primary = self
            .declared_identifier(&physical.primary_unit)
            .append(self.symbol(";"))
            .append(self.trailing_comment(physical.primary_unit.tree.token + 1));
        let secondary = physical.secondary_units.iter().map(|(unit, value)| {
            self.leading_comments(unit.tree.token)
                .append(self.declared_identifier(unit))
                .append(self.symbol(" = "))
                .append(self.format_physical_literal(value.get_start_token(), &value.item))
                .append(self.symbol(";"))
                .append(self.trailing_comment(value.get_end_token() + 1))
        });
        let units = std::iter::once(primary).chain(secondary);

        self.keyword("range")
            .append(self.space())
            .append(self.format_range(&physical.range))
            .append(self.break_keyword("units", Some(physical.units_token)))
            .append(self.indented(self.join_lines(units)))
            .append(self.break_keyword("end", end))
            .append(self.space())
            .append(self.keyword("units"))
            .append(self.space())
            .append(type_name)
    }

    fn format_array_type(&self, indices: &[ArrayIndex], subtype: &SubtypeIndication) -> Doc<'a> {
        let index_docs = indices.iter().map(|index| match index {
            ArrayIndex::IndexSubtypeDefintion(type_mark) => self
                .format_name(&type_mark.item)
                .append(self.space())
                .append(self.keyword("range"))
                .append(self.symbol(" <>")),
            ArrayIndex::Discrete(range) => self.format_discrete_range(&range.item),
        });
        self.keyword("array")
            .append(self.space())
            .append(self.parens(self.intersperse(index_docs, self.symbol(", "))))
            .append(
                self.nest(
                    self.line()
                        .append(self.keyword("of"))
                        .append(self.space())
                        .append(self.format_subtype_indication(subtype)),
                ),
            )
            .group()
    }

    /// The indented body of a block, or nothing when it is empty.
    fn optional_body(&self, is_empty: bool, body: Doc<'a>) -> Doc<'a> {
        if is_empty { self.nil() } else { self.indented(body) }
    }

    fn format_record_type(
        &self,
        elements: &[ElementDeclaration],
        type_name: Doc<'a>,
        record_token: Option<TokenId>,
        end: Option<TokenId>,
    ) -> Doc<'a> {
        let body = self.format_item_list(
            elements,
            |element| (element.get_start_token(), element.get_end_token()),
            |_| Some(()),
            Self::format_element_declarations,
        );
        self.keyword("record")
            .append(self.optional(record_token, |token| self.trailing_comment(token)))
            .append(self.optional_body(elements.is_empty(), body))
            .append(self.break_keyword("end", end))
            .append(self.space())
            .append(self.keyword("record"))
            .append(self.space())
            .append(type_name)
    }

    /// Record elements with aligned `:` (a single element is a group of one).
    fn format_element_declarations(&self, elements: &[ElementDeclaration]) -> Vec<Doc<'a>> {
        let rows: Vec<_> = elements
            .iter()
            .map(|element| {
                let names = self.declared_identifiers(&element.idents);
                (self.doc_width(&names), names, self.format_subtype_indication(&element.subtype))
            })
            .collect();
        let names_column = rows.iter().map(|(width, _, _)| *width).max().unwrap_or(0);
        rows.into_iter()
            .map(|(width, names, subtype)| {
                names
                    .append(self.pad(width, names_column))
                    .append(self.symbol(" : "))
                    .append(subtype)
                    .append(self.symbol(";"))
            })
            .collect()
    }

    fn format_protected_type_declaration(
        &self,
        protected: &ProtectedTypeDeclaration,
        type_name: Doc<'a>,
        end: Option<TokenId>,
    ) -> Doc<'a> {
        let body = self.format_item_list(
            &protected.items,
            |item| match item {
                ProtectedTypeDeclarativeItem::Subprogram(subprogram) => {
                    (subprogram.get_start_token(), subprogram.get_end_token())
                }
            },
            |_| None::<()>,
            |formatter, run| {
                run.iter()
                    .map(|item| match item {
                        ProtectedTypeDeclarativeItem::Subprogram(subprogram) => {
                            formatter.format_subprogram_declaration(subprogram)
                        }
                    })
                    .collect()
            },
        );
        self.keyword("protected")
            .append(self.optional_body(protected.items.is_empty(), body))
            .append(self.break_keyword("end", end))
            .append(self.space())
            .append(self.keyword("protected"))
            .append(self.space())
            .append(type_name)
    }

    fn format_protected_type_body(
        &self,
        body: &ProtectedTypeBody,
        type_name: Doc<'a>,
        end: Option<TokenId>,
    ) -> Doc<'a> {
        self.keywords(&["protected", "body"])
            .append(self.block_sections(self.declaration_sections(&body.decl)))
            .append(self.break_keyword("end", end))
            .append(self.space())
            .append(self.keywords(&["protected", "body"]))
            .append(self.space())
            .append(type_name)
    }

    // -------------------------------------------------------------------------
    // Component declarations
    // -------------------------------------------------------------------------

    fn format_component_declaration(&self, component: &ComponentDeclaration) -> Doc<'a> {
        let name = || self.declared_identifier(&component.ident);
        let mut sections = Vec::new();
        sections.extend(
            component
                .generic_list
                .as_ref()
                .map(|list| self.interface_clause("generic", list)),
        );
        sections
            .extend(component.port_list.as_ref().map(|list| self.interface_clause("port", list)));
        self.keyword("component")
            .append(self.space())
            .append(name())
            .append(self.space())
            .append(self.keyword("is"))
            .append(self.optional(component.is_token, |token| self.trailing_comment(token)))
            .append(self.block_sections(sections))
            .append(self.end_clause(Some(component.end_token), &["component"], Some(name())))
    }

    // -------------------------------------------------------------------------
    // Attribute declarations and specifications
    // -------------------------------------------------------------------------

    fn format_attribute_declaration(&self, attribute: &AttributeDeclaration) -> Doc<'a> {
        self.keyword("attribute")
            .append(self.space())
            .append(self.declared_identifier(&attribute.ident))
            .append(self.symbol(": "))
            .append(self.format_name(&attribute.type_mark.item))
            .append(self.symbol(";"))
    }

    /// `attribute a of <names> : class is value;`, where `names` are the
    /// entity names of all specifications in `group`.
    fn format_attribute_specification(
        &self,
        specification: &AttributeSpecification,
        group: &[&AttributeSpecification],
    ) -> Doc<'a> {
        let names = group.iter().map(|member| match &member.entity_name {
            EntityName::Name(name) => self.designator(&name.designator.item.item).append(
                self.optional(name.signature.as_ref(), |signature| {
                    self.format_signature(signature)
                }),
            ),
            EntityName::All => self.keyword("all"),
            EntityName::Others => self.keyword("others"),
        });
        self.keyword("attribute")
            .append(self.space())
            .append(self.identifier(&specification.ident.item.item.name_utf8()))
            .append(self.space())
            .append(self.keyword("of"))
            .append(self.space())
            .append(self.intersperse(names, self.symbol(", ")))
            .append(self.symbol(": "))
            .append(self.keyword(entity_class_keyword(specification.entity_class)))
            .append(self.space())
            .append(self.keyword("is"))
            .append(self.space())
            .append(self.format_conditional_expression(specification.expr.as_ref()))
            .append(self.symbol(";"))
    }

    // -------------------------------------------------------------------------
    // Alias declarations
    // -------------------------------------------------------------------------

    fn format_alias_declaration(&self, alias: &AliasDeclaration) -> Doc<'a> {
        let subtype = self.optional(alias.subtype_indication.as_ref(), |subtype| {
            self.symbol(" : ").append(self.format_subtype_indication(subtype))
        });
        self.keyword("alias")
            .append(self.space())
            .append(self.designator(&alias.designator.tree.item))
            .append(subtype)
            .append(self.space())
            .append(self.keyword("is"))
            .append(self.space())
            .append(self.format_name(&alias.name.item))
            .append(
                self.optional(alias.signature.as_ref(), |signature| {
                    self.format_signature(signature)
                }),
            )
            .append(self.symbol(";"))
    }

    // -------------------------------------------------------------------------
    // Use / library clauses
    // -------------------------------------------------------------------------

    #[must_use]
    pub fn format_use_clause(&self, clause: &UseClause) -> Doc<'a> {
        self.keyword("use")
            .append(self.space())
            .append(self.format_name_list(&clause.name_list))
            .append(self.symbol(";"))
    }

    #[must_use]
    pub fn format_library_clause(&self, clause: &LibraryClause) -> Doc<'a> {
        self.keyword("library")
            .append(self.space())
            .append(self.identifier_list(
                clause.name_list.iter().map(|library| library.item.item.name_utf8()),
            ))
            .append(self.symbol(";"))
    }

    // -------------------------------------------------------------------------
    // Package instantiation
    // -------------------------------------------------------------------------

    pub fn format_package_instantiation(&self, package: &PackageInstantiation) -> Doc<'a> {
        self.keyword("package")
            .append(self.space())
            .append(self.declared_identifier(&package.ident))
            .append(self.space())
            .append(self.keywords(&["is", "new"]))
            .append(self.space())
            .append(self.format_name(&package.package_name.item))
            .append(self.optional(package.generic_map.as_ref(), |map| {
                self.space().append(self.format_named_map_aspect("generic", map))
            }))
            .append(self.symbol(";"))
    }

    // -------------------------------------------------------------------------
    // Configuration specification (`for … use …`)
    // -------------------------------------------------------------------------

    fn format_configuration_specification(
        &self,
        configuration: &ConfigurationSpecification,
    ) -> Doc<'a> {
        let mut body = vec![self.format_binding_indication(&configuration.bind_ind)];
        body.extend(
            configuration
                .vunit_bind_inds
                .iter()
                .map(|vunit| self.format_vunit_binding_indication(vunit)),
        );
        let end_for = self
            .optional(configuration.end_token, |end| self.end_clause(Some(end), &["for"], None));
        self.keyword("for")
            .append(self.space())
            .append(self.format_component_specification(&configuration.spec))
            .append(self.indented(self.join_lines(body)))
            .append(end_for)
    }

    pub fn format_component_specification(
        &self,
        specification: &ComponentSpecification,
    ) -> Doc<'a> {
        let instances = match &specification.instantiation_list {
            InstantiationList::Labels(labels) => {
                self.identifier_list(labels.iter().map(|label| label.item.name_utf8()))
            }
            InstantiationList::Others => self.keyword("others"),
            InstantiationList::All => self.keyword("all"),
        };
        instances
            .append(self.symbol(": "))
            .append(self.format_name(&specification.component_name.item))
    }

    pub fn format_binding_indication(&self, binding: &BindingIndication) -> Doc<'a> {
        let aspect = self.optional(binding.entity_aspect.as_ref(), |aspect| {
            let aspect = match aspect {
                EntityAspect::Entity(name, architecture) => self
                    .keyword("entity")
                    .append(self.space())
                    .append(self.format_name(&name.item))
                    .append(self.optional(architecture.as_ref(), |architecture| {
                        self.parens(self.identifier(&architecture.item.name_utf8()))
                    })),
                EntityAspect::Configuration(name) => self
                    .keyword("configuration")
                    .append(self.space())
                    .append(self.format_name(&name.item)),
                EntityAspect::Open => self.keyword("open"),
            };
            self.keyword("use").append(self.space()).append(aspect)
        });
        let maps: Vec<Doc<'a>> = [("generic", &binding.generic_map), ("port", &binding.port_map)]
            .into_iter()
            .filter_map(|(keyword, map)| {
                map.as_ref().map(|map| self.format_named_map_aspect(keyword, map))
            })
            .collect();
        // The `;` ends the whole binding indication.
        let maps = if maps.is_empty() {
            self.nil()
        } else if binding.entity_aspect.is_some() {
            self.indented(self.join_lines(maps))
        } else {
            self.join_lines(maps)
        };
        aspect.append(maps).append(self.symbol(";"))
    }

    #[must_use]
    pub fn format_vunit_binding_indication(&self, vunit: &VUnitBindingIndication) -> Doc<'a> {
        self.keywords(&["use", "vunit"])
            .append(self.space())
            .append(self.format_name_list(&vunit.vunit_list))
            .append(self.symbol(";"))
    }

    // -------------------------------------------------------------------------
    // Mode view declarations
    // -------------------------------------------------------------------------

    fn format_view_declaration(&self, view: &ModeViewDeclaration) -> Doc<'a> {
        let name = || self.declared_identifier(&view.ident);
        let elements = view.elements.iter().map(|element| self.format_mode_view_element(element));
        self.keyword("view")
            .append(self.space())
            .append(name())
            .append(self.space())
            .append(self.keyword("of"))
            .append(self.space())
            .append(self.format_subtype_indication(&view.typ))
            .append(self.space())
            .append(self.keyword("is"))
            .append(self.trailing_comment(view.is_token))
            .append(self.optional_body(view.elements.is_empty(), self.join_lines(elements)))
            .append(self.end_clause(Some(view.end_token), &["view"], Some(name())))
    }
}

const fn entity_class_keyword(class: EntityClass) -> &'static str {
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
