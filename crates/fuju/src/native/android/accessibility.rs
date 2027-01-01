use super::with_activity;
use crate::native::{Events, Message};
use accesskit::{ActionHandler, ActionRequest, ActivationHandler, TreeUpdate};
use accesskit_android::InjectingAdapter;
use android_activity::AndroidApp;

impl ActivationHandler for Events {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.post(Message::Access);
        None
    }
}
impl ActionHandler for Events {
    fn do_action(&mut self, request: ActionRequest) {
        self.post(Message::Action(request))
    }
}

pub(in crate::native) fn attach(
    app: &AndroidApp,
    events: Events,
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
        Ok(Some(InjectingAdapter::new(
            env,
            &view,
            events.clone(),
            events,
        )))
    })
    .ok_or_else(|| "Unable to attach accessibility to the Android window".to_owned())
}
