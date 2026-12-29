use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, c_char, c_void};
use std::fmt;
use std::ptr;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use core_foundation::ConcreteCFType;
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{
    CFEqual, CFGetTypeID, CFHash, CFRelease, CFRetain, CFTypeID, CFTypeRef, TCFType,
};
use core_foundation::boolean::CFBoolean;
use core_foundation::number::CFNumber;
use core_foundation::runloop::{
    CFRunLoop, CFRunLoopAddSource, CFRunLoopRun, CFRunLoopSourceRef, CFRunLoopWakeUp,
    kCFRunLoopDefaultMode,
};
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::geometry::{CGPoint, CGRect, CGSize};

use super::super::{BackendError, BackendErrorCode, RootInfo, RootKind};
use super::{cf_cast, cg_frame, operation};
use crate::outline::{Frame, UiNode, canonical_role, is_text_sparse};

type AXUIElementRef = CFTypeRef;
type AXValueRef = CFTypeRef;
type AXObserverRef = CFTypeRef;
type AXError = i32;
type AXValueType = u32;

const AX_SUCCESS: AXError = 0;
const AX_ERROR_ATTRIBUTE_UNSUPPORTED: AXError = -25205;
const AX_ERROR_API_DISABLED: AXError = -25211;
const AX_ERROR_NO_VALUE: AXError = -25212;
const AX_VALUE_CGPOINT: AXValueType = 1;
const AX_VALUE_CGSIZE: AXValueType = 2;
const AX_VALUE_CGRECT: AXValueType = 3;
const MAX_NODES: usize = 3_000;
const MAX_CHILDREN_PER_NODE: usize = 500;

static ACTIVATED_PIDS: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
static WEB_SPARSE_PIDS: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
static AX_OBSERVERS: OnceLock<Mutex<HashMap<u32, usize>>> = OnceLock::new();

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementGetTypeID() -> CFTypeID;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    fn AXUIElementGetAttributeValueCount(
        element: AXUIElementRef,
        attribute: CFStringRef,
        count: *mut isize,
    ) -> AXError;
    fn AXUIElementCopyAttributeValues(
        element: AXUIElementRef,
        attribute: CFStringRef,
        index: isize,
        max_values: isize,
        values: *mut CFArrayRef,
    ) -> AXError;
    fn AXUIElementCopyActionNames(element: AXUIElementRef, names: *mut CFArrayRef) -> AXError;
    fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
    fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;
    fn AXValueGetTypeID() -> CFTypeID;
    fn AXValueGetType(value: AXValueRef) -> AXValueType;
    fn AXValueGetValue(value: AXValueRef, value_type: AXValueType, value_ptr: *mut c_void) -> bool;
    fn AXObserverCreateWithInfoCallback(
        pid: i32,
        callback: extern "C" fn(AXObserverRef, AXUIElementRef, CFStringRef, CFTypeRef, *mut c_void),
        observer: *mut AXObserverRef,
    ) -> AXError;
    fn AXObserverGetRunLoopSource(observer: AXObserverRef) -> CFRunLoopSourceRef;
    fn AXObserverAddNotification(
        observer: AXObserverRef,
        element: AXUIElementRef,
        notification: CFStringRef,
        refcon: *mut c_void,
    ) -> AXError;
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "objc")]
unsafe extern "C" {
    pub(super) fn objc_getClass(name: *const c_char) -> *mut c_void;
    pub(super) fn sel_registerName(name: *const c_char) -> *mut c_void;
    pub(super) fn objc_msgSend();
}

struct OwnedCf(CFTypeRef);

impl OwnedCf {
    fn as_ax(&self) -> AXUIElementRef {
        self.0
    }

    unsafe fn from_create(value: CFTypeRef) -> Option<Self> {
        (!value.is_null()).then_some(Self(value))
    }

    fn cast<T: ConcreteCFType>(&self) -> Option<T> {
        // SAFETY: OwnedCf holds a live reference for this call.
        unsafe { cf_cast(self.0) }
    }

