mod capture;
mod input;
mod map;
mod overlay;
mod uia;

use std::cell::RefCell;
use std::collections::HashSet;

use uiautomation::patterns::{
    UIExpandCollapsePattern, UIInvokePattern, UILegacyIAccessiblePattern, UIPattern,
    UIRangeValuePattern, UIScrollItemPattern, UIScrollPattern, UISelectionItemPattern,
    UITogglePattern, UIValuePattern, UIWindowPattern,
};
use uiautomation::types::{
    ControlType, ExpandCollapseState, Handle, Point, ScrollAmount, ToggleState,
    WindowInteractionState,
};
use uiautomation::{UIAutomation, UIElement, UITreeWalker};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{IUnknown, PWSTR};

use super::cursor::{self, CursorArrival, OverlayActionKind as K};
use super::{
    ActionKind, ActionRequest, ActionResult, BackendError, BackendErrorCode, Delivery,
    ObserveRequest, RootFilters, RootInfo, RootKind, RootObservation, matches_root_filters,
};
use crate::outline::{Frame, UiNode, canonical_role, is_text_sparse};

use self::uia::{role_for_control_type, root_kind_for_control_type};

const MAX_NODES: usize = 3_000;
const MAX_CHILDREN_PER_NODE: usize = 500;
const PROCESS_PATH_CAPACITY: usize = 32_768;
const MOUSE_MESSAGES: &str = "mouse messages were posted to the target window";

thread_local! {
    static AUTOMATION: RefCell<Option<UIAutomation>> = const { RefCell::new(None) };
}

macro_rules! attempt {
    ($failures:ident, $name:literal, $result:expr) => {
        match $result {
            Ok(done) => return Ok(done),
            Err(error) => $failures.push(format!(concat!($name, " failed: {}"), error)),
        }
    };
}

pub fn observe(root: &RootInfo, request: ObserveRequest) -> Result<RootObservation, BackendError> {
    let (tree, live_root) = if request.semantic {
        let opened = open_root(
            root,
            BackendErrorCode::ObservationFailed,
            "opening the UIAutomation root for observation",
        )?;
        (observe_tree(&opened, root)?, Some(opened))
    } else {
        let tree = UiNode {
            role: root.kind.to_string(),
            title: root.title.clone(),
            frame: root.frame,
            enabled: true,
            ..UiNode::default()
        };
        (tree, None)
    };
    let text_sparse = is_text_sparse(&tree);
    let screenshot = if request.capture.should_capture(text_sparse) {
        Some(capture::capture_window(root).or_else(|error| {
            log::debug!(
                "PrintWindow capture failed for root {}; falling back to UIAutomation: {error}",
                root.ref_id
            );
            let opened = match live_root {
                Some(opened) => opened,
                None => open_root(
                    root,
                    BackendErrorCode::CaptureFailed,
                    "opening the UIAutomation root for capture",
                )?,
            };
            capture::capture_element(&opened.element)
        })?)
    } else {
        None
    };
    Ok(RootObservation {
        root: root.clone(),
        tree,
        text_sparse,
        screenshot,
        screenshot_mime: "image/png",
    })
}

pub fn perform_action(
    root: &RootInfo,
    request: &ActionRequest,
) -> Result<ActionResult, BackendError> {
    perform_action_with_feedback(root, request, None, false)
}

