use crate::{AccessAction, App, LiveRegion, Orientation, Point, Role, Toggle};
use accesskit::{Action, Node, NodeId, Role as NativeRole, TreeId, TreeInfo, TreeUpdate};
use std::collections::HashMap;

pub(super) fn update(app: &App, title: &str) -> TreeUpdate {
    let scale = f64::from(app.scale());
    let semantics = app.semantics();
    let root = NodeId(semantics[0].id.to_u64());
    let mut focus = root;
    let mut nodes: Vec<(NodeId, Node)> = Vec::with_capacity(semantics.len());
    let mut positions = HashMap::with_capacity(semantics.len());
    for entry in semantics {
        let id = NodeId(entry.id.to_u64());
        let role = if id == root {
            NativeRole::Window
        } else {
            match entry.role {
                Role::Group => NativeRole::Group,
                Role::Button => NativeRole::Button,
                Role::Text => NativeRole::Label,
                Role::TextInput => NativeRole::TextInput,
                Role::Image => NativeRole::Image,
                Role::CheckBox => NativeRole::CheckBox,
                Role::Link => NativeRole::Link,
                Role::List => NativeRole::List,
                Role::ListItem => NativeRole::ListItem,
                Role::Scroll => NativeRole::ScrollView,
                Role::Dialog => NativeRole::Dialog,
                Role::Slider => NativeRole::Slider,
                Role::Document => NativeRole::Document,
                Role::Menu => NativeRole::Menu,
                Role::MenuBar => NativeRole::MenuBar,
                Role::MenuItem => NativeRole::MenuItem,
                Role::MenuItemCheckBox => NativeRole::MenuItemCheckBox,
                Role::MenuItemRadio => NativeRole::MenuItemRadio,
                Role::Switch => NativeRole::Switch,
                Role::RadioButton => NativeRole::RadioButton,
                Role::RadioGroup => NativeRole::RadioGroup,
                Role::ComboBox => NativeRole::ComboBox,
                Role::ListBox => NativeRole::ListBox,
                Role::Option => NativeRole::ListBoxOption,
                Role::TabList => NativeRole::TabList,
                Role::Tab => NativeRole::Tab,
                Role::TabPanel => NativeRole::TabPanel,
                Role::Tree => NativeRole::Tree,
                Role::TreeItem => NativeRole::TreeItem,
                Role::Table => NativeRole::Table,
                Role::Grid => NativeRole::Grid,
                Role::Row => NativeRole::Row,
                Role::RowHeader => NativeRole::RowHeader,
                Role::ColumnHeader => NativeRole::ColumnHeader,
                Role::Cell => NativeRole::Cell,
                Role::GridCell => NativeRole::GridCell,
                Role::Toolbar => NativeRole::Toolbar,
                Role::Tooltip => NativeRole::Tooltip,
                Role::Progress => NativeRole::ProgressIndicator,
                Role::SpinButton => NativeRole::SpinButton,
                Role::ScrollBar => NativeRole::ScrollBar,
                Role::Separator => NativeRole::Splitter,
                Role::Heading => NativeRole::Heading,
                Role::Navigation => NativeRole::Navigation,
                Role::Main => NativeRole::Main,
                Role::Complementary => NativeRole::Complementary,
                Role::Region => NativeRole::Region,
                Role::Status => NativeRole::Status,
                Role::Alert => NativeRole::Alert,
                Role::Log => NativeRole::Log,
                Role::Terminal => NativeRole::Terminal,
                Role::Code => NativeRole::Code,
                Role::Paragraph => NativeRole::Paragraph,
                Role::Article => NativeRole::Article,
                Role::Feed => NativeRole::Feed,
                Role::Search => NativeRole::Search,
                Role::Form => NativeRole::Form,
            }
        };
        let mut node = Node::new(role);
        if id == root {
            node.set_label(title)
        } else if entry.role == Role::Text {
            node.set_value(entry.name)
        } else if !entry.name.is_empty() {
            node.set_label(entry.name)
        }
        if let Some(active) = entry.active_descendant {
            node.set_active_descendant(NodeId(active.to_u64()));
        }
        let info = entry.info;
        if !info.description.is_empty() {
            node.set_description(info.description);
        }
        if !info.shortcut.is_empty() {
            node.set_keyboard_shortcut(info.shortcut);
        }
        if let Some(value) = info.value {
            node.set_value(value);
        }
        if let Some(checked) = info.checked {
            node.set_toggled(match checked {
                Toggle::On => accesskit::Toggled::True,
                Toggle::Off => accesskit::Toggled::False,
                Toggle::Mixed => accesskit::Toggled::Mixed,
            });
        }
        if let Some(orientation) = info.orientation {
            node.set_orientation(match orientation {
                Orientation::Horizontal => accesskit::Orientation::Horizontal,
                Orientation::Vertical => accesskit::Orientation::Vertical,
            });
        }
        if let Some(live) = info.live {
            node.set_live(match live {
                LiveRegion::Polite => accesskit::Live::Polite,
                LiveRegion::Assertive => accesskit::Live::Assertive,
            });
        }
        if let Some(value) = info.expanded {
            node.set_expanded(value);
            if !entry.disabled {
                node.add_action(if value {
                    Action::Collapse
                } else {
                    Action::Expand
                });
            }
        }
        if let Some(value) = info.level {
            node.set_level(value);
        }
        if let Some(value) = info.position {
            node.set_position_in_set(value);
        }
        if let Some(value) = info.count {
            node.set_size_of_set(value);
        }
        if info.required {
            node.set_required()
        }
        if info.read_only {
            node.set_read_only()
        }
        if info.busy {
            node.set_busy()
        }
        if info.invalid {
            node.set_invalid(accesskit::Invalid::True)
        }
        if info.multiselect {
            node.set_multiselectable()
        }
        if entry.modal {
            node.set_modal()
        }
        if let Some(range) = info.range {
            node.set_min_numeric_value(range.min);
            node.set_max_numeric_value(range.max);
            node.set_numeric_value(range.value);
            if range.step > 0. {
                node.set_numeric_value_step(range.step);
            }
            if !entry.disabled && !info.read_only && entry.role != Role::Progress {
                node.add_action(Action::SetValue);
                if range.step > 0. {
                    node.add_action(Action::Increment);
                    node.add_action(Action::Decrement);
                }
            }
        }
        if let Some((p, max)) = entry.scroll {
            node.set_scroll_x_min(0.);
            node.set_scroll_y_min(0.);
            node.set_scroll_x_max(max.x as f64 * scale);
            node.set_scroll_y_max(max.y as f64 * scale);
            node.set_scroll_x(p.x as f64 * scale);
            node.set_scroll_y(p.y as f64 * scale);
            if !entry.disabled && max != Point::ZERO {
                node.add_action(Action::SetScrollOffset);
                for (available, action) in [
                    (p.x > 0., Action::ScrollLeft),
                    (p.x < max.x, Action::ScrollRight),
                    (p.y > 0., Action::ScrollUp),
                    (p.y < max.y, Action::ScrollDown),
                ] {
                    if available {
                        node.add_action(action);
                    }
                }
            }
        }
        if entry.role == Role::TextInput
            && let Some(field) = app.field(entry.id)
        {
            if field.options.purpose == crate::InputPurpose::Password {
                node.set_role(NativeRole::PasswordInput);
            } else {
                if field.multiline {
                    node.set_role(NativeRole::MultilineTextInput);
                }
                node.set_value(field.text);
            }
            if !field.placeholder.is_empty() {
                node.set_placeholder(field.placeholder);
            }
            if !info.read_only && !entry.disabled {
                node.add_action(Action::SetValue)
            }
        }
        if entry.disabled {
            node.set_disabled()
        } else {
            if entry.focusable {
                node.add_action(Action::Focus)
            }
            if entry.clickable {
                node.add_action(Action::Click)
            }
            if entry.parent.is_some() {
                node.add_action(Action::ScrollIntoView)
            }
        }
        if entry.role.selectable() {
            node.set_selected(entry.selected);
        }
        if entry.focused {
            focus = id
        }
        let b = entry.bounds;
        node.set_bounds(accesskit::Rect {
            x0: b.x as f64 * scale,
            y0: b.y as f64 * scale,
            x1: b.right() as f64 * scale,
            y1: b.bottom() as f64 * scale,
        });
        if let Some(parent) = entry.parent {
            let pos: usize = positions[&parent];
            nodes[pos].1.push_child(id);
        }
        positions.insert(entry.id, nodes.len());
        nodes.push((id, node));
    }
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(root)),
        tree_id: TreeId::ROOT,
        focus,
    }
}

