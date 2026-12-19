use vhdl_lang::ast::token_range::WithTokenSpan;
use vhdl_lang::ast::{
    ActualPart, AssociationElement, AttributeDesignator, AttributeName, CallOrIndexed,
    ExternalName, ExternalObjectClass, ExternalPath, MapAspect, Name, RangeAttribute,
    SeparatedList, SignalAttribute, TypeAttribute,
};
use vhdl_lang::{HasTokenSpan, TokenId};

use crate::fmt::{Delimiters, Doc, Formatter, ListItem, ListLayout};

impl<'a> Formatter<'a> {
    pub fn format_name(&self, name: &Name) -> Doc<'a> {
        match name {
            Name::Designator(designator) => self.designator(&designator.item),
            Name::Selected(prefix, suffix) => self
                .format_name(&prefix.item)
                .append(self.symbol("."))
                .append(self.designator(&suffix.item.item)),
            Name::SelectedAll(prefix) => self
                .format_name(&prefix.item)
                .append(self.symbol("."))
                .append(self.keyword("all")),
            Name::Slice(prefix, range) => self
                .format_name(&prefix.item)
                .append(self.parens(self.format_discrete_range(range))),
            Name::Attribute(attribute) => self.format_attribute_name(attribute),
            Name::CallOrIndexed(call) => self.format_call_or_indexed(call),
            Name::External(external) => self.format_external_name(external),
        }
    }

    pub fn format_name_list(&self, names: &[WithTokenSpan<Name>]) -> Doc<'a> {
        self.intersperse(names.iter().map(|name| self.format_name(&name.item)), self.symbol(", "))
    }

    pub fn format_call_or_indexed(&self, call: &CallOrIndexed) -> Doc<'a> {
        let open = self.find_kind(call.name.get_end_token(), "(", 1);
        self.format_name(&call.name.item)
            .append(self.format_association_list_parens(&call.parameters, open))
    }

    pub fn format_attribute_name(&self, attribute: &AttributeName) -> Doc<'a> {
        self.format_name(&attribute.name.item)
            .append(self.optional(attribute.signature.as_ref(), |signature| {
                self.format_signature(signature)
            }))
            .append(self.symbol("'"))
            .append(self.format_attribute_designator(&attribute.attr.item))
            .append(self.optional(attribute.expr.as_ref(), |expr| {
                self.parens(self.format_expression((**expr).as_ref()))
            }))
    }

    fn format_attribute_designator(&self, designator: &AttributeDesignator) -> Doc<'a> {
        // Attribute names are identifiers, except the reserved words
        // `range` and `subtype`.
        let name = match designator {
            AttributeDesignator::Ident(symbol) => {
                return self.identifier(&symbol.item.name_utf8());
            }
            AttributeDesignator::Type(TypeAttribute::Subtype) => return self.keyword("subtype"),
            AttributeDesignator::Range(RangeAttribute::Range) => return self.keyword("range"),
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
            AttributeDesignator::Signal(signal_attribute) => match signal_attribute {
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
        self.identifier(name)
    }

    /// `<< class path : subtype >>`.
    fn format_external_name(&self, external: &ExternalName) -> Doc<'a> {
        let class = match external.class {
            ExternalObjectClass::Constant => "constant",
            ExternalObjectClass::Signal => "signal",
            ExternalObjectClass::Variable => "variable",
        };
        let path = match &external.path.item {
            ExternalPath::Package(name) => self.symbol("@").append(self.format_name(&name.item)),
            ExternalPath::Absolute(name) => self.symbol(".").append(self.format_name(&name.item)),
            ExternalPath::Relative(name, levels_up) => {
                self.text("^.".repeat(*levels_up)).append(self.format_name(&name.item))
            }
        };
        self.symbol("<< ")
            .append(self.keyword(class))
            .append(self.space())
            .append(path)
            .append(self.symbol(" : "))
            .append(self.format_subtype_indication(&external.subtype))
            .append(self.symbol(" >>"))
    }

    // -------------------------------------------------------------------------
    // Association lists (call arguments, generic map, port map)
    // -------------------------------------------------------------------------

    fn association_span(element: &AssociationElement) -> (TokenId, TokenId) {
        let start = element
            .formal
            .as_ref()
            .map_or_else(|| element.actual.get_start_token(), HasTokenSpan::get_start_token);
        (start, element.actual.get_end_token())
    }

    fn format_actual(&self, element: &AssociationElement) -> Doc<'a> {
        match &element.actual.item {
            ActualPart::Expression(expr) => {
                self.format_conditional_expression(WithTokenSpan::new(expr, element.actual.span))
            }
            ActualPart::Open => self.keyword("open"),
        }
    }

    /// The parentheses around an association list, when `open` is a `(` and
    /// the list ends at a `)`.
    fn association_delimiters(
        &self,
        list: &SeparatedList<AssociationElement>,
        open: Option<TokenId>,
    ) -> Option<Delimiters> {
        let open = open.filter(|token| self.is_kind(*token, "("))?;
        let close = list.items.last().map(|element| Self::association_span(element).1 + 1)?;
        self.is_kind(close, ")").then_some(Delimiters { open, close })
    }

    /// A separated association list in parentheses (taking comments around
    /// the parentheses when their tokens are known).
    fn parenthesized_association_list(
        &self,
        list: &SeparatedList<AssociationElement>,
        items: Vec<ListItem<'a>>,
        open: Option<TokenId>,
        layout: ListLayout,
    ) -> Doc<'a> {
        let delimiters = self.association_delimiters(list, open);
        let doc = self.separated_list(items, &list.tokens, ",", delimiters, layout);
        if delimiters.is_none() { self.parens(doc) } else { doc }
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
            .map(|element| {
                let (start, end) = Self::association_span(element);
                let actual = self.format_actual(element);
                let doc = match &element.formal {
                    Some(formal) => {
                        self.format_name(&formal.item).append(self.symbol(" => ")).append(actual)
                    }
                    None => actual,
                };
                ListItem { doc, start, end }
            })
            .collect();
        self.parenthesized_association_list(list, items, open, ListLayout::Fit)
    }

    /// The list of a generic/port map.  With two or more named elements it is
    /// always one element per line with aligned `=>`.
    #[must_use]
    pub fn format_map_association_list(&self, aspect: &MapAspect) -> Doc<'a> {
        let list = &aspect.list;
        let open = self.find_kind(aspect.get_start_token(), "(", 3);
        let all_named = list.items.iter().all(|element| element.formal.is_some());
        if !all_named || list.items.len() < 2 {
            return self.format_association_list_parens(list, open);
        }

        let rows: Vec<_> = list
            .items
            .iter()
            .filter_map(|element| {
                let formal = self.format_name(&element.formal.as_ref()?.item);
                Some((self.doc_width(&formal), formal, element))
            })
            .collect();
        let formal_column = rows.iter().map(|(width, _, _)| *width).max().unwrap_or(0);
        let items = rows
            .into_iter()
            .map(|(width, formal, element)| {
                let (start, end) = Self::association_span(element);
                let doc = formal
                    .append(self.pad(width, formal_column))
                    .append(self.symbol(" => "))
                    .append(self.format_actual(element));
                ListItem { doc, start, end }
            })
            .collect();
        self.parenthesized_association_list(list, items, open, ListLayout::Break)
    }
}