pub(crate) fn perform_action_with_feedback(
    root: &RootInfo,
    request: &ActionRequest,
    feedback: Option<&crate::feedback::FeedbackRun>,
    paced: bool,
) -> Result<ActionResult, BackendError> {
    reflect_overlay(root, request, feedback, paced).wait();
    if feedback.is_some_and(|run| !run.is_current()) {
        return Ok(ActionResult::didnt(
            "computer-use action cancelled",
            Delivery::None,
        ));
    }
    match request.kind {
        ActionKind::Press | ActionKind::Click => {
            if request.kind == ActionKind::Press
                || (request.target_path.is_some()
                    && request.button == super::MouseButton::Left
                    && request.click_count == 1)
            {
                let target = target(root, request)?;
                return Ok(match target.press() {
                    Ok(message) => ActionResult::worked(message, Delivery::Ax),
                    Err(uia_error) => {
                        let live_frame = target.frame();
                        let frame = live_frame
                            .has_area()
                            .then_some(live_frame)
                            .or_else(|| request.target_frame.filter(|frame| frame.has_area()));
                        let Some(frame) = frame else {
                            return Ok(ActionResult::didnt(
                                format!("{uia_error}; the target has no clickable frame"),
                                Delivery::None,
                            ));
                        };
                        let (x, y) = frame.center();
                        posted(
                            input::click(root, x, y, super::MouseButton::Left, 1),
                            format!("{uia_error}; {MOUSE_MESSAGES} instead"),
                        )
                    }
                });
            }
            let (x, y) = action_point(root, request)?;
            Ok(posted(
                input::click(root, x, y, request.button, request.click_count),
                MOUSE_MESSAGES.to_string(),
            ))
        }
        ActionKind::SetText => {
            let text = request
                .text
                .as_deref()
                .ok_or_else(|| invalid("set_text requires text"))?;
            let target = target(root, request)?;
            match target.set_text(text) {
                Ok(message) => Ok(ActionResult::worked(message, Delivery::Ax)),
                Err(uia_error) => {
                    if let Err(failure) = focus_for_keyboard(root, &target) {
                        return Ok(ActionResult::didnt(
                            format!("{uia_error}; {failure}"),
                            Delivery::None,
                        ));
                    }
                    Ok(posted(
                        input::keyboard_window(root).and_then(|window| {
                            input::select_all(window)?;
                            input::type_text(window, text)
                        }),
                        format!(
                            "{uia_error}; an EM_SETSEL select-all, which only standard edit controls honour, and the text as WM_CHAR messages were posted to the target's focused window instead"
                        ),
                    ))
                }
            }
        }
        ActionKind::TypeText => {
            let text = request
                .text
                .as_deref()
                .ok_or_else(|| invalid("type_text requires text"))?;
            if let Err(failure) = focus_requested_target(root, request)? {
                return Ok(ActionResult::didnt(failure, Delivery::None));
            }
            Ok(posted(
                input::keyboard_window(root).and_then(|window| input::type_text(window, text)),
                "the text was posted as WM_CHAR messages to the target's focused window".into(),
            ))
        }
        ActionKind::Keypress => {
            let keys = request
                .keys
                .as_deref()
                .ok_or_else(|| invalid("keypress requires keys"))?;
            if let Err(failure) = focus_requested_target(root, request)? {
                return Ok(ActionResult::didnt(failure, Delivery::None));
            }
            let modified = super::parse_key_chord(keys).is_ok_and(|chord| {
                chord.modifiers.command
                    || chord.modifiers.control
                    || chord.modifiers.option
                    || chord.modifiers.shift
            });
            let mut message = "key messages were posted to the target's focused window".to_string();
            if modified {
                message.push_str(
                    "; posted messages leave the target's key state unchanged, so an application that reads modifiers with GetKeyState sees the key without them",
                );
            }
            Ok(posted(
                input::keyboard_window(root).and_then(|window| input::keypress(window, keys)),
                message,
            ))
        }
        ActionKind::Scroll => {
            let scroll_x = request.scroll_x.unwrap_or(0.0);
            let scroll_y = request.scroll_y.unwrap_or(0.0);
            if !scroll_x.is_finite() || !scroll_y.is_finite() {
                return Err(invalid("scroll deltas must be finite"));
            }
            if scroll_x == 0.0 && scroll_y == 0.0 {
                return Ok(ActionResult::worked(
                    "scroll deltas were zero; no action was needed",
                    Delivery::None,
                ));
            }
            let target = scroll_target(root, request)?;
            match target.scroll(scroll_x, scroll_y) {
                Ok(message) => Ok(ActionResult::worked(message, Delivery::Ax)),
                Err(uia_error) => {
                    let point = action_point(root, request)
                        .ok()
                        .or_else(|| {
                            let frame = target.frame();
                            frame.has_area().then(|| frame.center())
                        })
                        .unwrap_or_else(|| root.frame.center());
                    Ok(posted(
                        input::scroll(root, point, scroll_x, scroll_y),
                        format!(
                            "{uia_error}; mouse-wheel messages were posted to the target window instead"
                        ),
                    ))
                }
            }
        }
        ActionKind::Drag => {
            let path = request
                .path
                .as_deref()
                .ok_or_else(|| invalid("drag requires a path"))?;
            Ok(posted(
                input::drag(root, path, request.button),
                "mouse drag messages were posted to the target window; an OLE drag-and-drop follows the real pointer and does not start from them".into(),
            ))
        }
        ActionKind::MoveMouse => {
            let (x, y) = action_point(root, request)?;
            Ok(posted(
                input::move_mouse(root, x, y),
                "a mouse-move message was posted to the target window; hover that the application tracks from the real pointer, such as TrackMouseEvent tooltips, may not appear".into(),
            ))
        }
    }
}

