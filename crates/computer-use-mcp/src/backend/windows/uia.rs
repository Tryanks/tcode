use uiautomation::types::ControlType as C;

use crate::backend::RootKind;

pub(super) fn role_for_control_type(control_type: C) -> &'static str {
    match control_type {
        C::Button => "button",
        C::Calendar => "calendar",
        C::CheckBox => "checkbox",
        C::ComboBox => "combo_box",
        C::Edit => "text_field",
        C::Hyperlink => "link",
        C::Image => "image",
        C::ListItem | C::TreeItem => "row",
        C::List => "list",
        C::Menu => "menu",
        C::MenuBar => "menu_bar",
        C::MenuItem => "menu_item",
        C::ProgressBar => "progress_indicator",
        C::RadioButton => "radio_button",
        C::ScrollBar => "scroll_bar",
        C::Slider => "slider",
        C::Spinner => "incrementor",
        C::Tab => "tab_group",
        C::TabItem => "tab",
        C::Text => "static_text",
        C::ToolBar | C::AppBar => "toolbar",
        C::ToolTip => "help_tag",
        C::Tree => "outline",
        C::StatusBar
        | C::Custom
        | C::Group
        | C::Pane
        | C::TitleBar
        | C::SemanticZoom
        | C::Header => "group",
        C::Thumb => "value_indicator",
        C::DataGrid | C::Table => "table",
        C::DataItem => "cell",
        C::Document => "text_area",
        C::SplitButton => "pop_up_button",
        C::Window => "window",
        C::HeaderItem => "column",
        C::Separator => "splitter",
    }
}

pub(super) fn root_kind_for_control_type(
    control_type: C,
    localized_control_type: &str,
    class_name: &str,
) -> Option<RootKind> {
    let hint = format!("{localized_control_type} {class_name}").to_ascii_lowercase();
    if hint.contains("sheet") {
        Some(RootKind::Sheet)
    } else if control_type == C::Menu || hint.contains("menu") {
        Some(RootKind::Menu)
    } else if hint.contains("dialog") || class_name.eq_ignore_ascii_case("#32770") {
        Some(RootKind::Dialog)
    } else if matches!(control_type, C::ToolTip | C::AppBar)
        || ["popover", "flyout", "tooltip"]
            .iter()
            .any(|word| hint.contains(word))
    {
        Some(RootKind::Popover)
    } else {
        matches!(control_type, C::Window | C::Pane).then_some(RootKind::Window)
    }
}
