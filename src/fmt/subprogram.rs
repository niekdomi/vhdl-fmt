use vhdl_lang::HasTokenSpan;
use vhdl_lang::ast::token_range::WithTokenSpan;
use vhdl_lang::ast::{
    InterfaceList, Signature, SubprogramBody, SubprogramDeclaration, SubprogramHeader,
    SubprogramInstantiation, SubprogramKind, SubprogramSpecification,
};

use crate::fmt::{Doc, Formatter};

impl<'a> Formatter<'a> {
    pub fn format_subprogram_declaration(&self, declaration: &SubprogramDeclaration) -> Doc<'a> {
        self.format_subprogram_specification(&declaration.specification)
            .append(self.symbol(";"))
    }

    /// `[pure|impure] function name [generic …] [parameter] (…) return t` or
    /// `procedure name [generic …] [parameter] (…)`.
    pub fn format_subprogram_specification(
        &self,
        specification: &SubprogramSpecification,
    ) -> Doc<'a> {
        let (keyword, designator, header, parameters, return_type) = match specification {
            SubprogramSpecification::Procedure(procedure) => (
                self.keyword("procedure"),
                &procedure.designator,
                &procedure.header,
                &procedure.parameter_list,
                self.nil(),
            ),
            SubprogramSpecification::Function(function) => {
                // `vhdl_lang` reports plain `function` as pure; only print
                // the purity keyword that was actually written.
                let purity_token = self
                    .previous_token(function.designator.tree.token)
                    .and_then(|function_token| self.previous_token(function_token));
                let purity = ["pure", "impure"]
                    .into_iter()
                    .find(|purity| purity_token.is_some_and(|token| self.is_kind(token, purity)));
                let keyword = self
                    .optional(purity, |purity| self.keyword(purity).append(self.space()))
                    .append(self.keyword("function"));
                let return_type = self
                    .space()
                    .append(self.keyword("return"))
                    .append(self.space())
                    .append(self.format_name(&function.return_type.item));
                (
                    keyword,
                    &function.designator,
                    &function.header,
                    &function.parameter_list,
                    return_type,
                )
            }
        };
        keyword
            .append(self.space())
            .append(self.subprogram_designator(&designator.tree.item))
            .append(self.optional(header.as_ref(), |header| self.format_subprogram_header(header)))
            .append(self.optional(parameters.as_ref(), |parameters| {
                self.space().append(self.format_parameter_list(parameters))
            }))
            .append(return_type)
    }

    /// A parameter list, with the VHDL-2019 `parameter` keyword if written.
    fn format_parameter_list(&self, parameters: &InterfaceList) -> Doc<'a> {
        // `vhdl_lang` starts the list's span at the keyword.
        let keyword = if self.is_kind(parameters.get_start_token(), "parameter") {
            self.keyword("parameter").append(self.space())
        } else {
            self.nil()
        };
        keyword.append(self.format_interface_list(parameters))
    }

    /// `generic (…) [generic map (…)]` of an uninstantiated subprogram.
    fn format_subprogram_header(&self, header: &SubprogramHeader) -> Doc<'a> {
        self.indented(
            self.keyword("generic")
                .append(self.space())
                .append(self.format_interface_list(&header.generic_list))
                .append(self.optional(header.map_aspect.as_ref(), |map| {
                    self.space().append(self.format_named_map_aspect("generic", map))
                })),
        )
    }

    pub fn format_subprogram_body(&self, body: &SubprogramBody) -> Doc<'a> {
        let (keyword, name) = match &body.specification {
            SubprogramSpecification::Procedure(procedure) => {
                ("procedure", self.subprogram_designator(&procedure.designator.tree.item))
            }
            SubprogramSpecification::Function(function) => {
                ("function", self.subprogram_designator(&function.designator.tree.item))
            }
        };
        let is_token = self.find_kind(body.specification.get_end_token(), "is", 1);
        self.format_subprogram_specification(&body.specification)
            .append(self.space())
            .append(self.keyword("is"))
            .append(self.optional(is_token, |token| self.trailing_comment(token)))
            .append(self.block_sections(self.declaration_sections(&body.declarations)))
            .append(self.break_keyword("begin", Some(body.begin_token)))
            .append(self.format_sequential_statements(&body.statements))
            .append(self.end_clause(Some(body.end_token), &[keyword], Some(name)))
    }

    /// `[t1, t2 return t3]`.
    pub fn format_signature(&self, signature: &WithTokenSpan<Signature>) -> Doc<'a> {
        let (parameters, return_type) = match &signature.item {
            Signature::Function(parameters, return_type) => (parameters, Some(return_type)),
            Signature::Procedure(parameters) => (parameters, None),
        };
        let return_type = self.optional(return_type, |return_type| {
            let separator = if parameters.is_empty() { self.nil() } else { self.space() };
            separator
                .append(self.keyword("return"))
                .append(self.space())
                .append(self.format_name(&return_type.item))
        });
        let parameters = self.intersperse(
            parameters.iter().map(|parameter| self.format_name(&parameter.item)),
            self.symbol(", "),
        );
        self.symbol("[").append(parameters).append(return_type).append(self.symbol("]"))
    }

    pub fn format_subprogram_instantiation(
        &self,
        instantiation: &SubprogramInstantiation,
    ) -> Doc<'a> {
        let kind = match instantiation.kind {
            SubprogramKind::Procedure => "procedure",
            SubprogramKind::Function => "function",
        };
        self.keyword(kind)
            .append(self.space())
            .append(self.declared_identifier(&instantiation.ident))
            .append(self.space())
            .append(self.keywords(&["is", "new"]))
            .append(self.space())
            .append(self.format_name(&instantiation.subprogram_name.item))
            .append(self.optional(instantiation.signature.as_ref(), |signature| {
                self.format_signature(signature)
            }))
            .append(self.optional(instantiation.generic_map.as_ref(), |map| {
                self.space().append(self.format_named_map_aspect("generic", map))
            }))
            .append(self.symbol(";"))
    }
}