fn posted(delivery: Result<(), BackendError>, message: String) -> ActionResult {
    match delivery {
        Ok(()) => ActionResult::unknown(message, Delivery::WindowMessage),
        Err(error) => ActionResult::didnt(
            format!("window-message delivery failed: {error}"),
            Delivery::None,
        ),
    }
}

fn focus_requested_target(
    root: &RootInfo,
    request: &ActionRequest,
) -> Result<Result<(), String>, BackendError> {
    if request.target_path.is_none() {
        return Ok(Ok(()));
    }
    Ok(focus_for_keyboard(root, &target(root, request)?))
}

fn focus_for_keyboard(root: &RootInfo, target: &AutomationRoot) -> Result<(), String> {
    if target.element.set_focus().is_ok() {
        return Ok(());
    }
    let frame = target.frame();
    if !frame.has_area() {
        return Err("target rejected focus and has no clickable frame".into());
    }
    let (x, y) = frame.center();
    input::click(root, x, y, super::MouseButton::Left, 1).map_err(|error| {
        format!("target rejected focus, and posting a focusing click failed: {error}")
    })
}

fn reflect_overlay(
    root: &RootInfo,
    request: &ActionRequest,
    feedback: Option<&crate::feedback::FeedbackRun>,
    paced: bool,
) -> CursorArrival {
    let Some(publication) = cursor::begin_action(feedback.map(|run| run.ticket())) else {
        return CursorArrival::none();
    };
    let window = root.window_id;
    overlay::publish(match request.kind {
        ActionKind::Drag => request.path.as_deref().and_then(|path| {
            let (first, last) = (path.first()?, path.last()?);
            cursor::drag(
                publication,
                window,
                (first[0], first[1]),
                (last[0], last[1]),
                paced,
            )
        }),
        ActionKind::TypeText | ActionKind::SetText | ActionKind::Keypress => {
            let point = action_point(root, request).ok();
            cursor::action(publication, window, K::Point, point, paced)
        }
        other => {
            let kind = match other {
                ActionKind::Scroll | ActionKind::MoveMouse => K::Point,
                _ => K::Click,
            };
            action_point(root, request)
                .ok()
                .and_then(|point| cursor::action(publication, window, kind, Some(point), paced))
        }
    })
}

pub fn list_roots(filters: &RootFilters) -> Result<Vec<RootInfo>, BackendError> {
    let code = BackendErrorCode::ObservationFailed;
    let automation = create_automation(code, "initializing uiautomation for root enumeration")?;
    let desktop = automation
        .get_root_element()
        .map_err(uia_failed(code, "uiautomation get_root_element"))?;
    let walker = automation
        .get_control_view_walker()
        .map_err(uia_failed(code, "uiautomation get_control_view_walker"))?;
    let (windows, _, error) = raw_children(&walker, &desktop, usize::MAX);
    if let Some(error) = error {
        return Err(BackendError::new(
            code,
            format!("uiautomation could not list the desktop's windows: {error}"),
        ));
    }
    let mut roots = Vec::new();
    for element in windows {
        if element.is_offscreen().unwrap_or(true) {
            continue;
        }
        let Ok(control_type) = element.get_control_type() else {
            continue;
        };
        let localized_control_type = element.get_localized_control_type().unwrap_or_default();
        let class_name = element.get_classname().unwrap_or_default();
        let Some(kind) =
            root_kind_for_element(&element, control_type, &localized_control_type, &class_name)
        else {
            continue;
        };
        let pid = element.get_process_id().unwrap_or_default();
        if pid == 0 {
            continue;
        }
        let frame = element_frame(&element);
        if !frame.has_area() {
            continue;
        }
        let Some(window_id) = element_window_id(&element) else {
            continue;
        };
        let executable_name = process_executable_name(pid).unwrap_or_default();
        let root = RootInfo {
            ref_id: String::new(),
            app_name: app_display_name(&executable_name, &class_name),
            bundle_id: executable_name,
            pid,
            title: element.get_name().unwrap_or_default(),
            kind,
            window_id,
            frame,
        };
        if matches_root_filters(&root, filters) {
            roots.push(root);
        }
    }
    Ok(roots)
}