pub(super) fn act(app: &mut App, request: accesskit::ActionRequest) {
    let Some(id) = app
        .semantics()
        .iter()
        .find(|s| s.id.to_u64() == request.target_node.0)
        .map(|s| s.id)
    else {
        return;
    };
    use accesskit::ActionData;
    let action = match (request.action, request.data) {
        (Action::Click, _) => AccessAction::Click,
        (Action::Focus, _) => AccessAction::Focus,
        (Action::Blur, _) => AccessAction::Blur,
        (Action::ScrollIntoView, _) => AccessAction::Reveal,
        (Action::Expand, _) => AccessAction::Expand(true),
        (Action::Collapse, _) => AccessAction::Expand(false),
        (Action::Increment, _) => AccessAction::Increment,
        (Action::Decrement, _) => AccessAction::Decrement,
        (Action::ShowContextMenu, _) => AccessAction::ContextMenu,
        (
            direction @ (Action::ScrollUp
            | Action::ScrollDown
            | Action::ScrollLeft
            | Action::ScrollRight),
            unit,
        ) => {
            let Some(viewport) = app.geometry(id) else {
                return;
            };
            let step = |page: f32| match unit {
                Some(ActionData::ScrollUnit(accesskit::ScrollUnit::Item)) => page.min(32.),
                _ => page,
            };
            let dx = step(viewport.content.width);
            let dy = step(viewport.content.height);
            AccessAction::ScrollBy(match direction {
                Action::ScrollUp => Point::new(0., -dy),
                Action::ScrollDown => Point::new(0., dy),
                Action::ScrollLeft => Point::new(-dx, 0.),
                _ => Point::new(dx, 0.),
            })
        }
        (Action::SetScrollOffset, Some(ActionData::SetScrollOffset(p))) => AccessAction::ScrollTo(
            Point::new(p.x as f32 / app.scale(), p.y as f32 / app.scale()),
        ),
        (Action::SetValue, Some(ActionData::Value(text))) => AccessAction::SetValue(text.into()),
        (Action::SetValue, Some(ActionData::NumericValue(n))) => AccessAction::SetNumber(n),
        _ => return,
    };
    app.access(id, action);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, ScrollSource, Size};
    use accesskit::{ActionData, ActionRequest, ScrollUnit};
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn screen_reader_pages_move_one_content_box_and_stop_at_the_end() {
        let source = Rc::new(Cell::new(ScrollSource::Layout));
        let mut allowed = None;
        let mut app = App::new(|ui| {
            let source = source.clone();
            let enabled = ui.state(true);
            allowed = Some(enabled);
            ui.scroll(|ui| {
                ui.column(|_| {}).height(175.);
            })
            .height(100.)
            .padding(10.)
            .test_id("log")
            .user_scroll(enabled)
            .on_event(move |_, event| {
                if let Event::Scrolled { source: origin, .. } = event {
                    source.set(*origin);
                }
                false
            });
        });
        app.resize(Size::new(200., 150.), 2.);
        app.flush();
        let id = app.find("log").unwrap();
        let target = NodeId(id.to_u64());
        let accessible = |app: &App| {
            update(app, "Log")
                .nodes
                .into_iter()
                .find(|(key, _)| *key == target)
                .unwrap()
                .1
        };
        let request = |app: &mut App, action, data| {
            act(
                app,
                ActionRequest {
                    target_node: target,
                    target_tree: TreeId::ROOT,
                    action,
                    data,
                },
            );
        };
        let first = accessible(&app);
        assert!(!first.supports_action(Action::ScrollUp));
        assert!(first.supports_action(Action::ScrollDown));
        request(
            &mut app,
            Action::ScrollDown,
            Some(ActionData::ScrollUnit(ScrollUnit::Page)),
        );
        assert_eq!(app.scroll_offset(id).unwrap().y, 80.);
        assert_eq!(source.get(), ScrollSource::Accessibility);
        assert!(source.get().is_user());
        request(&mut app, Action::ScrollDown, None);
        assert_eq!(app.scroll_offset(id).unwrap().y, 95.);
        let last = accessible(&app);
        assert!(last.supports_action(Action::ScrollUp));
        assert!(!last.supports_action(Action::ScrollDown));
        request(&mut app, Action::ScrollUp, None);
        assert_eq!(app.scroll_offset(id).unwrap().y, 15.);
        request(&mut app, Action::ScrollUp, None);
        assert_eq!(app.scroll_offset(id).unwrap().y, 0.);
        app.update(|cx| allowed.unwrap().set(cx, false));
        assert!(!accessible(&app).supports_action(Action::ScrollDown));
        request(&mut app, Action::ScrollDown, None);
        assert_eq!(app.scroll_offset(id).unwrap().y, 0.);
    }
}
