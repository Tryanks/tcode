mod ax;
mod background;
mod capture;
mod input;
mod overlay;

use std::collections::HashMap;

use core_foundation::ConcreteCFType;
use core_foundation::array::CFArray;
use core_foundation::base::{CFGetTypeID, CFType, CFTypeRef, TCFType};
use core_foundation::dictionary::{
    CFDictionary, CFDictionaryGetTypeID, CFDictionaryGetValue, CFDictionaryRef,
};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::geometry::CGRect;
use core_graphics::window::{
    kCGNullWindowID, kCGWindowBounds, kCGWindowLayer, kCGWindowListExcludeDesktopElements,
    kCGWindowListOptionIncludingWindow, kCGWindowListOptionOnScreenOnly, kCGWindowName,
    kCGWindowNumber, kCGWindowOwnerName, kCGWindowOwnerPID,
};

use super::{
    ActionKind, ActionRequest, ActionResult, BackendError, BackendErrorCode, Delivery, MouseButton,
    ObserveRequest, RootFilters, RootInfo, RootObservation, matches_root_filters,
};
use crate::outline::{Frame, UiNode, is_text_sparse};

use self::background::{BackgroundActivation, BackgroundDispatcher};

pub fn list_roots(filters: &RootFilters) -> Result<Vec<RootInfo>, BackendError> {
    let options = kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements;
    let array =
        core_graphics::window::copy_window_info(options, kCGNullWindowID).ok_or_else(|| {
            BackendError::new(
                BackendErrorCode::ObservationFailed,
                "CGWindowListCopyWindowInfo returned no window list",
            )
        })?;
    let mut roots = Vec::new();
    let mut identifiers = HashMap::<u32, String>::new();
    for dictionary in window_dictionaries(&array) {
        if dictionary_i64(dictionary, unsafe { kCGWindowLayer }).unwrap_or(-1) != 0 {
            continue;
        }
        let id = |key| {
            dictionary_i64(dictionary, key)
                .and_then(|id| u32::try_from(id).ok())
                .unwrap_or_default()
        };
        let pid = id(unsafe { kCGWindowOwnerPID });
        let window_id = id(unsafe { kCGWindowNumber });
        if pid == 0 || window_id == 0 || pid == std::process::id() {
            continue;
        }
        let app_name =
            dictionary_string(dictionary, unsafe { kCGWindowOwnerName }).unwrap_or_default();
        let title = dictionary_string(dictionary, unsafe { kCGWindowName }).unwrap_or_default();
        let frame = dictionary_get::<CFDictionary>(dictionary, unsafe { kCGWindowBounds })
            .and_then(|bounds| window_bounds(&bounds))
            .unwrap_or_default();
        if !frame.has_area() {
            continue;
        }
        let bundle_id = identifiers
            .entry(pid)
            .or_insert_with(|| ax::bundle_identifier(pid).unwrap_or_default())
            .clone();
        let mut root = RootInfo {
            ref_id: String::new(),
            app_name,
            bundle_id,
            pid,
            title,
            kind: super::RootKind::Window,
            window_id,
            frame,
        };
        root.kind = ax::root_kind(&root);
        if matches_root_filters(&root, filters) {
            roots.push(root);
        }
    }
    Ok(roots)
}

fn require_control(root: &RootInfo) -> Result<(), BackendError> {
    if crate::permissions::may_control(&root.bundle_id) {
        return Ok(());
    }
    crate::permissions::ask_to_control(&root.bundle_id);
    Err(BackendError::new(
        BackendErrorCode::NotAllowed,
        format!(
            "macOS lets Tcode control only the apps the user chose, and does not allow {app} ({bundle_id}) now. If the user set {app} to Ask First, macOS is asking them now: retry once they allow it. Otherwise ask the user to follow the steps in Tcode Settings → Computer Use, or to add {app} for Tcode in System Settings → Privacy & Security → System & App Protection Override. Restarting Tcode does not help.",
            app = root.app_name,
            bundle_id = root.bundle_id,
        ),
    ))
}

