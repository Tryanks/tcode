//! The browser mirrors the semantic tree and sends actions by generational id.
use super::{
    fields::Fields,
    wire::{Bytes, WINDOW},
};
use crate::{
    AccessAction, App, LiveRegion, Orientation, Point, Rect, Role, SemanticNode, Size, Toggle,
};
use serde_json::{Value, json};
use std::collections::HashMap;

// The v5 baseline is always a complete tree. Only a client that requests
// subsequent patches in Hello can receive message 130.
const PATCHES: i32 = 1 << 24;

pub(super) struct Mirror {
    previous: Tree,
    title: String,
    size: Option<Size>,
    patches: bool,
}

impl Mirror {
    pub fn new(features: i32) -> Self {
        Self {
            previous: Tree::default(),
            title: String::new(),
            size: None,
            patches: features & PATCHES != 0,
        }
    }

    pub fn reset(&mut self) {
        // A refused paint frame does not discard the v5 mirror. Only
        // clients using deltas need a new baseline for later patches.
        if self.patches {
            self.size = None;
        }
    }

    pub fn sync(
        &mut self,
        nodes: Vec<SemanticNode>,
        fields: &Fields,
        size: Size,
        title: &str,
        out: &mut Vec<Bytes>,
    ) {
        let next = Tree::new(nodes, fields);
        let reset = self.title != title || self.size != Some(size);
        let (tag, data) = if !reset && self.patches {
            let Some(delta) = next.diff(&self.previous) else {
                return;
            };
            (130, delta)
        } else {
            if !reset && self.previous == next {
                return;
            }
            title.clone_into(&mut self.title);
            self.size = Some(size);
            let roots = next.branches(&next.roots);
            (
                34,
                json!({"lo":0,"hi":0,"attrs":{"role":"application","aria-label":title},
                "bounds":[0,0,size.width,size.height],"children":roots}),
            )
        };
        let mut m = Bytes::message(tag, WINDOW);
        m.int(fields.seen);
        m.text(&data.to_string());
        out.push(m);
        self.previous = next;
    }
    pub fn action(&self, app: &mut App, lo: i32, hi: i32, action: i32, value: Option<&[u16]>) {
        let key = (hi as u32 as u64) << 32 | lo as u32 as u64;
        let Some(entry) = self.previous.entries.get(&key) else {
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
        app.access(entry.data.id, action);
    }
}

#[derive(Default, PartialEq)]
struct Tree {
    entries: HashMap<u64, Entry>,
    roots: Vec<u64>,
}

#[derive(PartialEq)]
struct Entry {
    data: SemanticNode,
    field: Option<i32>,
    origin: Point,
    bounds: Rect,
    children: Vec<u64>,
}

impl Tree {
    fn new(nodes: Vec<SemanticNode>, fields: &Fields) -> Self {
        let mut entries: HashMap<u64, Entry> = HashMap::with_capacity(nodes.len());
        let mut roots = Vec::new();
        // Parents precede children. Store relative geometry separately from
        // the attributes so a scroll doesn't invalidate descendant labels.
        for mut data in nodes {
            let id = data.id.to_u64();
            let field = fields.id(data.id);
            let origin = data.bounds.origin();
            let mut bounds = std::mem::take(&mut data.bounds);
            data.scroll = None;
            if let Some(parent) = data
                .parent
                .take()
                .and_then(|p| entries.get_mut(&p.to_u64()))
            {
                parent.children.push(id);
                bounds = bounds.offset(Point::ZERO - parent.origin);
            } else {
                roots.push(id);
            }
            entries.insert(
                id,
                Entry {
                    data,
                    field,
                    origin,
                    bounds,
                    children: Vec::new(),
                },
            );
        }
        Self { entries, roots }
    }

    fn branches(&self, ids: &[u64]) -> Vec<Value> {
        ids.iter()
            .map(|id| {
                let entry = &self.entries[id];
                let mut value = entry.element();
                if !entry.children.is_empty() {
                    value["children"] = Value::Array(self.branches(&entry.children));
                }
                value
            })
            .collect()
    }

