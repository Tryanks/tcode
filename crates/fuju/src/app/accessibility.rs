//! Host-independent accessibility metadata and requests.
use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Role {
    #[default]
    Group,
    Button,
    Text,
    TextInput,
    Image,
    CheckBox,
    Link,
    List,
    ListItem,
    Scroll,
    Dialog,
    Slider,
    Document,
    Menu,
    MenuBar,
    MenuItem,
    MenuItemCheckBox,
    MenuItemRadio,
    Switch,
    RadioButton,
    RadioGroup,
    ComboBox,
    ListBox,
    Option,
    TabList,
    Tab,
    TabPanel,
    Tree,
    TreeItem,
    Table,
    Grid,
    Row,
    RowHeader,
    ColumnHeader,
    Cell,
    GridCell,
    Toolbar,
    Tooltip,
    Progress,
    SpinButton,
    ScrollBar,
    Separator,
    Heading,
    Navigation,
    Main,
    /// Supporting content such as a sidebar alongside the main document.
    Complementary,
    Region,
    Status,
    Alert,
    Log,
    Terminal,
    Code,
    Paragraph,
    Article,
    Feed,
    Search,
    Form,
}

impl Role {
    pub fn selectable(self) -> bool {
        matches!(
            self,
            Self::ListItem
                | Self::Option
                | Self::TreeItem
                | Self::Tab
                | Self::Row
                | Self::GridCell
                | Self::RowHeader
                | Self::ColumnHeader
        )
    }
    pub fn checkable(self) -> bool {
        matches!(
            self,
            Self::CheckBox
                | Self::Switch
                | Self::RadioButton
                | Self::MenuItemCheckBox
                | Self::MenuItemRadio
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Off,
    On,
    Mixed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Horizontal,
    Vertical,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveRegion {
    Polite,
    Assertive,
}

/// Native and browser adapters report the same numeric limits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ValueRange {
    pub min: f64,
    pub max: f64,
    pub value: f64,
    pub step: f64,
}
impl ValueRange {
    pub fn new(min: f64, max: f64, value: f64, step: f64) -> Self {
        Self {
            min,
            max,
            value,
            step,
        }
    }
    fn normalized(mut self) -> Option<Self> {
        if ![self.min, self.max, self.value, self.step]
            .iter()
            .all(|n| n.is_finite())
            || self.max < self.min
            || self.step < 0.
        {
            return None;
        }
        self.value = self.value.clamp(self.min, self.max);
        Some(self)
    }
}

/// Extra properties for an application-defined control.
/// Level and position start at one. Omit unknown or irrelevant properties.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Accessibility {
    pub description: String,
    pub value: Option<String>,
    pub shortcut: String,
    pub range: Option<ValueRange>,
    pub level: Option<usize>,
    pub position: Option<usize>,
    pub count: Option<usize>,
    pub checked: Option<Toggle>,
    pub expanded: Option<bool>,
    pub orientation: Option<Orientation>,
    pub live: Option<LiveRegion>,
    pub busy: bool,
    pub required: bool,
    pub read_only: bool,
    pub multiselect: bool,
    /// Identify the active item of the nearest composite widget. This can
    /// differ from selection, for example while navigating a multi-select list.
    pub active_option: bool,
    pub invalid: bool,
    /// Excludes this subtree from the accessibility tree.
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SemanticNode {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub role: Role,
    pub name: String,
    pub bounds: Rect,
    pub disabled: bool,
    pub focused: bool,
    /// The first mounted active item of this composite, in paint order.
    pub active_descendant: Option<NodeId>,
    pub selected: bool,
    pub focusable: bool,
    pub clickable: bool,
    pub modal: bool,
    /// The current and maximum offsets in logical pixels.
    pub scroll: Option<(Point, Point)>,
    pub info: Accessibility,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AccessAction {
    Click,
    Focus,
    Blur,
    Reveal,
    ScrollTo(Point),
    /// Move by a distance in local logical pixels, limited to this viewport.
    ScrollBy(Point),
    Expand(bool),
    SetValue(String),
    SetNumber(f64),
    Increment,
    Decrement,
    ContextMenu,
}

impl App {
    /// Nodes in paint order, with parents preceding children. Virtual rows
    /// are indexed against the full collection, including unmounted rows.
    pub fn semantics(&self) -> Vec<SemanticNode> {
        if self.rt.is_failed() {
            return vec![];
        }
        let t = self.tree.borrow();
        let mut result = Vec::with_capacity(t.order.len());
        let mut omitted = HashSet::new();
        let mut rows = HashMap::new();
        let mut active = HashMap::new();
        for &id in &t.order {
            let n = &t.nodes[id];
            let mut parent = n.parent;
            while let Some(p) = parent
                && t.nodes[p].fragment
            {
                parent = t.nodes[p].parent;
            }
            if id != t.root
                && (parent.is_some_and(|p| omitted.contains(&p))
                    || n.access.as_ref().is_some_and(|a| a.hidden))
            {
                omitted.insert(id);
                continue;
            }
            let mut info = n.access.as_deref().cloned().unwrap_or_default();
            info.range = info.range.and_then(ValueRange::normalized);
            if let Some(list) = t.list_info(id) {
                info.count.get_or_insert(list.count);
                for row in list.rows {
                    rows.insert(row.id, (row.index + 1, list.count));
                }
            }
            if omitted.contains(&id) {
                continue;
            }
            if let Some((index, count)) = rows.get(&id) {
                info.position.get_or_insert(*index);
                info.count.get_or_insert(*count);
            }
            if n.role.checkable() && info.checked.is_none() {
                info.checked = Some(if n.selected { Toggle::On } else { Toggle::Off });
            }
            if let Some(editor) = &n.editor {
                let editor = editor.borrow();
                info.read_only |= editor.options.read_only;
                if editor.options.purpose == InputPurpose::Password {
                    info.value = None;
                }
            }
            let name = if !n.name.is_empty() {
                n.name.clone()
            } else if n.editor.is_none()
                && let Some(text) = n.text.as_deref()
            {
                text.into()
            } else {
                n.placeholder.clone()
            };
            let modal = n
                .overlay
                .is_some_and(|o| o.options.mode == PopupMode::Modal);
            if modal {
                parent = Some(t.root);
            }
            if info.active_option {
                let mut ancestor = parent;
                while let Some(owner) = ancestor {
                    let group = &t.nodes[owner];
                    if matches!(
                        group.role,
                        Role::ListBox
                            | Role::ComboBox
                            | Role::Tree
                            | Role::Grid
                            | Role::Menu
                            | Role::MenuBar
                            | Role::TabList
                            | Role::RadioGroup
                            | Role::Toolbar
                    ) {
                        active.entry(owner).or_insert(id);
                        break;
                    }
                    if group
                        .overlay
                        .is_some_and(|o| o.options.mode == PopupMode::Modal)
                    {
                        break;
                    }
                    ancestor = group.parent;
                }
            }
            result.push(SemanticNode {
                id,
                parent,
                role: n.role,
                name,
                bounds: n.bounds,
                info,
                disabled: !n.effective_enabled || id != t.root && !self.in_scope(id),
                focused: self.focus == Some(id),
                active_descendant: None,
                selected: n.selected,
                focusable: n.focusable,
                clickable: n.clickable,
                scroll: (n.scrollable && n.user_scroll).then_some((n.scroll, n.scroll_max)),
                modal,
            });
        }
        if !active.is_empty() {
            for node in &mut result {
                node.active_descendant = active.get(&node.id).copied();
            }
        }
        result
    }

    /// Apply a request to a mounted accessible element. Requests from an
    /// obsolete frame cannot address a later occupant of the same slot.
    pub fn access(&mut self, id: NodeId, action: AccessAction) -> bool {
        if !self.begin_input() {
            return false;
        }
        let Some(entry) = self.semantics().into_iter().find(|s| s.id == id) else {
            return false;
        };
        if entry.disabled || !self.in_scope(id) {
            return false;
        }
        let handled = match action {
            AccessAction::Click => entry.clickable && self.activate(id),
            AccessAction::Focus if entry.focusable => {
                self.focus(Some(id));
                self.focused() == Some(id)
            }
            AccessAction::Blur if entry.focused => {
                self.focus(None);
                true
            }
            AccessAction::Focus | AccessAction::Blur => false,
            AccessAction::Reveal => {
                self.reveal(id);
                true
            }
            AccessAction::ScrollTo(p) | AccessAction::ScrollBy(p) => {
                let Some((_, max)) = entry.scroll else {
                    return false;
                };
                if !p.x.is_finite() || !p.y.is_finite() {
                    return false;
                }
                self.cancel_scroll();
                let mut tree = self.tree.borrow_mut();
                let node = &mut tree.nodes[id];
                if matches!(action, AccessAction::ScrollBy(_)) {
                    if node.scroll_by(p) == Point::ZERO {
                        return false;
                    }
                } else {
                    node.scroll_to(Point::new(p.x.clamp(0., max.x), p.y.clamp(0., max.y)));
                }
                node.scroll_source = ScrollSource::Accessibility;
                tree.changed = true;
                true
            }
            AccessAction::SetValue(text) if self.field(id).is_some() => {
                let end = text.len();
                !entry.info.read_only && self.edit(id, text, end..end)
            }
            mut action => {
                if entry.info.read_only
                    && !matches!(action, AccessAction::ContextMenu | AccessAction::Expand(_))
                {
                    return false;
                }
                match action {
                    AccessAction::SetNumber(_)
                    | AccessAction::Increment
                    | AccessAction::Decrement => {
                        let Some(range) = entry.info.range else {
                            return false;
                        };
                        if entry.role == Role::Progress {
                            return false;
                        }
                        let value = match action {
                            AccessAction::SetNumber(n) => n,
                            AccessAction::Increment => range.value + range.step,
                            _ => range.value - range.step,
                        };
                        if !value.is_finite() {
                            return false;
                        }
                        action = AccessAction::SetNumber(value.clamp(range.min, range.max));
                    }
                    AccessAction::Expand(_) if entry.info.expanded.is_none() => return false,
                    _ => {}
                }
                self.route(&self.path(Some(id)), &Event::Access(action))
            }
        };
        self.flush();
        handled
    }
}
