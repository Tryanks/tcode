//! The browser mirrors the semantic tree and sends actions by generational id.
use super::{
    fields::Fields,
    wire::{Bytes, WINDOW},
};
use crate::{AccessAction, App, LiveRegion, NodeId, Orientation, Role, SemanticNode, Size, Toggle};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Mirror {
    previous: Vec<SemanticNode>,
    title: String,
    size: Option<Size>,
    ids: HashMap<u64, NodeId>,
    fields: HashMap<NodeId, i32>,
}

impl Mirror {
    pub fn sync(
        &mut self,
        nodes: Vec<SemanticNode>,
        fields: &Fields,
        size: Size,
        title: &str,
        out: &mut Vec<Bytes>,
    ) {
        let inputs: HashMap<_, _> = nodes
            .iter()
            .filter_map(|n| Some((n.id, fields.id(n.id)?)))
            .collect();
        if self.title == title
            && self.previous == nodes
            && self.size == Some(size)
            && self.fields == inputs
        {
            return;
        }
        title.clone_into(&mut self.title);
        self.ids.clear();
        self.ids.extend(nodes.iter().map(|n| (n.id.to_u64(), n.id)));
        self.fields = inputs;
        self.size = Some(size);
        let mut children: HashMap<_, Vec<&SemanticNode>> = HashMap::new();
        for n in &nodes {
            let parent = n.parent.filter(|id| self.ids.contains_key(&id.to_u64()));
            children.entry(parent).or_default().push(n);
        }
        let roots = children
            .get(&None)
            .into_iter()
            .flatten()
            .map(|node| self.element(node, &children, 0., 0.))
            .collect::<Vec<_>>();
        let tree = json!({"lo":0,"hi":0,"attrs":{"role":"application","aria-label":title},
            "bounds":[0,0,size.width,size.height],"children":roots});
        let mut m = Bytes::message(34, WINDOW);
        m.int(fields.seen);
        m.text(&tree.to_string());
        out.push(m);
        self.previous = nodes;
    }

