use vhdl_lang::HasTokenSpan;
use vhdl_lang::ast::{
    ElementMode, InterfaceDeclaration, InterfaceFileDeclaration, InterfaceList,
    InterfaceObjectDeclaration, InterfacePackageDeclaration, InterfacePackageGenericMapAspect,
    InterfaceSubprogramDeclaration, InterfaceType, MapAspect, ModeIndication, ModeViewElement,
    ModeViewIndication, ModeViewIndicationKind, ObjectClass, SubprogramDefault,
};

use crate::fmt::{Delims, Doc, Formatter, ListItem, ListLayout, mode_str};

impl<'a> Formatter<'a> {
    // -------------------------------------------------------------------------
    // Interface lists (generic / port clauses and parameter lists)
    // -------------------------------------------------------------------------

    /// `generic (…);` / `port (…);` as a block section.
    #[must_use]
    pub fn interface_clause(&self, keyword: &str, list: &InterfaceList) -> ListItem<'a> {
        ListItem {
            doc: self.kw(keyword).append(self.space()).append(self.format_interface_list(list)),
            start: list.get_start_token(),
            end: list.get_end_token(),
        }
    }

    /// The parenthesised list of an interface list.  For generic and port
    /// clauses the span is `keyword ( items ) ;` and the `;` is included;
    /// for parameter lists it is just `( items )`.
    #[must_use]
    pub fn format_interface_list(&self, list: &InterfaceList) -> Doc<'a> {
        let is_clause = list.interface_type != InterfaceType::Parameter;
        let (start, end) = (list.get_start_token(), list.get_end_token());
        // A generic list in a subprogram header has no trailing `;`.
        let has_semi = is_clause && self.is_kind(end, ";");
        let delims = Some(Delims {
            // Clauses start with their keyword (as do parameter lists with
            // the VHDL-2019 `parameter` keyword).
            open: self.find_kind(start, "(", 1).unwrap_or(start),
            close: if has_semi { self.rfind_kind(end, ")", 1).unwrap_or(end) } else { end },
        });

        let spans: Vec<_> =
            list.items.iter().map(|i| (i.get_start_token(), i.get_end_token())).collect();
        // Port and generic clauses are always one item per line; parameter
        // lists stay on one line when they fit and have no comments.
        let layout = if is_clause { ListLayout::Break } else { ListLayout::Fit };
        let aligned = layout == ListLayout::Break || self.list_has_trivia(&spans, delims);

        let mut docs: Vec<Option<Doc<'a>>> = vec![None; list.items.len()];
        if aligned {
            let keys: Vec<Option<()>> = list
                .items
                .iter()
                .map(|i| matches!(i, InterfaceDeclaration::Object(_)).then_some(()))
                .collect();
            for run in self.runs(&spans, &keys) {
                let objects: Vec<&InterfaceObjectDeclaration> = list.items[run.clone()]
                    .iter()
                    .filter_map(|i| match i {
                        InterfaceDeclaration::Object(o) => Some(o),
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
            .map(|(item, doc)| ListItem {
                doc: doc.unwrap_or_else(|| self.format_interface_declaration(item)),
                start: item.get_start_token(),
                end: item.get_end_token(),
            })
            .collect();
        let seps: Vec<_> = spans.iter().map(|(_, end)| *end + 1).collect();
        let doc = self.separated_list(items, &seps, ";", delims, layout);
        if has_semi { doc.append(self.punct(";")) } else { doc }
    }

    /// Interface objects with aligned `:`, mode keywords and subtypes (a
    /// single object is a group of one).
    fn format_interface_objects(&self, objs: &[&InterfaceObjectDeclaration]) -> Vec<Doc<'a>> {
        let rows: Vec<_> = objs
            .iter()
            .map(|obj| {
                let prefix = self.interface_prefix(obj);
                let (mode, rest) = match &obj.mode {
                    ModeIndication::Simple(simple) => (
                        simple.mode.as_ref().map(|m| mode_str(m.item)),
                        self.format_subtype_indication(&simple.subtype_indication)
                            .append(if simple.bus {
                                self.space().append(self.kw("bus"))
                            } else {
                                self.nil()
                            })
                            .append(
                                self.opt(simple.expression.as_ref(), |e| self.format_default(e)),
                            ),
                    ),
                    ModeIndication::View(view) => (None, self.format_mode_view_indication(view)),
                };
                (self.doc_width(&prefix), prefix, mode, rest)
            })
            .collect();

        let max_prefix = rows.iter().map(|r| r.0).max().unwrap_or(0);
        let max_mode = rows.iter().filter_map(|r| r.2.map(str::len)).max();

        rows.into_iter()
            .map(|(pw, prefix, mode, rest)| {
                let mode_doc = match (mode, max_mode) {
                    (Some(m), Some(max)) => {
                        self.kw(m).append(self.pad(m.len(), max)).append(self.space())
                    }
                    (None, Some(max)) => self.pad(0, max + 1),
                    _ => self.nil(),
                };
                prefix
                    .append(self.pad(pw, max_prefix))
                    .append(self.punct(" : "))
                    .append(mode_doc)
                    .append(rest)
            })
            .collect()
    }

    /// `[class] idents` of an interface object.  The class keyword is left
    /// out when it is implicit (`signal` in ports, `constant` in generics) or
    /// was not written in a parameter list (`vhdl_lang` infers it).
    fn interface_prefix(&self, obj: &InterfaceObjectDeclaration) -> Doc<'a> {
        let idents = self.ident_list(obj.idents.iter().map(|id| id.tree.item.name_utf8()));
        let ModeIndication::Simple(simple) = &obj.mode else {
            return idents;
        };
        let implicit = matches!(
            (obj.list_type, simple.class),
            (InterfaceType::Port, ObjectClass::Signal)
                | (InterfaceType::Generic, ObjectClass::Constant)
        );
        let written = obj.get_start_token() < obj.idents[0].tree.token;
        if implicit || (obj.list_type == InterfaceType::Parameter && !written) {
            idents
        } else {
            self.object_class_kw(simple.class).append(self.space()).append(idents)
        }
    }

    // -------------------------------------------------------------------------
    // Other interface declarations
    // -------------------------------------------------------------------------

    fn format_interface_declaration(&self, decl: &InterfaceDeclaration) -> Doc<'a> {
        match decl {
            InterfaceDeclaration::Object(obj) => self.format_interface_objects(&[obj]).remove(0),
            InterfaceDeclaration::File(file) => self.format_interface_file_declaration(file),
            InterfaceDeclaration::Type(type_decl) => self
                .kw("type")
                .append(self.space())
                .append(self.ident(&type_decl.tree.item.name_utf8())),
            InterfaceDeclaration::Subprogram(sub) => self.format_interface_subprogram(sub),
            InterfaceDeclaration::Package(pkg) => self.format_interface_package(pkg),
        }
    }

    fn format_interface_file_declaration(&self, decl: &InterfaceFileDeclaration) -> Doc<'a> {
        self.kw("file")
            .append(self.space())
            .append(self.ident_list(decl.idents.iter().map(|id| id.tree.item.name_utf8())))
            .append(self.punct(": "))
            .append(self.format_subtype_indication(&decl.subtype_indication))
    }

    fn format_interface_subprogram(&self, decl: &InterfaceSubprogramDeclaration) -> Doc<'a> {
        let default = self.opt(decl.default.as_ref(), |default| {
            let default_doc = match default {
                SubprogramDefault::Name(name) => self.format_name(&name.item),
                SubprogramDefault::Box => self.punct("<>"),
            };
            self.space().append(self.kw("is")).append(self.space()).append(default_doc)
        });
        self.format_subprogram_specification(&decl.specification).append(default)
    }

    fn format_interface_package(&self, pkg: &InterfacePackageDeclaration) -> Doc<'a> {
        let map = match &pkg.generic_map.item {
            InterfacePackageGenericMapAspect::Map(list) => {
                let open = self.find_kind(pkg.generic_map.get_start_token(), "(", 2);
                self.format_association_list_parens(list, open)
            }
            InterfacePackageGenericMapAspect::Box => self.punct("(<>)"),
            InterfacePackageGenericMapAspect::Default => self.parens(self.kw("default")),
        };
        self.kw("package")
            .append(self.space())
            .append(self.ident(&pkg.ident.tree.item.name_utf8()))
            .append(self.space())
            .append(self.kws(&["is", "new"]))
            .append(self.space())
            .append(self.format_name(&pkg.package_name.item))
            .append(self.space())
            .append(self.kws(&["generic", "map"]))
            .append(self.space())
            .append(map)
    }

    // -------------------------------------------------------------------------
    // Mode views
    // -------------------------------------------------------------------------

    fn format_mode_view_indication(&self, mode: &ModeViewIndication) -> Doc<'a> {
        let name = self.format_name(&mode.name.item);
        let name = match mode.kind {
            ModeViewIndicationKind::Array => self.parens(name),
            ModeViewIndicationKind::Record => name,
        };
        let subtype = self.opt(mode.subtype_indication.as_ref(), |(_, subtype)| {
            self.space()
                .append(self.kw("of"))
                .append(self.space())
                .append(self.format_subtype_indication(subtype))
        });
        self.kw("view").append(self.space()).append(name).append(subtype)
    }

    pub fn format_mode_view_element(&self, elem: &ModeViewElement) -> Doc<'a> {
        let mode = match &elem.mode {
            ElementMode::Simple(m) => self.kw(mode_str(m.item)),
            ElementMode::Record(name) => {
                self.kw("view").append(self.space()).append(self.format_name(&name.item))
            }
            ElementMode::Array(name) => self
                .kw("view")
                .append(self.space())
                .append(self.parens(self.format_name(&name.item))),
        };
        self.ident_list(elem.names.iter().map(|id| id.tree.item.name_utf8()))
            .append(self.punct(": "))
            .append(mode)
            .append(self.punct(";"))
    }

    // -------------------------------------------------------------------------
    // Map aspects
    // -------------------------------------------------------------------------

    /// `generic map (…)` / `port map (…)`.
    #[must_use]
    pub fn format_named_map_aspect(&self, keyword: &str, aspect: &MapAspect) -> Doc<'a> {
        self.kws(&[keyword, "map"])
            .append(self.space())
            .append(self.format_map_association_list(aspect))
    }
}