    unsafe fn from_borrowed(value: CFTypeRef) -> Option<Self> {
        if value.is_null() {
            None
        } else {
            // SAFETY: the caller supplied a live CF object borrowed from a
            // container; retaining gives this wrapper independent ownership.
            unsafe { CFRetain(value) };
            Some(Self(value))
        }
    }
}

impl Drop for OwnedCf {
    fn drop(&mut self) {
        // SAFETY: OwnedCf is constructed only for create-rule or retained refs.
        unsafe { CFRelease(self.0) };
    }
}

#[derive(Debug)]
pub(super) struct AxFailure {
    operation: &'static str,
    code: AXError,
}

impl fmt::Display for AxFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} failed with AX error {} ({})",
            self.operation,
            self.code,
            ax_error_name(self.code)
        )
    }
}

pub(super) struct Target {
    _application: OwnedCf,
    element: OwnedCf,
}

impl Target {
    pub(super) fn press(&self) -> Result<(), AxFailure> {
        let action = CFString::new("AXPress");
        let code =
            unsafe { AXUIElementPerformAction(self.element.as_ax(), action.as_concrete_TypeRef()) };
        ax_result("AXPress", code)
    }

    pub(super) fn set_text(&self, text: &str) -> Result<(), AxFailure> {
        let value = CFString::new(text);
        let code = set_attribute(self.element.as_ax(), "AXValue", value.as_CFTypeRef());
        ax_result("setting AXValue", code)
    }

    pub(super) fn focus(&self) -> Result<(), AxFailure> {
        let value = CFBoolean::true_value();
        let code = set_attribute(self.element.as_ax(), "AXFocused", value.as_CFTypeRef());
        ax_result("setting AXFocused", code)
    }

    pub(super) fn frame(&self) -> Frame {
        element_frame(self.element.as_ax())
    }
}

pub(super) fn bundle_identifier(pid: u32) -> Option<String> {
    // SAFETY: all selectors and return types below are stable Foundation/AppKit
    // APIs. The autorelease pool bounds temporary Objective-C objects created
    // on the MCP runtime thread.
    unsafe {
        let pool_class = objc_getClass(c"NSAutoreleasePool".as_ptr());
        let application_class = objc_getClass(c"NSRunningApplication".as_ptr());
        if pool_class.is_null() || application_class.is_null() {
            return None;
        }
        let pool: *mut c_void = send(pool_class, c"new");
        let application = send_id_i32(
            application_class,
            c"runningApplicationWithProcessIdentifier:",
            pid as i32,
        );
        let result = if application.is_null() {
            None
        } else {
            let identifier: *mut c_void = send(application, c"bundleIdentifier");
            if identifier.is_null() {
                None
            } else {
                let utf8: *const c_char = send(identifier, c"UTF8String");
                (!utf8.is_null()).then(|| CStr::from_ptr(utf8).to_string_lossy().into_owned())
            }
        };
        send::<()>(pool, c"drain");
        result
    }
}

pub(super) fn frontmost_application_pid() -> Option<u32> {
    // SAFETY: all selectors and return types below are stable AppKit APIs. The
    // autorelease pool bounds temporary Objective-C objects on this thread.
    unsafe {
        let pool_class = objc_getClass(c"NSAutoreleasePool".as_ptr());
        let workspace_class = objc_getClass(c"NSWorkspace".as_ptr());
        if pool_class.is_null() || workspace_class.is_null() {
            return None;
        }
        let pool: *mut c_void = send(pool_class, c"new");
        let workspace: *mut c_void = send(workspace_class, c"sharedWorkspace");
        let application: *mut c_void = send(workspace, c"frontmostApplication");
        let pid = (!application.is_null()).then(|| send::<i32>(application, c"processIdentifier"));
        send::<()>(pool, c"drain");
        pid.filter(|pid| *pid > 0)
            .and_then(|pid| u32::try_from(pid).ok())
    }
}