    fn element(
        &self,
        n: &SemanticNode,
        children: &HashMap<Option<NodeId>, Vec<&SemanticNode>>,
        x: f32,
        y: f32,
    ) -> Value {
        let id = n.id.to_u64();
        let r = n.bounds;
        let role = match n.role {
            Role::Group => "group",
            Role::Button => "button",
            Role::Text => "generic",
            Role::TextInput => "textbox",
            Role::Image => "img",
            Role::CheckBox => "checkbox",
            Role::Link => "link",
            Role::List => "list",
            Role::ListItem => "listitem",
            Role::Scroll => "group",
            Role::Dialog => "dialog",
            Role::Slider => "slider",
            Role::Document => "document",
            Role::Menu => "menu",
            Role::MenuBar => "menubar",
            Role::MenuItem => "menuitem",
            Role::MenuItemCheckBox => "menuitemcheckbox",
            Role::MenuItemRadio => "menuitemradio",
            Role::Switch => "switch",
            Role::RadioButton => "radio",
            Role::RadioGroup => "radiogroup",
            Role::ComboBox => "combobox",
            Role::ListBox => "listbox",
            Role::Option => "option",
            Role::TabList => "tablist",
            Role::Tab => "tab",
            Role::TabPanel => "tabpanel",
            Role::Tree => "tree",
            Role::TreeItem => "treeitem",
            Role::Table => "table",
            Role::Grid => "grid",
            Role::Row => "row",
            Role::RowHeader => "rowheader",
            Role::ColumnHeader => "columnheader",
            Role::Cell => "cell",
            Role::GridCell => "gridcell",
            Role::Toolbar => "toolbar",
            Role::Tooltip => "tooltip",
            Role::Progress => "progressbar",
            Role::SpinButton => "spinbutton",
            Role::ScrollBar => "scrollbar",
            Role::Separator => "separator",
            Role::Heading => "heading",
            Role::Navigation => "navigation",
            Role::Main => "main",
            Role::Complementary => "complementary",
            Role::Region => "region",
            Role::Status => "status",
            Role::Alert => "alert",
            Role::Log => "log",
            Role::Terminal => "log",
            Role::Code => "code",
            Role::Paragraph => "paragraph",
            Role::Article => "article",
            Role::Feed => "feed",
            Role::Search => "search",
            Role::Form => "form",
        };
        let info = &n.info;
        let mut attrs = json!({"role":role});
        if info.active_option {
            attrs["id"] = json!(format!("fuju-option-{id}"));
        }
        if let Some(active) = n.active_descendant {
            attrs["aria-activedescendant"] = json!(format!("fuju-option-{}", active.to_u64()));
        }
        if !n.name.is_empty() && n.role != Role::Text {
            attrs["aria-label"] = json!(n.name);
        }
        if n.disabled {
            attrs["aria-disabled"] = json!("true");
        }
        if !info.description.is_empty() {
            attrs["aria-description"] = json!(info.description);
        }
        if !info.shortcut.is_empty() {
            attrs["aria-keyshortcuts"] = json!(info.shortcut);
        }
        if let Some(value) = &info.value {
            attrs["aria-valuetext"] = json!(value);
        }
        if let Some(checked) = info.checked {
            attrs["aria-checked"] = json!(match checked {
                Toggle::On => "true",
                Toggle::Off => "false",
                Toggle::Mixed => "mixed",
            });
        }
        if n.role.selectable() {
            attrs["aria-selected"] = json!(n.selected.to_string());
        }
        if let Some(expanded) = info.expanded {
            attrs["aria-expanded"] = json!(expanded.to_string());
        }
        if let Some(level) = info.level {
            attrs["aria-level"] = json!(level.to_string());
        }
        if let Some(index) = info.position {
            attrs["aria-posinset"] = json!(index.to_string());
        }
        if let Some(count) = info.count {
            attrs["aria-setsize"] = json!(count.to_string());
        }
        if let Some(orientation) = info.orientation {
            attrs["aria-orientation"] = json!(match orientation {
                Orientation::Horizontal => "horizontal",
                Orientation::Vertical => "vertical",
            });
        }
        if let Some(live) = info.live {
            attrs["aria-live"] = json!(match live {
                LiveRegion::Polite => "polite",
                LiveRegion::Assertive => "assertive",
            });
        }
        for (name, enabled) in [
            ("aria-busy", info.busy),
            ("aria-required", info.required),
            ("aria-readonly", info.read_only),
            ("aria-multiselectable", info.multiselect),
            ("aria-invalid", info.invalid),
            ("aria-modal", n.modal),
        ] {
            if enabled {
                attrs[name] = json!("true");
            }
        }
        let mut node = json!({"lo":id as i32,"hi":(id>>32) as i32,"bounds":[r.x-x,r.y-y,r.width,r.height],
            "focus":n.focusable&&!n.disabled,"focused":n.focused,"click":n.clickable&&!n.disabled});
        if let Some(range) = info.range {
            attrs["aria-valuemin"] = json!(range.min.to_string());
            attrs["aria-valuemax"] = json!(range.max.to_string());
            attrs["aria-valuenow"] = json!(range.value.to_string());
            if n.role == Role::Slider && !children.contains_key(&Some(n.id)) {
                node["tag"] = json!("input");
                node["type"] = json!("range");
                node["value"] = json!(range.value.to_string());
                node["setValue"] = json!(!info.read_only && !n.disabled);
                attrs["min"] = json!(range.min.to_string());
                attrs["max"] = json!(range.max.to_string());
                attrs["step"] = json!(if range.step == 0. {
                    "any".into()
                } else {
                    range.step.to_string()
                });
                if n.disabled {
                    attrs["disabled"] = json!("");
                }
            }
        }
        if let Some(field) = self.fields.get(&n.id) {
            node["field"] = json!(field);
            node["attrs"] = json!({"aria-owns":format!("fuju-field-{field}")});
            node["fieldAttrs"] = attrs;
        } else {
            node["attrs"] = attrs;
            if n.role == Role::Text {
                node["text"] = json!(n.name);
            }
        }
        if let Some(kids) = children.get(&Some(n.id)) {
            node["children"] = Value::Array(
                kids.iter()
                    .map(|k| self.element(k, children, r.x, r.y))
                    .collect(),
            );
        }
        node
    }
    pub fn action(&self, app: &mut App, lo: i32, hi: i32, action: i32, value: Option<&[u16]>) {
        let key = (hi as u32 as u64) << 32 | lo as u32 as u64;
        let Some(&id) = self.ids.get(&key) else {
            return;
        };
        let action = match action {
            0 => AccessAction::Click,
            1 => AccessAction::Focus,
            2 => {
                let Some(v) = value
                    .and_then(|v| String::from_utf16(v).ok())
                    .and_then(|s| s.parse::<f64>().ok())
                else {
                    return;
                };
                AccessAction::SetNumber(v)
            }
            _ => return,
        };
        app.access(id, action);
    }
}