pub fn observe(root: &RootInfo, request: ObserveRequest) -> Result<RootObservation, BackendError> {
    let tree = if request.semantic {
        require_control(root)?;
        ax::observe_tree(root)?
    } else {
        UiNode {
            role: root.kind.to_string(),
            title: root.title.clone(),
            frame: root.frame,
            enabled: true,
            ..UiNode::default()
        }
    };
    let text_sparse = is_text_sparse(&tree);
    let should_capture = request.capture.should_capture(text_sparse);
    let screenshot = should_capture
        .then(|| capture::capture_window(root))
        .transpose()?;
    Ok(RootObservation {
        root: root.clone(),
        tree,
        window_only: !request.semantic,
        text_sparse,
        screenshot,
        screenshot_mime: "image/jpeg",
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
    require_control(root)?;
    reflect_overlay(root, request, feedback, paced).wait();
    if feedback.is_some_and(|run| !run.is_current()) {
        return Ok(ActionResult::didnt(
            "computer-use action cancelled",
            Delivery::None,
        ));
    }
    match request.kind {
        ActionKind::Press => {
            let target = target(root, request)?;
            Ok(match target.press() {
                Ok(()) => ActionResult::worked("", Delivery::Ax),
                Err(error) => ActionResult::didnt(error.to_string(), Delivery::None),
            })
        }
        ActionKind::Click => {
            let click = |x: f64, y: f64, worked: &str, failed: &str| {
                delivered(
                    background(root, |dispatcher| {
                        dispatcher.click(x, y, request.button, request.click_count)
                    }),
                    worked,
                    failed,
                )
            };
            if request.target_path.is_some() && request.target_actions.iter().any(|a| a == "press")
            {
                let target = target(root, request)?;
                if target.press().is_ok() {
                    return Ok(ActionResult::worked("", Delivery::Ax));
                }
                let (x, y) = target.frame().center();
                return Ok(click(
                    x,
                    y,
                    "AXPress was rejected; click events were posted instead",
                    "AXPress was rejected; background click delivery failed",
                ));
            }
            let (x, y) = action_point(root, request)?;
            Ok(click(x, y, "", "background click delivery failed"))
        }
        ActionKind::SetText => {
            let text = request
                .text
                .as_deref()
                .ok_or_else(|| invalid("set_text requires text"))?;
            let target = target(root, request)?;
            let Err(ax_error) = target.set_text(text) else {
                return Ok(ActionResult::worked("", Delivery::Ax));
            };
            let Some(click_point) = focus_or_click_point(&target) else {
                return Ok(ActionResult::didnt(
                    format!(
                        "{ax_error}; the target also rejected focus and has no clickable frame"
                    ),
                    Delivery::None,
                ));
            };
            Ok(keyboard(
                root,
                click_point,
                &format!("{ax_error}; keyboard replacement events were posted instead"),
                "keyboard replacement events",
                |dispatcher| {
                    dispatcher.keypress(&["cmd+a".into()])?;
                    dispatcher.type_text(text)
                },
            ))
        }
        ActionKind::TypeText => {
            let text = request
                .text
                .as_deref()
                .ok_or_else(|| invalid("type_text requires text"))?;
            let Some(click_point) = targeted_click_point(root, request)? else {
                return Ok(ActionResult::didnt(
                    "target rejected focus and has no clickable frame",
                    Delivery::None,
                ));
            };
            Ok(keyboard(
                root,
                click_point,
                "",
                "Unicode keyboard events",
                |dispatcher| dispatcher.type_text(text),
            ))
        }
        ActionKind::Keypress => {
            let keys = request
                .keys
                .as_deref()
                .ok_or_else(|| invalid("keypress requires keys"))?;
            let Some(click_point) = targeted_click_point(root, request)? else {
                return Ok(ActionResult::didnt(
                    "keypress target rejected focus and has no clickable frame",
                    Delivery::None,
                ));
            };
            Ok(keyboard(
                root,
                click_point,
                "",
                "keyboard events",
                |dispatcher| dispatcher.keypress(keys),
            ))
        }
        ActionKind::Scroll => {
            let point = (request.target_path.is_some()
                || (request.x.is_some() && request.y.is_some()))
            .then(|| action_point(root, request))
            .transpose()?;
            Ok(delivered(
                background(root, |dispatcher| {
                    if let Some((x, y)) = point {
                        dispatcher.move_mouse(x, y)?;
                    }
                    dispatcher.scroll(
                        request.scroll_x.unwrap_or(0.0),
                        request.scroll_y.unwrap_or(0.0),
                    )
                }),
                "",
                "background scroll delivery failed",
            ))
        }
        ActionKind::Drag => {
            let path = request
                .path
                .as_deref()
                .ok_or_else(|| invalid("drag requires a path"))?;
            Ok(delivered(
                background(root, |dispatcher| dispatcher.drag(path, request.button)),
                "",
                "background drag delivery failed",
            ))
        }
        ActionKind::MoveMouse => {
            let (x, y) = action_point(root, request)?;
            Ok(delivered(
                background(root, |dispatcher| dispatcher.move_mouse(x, y)),
                "hover that the app tracks with AppKit tracking areas may not respond, and the user's own pointer over the window replaces this one",
                "background mouse-move delivery failed",
            ))
        }
    }
}

pub(super) fn frontmost_pid() -> Option<u32> {
    ax::frontmost_application_pid()
}

fn background(
    root: &RootInfo,
    action: impl FnOnce(&BackgroundDispatcher) -> Result<(), BackendError>,
) -> Result<(), BackendError> {
    let _activation = BackgroundActivation::acquire(root)?;
    let dispatcher = BackgroundDispatcher::new(root)?;
    action(&dispatcher)
}

fn delivered(attempt: Result<(), BackendError>, worked: &str, failed: &str) -> ActionResult {
    match attempt {
        Ok(()) => ActionResult::unknown(worked, Delivery::BackgroundPid),
        Err(error) => ActionResult::didnt(format!("{failed}: {error}"), Delivery::None),
    }
}

fn keyboard(
    root: &RootInfo,
    click_point: Option<(f64, f64)>,
    sent: &str,
    events: &str,
    send: impl FnOnce(&BackgroundDispatcher) -> Result<(), BackendError>,
) -> ActionResult {
    let attempt = background(root, |dispatcher| {
        if let Some((x, y)) = click_point {
            dispatcher.click(x, y, MouseButton::Left, 1)?;
        }
        send(dispatcher)
    });
    delivered(
        attempt,
        sent,
        &format!("{events} were not sent: background key delivery could not start"),
    )
}

fn focus_or_click_point(target: &ax::Target) -> Option<Option<(f64, f64)>> {
    if target.focus().is_ok() {
        return Some(None);
    }
    let frame = target.frame();
    frame.has_area().then(|| Some(frame.center()))
}

fn targeted_click_point(
    root: &RootInfo,
    request: &ActionRequest,
) -> Result<Option<Option<(f64, f64)>>, BackendError> {
    if request.target_path.is_none() {
        return Ok(Some(None));
    }
    Ok(focus_or_click_point(&target(root, request)?))
}

fn reflect_overlay(
    root: &RootInfo,
    request: &ActionRequest,
    feedback: Option<&crate::feedback::FeedbackRun>,
    paced: bool,
) -> overlay::CursorArrival {
    let Some(publication) = overlay::begin_action(feedback.map(|run| run.ticket())) else {
        return overlay::CursorArrival::none();
    };
    use overlay::OverlayActionKind as K;
    match request.kind {
        ActionKind::Drag => {
            if let Some(path) = request.path.as_ref()
                && let (Some(first), Some(last)) = (path.first(), path.last())
            {
                overlay::show_drag(
                    publication,
                    root.window_id,
                    (first[0], first[1]),
                    (last[0], last[1]),
                    paced,
                )
            } else {
                overlay::CursorArrival::none()
            }
        }
        ActionKind::TypeText | ActionKind::SetText | ActionKind::Keypress => {
            let point = action_point(root, request).ok();
            overlay::show_action(publication, root.window_id, K::Point, point, paced)
        }
        other => {
            let kind = match other {
                ActionKind::Scroll | ActionKind::MoveMouse => K::Point,
                _ => K::Click,
            };
            match action_point(root, request) {
                Ok(point) => {
                    overlay::show_action(publication, root.window_id, kind, Some(point), paced)
                }
                Err(_) => overlay::CursorArrival::none(),
            }
        }
    }
}

fn target(root: &RootInfo, request: &ActionRequest) -> Result<ax::Target, BackendError> {
    let path = request
        .target_path
        .as_deref()
        .ok_or_else(|| invalid("this action requires an element ref"))?;
    ax::locate_target(
        root,
        path,
        request.target_role.as_deref(),
        request.target_title.as_deref(),
    )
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
    if let Some(frame) = request.target_frame.filter(|frame| frame.has_area()) {
        return Ok(frame.center());
    }
    Err(invalid(
        "action requires x/y coordinates or an element with a non-empty frame",
    ))
}

fn window_exists(root: &RootInfo) -> bool {
    let Some(array) =
        core_graphics::window::copy_window_info(kCGWindowListOptionIncludingWindow, root.window_id)
    else {
        return false;
    };
    window_dictionaries(&array).any(|dictionary| {
        dictionary_i64(dictionary, unsafe { kCGWindowNumber }) == Some(i64::from(root.window_id))
            && dictionary_i64(dictionary, unsafe { kCGWindowOwnerPID }) == Some(i64::from(root.pid))
    })
}

fn window_dictionaries(array: &CFArray) -> impl Iterator<Item = CFDictionaryRef> + '_ {
    array
        .iter()
        .map(|value| *value as CFDictionaryRef)
        .filter(|dictionary| {
            !dictionary.is_null()
                && unsafe { CFGetTypeID(dictionary.cast()) } == unsafe { CFDictionaryGetTypeID() }
        })
}

unsafe fn cf_cast<T: ConcreteCFType>(value: CFTypeRef) -> Option<T> {
    if value.is_null() {
        return None;
    }
    // SAFETY: the caller passes a live CF object; the get rule takes its own
    // reference, and downcast checks the type id before wrapping it as `T`.
    unsafe { CFType::wrap_under_get_rule(value) }.downcast()
}

fn dictionary_get<T: ConcreteCFType>(dictionary: CFDictionaryRef, key: CFStringRef) -> Option<T> {
    // SAFETY: dictionary is live and owns the borrowed value for this scope.
    unsafe { cf_cast(CFDictionaryGetValue(dictionary, key.cast())) }
}

fn dictionary_i64(dictionary: CFDictionaryRef, key: CFStringRef) -> Option<i64> {
    dictionary_get::<CFNumber>(dictionary, key)?.to_i64()
}

fn dictionary_string(dictionary: CFDictionaryRef, key: CFStringRef) -> Option<String> {
    dictionary_get::<CFString>(dictionary, key).map(|value| value.to_string())
}

fn window_bounds(bounds: &CFDictionary) -> Option<Frame> {
    let number = |key: &str| {
        dictionary_get::<CFNumber>(
            bounds.as_concrete_TypeRef(),
            CFString::new(key).as_concrete_TypeRef(),
        )?
        .to_f64()
    };
    Some(Frame {
        x: number("X")?,
        y: number("Y")?,
        w: number("Width")?,
        h: number("Height")?,
    })
}

fn cg_frame(rect: CGRect) -> Frame {
    Frame {
        x: rect.origin.x,
        y: rect.origin.y,
        w: rect.size.width,
        h: rect.size.height,
    }
}

fn invalid(message: impl Into<String>) -> BackendError {
    BackendError::new(BackendErrorCode::InvalidAction, message)
}

fn operation(message: impl Into<String>) -> BackendError {
    BackendError::new(BackendErrorCode::OperationFailed, message)
}

pub(crate) use overlay::{clear as clear_feedback, set_enabled as set_feedback_enabled};