fn root_kind_for_element(
    element: &UIElement,
    control_type: ControlType,
    localized_control_type: &str,
    class_name: &str,
) -> Option<RootKind> {
    let mut kind = root_kind_for_control_type(control_type, localized_control_type, class_name)?;
    if let Ok(pattern) = element.get_pattern::<UIWindowPattern>() {
        if pattern.get_window_interaction_state().ok() == Some(WindowInteractionState::Closing) {
            return None;
        }
        if pattern.is_modal().unwrap_or(false) {
            kind = RootKind::Dialog;
        }
    }
    if element.is_dialog().unwrap_or(false) {
        kind = RootKind::Dialog;
    }
    Some(kind)
}

struct AutomationRoot {
    automation: UIAutomation,
    walker: UITreeWalker,
    element: UIElement,
}

fn open_root(
    root: &RootInfo,
    code: BackendErrorCode,
    operation: &str,
) -> Result<AutomationRoot, BackendError> {
    let automation = create_automation(code, operation)?;
    let walker = automation.get_control_view_walker().map_err(uia_failed(
        code,
        format!("{operation}: uiautomation get_control_view_walker"),
    ))?;
    let element = locate_root_element(&automation, root)?;
    Ok(AutomationRoot {
        automation,
        walker,
        element,
    })
}

fn create_automation(
    code: BackendErrorCode,
    operation: &str,
) -> Result<UIAutomation, BackendError> {
    AUTOMATION.with(|slot| {
        let mut slot = slot.try_borrow_mut().map_err(|error| {
            BackendError::new(
                code,
                format!("{operation}: UIAutomation cache was already borrowed: {error}"),
            )
        })?;
        if let Some(automation) = slot.as_ref() {
            return Ok(automation.clone());
        }
        let automation = UIAutomation::new()
            .map_err(uia_failed(code, format!("{operation}: UIAutomation::new")))?;
        *slot = Some(automation.clone());
        Ok(automation)
    })
}

fn uia_failed(
    code: BackendErrorCode,
    operation: impl std::fmt::Display,
) -> impl FnOnce(uiautomation::Error) -> BackendError {
    move |error| BackendError::new(code, format!("{operation} failed: {error}"))
}

fn locate_root_element(
    automation: &UIAutomation,
    root: &RootInfo,
) -> Result<UIElement, BackendError> {
    let gone = |reason: String| {
        BackendError::new(
            BackendErrorCode::RootNotFound,
            format!(
                "the window of root {} is no longer open ({reason}); call find_roots again",
                root.ref_id
            ),
        )
    };
    let handle = isize::try_from(root.window_id)
        .map(Handle::from)
        .ok()
        .filter(|handle| !handle.is_invalid())
        .ok_or_else(|| {
            gone(format!(
                "window id {} is not a window handle",
                root.window_id
            ))
        })?;
    let element = automation
        .element_from_handle(handle)
        .map_err(|error| gone(uia_error_text(&error)))?;
    match element.get_process_id() {
        Ok(pid) if pid == root.pid => Ok(element),
        Ok(pid) => Err(gone(format!(
            "its handle now belongs to process {pid}, not {}",
            root.pid
        ))),
        Err(error) => Err(gone(uia_error_text(&error))),
    }
}

struct ElementNode {
    element: UIElement,
    node: UiNode,
    children: Vec<ElementNode>,
}

impl ElementNode {
    fn into_ui_node(self) -> UiNode {
        let mut node = self.node;
        node.children = self.children.into_iter().map(Self::into_ui_node).collect();
        node
    }

    fn element_at_path(&self, path: &[usize]) -> Result<&UIElement, BackendError> {
        let mut current = self;
        for &index in path {
            current = current.children.get(index).ok_or_else(|| {
                operation(match &current.node.children_error {
                    Some(error) => format!(
                        "could not read the children along the target's UIAutomation path: {error}"
                    ),
                    None => "the target's UIAutomation path moved; call observe_ui again".into(),
                })
            })?;
        }
        Ok(&current.element)
    }
}

struct WalkContext<'a> {
    count: usize,
    visited: HashSet<Vec<i32>>,
    root_frame: Frame,
    walker: &'a UITreeWalker,
}