unsafe fn send<R>(receiver: *mut c_void, selector: &CStr) -> R {
    let send: unsafe extern "C" fn(*mut c_void, *mut c_void) -> R =
        unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
    unsafe { send(receiver, sel_registerName(selector.as_ptr())) }
}

unsafe fn send_id_i32(receiver: *mut c_void, selector: &CStr, value: i32) -> *mut c_void {
    let send: unsafe extern "C" fn(*mut c_void, *mut c_void, i32) -> *mut c_void =
        unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
    unsafe { send(receiver, sel_registerName(selector.as_ptr()), value) }
}

pub(super) fn root_kind(root: &RootInfo) -> RootKind {
    let Ok((_application, window)) = locate_window(root) else {
        return RootKind::Window;
    };
    let role = attribute_string(window.as_ax(), "AXRole").unwrap_or_default();
    let subrole = attribute_string(window.as_ax(), "AXSubrole").unwrap_or_default();
    let combined = format!("{role} {subrole}").to_ascii_lowercase();
    if combined.contains("sheet") {
        RootKind::Sheet
    } else if combined.contains("dialog") {
        RootKind::Dialog
    } else if combined.contains("popover") {
        RootKind::Popover
    } else if combined.contains("menu") {
        RootKind::Menu
    } else {
        RootKind::Window
    }
}

fn should_activate_chromium(root: &RootInfo) -> bool {
    let bundle_id = root.bundle_id.to_ascii_lowercase();
    ["chrome", "chromium", "electron"]
        .into_iter()
        .any(|marker| bundle_id.contains(marker))
        || lock(&WEB_SPARSE_PIDS).contains(&root.pid)
}

fn activate_chromium_accessibility(pid: u32, application: AXUIElementRef) {
    for attribute_name in ["AXManualAccessibility", "AXEnhancedUserInterface"] {
        let value = CFBoolean::true_value();
        let code = set_attribute(application, attribute_name, value.as_CFTypeRef());
        if code != AX_SUCCESS {
            log::debug!(
                "Chromium AX activation attribute {attribute_name} was rejected for pid {pid}: {}",
                ax_error_name(code)
            );
        }
    }

    if !lock(&ACTIVATED_PIDS).insert(pid) {
        return;
    }
    register_chromium_observer(pid, application);
    std::thread::sleep(Duration::from_millis(300));
}

fn register_chromium_observer(pid: u32, application: AXUIElementRef) {
    let Ok(pid_i32) = i32::try_from(pid) else {
        log::debug!("Chromium AX observer pid {pid} is out of range");
        return;
    };
    let mut observer: AXObserverRef = ptr::null();
    // SAFETY: the output pointer is valid, the callback has the verified AX
    // ABI, and a null/failed observer is handled without dereferencing it.
    let code = unsafe {
        AXObserverCreateWithInfoCallback(pid_i32, chromium_observer_callback, &mut observer)
    };
    if code != AX_SUCCESS || observer.is_null() {
        log::debug!(
            "could not create Chromium AX observer for pid {pid}: {}",
            ax_error_name(code)
        );
        return;
    }

    for notification_name in CHROMIUM_NOTIFICATIONS {
        let notification = CFString::new(notification_name);
        // SAFETY: observer, application, and notification are live values using
        // the public AXObserverAddNotification ABI; null refcon is permitted.
        let code = unsafe {
            AXObserverAddNotification(
                observer,
                application,
                notification.as_concrete_TypeRef(),
                ptr::null_mut(),
            )
        };
        if code != AX_SUCCESS {
            log::debug!(
                "Chromium AX notification {notification_name} was rejected for pid {pid}: {}",
                ax_error_name(code)
            );
        }
    }

    // SAFETY: observer is a live create-rule AXObserver returned above; the
    // borrowed run-loop source remains live while the observer is retained.
    let source = unsafe { AXObserverGetRunLoopSource(observer) };
    if source.is_null() || add_observer_run_loop_source(source).is_none() {
        log::debug!("could not attach Chromium AX observer for pid {pid} to its run loop");
        // SAFETY: observer is the create-rule object returned above and has not
        // been handed to the persistent registry on this failure path.
        unsafe { CFRelease(observer) };
        return;
    }

    lock(&AX_OBSERVERS).insert(pid, observer as usize);
}

