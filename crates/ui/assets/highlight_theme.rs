// Shared by the original GPUI front end and the Fuju markup renderer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StyleValue {
    Color(&'static str),
    Foreground,
    Italic,
    Weight(u16),
    ColorItalic(&'static str),
    ColorWithWeight(&'static str, u16),
}

use StyleValue::{Color, ColorItalic, ColorWithWeight, Foreground, Italic, Weight};

pub(crate) const STYLES: &[(&str, StyleValue, StyleValue)] = &[
    ("attribute", Color("#986801"), Color("#D19A66")),
    ("boolean", Color("#986801"), Color("#D19A66")),
    ("comment", ColorItalic("#A0A1A7"), ColorItalic("#7F848E")),
    (
        "comment.doc",
        ColorItalic("#A0A1A7"),
        ColorItalic("#7F848E"),
    ),
    ("constant", Color("#986801"), Color("#D19A66")),
    ("constructor", Color("#C18401"), Color("#E5C07B")),
    ("embedded", Foreground, Foreground),
    ("emphasis", Italic, Italic),
    ("emphasis.strong", Weight(700), Weight(700)),
    ("function", Color("#4078F2"), Color("#61AFEF")),
    ("keyword", Color("#A626A4"), Color("#C678DD")),
    ("link_text", Color("#4078F2"), Color("#61AFEF")),
    ("link_uri", Color("#0184BC"), Color("#56B6C2")),
    ("number", Color("#986801"), Color("#D19A66")),
    ("property", Color("#E45649"), Color("#E06C75")),
    ("string", Color("#50A14F"), Color("#98C379")),
    ("string.escape", Color("#50A14F"), Color("#98C379")),
    ("string.regex", Color("#50A14F"), Color("#98C379")),
    ("string.special", Color("#0184BC"), Color("#56B6C2")),
    ("string.special.symbol", Color("#0184BC"), Color("#56B6C2")),
    ("tag", Color("#E45649"), Color("#E06C75")),
    ("text.code.span", Color("#A626A4"), Color("#C678DD")),
    ("text.literal", Color("#A626A4"), Color("#C678DD")),
    (
        "title",
        ColorWithWeight("#4078F2", 600),
        ColorWithWeight("#61AFEF", 600),
    ),
    ("type", Color("#C18401"), Color("#E5C07B")),
    ("variable", Foreground, Foreground),
    ("variable.special", Color("#E45649"), Color("#E06C75")),
];

pub(crate) const SCOPE_TO_THEME_KEY: &[(&str, &str)] = &[
    ("comment.documentation", "comment.doc"),
    ("constant.character.escape", "string.escape"),
    ("constant.character", "string"),
    ("string.regexp", "string.regex"),
    ("string.quoted", "string"),
    ("string.unquoted", "string"),
    ("punctuation.section.brackets", "punctuation.bracket"),
    ("punctuation.section.braces", "punctuation.bracket"),
    ("punctuation.section.parens", "punctuation.bracket"),
    ("punctuation.separator", "punctuation.delimiter"),
    ("punctuation.terminator", "punctuation.delimiter"),
    ("variable.other.member", "property"),
    ("variable.other.property", "property"),
    ("entity.other.attribute-name", "attribute"),
    ("keyword.control.preprocessor", "preproc"),
    ("keyword.control.import", "keyword"),
    ("keyword.control", "keyword"),
    ("keyword.operator", "operator"),
    ("storage.modifier", "keyword"),
    ("storage.type.function", "keyword"),
    ("storage.type", "type"),
    ("entity.name.function", "function"),
    ("support.function", "function"),
    ("entity.name.type", "type"),
    ("entity.name.class", "type"),
    ("entity.name.struct", "type"),
    ("entity.name.enum", "type"),
    ("support.type", "type"),
    ("entity.name.tag", "tag"),
    ("entity.name.section", "title"),
    ("markup.heading", "title"),
    ("markup.bold", "emphasis.strong"),
    ("markup.italic", "emphasis"),
    ("markup.raw", "text.literal"),
    ("entity.name.label", "label"),
    ("support.class", "constructor"),
    ("support.constant", "constructor"),
    ("meta.preprocessor", "preproc"),
    ("constant.numeric", "number"),
    ("constant.language", "boolean"),
    ("constant", "constant"),
    ("variable", "variable"),
    ("keyword", "keyword"),
    ("comment", "comment"),
    ("string", "string"),
    ("punctuation", "punctuation"),
];

pub(crate) fn scope_matches(scope: &str, selector: &str) -> bool {
    scope == selector
        || scope
            .strip_prefix(selector)
            .is_some_and(|suffix| suffix.starts_with('.'))
}