fn observe_tree(opened: &AutomationRoot, root: &RootInfo) -> Result<UiNode, BackendError> {
    let mut tree = walk_tree(opened, root.frame)
        .ok_or_else(|| {
            BackendError::new(
                BackendErrorCode::ObservationFailed,
                format!("the uiautomation tree for {} was empty", root.title),
            )
        })?
        .into_ui_node();
    if tree.title.is_empty() {
        tree.title.clone_from(&root.title);
    }
    if !tree.frame.has_area() {
        tree.frame = root.frame;
    }
    Ok(tree)
}

fn walk_tree(opened: &AutomationRoot, root_frame: Frame) -> Option<ElementNode> {
    let mut context = WalkContext {
        count: 0,
        visited: HashSet::new(),
        root_frame,
        walker: &opened.walker,
    };
    let mut stack = vec![read_element(&opened.element, &mut context)?];
    loop {
        let (tree, children) = stack.last_mut()?;
        let child = if context.count < MAX_NODES {
            children.next()
        } else {
            tree.node.children_omitted |= children.len() > 0;
            None
        };
        if let Some(child) = child {
            if let Some(entry) = read_element(&child, &mut context) {
                stack.push(entry);
            }
            continue;
        }
        let (tree, _) = stack.pop()?;
        let Some((parent, _)) = stack.last_mut() else {
            return Some(tree);
        };
        if !is_invisible_leaf(&tree, context.root_frame) {
            parent.children.push(tree);
        }
    }
}

fn read_element(
    element: &UIElement,
    context: &mut WalkContext<'_>,
) -> Option<(ElementNode, std::vec::IntoIter<UIElement>)> {
    if context.count >= MAX_NODES {
        return None;
    }
    if let Ok(runtime_id) = element.get_runtime_id()
        && !runtime_id.is_empty()
        && !context.visited.insert(runtime_id)
    {
        return None;
    }
    context.count += 1;
    let title = element.get_name().unwrap_or_default();
    let value = element_value(element);
    let description = [element.get_help_text(), element.get_item_status()]
        .into_iter()
        .filter_map(Result::ok)
        .find(|description| !description.is_empty() && description != &title)
        .unwrap_or_default();
    let maximum = (MAX_NODES - context.count).min(MAX_CHILDREN_PER_NODE);
    let (children, children_omitted, children_error) =
        raw_children(context.walker, element, maximum);
    let tree = ElementNode {
        element: element.clone(),
        node: UiNode {
            ref_id: String::new(),
            role: element_role(element),
            title,
            value,
            description,
            frame: element_frame(element),
            actions: element_actions(element),
            enabled: element.is_enabled().unwrap_or(true),
            focused: element.has_keyboard_focus().unwrap_or(false),
            children: Vec::new(),
            children_error,
            children_omitted,
        },
        children: Vec::new(),
    };
    Some((tree, children.into_iter()))
}

fn raw_children(
    walker: &UITreeWalker,
    element: &UIElement,
    maximum: usize,
) -> (Vec<UIElement>, bool, Option<String>) {
    let end = |error: uiautomation::Error| (error.code() != 0).then(|| uia_error_text(&error));
    let mut child = match walker.get_first_child(element) {
        Ok(child) => child,
        Err(error) => return (Vec::new(), false, end(error)),
    };
    if maximum == 0 {
        return (Vec::new(), true, None);
    }
    let mut children = Vec::with_capacity(maximum.min(32));
    loop {
        children.push(child.clone());
        let sibling = match walker.get_next_sibling(&child) {
            Ok(sibling) => sibling,
            Err(error) => return (children, false, end(error)),
        };
        if children.len() >= maximum {
            return (children, true, None);
        }
        child = sibling;
    }
}

fn uia_error_text(error: &uiautomation::Error) -> String {
    format!("UIAutomation error {:#010x}: {error}", error.code())
}

fn is_invisible_leaf(tree: &ElementNode, root_frame: Frame) -> bool {
    tree.children.is_empty()
        && tree.node.children_error.is_none()
        && !tree.node.children_omitted
        && !tree.node.is_interactive()
        && tree.node.title.is_empty()
        && tree.node.value.is_empty()
        && (!tree.node.frame.has_area()
            || (root_frame.has_area() && !tree.node.frame.intersects(root_frame)))
}

fn element_role(element: &UIElement) -> String {
    element
        .get_control_type()
        .map_or("unknown", role_for_control_type)
        .to_string()
}

