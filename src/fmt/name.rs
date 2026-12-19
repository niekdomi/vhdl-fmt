use vhdl_lang::ast::token_range::WithTokenSpan;
use vhdl_lang::ast::{
    ActualPart, AssociationElement, AttributeDesignator, AttributeName, CallOrIndexed,
    ExternalName, ExternalObjectClass, ExternalPath, MapAspect, Name, RangeAttribute,
    SeparatedList, SignalAttribute, TypeAttribute,
};
use vhdl_lang::{HasTokenSpan, TokenId};

use crate::fmt::{Delims, Doc, Formatter, ListItem, ListLayout};

impl<'a> Formatter<'a> {
    pub fn format_name(&self, name: &Name) -> Doc<'a> {
        match name {
            Name::Designator(designator) => self.designator(&designator.item),
            Name::Selected(prefix, suffix) => self
                .format_name(&prefix.item)
                .append(self.punct("."))
                .append(self.designator(&suffix.item.item)),
            Name::SelectedAll(prefix) => {
                self.format_name(&prefix.item).append(self.punct(".")).append(self.kw("all"))
            }
            Name::Slice(prefix, range) => self
                .format_name(&prefix.item)
                .append(self.parens(self.format_discrete_range(range))),
            Name::Attribute(attr) => self.format_attribute_name(attr),
            Name::CallOrIndexed(call) => self.format_call_or_indexed(call),
            Name::External(ext) => self.format_external_name(ext),
        }
    }

    pub fn format_name_list(&self, names: &[WithTokenSpan<Name>]) -> Doc<'a> {
        self.intersperse(names.iter().map(|n| self.format_name(&n.item)), self.text(", "))
    }

    pub fn format_call_or_indexed(&self, call: &CallOrIndexed) -> Doc<'a> {
        let open = self.find_kind(call.name.get_end_token(), "(", 1);
        self.format_name(&call.name.item)
            .append(self.format_association_list_parens(&call.parameters, open))
    }

    pub fn format_attribute_name(&self, attr: &AttributeName) -> Doc<'a> {
        self.format_name(&attr.name.item)
            .append(self.opt(attr.signature.as_ref(), |sig| self.format_signature(sig)))
            .append(self.punct("'"))
            .append(self.format_attribute_designator(&attr.attr.item))
            .append(self.opt(attr.expr.as_ref(), |expr| {
                self.parens(self.format_expression((**expr).as_ref()))
            }))
    }

    fn format_attribute_designator(&self, attr: &AttributeDesignator) -> Doc<'a> {
        // Attribute names are identifiers, except the reserved words
        // `range` and `subtype`.
        let name = match attr {
            AttributeDesignator::Ident(sym) => return self.ident(&sym.item.name_utf8()),
            AttributeDesignator::Type(TypeAttribute::Subtype) => return self.kw("subtype"),
            AttributeDesignator::Range(RangeAttribute::Range) => return self.kw("range"),
            AttributeDesignator::Type(TypeAttribute::Element) => "element",
            AttributeDesignator::Range(RangeAttribute::ReverseRange) => "reverse_range",
            AttributeDesignator::Ascending => "ascending",
            AttributeDesignator::Left => "left",
            AttributeDesignator::Right => "right",
            AttributeDesignator::High => "high",
            AttributeDesignator::Low => "low",
            AttributeDesignator::Length => "length",
            AttributeDesignator::Image => "image",
            AttributeDesignator::Value => "value",
            AttributeDesignator::Pos => "pos",
            AttributeDesignator::Val => "val",
            AttributeDesignator::Succ => "succ",
            AttributeDesignator::Pred => "pred",
            AttributeDesignator::LeftOf => "leftof",
            AttributeDesignator::RightOf => "rightof",
            AttributeDesignator::Signal(sa) => match sa {
                SignalAttribute::Delayed => "delayed",
                SignalAttribute::Stable => "stable",
                SignalAttribute::Quiet => "quiet",
                SignalAttribute::Transaction => "transaction",
                SignalAttribute::Event => "event",
                SignalAttribute::Active => "active",
                SignalAttribute::LastEvent => "last_event",
                SignalAttribute::LastActive => "last_active",
                SignalAttribute::LastValue => "last_value",
                SignalAttribute::Driving => "driving",
                SignalAttribute::DrivingValue => "driving_value",
            },
            AttributeDesignator::SimpleName => "simple_name",
            AttributeDesignator::InstanceName => "instance_name",
            AttributeDesignator::PathName => "path_name",
            AttributeDesignator::Converse => "converse",
        };
        self.ident(name)
    }

    /// `<< class path : subtype >>`.
    fn format_external_name(&self, ext: &ExternalName) -> Doc<'a> {
        let class = match ext.class {
            ExternalObjectClass::Constant => "constant",
            ExternalObjectClass::Signal => "signal",
            ExternalObjectClass::Variable => "variable",
        };
        let path = match &ext.path.item {
            ExternalPath::Package(name) => self.punct("@").append(self.format_name(&name.item)),
            ExternalPath::Absolute(name) => self.punct(".").append(self.format_name(&name.item)),
            ExternalPath::Relative(name, up) => {
                self.text("^.".repeat(*up)).append(self.format_name(&name.item))
            }
        };
        self.punct("<< ")
            .append(self.kw(class))
            .append(self.space())
            .append(path)
            .append(self.punct(" : "))
            .append(self.format_subtype_indication(&ext.subtype))
            .append(self.punct(" >>"))
    }

    // -------------------------------------------------------------------------
    // Association lists (call arguments, generic map, port map)
    // -------------------------------------------------------------------------

    fn assoc_span(el: &AssociationElement) -> (TokenId, TokenId) {
        let start = el
            .formal
            .as_ref()
            .map_or_else(|| el.actual.get_start_token(), vhdl_lang::HasTokenSpan::get_start_token);
        (start, el.actual.get_end_token())
    }

    fn format_actual(&self, el: &AssociationElement) -> Doc<'a> {
        match &el.actual.item {
            ActualPart::Expression(expr) => {
                self.format_conditional_expression(WithTokenSpan::new(expr, el.actual.span))
            }
            ActualPart::Open => self.kw("open"),
        }
    }

    fn assoc_delims(
        &self,
        list: &SeparatedList<AssociationElement>,
        open: Option<TokenId>,
    ) -> Option<Delims> {
        let open = open.filter(|t| self.is_kind(*t, "("))?;
        let close = list.items.last().map(|el| Self::assoc_span(el).1 + 1)?;
        self.is_kind(close, ")").then_some(Delims { open, close })
    }

    /// `(a, b => c)`: on one line if it fits, else one element per line.
    /// `open` is the `(` token, when known.
    #[must_use]
    pub fn format_association_list_parens(
        &self,
        list: &SeparatedList<AssociationElement>,
        open: Option<TokenId>,
    ) -> Doc<'a> {
        if list.items.is_empty() {
            return self.nil();
        }
        let items = list
            .items
            .iter()
            .map(|el| {
                let (start, end) = Self::assoc_span(el);
                let actual = self.format_actual(el);
                let doc = match &el.formal {
                    Some(formal) => {
                        self.format_name(&formal.item).append(self.punct(" => ")).append(actual)
                    }
                    None => actual,
                };
                ListItem { doc, start, end }
            })
            .collect();
        let delims = self.assoc_delims(list, open);
        let doc = self.separated_list(items, &list.tokens, ",", delims, ListLayout::Fit);
        if delims.is_none() { self.parens(doc) } else { doc }
    }

    /// The list of a generic/port map.  With two or more named elements it is
    /// always one element per line with aligned `=>`.
    #[must_use]
    pub fn format_map_association_list(&self, aspect: &MapAspect) -> Doc<'a> {
        let list = &aspect.list;
        let open = self.find_kind(aspect.get_start_token(), "(", 3);
        let all_named = list.items.iter().all(|el| el.formal.is_some());
        if !all_named || list.items.len() < 2 {
            return self.format_association_list_parens(list, open);
        }

        let rows: Vec<_> = list
            .items
            .iter()
            .filter_map(|el| {
                let formal = self.format_name(&el.formal.as_ref()?.item);
                Some((self.doc_width(&formal), formal, el))
            })
            .collect();
        let max = rows.iter().map(|r| r.0).max().unwrap_or(0);
        let items = rows
            .into_iter()
            .map(|(w, formal, el)| {
                let (start, end) = Self::assoc_span(el);
                let doc = formal
                    .append(self.pad(w, max))
                    .append(self.punct(" => "))
                    .append(self.format_actual(el));
                ListItem { doc, start, end }
            })
            .collect();
        let delims = self.assoc_delims(list, open);
        let doc = self.separated_list(items, &list.tokens, ",", delims, ListLayout::Break);
        if delims.is_none() { self.parens(doc) } else { doc }
    }
}
