//! NativeActivity draws into the whole window. The Android implementation
//! in accesskit_winit expects a GameActivity and its Java SurfaceView.
//! Install the same virtual hierarchy on our window's existing decor view.
use super::with_activity;
use crate::native::{Access, AccessEvent, EventLoopProxy, HostEvent, WindowId};
use accesskit::{ActionHandler, ActionRequest, ActivationHandler, TreeUpdate};
use accesskit_android::InjectingAdapter;
use winit::platform::android::activity::AndroidApp;

#[derive(Clone)]
struct Route {
    id: WindowId,
    proxy: EventLoopProxy<HostEvent>,
}
impl Route {
    fn post(&self, event: AccessEvent) {
        let _ = self.proxy.send_event(
            Access {
                window_id: self.id,
                window_event: event,
            }
            .into(),
        );
    }
}
impl ActivationHandler for Route {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.post(AccessEvent::InitialTreeRequested);
        None
    }
}
impl ActionHandler for Route {
    fn do_action(&mut self, request: ActionRequest) {
        self.post(AccessEvent::ActionRequested(request))
    }
}

pub(in crate::native) fn attach(
    app: &AndroidApp,
    id: WindowId,
    proxy: EventLoopProxy<HostEvent>,
) -> Result<Option<InjectingAdapter>, String> {
    with_activity(app, "android.app.Activity", |env, activity, _| {
        let window = env
            .call_method(activity, "getWindow", "()Landroid/view/Window;", &[])?
            .l()?;
        // Surface creation has already installed the decor. Avoid asking
        // Android to construct a view on the native event thread.
        let view = env
            .call_method(&window, "peekDecorView", "()Landroid/view/View;", &[])?
            .l()?;
        // A custom Activity may already provide its own hierarchy. AccessKit
        // requires an unclaimed host and does the installation on the UI thread.
        let delegate = env
            .call_method(
                &view,
                "getAccessibilityDelegate",
                "()Landroid/view/View$AccessibilityDelegate;",
                &[],
            )?
            .l()?;
        if !delegate.is_null() {
            return Ok(None);
        }
        let handler = Route { id, proxy };
        Ok(Some(InjectingAdapter::new(
            env,
            &view,
            handler.clone(),
            handler,
        )))
    })
    .ok_or_else(|| "Unable to attach accessibility to the Android window".to_owned())
}