fn element_frame(element: &UIElement) -> Frame {
    element
        .get_bounding_rectangle()
        .map(|rect| {
            let (left, top) = (rect.get_left(), rect.get_top());
            Frame {
                x: f64::from(left),
                y: f64::from(top),
                w: (i64::from(rect.get_right()) - i64::from(left)).max(0) as f64,
                h: (i64::from(rect.get_bottom()) - i64::from(top)).max(0) as f64,
            }
        })
        .unwrap_or_default()
}

fn element_window_id(element: &UIElement) -> Option<u32> {
    let handle = element.get_native_window_handle().ok()?;
    if handle.is_invalid() {
        return None;
    }
    let raw: isize = handle.into();
    u32::try_from(raw).ok().filter(|window_id| *window_id != 0)
}

fn element_value(element: &UIElement) -> String {
    element
        .get_pattern::<UIValuePattern>()
        .and_then(|pattern| pattern.get_value())
        .or_else(|_| {
            element
                .get_pattern::<UIRangeValuePattern>()
                .and_then(|pattern| pattern.get_value())
                .map(|value| value.to_string())
        })
        .or_else(|_| {
            element
                .get_pattern::<UITogglePattern>()
                .and_then(|pattern| pattern.get_toggle_state())
                .map(|value| {
                    match value {
                        ToggleState::On => "true",
                        ToggleState::Off => "false",
                        ToggleState::Indeterminate => "mixed",
                    }
                    .into()
                })
        })
        .or_else(|_| {
            element
                .get_pattern::<UIExpandCollapsePattern>()
                .and_then(|pattern| pattern.get_state())
                .map(|value| {
                    match value {
                        ExpandCollapseState::Expanded => "expanded",
                        ExpandCollapseState::Collapsed => "collapsed",
                        ExpandCollapseState::PartiallyExpanded => "partially_expanded",
                        ExpandCollapseState::LeafNode => "",
                    }
                    .into()
                })
        })
        .or_else(|_| {
            element
                .get_pattern::<UISelectionItemPattern>()
                .and_then(|pattern| pattern.is_selected())
                .map(|value| value.to_string())
        })
        .or_else(|_| {
            element
                .get_pattern::<UILegacyIAccessiblePattern>()
                .and_then(|pattern| pattern.get_value())
        })
        .unwrap_or_default()
}

fn has<P: UIPattern + TryFrom<IUnknown, Error = uiautomation::Error>>(element: &UIElement) -> bool {
    element.get_pattern::<P>().is_ok()
}

fn element_actions(element: &UIElement) -> Vec<String> {
    let invoke = has::<UIInvokePattern>(element);
    let value_writable = element
        .get_pattern::<UIValuePattern>()
        .is_ok_and(|pattern| !pattern.is_readonly().unwrap_or(false));
    let range_value_writable = element
        .get_pattern::<UIRangeValuePattern>()
        .is_ok_and(|pattern| !pattern.is_readonly().unwrap_or(false));
    let toggle = has::<UITogglePattern>(element);
    let expand_collapse = has::<UIExpandCollapsePattern>(element);
    let scroll = has::<UIScrollPattern>(element);
    let scroll_item = has::<UIScrollItemPattern>(element);
    let selection_item = has::<UISelectionItemPattern>(element);
    let legacy_default = element
        .get_pattern::<UILegacyIAccessiblePattern>()
        .and_then(|pattern| pattern.get_default_action())
        .is_ok_and(|action| !action.trim().is_empty());
    let pressable = invoke || toggle || expand_collapse || selection_item || legacy_default;
    let mut actions: Vec<&str> = [
        (pressable, &["press"][..]),
        (value_writable, &["set_text"]),
        (range_value_writable, &["set_text", "set_value"]),
        (toggle, &["toggle"]),
        (expand_collapse, &["collapse", "expand"]),
        (scroll, &["scroll"]),
        (scroll_item, &["scroll_to_visible"]),
        (selection_item, &["select"]),
    ]
    .into_iter()
    .filter(|(supported, _)| *supported)
    .flat_map(|(_, names)| names.iter().copied())
    .collect();
    actions.sort_unstable();
    actions.dedup();
    actions.into_iter().map(str::to_string).collect()
}

