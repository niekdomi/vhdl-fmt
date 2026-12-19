use vhdl_lang::HasTokenSpan;
use vhdl_lang::ast::{
    ElementMode, InterfaceDeclaration, InterfaceFileDeclaration, InterfaceList,
    InterfaceObjectDeclaration, InterfacePackageDeclaration, InterfacePackageGenericMapAspect,
    InterfaceSubprogramDeclaration, InterfaceType, MapAspect, ModeIndication, ModeViewElement,
    ModeViewIndication, ModeViewIndicationKind, ObjectClass, SubprogramDefault,
};

use crate::fmt::{Delimiters, Doc, Formatter, ListItem, ListLayout, mode_keyword};

impl<'a> Formatter<'a> {
    // -------------------------------------------------------------------------
    // Interface lists (generic / port clauses and parameter lists)
    // -------------------------------------------------------------------------

    /// `generic (…);` / `port (…);` as a block section.
    #[must_use]
    pub fn interface_clause(&self, keyword: &'static str, list: &InterfaceList) -> ListItem<'a> {
        let doc = self
            .keyword(keyword)
            .append(self.space())
            .append(self.format_interface_list(list));
        ListItem::for_node(list, doc)
    }

    /// The parenthesised list of an interface list.  For generic and port
    /// clauses the span is `keyword ( items ) ;` and the `;` is included;
    /// for parameter lists it is just `( items )`.
    #[must_use]
    pub fn format_interface_list(&self, list: &InterfaceList) -> Doc<'a> {
        let is_clause = list.interface_type != InterfaceType::Parameter;
        let (start, end) = (list.get_start_token(), list.get_end_token());
        // A generic list in a subprogram header has no trailing `;`.
        let has_semicolon = is_clause && self.is_kind(end, ";");
        let delimiters = Some(Delimiters {
            // Clauses start with their keyword (as do parameter lists with
            // the VHDL-2019 `parameter` keyword).
            open: self.find_kind(start, "(", 1).unwrap_or(start),
            close: if has_semicolon { self.rfind_kind(end, ")", 1).unwrap_or(end) } else { end },
        });

        let spans: Vec<_> = list
            .items
            .iter()
            .map(|item| (item.get_start_token(), item.get_end_token()))
            .collect();
        // Port and generic clauses are always one item per line; parameter
        // lists stay on one line when they fit and have no comments.
        let layout = if is_clause { ListLayout::Break } else { ListLayout::Fit };
        let aligned = layout == ListLayout::Break || self.list_has_trivia(&spans, delimiters);

        // Runs of objects are aligned in columns; everything else is
        // formatted on its own below.
        let mut docs: Vec<Option<Doc<'a>>> = vec![None; list.items.len()];
        if aligned {
            let keys: Vec<Option<()>> = list
                .items
                .iter()
                .map(|item| matches!(item, InterfaceDeclaration::Object(_)).then_some(()))
                .collect();
            for run in self.alignment_runs(&spans, &keys) {
                let objects: Vec<&InterfaceObjectDeclaration> = list.items[run.clone()]
                    .iter()
                    .filter_map(|item| match item {
                        InterfaceDeclaration::Object(object) => Some(object),
                        _ => None,
                    })
                    .collect();
                if objects.len() == run.len() {
                    for (slot, doc) in
                        docs[run].iter_mut().zip(self.format_interface_objects(&objects))
                    {
                        *slot = Some(doc);
                    }
                }
            }
        }

        let items: Vec<ListItem<'a>> = list
            .items
            .iter()
            .zip(docs)
            .map(|(item, doc)| {
                let doc = doc.unwrap_or_else(|| self.format_interface_declaration(item));
                ListItem::for_node(item, doc)
            })
            .collect();
        let separators: Vec<_> = spans.iter().map(|(_, end)| *end + 1).collect();
        let doc = self.separated_list(items, &separators, ";", delimiters, layout);
        if has_semicolon { doc.append(self.symbol(";")) } else { doc }
    }

    /// Interface objects with aligned `:`, mode keywords and subtypes (a
    /// single object is a group of one).
    fn format_interface_objects(&self, objects: &[&InterfaceObjectDeclaration]) -> Vec<Doc<'a>> {
        let rows: Vec<_> = objects
            .iter()
            .map(|object| {
                let prefix = self.interface_prefix(object);
                let (mode, rest) = match &object.mode {
                    ModeIndication::Simple(simple) => {
                        let bus = if simple.bus {
                            self.space().append(self.keyword("bus"))
                        } else {
                            self.nil()
                        };
                        let rest = self
                            .format_subtype_indication(&simple.subtype_indication)
                            .append(bus)
                            .append(self.optional(simple.expression.as_ref(), |default| {
                                self.format_default(default)
                            }));
                        (simple.mode.as_ref().map(|mode| mode_keyword(mode.item)), rest)
                    }
                    ModeIndication::View(view) => (None, self.format_mode_view_indication(view)),
                };
                (self.doc_width(&prefix), prefix, mode, rest)
            })
            .collect();

        let prefix_column = rows.iter().map(|row| row.0).max().unwrap_or(0);
        let mode_column = rows.iter().filter_map(|row| row.2.map(str::len)).max();