const CHROMIUM_NOTIFICATIONS: [&str; 13] = [
    "AXFocusedUIElementChanged",
    "AXFocusedWindowChanged",
    "AXApplicationActivated",
    "AXApplicationDeactivated",
    "AXApplicationHidden",
    "AXApplicationShown",
    "AXWindowCreated",
    "AXWindowMoved",
    "AXWindowResized",
    "AXValueChanged",
    "AXTitleChanged",
    "AXSelectedChildrenChanged",
    "AXLayoutChanged",
];

extern "C" fn chromium_observer_callback(
    _observer: AXObserverRef,
    _element: AXUIElementRef,
    _notification: CFStringRef,
    _info: CFTypeRef,
    _refcon: *mut c_void,
) {
}

struct ObserverRunLoop {
    run_loop: CFRunLoop,
    first_source: usize,
}

fn add_observer_run_loop_source(source: CFRunLoopSourceRef) -> Option<()> {
    static RUN_LOOP: OnceLock<Option<ObserverRunLoop>> = OnceLock::new();
    let runtime = RUN_LOOP
        .get_or_init(|| start_observer_run_loop(source))
        .as_ref()?;
    if runtime.first_source != source as usize {
        // SAFETY: the retained run loop and borrowed AXObserver source are
        // live; CFRunLoopAddSource retains the source in the default mode.
        unsafe {
            CFRunLoopAddSource(
                runtime.run_loop.as_concrete_TypeRef(),
                source,
                kCFRunLoopDefaultMode,
            );
            CFRunLoopWakeUp(runtime.run_loop.as_concrete_TypeRef());
        }
    }
    Some(())
}

fn start_observer_run_loop(source: CFRunLoopSourceRef) -> Option<ObserverRunLoop> {
    let source_address = source as usize;
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
    let thread = std::thread::Builder::new()
        .name("tcode-cu-ax-observer".into())
        .spawn(move || {
            let run_loop = CFRunLoop::get_current();
            // SAFETY: source_address is the live AXObserver source passed into
            // this thread setup, and the default mode is a static CF value.
            unsafe {
                CFRunLoopAddSource(
                    run_loop.as_concrete_TypeRef(),
                    source_address as CFRunLoopSourceRef,
                    kCFRunLoopDefaultMode,
                );
            }
            if ready_tx.send(run_loop).is_err() {
                return;
            }
            // SAFETY: this dedicated thread owns and runs its current run loop
            // for the process lifetime to service persistent AX observers.
            unsafe { CFRunLoopRun() };
            log::debug!("persistent Chromium AX observer run loop stopped unexpectedly");
        });
    if let Err(error) = thread {
        log::debug!("could not spawn Chromium AX observer run-loop thread: {error}");
        return None;
    }
    match ready_rx.recv() {
        Ok(run_loop) => Some(ObserverRunLoop {
            run_loop,
            first_source: source_address,
        }),
        Err(error) => {
            log::debug!("Chromium AX observer run-loop thread failed during setup: {error}");
            None
        }
    }
}