impl AutomationRoot {
    fn press(&self) -> Result<&'static str, String> {
        let mut failures = Vec::new();
        if let Ok(pattern) = self.element.get_pattern::<UIInvokePattern>() {
            attempt!(
                failures,
                "InvokePattern",
                pattern
                    .invoke()
                    .map(|()| "uiautomation InvokePattern completed")
            );
        }
        if let Ok(pattern) = self.element.get_pattern::<UITogglePattern>() {
            attempt!(
                failures,
                "TogglePattern",
                pattern
                    .toggle()
                    .map(|()| "uiautomation TogglePattern completed")
            );
        }
        if let Ok(pattern) = self.element.get_pattern::<UIExpandCollapsePattern>() {
            attempt!(
                failures,
                "ExpandCollapsePattern",
                match pattern.get_state() {
                    Ok(ExpandCollapseState::Expanded | ExpandCollapseState::PartiallyExpanded) => {
                        pattern
                            .collapse()
                            .map(|()| "uiautomation ExpandCollapsePattern collapsed")
                    }
                    _ => pattern
                        .expand()
                        .map(|()| "uiautomation ExpandCollapsePattern expanded"),
                }
            );
        }
        if let Ok(pattern) = self.element.get_pattern::<UISelectionItemPattern>() {
            attempt!(
                failures,
                "SelectionItemPattern",
                pattern
                    .select()
                    .map(|()| "uiautomation SelectionItemPattern selected the target")
            );
        }
        if let Ok(pattern) = self.element.get_pattern::<UILegacyIAccessiblePattern>()
            && pattern
                .get_default_action()
                .is_ok_and(|action| !action.trim().is_empty())
        {
            attempt!(
                failures,
                "legacy default action",
                pattern
                    .do_default_action()
                    .map(|()| "uiautomation legacy default action completed")
            );
        }
        Err(uia_failure("press", failures))
    }

    fn set_text(&self, text: &str) -> Result<&'static str, String> {
        let mut failures = Vec::new();
        if let Ok(pattern) = self.element.get_pattern::<UIValuePattern>() {
            attempt!(
                failures,
                "ValuePattern",
                pattern
                    .set_value(text)
                    .map(|()| "uiautomation ValuePattern value was set")
            );
        }
        if let Ok(pattern) = self.element.get_pattern::<UIRangeValuePattern>() {
            match text.parse::<f64>() {
                Ok(value) => attempt!(
                    failures,
                    "RangeValuePattern",
                    pattern
                        .set_value(value)
                        .map(|()| "uiautomation RangeValuePattern value was set")
                ),
                Err(error) => {
                    failures.push(format!("RangeValuePattern requires a number: {error}"));
                }
            }
        }
        if let Ok(pattern) = self.element.get_pattern::<UILegacyIAccessiblePattern>() {
            attempt!(
                failures,
                "legacy value",
                pattern
                    .set_value(text)
                    .map(|()| "uiautomation legacy value was set")
            );
        }
        Err(uia_failure("set_text", failures))
    }

    fn scroll(&self, x: f64, y: f64) -> Result<&'static str, String> {
        let horizontal = scroll_amount(x);
        let vertical = scroll_amount(-y);
        let mut failures = Vec::new();
        let mut current = self.element.clone();
        loop {
            if let Ok(pattern) = current.get_pattern::<UIScrollPattern>() {
                attempt!(
                    failures,
                    "ScrollPattern",
                    pattern
                        .scroll(horizontal, vertical)
                        .map(|()| "uiautomation ScrollPattern completed")
                );
            }
            let Ok(parent) = self.walker.get_parent(&current) else {
                break;
            };
            current = parent;
        }
        if let Ok(pattern) = self.element.get_pattern::<UIScrollItemPattern>() {
            attempt!(
                failures,
                "ScrollItemPattern",
                pattern
                    .scroll_into_view()
                    .map(|()| "uiautomation ScrollItemPattern scrolled the target into view")
            );
        }
        Err(uia_failure("scroll", failures))
    }

    fn frame(&self) -> Frame {
        element_frame(&self.element)
    }
}

fn uia_failure(operation: &str, failures: Vec<String>) -> String {
    if failures.is_empty() {
        format!("uiautomation target exposes no pattern for {operation}")
    } else {
        failures.join("; ")
    }
}

