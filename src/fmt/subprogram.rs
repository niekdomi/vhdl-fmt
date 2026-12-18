use vhdl_lang::HasTokenSpan;
use vhdl_lang::ast::token_range::WithTokenSpan;
use vhdl_lang::ast::{
    InterfaceList, Signature, SubprogramBody, SubprogramDeclaration, SubprogramHeader,
    SubprogramInstantiation, SubprogramKind, SubprogramSpecification,
};

use crate::fmt::{Doc, Formatter, ListItem};

impl<'a> Formatter<'a> {
    pub fn format_subprogram_declaration(&self, decl: &SubprogramDeclaration) -> Doc<'a> {
        self.format_subprogram_specification(&decl.specification)
            .append(self.punct(";"))
    }

    /// `[pure|impure] function name [generic …] [parameter] (…) return t` or
    /// `procedure name [generic …] [parameter] (…)`.
    pub fn format_subprogram_specification(&self, spec: &SubprogramSpecification) -> Doc<'a> {
        let (designator, header, params) = match spec {
            SubprogramSpecification::Procedure(p) => (&p.designator, &p.header, &p.parameter_list),
            SubprogramSpecification::Function(f) => (&f.designator, &f.header, &f.parameter_list),
        };
        let keyword = match spec {
            SubprogramSpecification::Procedure(_) => self.kw("procedure"),
            SubprogramSpecification::Function(_) => {
                // `vhdl_lang` reports plain `function` as pure; only print
                // the purity keyword that was actually written.
                let purity = self
                    .prev_token(designator.tree.token)
                    .and_then(|function| self.prev_token(function))
                    .filter(|t| self.is_kind(*t, "pure") || self.is_kind(*t, "impure"))
                    .and_then(|t| self.source_text(t))
                    .map(|word| self.kw(&word.to_lowercase()).append(self.space()));
                self.opt(purity, |p| p).append(self.kw("function"))
            }
        };
        let return_type = match spec {
            SubprogramSpecification::Function(f) => self
                .space()
                .append(self.kw("return"))
                .append(self.space())
                .append(self.format_name(&f.return_type.item)),
            SubprogramSpecification::Procedure(_) => self.nil(),
        };
        keyword
            .append(self.space())
            .append(self.subprogram_designator(&designator.tree.item))
            .append(self.opt(header.as_ref(), |h| self.format_subprogram_header(h)))
            .append(
                self.opt(params.as_ref(), |p| self.space().append(self.format_parameter_list(p))),
            )
            .append(return_type)
    }

    /// A parameter list, with the VHDL-2019 `parameter` keyword if written.
    fn format_parameter_list(&self, params: &InterfaceList) -> Doc<'a> {
        // `vhdl_lang` starts the list's span at the keyword.
        let keyword = self
            .is_kind(params.get_start_token(), "parameter")
            .then(|| self.kw("parameter").append(self.space()));
        self.opt(keyword, |k| k).append(self.format_interface_list(params))
    }

    /// `generic (…) [generic map (…)]` of an uninstantiated subprogram.
    fn format_subprogram_header(&self, header: &SubprogramHeader) -> Doc<'a> {
        self.indented(
            self.kw("generic")
                .append(self.space())
                .append(self.format_interface_list(&header.generic_list))
                .append(self.opt(header.map_aspect.as_ref(), |map| {
                    self.space().append(self.format_named_map_aspect("generic", map))
                })),
        )
    }

    pub fn format_subprogram_body(&self, body: &SubprogramBody) -> Doc<'a> {
        let (keyword, name) = match &body.specification {
            SubprogramSpecification::Procedure(p) => {
                ("procedure", self.subprogram_designator(&p.designator.tree.item))
            }
            SubprogramSpecification::Function(f) => {
                ("function", self.subprogram_designator(&f.designator.tree.item))
            }
        };
        let is_token = self.find_kind(body.specification.get_end_token(), "is", 1);
        let decls =
            body.declarations
                .first()
                .zip(body.declarations.last())
                .map(|(first, last)| ListItem {
                    doc: self.format_declarations(&body.declarations),
                    start: first.get_start_token(),
                    end: last.get_end_token(),
                });
        self.format_subprogram_specification(&body.specification)
            .append(self.space())
            .append(self.kw("is"))
            .append(self.opt(is_token, |t| self.trailing_comment(t)))
            .append(self.block_sections(decls.into_iter().collect()))
            .append(self.break_kw("begin", Some(body.begin_token)))
            .append(self.format_sequential_statements(&body.statements))
            .append(self.end_clause(Some(body.end_token), &[keyword], Some(name)))
    }

    /// `[t1, t2 return t3]`.
    pub fn format_signature(&self, sig: &WithTokenSpan<Signature>) -> Doc<'a> {
        let (params, return_type) = match &sig.item {
            Signature::Function(params, ret) => (params, Some(ret)),
            Signature::Procedure(params) => (params, None),
        };
        let has_params = !params.is_empty();
        let params =
            self.intersperse(params.iter().map(|p| self.format_name(&p.item)), self.text(", "));
        let ret = self.opt(return_type, |r| {
            (if has_params { self.space() } else { self.nil() })
                .append(self.kw("return"))
                .append(self.space())
                .append(self.format_name(&r.item))
        });
        self.punct("[").append(params).append(ret).append(self.punct("]"))
    }

    pub fn format_subprogram_instantiation(&self, inst: &SubprogramInstantiation) -> Doc<'a> {
        let kind = match inst.kind {
            SubprogramKind::Procedure => "procedure",
            SubprogramKind::Function => "function",
        };
        self.kw(kind)
            .append(self.space())
            .append(self.ident(&inst.ident.tree.item.name_utf8()))
            .append(self.space())
            .append(self.kws(&["is", "new"]))
            .append(self.space())
            .append(self.format_name(&inst.subprogram_name.item))
            .append(self.opt(inst.signature.as_ref(), |sig| self.format_signature(sig)))
            .append(self.opt(inst.generic_map.as_ref(), |gm| {
                self.space().append(self.format_named_map_aspect("generic", gm))
            }))
            .append(self.punct(";"))
    }
}