fn lock<T: Default>(cell: &'static OnceLock<Mutex<T>>) -> MutexGuard<'static, T> {
    cell.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn observe_tree(root: &RootInfo) -> Result<UiNode, BackendError> {
    let application = create_application(root)?;
    if should_activate_chromium(root) {
        activate_chromium_accessibility(root.pid, application.as_ax());
    }
    let window = locate_window_in_application(application.as_ax(), root)?;
    let mut context = WalkContext {
        count: 0,
        visited: VisitedElements::default(),
        root_frame: root.frame,
    };
    let mut tree = walk_tree(window.as_ax(), &mut context).ok_or_else(|| {
        BackendError::new(
            BackendErrorCode::ObservationFailed,
            format!("the accessibility tree for {} was empty", root.title),
        )
    })?;
    if tree.title.is_empty() {
        tree.title.clone_from(&root.title);
    }
    if !tree.frame.has_area() {
        tree.frame = root.frame;
    }
    if is_text_sparse(&tree) {
        lock(&WEB_SPARSE_PIDS).insert(root.pid);
    }
    Ok(tree)
}

fn element_title(element: AXUIElementRef) -> String {
    attribute_string(element, "AXTitle")
        .or_else(|| attribute_string(element, "AXLabel"))
        .unwrap_or_default()
}

pub(super) fn locate_target(
    root: &RootInfo,
    path: &[usize],
    expected_role: Option<&str>,
    expected_title: Option<&str>,
) -> Result<Target, BackendError> {
    let (application, mut element) = locate_window(root)?;
    for &index in path {
        let (children, _) =
            copy_children(element.as_ax(), index.saturating_add(1)).map_err(|code| {
                operation(format!(
                    "could not read the children along the target's accessibility path: {}",
                    ax_error_text(code)
                ))
            })?;
        let Some(child) = children.into_iter().nth(index) else {
            return Err(operation(
                "the target's accessibility path moved; call observe_ui again",
            ));
        };
        element = child;
    }

    if let Some(expected_role) = expected_role {
        let actual = attribute_string(element.as_ax(), "AXRole").unwrap_or_default();
        if canonical_role(&actual) != canonical_role(expected_role) {
            return Err(operation(format!(
                "target role changed from {} to {}; call observe_ui again",
                canonical_role(expected_role),
                canonical_role(&actual)
            )));
        }
    }
    if let Some(expected_title) = expected_title.filter(|title| !title.is_empty())
        && element_title(element.as_ax()) != expected_title
    {
        return Err(operation("target title changed; call observe_ui again"));
    }
    Ok(Target {
        _application: application,
        element,
    })
}

fn create_application(root: &RootInfo) -> Result<OwnedCf, BackendError> {
    let application = unsafe { AXUIElementCreateApplication(root.pid as i32) };
    // SAFETY: AXUIElementCreateApplication follows the create rule.
    unsafe { OwnedCf::from_create(application) }.ok_or_else(|| {
        BackendError::new(
            BackendErrorCode::RootNotFound,
            format!("could not create an AX application for pid {}", root.pid),
        )
    })
}

fn locate_window(root: &RootInfo) -> Result<(OwnedCf, OwnedCf), BackendError> {
    let application = create_application(root)?;
    let window = locate_window_in_application(application.as_ax(), root)?;
    Ok((application, window))
}

fn locate_window_in_application(
    application: AXUIElementRef,
    root: &RootInfo,
) -> Result<OwnedCf, BackendError> {
    if !super::window_exists(root) {
        return Err(BackendError::new(
            BackendErrorCode::RootNotFound,
            format!(
                "the window of root {} is no longer open; call find_roots again",
                root.ref_id
            ),
        ));
    }
    let (windows, _) = try_copy_attribute_elements(application, "AXWindows", 200).map_err(|code| {
        let message = if code == AX_ERROR_API_DISABLED {
            format!(
                "the system refused Accessibility access for this Tcode process while listing the windows of root {} (AX error {code}); the grant is not in effect for this process even if System Settings lists it, which happens after Tcode's executable changed on disk, so restart Tcode",
                root.ref_id
            )
        } else {
            format!(
                "could not list the windows of root {} (AX error {code}); the app may still be launching or not responding, so call find_roots and observe_ui again",
                root.ref_id
            )
        };
        BackendError::new(BackendErrorCode::ObservationFailed, message)
    })?;
    windows
        .into_iter()
        .max_by(|left, right| {
            window_match_score(left.as_ax(), root)
                .total_cmp(&window_match_score(right.as_ax(), root))
        })
        .ok_or_else(|| {
            BackendError::new(
                BackendErrorCode::RootNotFound,
                format!(
                    "the app no longer lists the window of root {}; call find_roots again",
                    root.ref_id
                ),
            )
        })
}

fn window_match_score(window: AXUIElementRef, root: &RootInfo) -> f64 {
    let title = attribute_string(window, "AXTitle").unwrap_or_default();
    let frame = element_frame(window);
    let exact_title = if !root.title.is_empty() && title == root.title {
        1_000_000.0
    } else if title.to_lowercase().contains(&root.title.to_lowercase()) {
        100_000.0
    } else {
        0.0
    };
    let frame_distance = (frame.x - root.frame.x).abs()
        + (frame.y - root.frame.y).abs()
        + (frame.w - root.frame.w).abs()
        + (frame.h - root.frame.h).abs();
    exact_title - frame_distance
}

struct WalkContext {
    count: usize,
    visited: VisitedElements,
    root_frame: Frame,
}

#[derive(Default)]
struct VisitedElements {
    buckets: HashMap<usize, Vec<OwnedCf>>,
}

impl VisitedElements {
    fn insert(&mut self, element: AXUIElementRef) -> bool {
        let value = element as CFTypeRef;
        // SAFETY: the caller holds `element` live for the call.
        let hash = unsafe { CFHash(value) };
        let bucket = self.buckets.entry(hash).or_default();
        if bucket
            .iter()
            .any(|seen| unsafe { CFEqual(seen.0, value) } != 0)
        {
            return false;
        }
        // SAFETY: `element` is live; retaining keeps it so for the walk.
        if let Some(owned) = unsafe { OwnedCf::from_borrowed(value) } {
            bucket.push(owned);
        }
        true
    }
}

fn walk_tree(root: AXUIElementRef, context: &mut WalkContext) -> Option<UiNode> {
    let mut stack = vec![read_element(root, context)?];
    loop {
        let (node, children) = stack.last_mut()?;
        let child = if context.count < MAX_NODES {
            children.next()
        } else {
            node.children_omitted |= children.len() > 0;
            None
        };
        if let Some(child) = child {
            if let Some(entry) = read_element(child.as_ax(), context) {
                stack.push(entry);
            }
            continue;
        }
        let (node, _) = stack.pop()?;
        let Some((parent, _)) = stack.last_mut() else {
            return Some(node);
        };
        let invisible_leaf = node.children.is_empty()
            && node.children_error.is_none()
            && !node.children_omitted
            && !node.is_interactive()
            && node.title.is_empty()
            && node.value.is_empty()
            && (!node.frame.has_area()
                || (context.root_frame.has_area() && !node.frame.intersects(context.root_frame)));
        if !invisible_leaf {
            parent.children.push(node);
        }
    }
}

fn read_element(
    element: AXUIElementRef,
    context: &mut WalkContext,
) -> Option<(UiNode, std::vec::IntoIter<OwnedCf>)> {
    if context.count >= MAX_NODES || !context.visited.insert(element) {
        return None;
    }
    context.count += 1;
    let role = attribute_string(element, "AXRole").unwrap_or_else(|| "AXUnknown".into());
    let title = element_title(element);
    let value = attribute_text(element, "AXValue").unwrap_or_default();
    let description = ["AXDescription", "AXHelp", "AXRoleDescription"]
        .into_iter()
        .filter_map(|attribute| attribute_string(element, attribute))
        .find(|description| !description.is_empty() && description != &title)
        .unwrap_or_default();
    let frame = element_frame(element);
    let actions = action_names(element);
    let enabled = attribute_bool(element, "AXEnabled").unwrap_or(true);
    let focused = attribute_bool(element, "AXFocused").unwrap_or(false);
    let remaining = MAX_NODES - context.count;
    let maximum = remaining.min(MAX_CHILDREN_PER_NODE);
    let (children, children_omitted, children_error) = match copy_children(element, maximum) {
        Ok((children, total)) => (children, total > maximum, None),
        Err(code) => (Vec::new(), false, Some(ax_error_text(code))),
    };
    let node = UiNode {
        ref_id: String::new(),
        role: canonical_role(&role),
        title,
        value,
        description,
        frame,
        actions,
        enabled,
        focused,
        children: Vec::new(),
        children_error,
        children_omitted,
    };
    Some((node, children.into_iter()))
}

fn copy_children(
    element: AXUIElementRef,
    maximum: usize,
) -> Result<(Vec<OwnedCf>, usize), AXError> {
    match try_copy_attribute_elements(element, "AXChildren", maximum) {
        Err(AX_ERROR_ATTRIBUTE_UNSUPPORTED | AX_ERROR_NO_VALUE) => Ok((Vec::new(), 0)),
        result => result,
    }
}

fn try_copy_attribute_elements(
    element: AXUIElementRef,
    attribute_name: &str,
    maximum: usize,
) -> Result<(Vec<OwnedCf>, usize), AXError> {
    let attribute = CFString::new(attribute_name);
    let mut count = 0_isize;
    let count_code = unsafe {
        AXUIElementGetAttributeValueCount(element, attribute.as_concrete_TypeRef(), &mut count)
    };
    if count_code != AX_SUCCESS {
        return Err(count_code);
    }
    let total = usize::try_from(count).unwrap_or(0);
    let count = total.min(maximum);
    if count == 0 {
        return Ok((Vec::new(), total));
    }
    let mut array: CFArrayRef = ptr::null();
    let code = unsafe {
        AXUIElementCopyAttributeValues(
            element,
            attribute.as_concrete_TypeRef(),
            0,
            count as isize,
            &mut array,
        )
    };
    if code != AX_SUCCESS {
        return Err(code);
    }
    let values = owned_array(array)
        .iter()
        .flat_map(CFArray::iter)
        .filter(|value| {
            !value.is_null() && unsafe { CFGetTypeID(**value) } == unsafe { AXUIElementGetTypeID() }
        })
        // SAFETY: value is borrowed from the array, which remains live.
        .filter_map(|value| unsafe { OwnedCf::from_borrowed(*value) })
        .collect();
    Ok((values, total))
}

fn owned_array(array: CFArrayRef) -> Option<CFArray> {
    // SAFETY: the AX copy functions return a create-rule CFArray.
    (!array.is_null()).then(|| unsafe { CFArray::wrap_under_create_rule(array) })
}

fn copy_attribute(element: AXUIElementRef, attribute_name: &str) -> Option<OwnedCf> {
    let attribute = CFString::new(attribute_name);
    let mut value: CFTypeRef = ptr::null();
    let code = unsafe {
        AXUIElementCopyAttributeValue(element, attribute.as_concrete_TypeRef(), &mut value)
    };
    if code == AX_SUCCESS {
        // SAFETY: CopyAttributeValue returns a create-rule object on success.
        unsafe { OwnedCf::from_create(value) }
    } else {
        None
    }
}

fn set_attribute(element: AXUIElementRef, attribute_name: &str, value: CFTypeRef) -> AXError {
    let attribute = CFString::new(attribute_name);
    // SAFETY: element is a live AX element, and the attribute string and value
    // remain live for this call.
    unsafe { AXUIElementSetAttributeValue(element, attribute.as_concrete_TypeRef(), value) }
}

fn attribute_string(element: AXUIElementRef, attribute_name: &str) -> Option<String> {
    copy_attribute(element, attribute_name)?
        .cast::<CFString>()
        .map(|value| value.to_string())
}

fn attribute_text(element: AXUIElementRef, attribute_name: &str) -> Option<String> {
    let value = copy_attribute(element, attribute_name)?;
    value
        .cast::<CFString>()
        .map(|value| value.to_string())
        .or_else(|| {
            let number = value.cast::<CFNumber>()?;
            number
                .to_i64()
                .map(|number| number.to_string())
                .or_else(|| number.to_f64().map(|number| number.to_string()))
        })
        .or_else(|| {
            value
                .cast::<CFBoolean>()
                .map(|value| bool::from(value).to_string())
        })
}

fn attribute_bool(element: AXUIElementRef, attribute_name: &str) -> Option<bool> {
    copy_attribute(element, attribute_name)?
        .cast::<CFBoolean>()
        .map(bool::from)
}

fn element_frame(element: AXUIElementRef) -> Frame {
    let origin = CGPoint::new(0.0, 0.0);
    let size = CGSize::new(0.0, 0.0);
    if let Some(rect) = ax_value(
        element,
        "AXFrame",
        AX_VALUE_CGRECT,
        CGRect::new(&origin, &size),
    ) {
        return cg_frame(rect);
    }
    match (
        ax_value(element, "AXPosition", AX_VALUE_CGPOINT, origin),
        ax_value(element, "AXSize", AX_VALUE_CGSIZE, size),
    ) {
        (Some(origin), Some(size)) => cg_frame(CGRect::new(&origin, &size)),
        _ => Frame::default(),
    }
}

fn ax_value<T>(
    element: AXUIElementRef,
    attribute_name: &str,
    kind: AXValueType,
    mut value: T,
) -> Option<T> {
    let attribute = copy_attribute(element, attribute_name)?;
    // SAFETY: every caller pairs `kind` with its CoreGraphics type `T`, and
    // AXValueGetValue runs only on an AXValue of that kind.
    unsafe {
        CFGetTypeID(attribute.0) == AXValueGetTypeID()
            && AXValueGetType(attribute.0) == kind
            && AXValueGetValue(attribute.0, kind, (&mut value as *mut T).cast())
    }
    .then_some(value)
}

fn action_names(element: AXUIElementRef) -> Vec<String> {
    let mut array: CFArrayRef = ptr::null();
    let code = unsafe { AXUIElementCopyActionNames(element, &mut array) };
    if code != AX_SUCCESS {
        return Vec::new();
    }
    let mut actions: Vec<String> = owned_array(array)
        .iter()
        .flat_map(CFArray::iter)
        // SAFETY: the array owns the borrowed value for this scope.
        .filter_map(|value| unsafe { cf_cast::<CFString>(*value) })
        .map(|value| canonical_role(&value.to_string()))
        .collect();
    actions.sort();
    actions.dedup();
    actions
}

fn ax_result(operation: &'static str, code: AXError) -> Result<(), AxFailure> {
    if code == AX_SUCCESS {
        Ok(())
    } else {
        Err(AxFailure { operation, code })
    }
}

fn ax_error_text(code: AXError) -> String {
    format!("AX error {code} ({})", ax_error_name(code))
}

fn ax_error_name(code: AXError) -> &'static str {
    match code {
        0 => "success",
        -25200 => "failure",
        -25201 => "illegal argument",
        -25202 => "invalid UI element",
        -25203 => "invalid observer",
        -25204 => "cannot complete",
        -25205 => "attribute unsupported",
        -25206 => "action unsupported",
        -25207 => "notification unsupported",
        -25208 => "not implemented",
        -25209 => "notification already registered",
        -25210 => "notification not registered",
        -25211 => "API disabled",
        -25212 => "no value",
        -25213 => "parameterized attribute unsupported",
        -25214 => "not enough precision",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visited_elements_are_told_apart_by_identity_not_address() {
        let element = |pid: i32| {
            // SAFETY: AXUIElementCreateApplication follows the create rule and
            // needs no permission to make a reference.
            unsafe { OwnedCf::from_create(AXUIElementCreateApplication(pid) as CFTypeRef) }
                .expect("an application element")
        };
        let mut visited = VisitedElements::default();
        let own = std::process::id() as i32;
        assert!(visited.insert(element(own).as_ax()));
        assert!(
            !visited.insert(element(own).as_ax()),
            "a second reference to the same element is the same node"
        );
        for pid in 1..=256 {
            let other = element(pid);
            assert!(visited.insert(other.as_ax()), "pid {pid} is a new element");
        }
    }
}