fn target(root: &RootInfo, request: &ActionRequest) -> Result<AutomationRoot, BackendError> {
    let path = request
        .target_path
        .as_deref()
        .ok_or_else(|| invalid("this action requires an element ref"))?;
    let opened = open_root(
        root,
        BackendErrorCode::OperationFailed,
        "opening the UIAutomation root for an action",
    )?;
    let tree = walk_tree(&opened, root.frame).ok_or_else(|| {
        operation("the target's UIAutomation tree disappeared; call observe_ui again")
    })?;
    let element = tree.element_at_path(path)?.clone();
    if let Some(expected_role) = request.target_role.as_deref() {
        let actual = element_role(&element);
        if canonical_role(&actual) != canonical_role(expected_role) {
            return Err(operation(format!(
                "target role changed from {} to {}; call observe_ui again",
                canonical_role(expected_role),
                canonical_role(&actual)
            )));
        }
    }
    if let Some(expected_title) = request
        .target_title
        .as_deref()
        .filter(|title| !title.is_empty())
        && element.get_name().unwrap_or_default() != expected_title
    {
        return Err(operation("target title changed; call observe_ui again"));
    }
    Ok(AutomationRoot { element, ..opened })
}

fn scroll_target(root: &RootInfo, request: &ActionRequest) -> Result<AutomationRoot, BackendError> {
    if request.target_path.is_some() {
        return target(root, request);
    }
    let point = match (request.x, request.y) {
        (Some(x), Some(y)) => Some((x, y)),
        _ => request
            .target_frame
            .filter(|frame| frame.has_area())
            .map(Frame::center),
    }
    .map(|(x, y)| input::screen_point(x, y, "scroll coordinates"))
    .transpose()?;
    let opened = open_root(
        root,
        BackendErrorCode::OperationFailed,
        "opening the UIAutomation root for scroll",
    )?;
    let Some(point) = point else {
        return Ok(opened);
    };
    let element = opened
        .automation
        .element_from_point(Point::new(point.x, point.y))
        .map_err(|error| {
            operation(format!(
                "uiautomation element_from_point failed for scroll: {error}"
            ))
        })?;
    Ok(AutomationRoot { element, ..opened })
}

fn action_point(root: &RootInfo, request: &ActionRequest) -> Result<(f64, f64), BackendError> {
    if let (Some(x), Some(y)) = (request.x, request.y) {
        return Ok((x, y));
    }
    if request.target_path.is_some() {
        let live_frame = target(root, request)?.frame();
        if live_frame.has_area() {
            return Ok(live_frame.center());
        }
    }
    request
        .target_frame
        .filter(|frame| frame.has_area())
        .map(Frame::center)
        .ok_or_else(|| {
            invalid("action requires x/y coordinates or an element with a non-empty frame")
        })
}

fn scroll_amount(value: f64) -> ScrollAmount {
    if value == 0.0 {
        ScrollAmount::NoAmount
    } else if value >= 120.0 {
        ScrollAmount::LargeIncrement
    } else if value > 0.0 {
        ScrollAmount::SmallIncrement
    } else if value <= -120.0 {
        ScrollAmount::LargeDecrement
    } else {
        ScrollAmount::SmallDecrement
    }
}

fn process_executable_name(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let _handle = OwnedProcessHandle(handle);
    let mut buffer = vec![0_u16; PROCESS_PATH_CAPACITY];
    let mut length = u32::try_from(buffer.len()).ok()?;
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .ok()?;
    let length = usize::try_from(length).ok()?.min(buffer.len());
    let path = String::from_utf16_lossy(&buffer[..length]);
    let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
    (!name.is_empty()).then(|| name.to_string())
}

struct OwnedProcessHandle(HANDLE);

impl Drop for OwnedProcessHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn app_display_name(executable_name: &str, class_name: &str) -> String {
    if executable_name.is_empty() {
        return class_name.to_string();
    }
    let stem = executable_name.len().saturating_sub(4);
    match executable_name.get(stem..) {
        Some(suffix) if suffix.eq_ignore_ascii_case(".exe") => executable_name[..stem].to_string(),
        _ => executable_name.to_string(),
    }
}

fn invalid(message: impl Into<String>) -> BackendError {
    BackendError::new(BackendErrorCode::InvalidAction, message)
}

fn operation(message: impl Into<String>) -> BackendError {
    BackendError::new(BackendErrorCode::OperationFailed, message)
}

pub(crate) use overlay::{clear as clear_feedback, set_enabled as set_feedback_enabled};