    fn diff(&self, previous: &Tree) -> Option<Value> {
        let mut patch = Patch::default();
        patch.children(0, &self.roots, &previous.roots, self, previous);
        for (&id, entry) in &self.entries {
            let before = previous.entries.get(&id);
            if before.is_none_or(|last| !entry.same_content(last)) {
                patch.set.push(entry.element());
            }
            let old = before.map_or(&[][..], |item| &item.children[..]);
            if !old.is_empty() || !entry.children.is_empty() {
                patch.children(id, &entry.children, old, self, previous);
            }
        }
        for &id in previous.entries.keys() {
            if !self.entries.contains_key(&id) {
                patch.remove.push(key(id));
            }
        }
        patch.message()
    }
}

// JS numbers cannot represent a full generational id. Match the key of
// the browser's existing accessibility elements exactly.
fn key(id: u64) -> String {
    format!("{}:{}", id >> 32, id as u32)
}

#[derive(Default)]
struct Patch {
    set: Vec<Value>,
    order: Vec<Value>,
    remove: Vec<String>,
    shift: Vec<Value>,
    bounds: Vec<Value>,
}

impl Patch {
    fn children(&mut self, parent: u64, ids: &[u64], old: &[u64], tree: &Tree, previous: &Tree) {
        if ids != old {
            self.order.push(json!([
                key(parent),
                ids.iter().copied().map(key).collect::<Vec<_>>()
            ]));
        } else if ids.len() > 1 {
            let first = &ids[0];
            let delta =
                tree.entries[first].bounds.origin() - previous.entries[first].bounds.origin();
            // Only coalesce an exactly representable move. A nearby edge
            // can have a different f32 remainder even in the same list.
            if delta != Point::ZERO
                && ids
                    .iter()
                    .all(|id| previous.entries[id].bounds.offset(delta) == tree.entries[id].bounds)
            {
                self.shift.push(json!([key(parent), delta.x, delta.y]));
                return;
            }
        }
        for id in ids {
            let rect = tree.entries[id].bounds;
            if previous
                .entries
                .get(id)
                .is_some_and(|entry| entry.bounds != rect)
            {
                self.bounds
                    .push(json!([key(*id), rect.x, rect.y, rect.width, rect.height]));
            }
        }
    }

    fn message(self) -> Option<Value> {
        if self.set.is_empty()
            && self.order.is_empty()
            && self.remove.is_empty()
            && self.shift.is_empty()
            && self.bounds.is_empty()
        {
            return None;
        }
        Some(
            json!({"set":self.set,"order":self.order,"remove":self.remove,
            "shift":self.shift,"bounds":self.bounds}),
        )
    }
}

impl Entry {
    fn same_content(&self, last: &Self) -> bool {
        self.data == last.data
            && self.field == last.field
            && (self.data.role != Role::Slider
                || self.children.is_empty() == last.children.is_empty())
    }

    fn element(&self) -> Value {
        let n = &self.data;
        let id = n.id.to_u64();
        let r = self.bounds;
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
        let mut node = json!({"lo":id as i32,"hi":(id>>32) as i32,"bounds":[r.x,r.y,r.width,r.height],
            "focus":n.focusable&&!n.disabled,"focused":n.focused,"click":n.clickable&&!n.disabled});
        if let Some(range) = info.range {
            attrs["aria-valuemin"] = json!(range.min.to_string());
            attrs["aria-valuemax"] = json!(range.max.to_string());
            attrs["aria-valuenow"] = json!(range.value.to_string());
            if n.role == Role::Slider && self.children.is_empty() {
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
        if let Some(field) = self.field {
            node["field"] = json!(field);
            node["attrs"] = json!({"aria-owns":format!("fuju-field-{field}")});
            node["fieldAttrs"] = attrs;
        } else {
            node["attrs"] = attrs;
            if n.role == Role::Text {
                node["text"] = json!(n.name);
            }
        }
        node
    }
}