        rows.into_iter()
            .map(|(prefix_width, prefix, mode, rest)| {
                let mode = match (mode, mode_column) {
                    (Some(mode), Some(column)) => {
                        self.keyword(mode).append(self.pad(mode.len(), column)).append(self.space())
                    }
                    (None, Some(column)) => self.pad(0, column + 1),
                    _ => self.nil(),
                };
                prefix
                    .append(self.pad(prefix_width, prefix_column))
                    .append(self.symbol(" : "))
                    .append(mode)
                    .append(rest)
            })
            .collect()
    }

    /// `[class] names` of an interface object.  The class keyword is left
    /// out when it is implicit (`signal` in ports, `constant` in generics) or
    /// was not written in a parameter list (`vhdl_lang` infers it).
    fn interface_prefix(&self, object: &InterfaceObjectDeclaration) -> Doc<'a> {
        let names = self.declared_identifiers(&object.idents);
        let ModeIndication::Simple(simple) = &object.mode else {
            return names;
        };
        let implicit = matches!(
            (object.list_type, simple.class),
            (InterfaceType::Port, ObjectClass::Signal)
                | (InterfaceType::Generic, ObjectClass::Constant)
        );
        let written = object.get_start_token() < object.idents[0].tree.token;
        if implicit || (object.list_type == InterfaceType::Parameter && !written) {
            names
        } else {
            self.object_class_keyword(simple.class).append(self.space()).append(names)
        }
    }

    // -------------------------------------------------------------------------
    // Other interface declarations
    // -------------------------------------------------------------------------

    fn format_interface_declaration(&self, declaration: &InterfaceDeclaration) -> Doc<'a> {
        match declaration {
            InterfaceDeclaration::Object(object) => {
                self.format_interface_objects(&[object]).remove(0)
            }
            InterfaceDeclaration::File(file) => self.format_interface_file_declaration(file),
            InterfaceDeclaration::Type(type_name) => self
                .keyword("type")
                .append(self.space())
                .append(self.declared_identifier(type_name)),
            InterfaceDeclaration::Subprogram(subprogram) => {
                self.format_interface_subprogram(subprogram)
            }
            InterfaceDeclaration::Package(package) => self.format_interface_package(package),
        }
    }

    fn format_interface_file_declaration(&self, file: &InterfaceFileDeclaration) -> Doc<'a> {
        self.keyword("file")
            .append(self.space())
            .append(self.declared_identifiers(&file.idents))
            .append(self.symbol(": "))
            .append(self.format_subtype_indication(&file.subtype_indication))
    }

    fn format_interface_subprogram(&self, subprogram: &InterfaceSubprogramDeclaration) -> Doc<'a> {
        let default = self.optional(subprogram.default.as_ref(), |default| {
            let default = match default {
                SubprogramDefault::Name(name) => self.format_name(&name.item),
                SubprogramDefault::Box => self.symbol("<>"),
            };
            self.space().append(self.keyword("is")).append(self.space()).append(default)
        });
        self.format_subprogram_specification(&subprogram.specification).append(default)
    }

    fn format_interface_package(&self, package: &InterfacePackageDeclaration) -> Doc<'a> {
        let map = match &package.generic_map.item {
            InterfacePackageGenericMapAspect::Map(list) => {
                let open = self.find_kind(package.generic_map.get_start_token(), "(", 2);
                self.format_association_list_parens(list, open)
            }
            InterfacePackageGenericMapAspect::Box => self.symbol("(<>)"),
            InterfacePackageGenericMapAspect::Default => self.parens(self.keyword("default")),
        };
        self.keyword("package")
            .append(self.space())
            .append(self.declared_identifier(&package.ident))
            .append(self.space())
            .append(self.keywords(&["is", "new"]))
            .append(self.space())
            .append(self.format_name(&package.package_name.item))
            .append(self.space())
            .append(self.keywords(&["generic", "map"]))
            .append(self.space())
            .append(map)
    }

    // -------------------------------------------------------------------------
    // Mode views
    // -------------------------------------------------------------------------

    fn format_mode_view_indication(&self, indication: &ModeViewIndication) -> Doc<'a> {
        let name = self.format_name(&indication.name.item);
        let name = match indication.kind {
            ModeViewIndicationKind::Array => self.parens(name),
            ModeViewIndicationKind::Record => name,
        };
        let subtype = self.optional(indication.subtype_indication.as_ref(), |(_, subtype)| {
            self.space()
                .append(self.keyword("of"))
                .append(self.space())
                .append(self.format_subtype_indication(subtype))
        });
        self.keyword("view").append(self.space()).append(name).append(subtype)
    }

    pub fn format_mode_view_element(&self, element: &ModeViewElement) -> Doc<'a> {
        let mode = match &element.mode {
            ElementMode::Simple(mode) => self.keyword(mode_keyword(mode.item)),
            ElementMode::Record(name) => {
                self.keyword("view").append(self.space()).append(self.format_name(&name.item))
            }
            ElementMode::Array(name) => self
                .keyword("view")
                .append(self.space())
                .append(self.parens(self.format_name(&name.item))),
        };
        self.declared_identifiers(&element.names)
            .append(self.symbol(": "))
            .append(mode)
            .append(self.symbol(";"))
    }

    // -------------------------------------------------------------------------
    // Map aspects
    // -------------------------------------------------------------------------

    /// `generic map (…)` / `port map (…)`.
    #[must_use]
    pub fn format_named_map_aspect(&self, keyword: &'static str, aspect: &MapAspect) -> Doc<'a> {
        self.keywords(&[keyword, "map"])
            .append(self.space())
            .append(self.format_map_association_list(aspect))
    }
}
