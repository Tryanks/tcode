use wasm_bindgen::{JsCast as _, prelude::*};

use crate::host::window;

pub(crate) fn install() {
    let blurred: std::rc::Rc<std::cell::RefCell<Option<web_sys::HtmlElement>>> =
        std::rc::Rc::default();
    let down = Closure::<dyn FnMut(web_sys::PointerEvent)>::new({
        let blurred = blurred.clone();
        move |event: web_sys::PointerEvent| {
            if event.pointer_type() != "touch" || !keyboard_dismissed() {
                return;
            }
            let Some(input) = focused_text_input() else {
                return;
            };
            input.blur().ok();
            *blurred.borrow_mut() = Some(input);
        }
    });
    let up = Closure::<dyn FnMut(web_sys::PointerEvent)>::new({
        let blurred = blurred.clone();
        move |_: web_sys::PointerEvent| {
            let Some(input) = blurred.borrow_mut().take() else {
                return;
            };
            let restore = Closure::once_into_js(move || {
                let focused = window()
                    .document()
                    .and_then(|document| document.active_element());
                if focused.as_ref() != Some(input.as_ref()) {
                    input.focus().ok();
                }
            });
            let _ = window().set_timeout_with_callback(restore.unchecked_ref());
        }
    });
    let window = window();
    let _ = window.add_event_listener_with_callback_and_bool(
        "pointerdown",
        down.as_ref().unchecked_ref(),
        true,
    );
    let _ = window.add_event_listener_with_callback("pointerup", up.as_ref().unchecked_ref());
    down.forget();
    up.forget();

    suppress_middle_click_paste(&window);
}

fn suppress_middle_click_paste(window: &web_sys::Window) {
    const MIDDLE_BUTTON: i16 = 1;
    let handler = Closure::<dyn FnMut(web_sys::MouseEvent)>::new(|event: web_sys::MouseEvent| {
        if event.button() == MIDDLE_BUTTON {
            event.prevent_default();
        }
    });
    for event_name in ["mousedown", "mouseup", "auxclick"] {
        let _ = window.add_event_listener_with_callback_and_bool(
            event_name,
            handler.as_ref().unchecked_ref(),
            true,
        );
    }
    handler.forget();
}

fn focused_text_input() -> Option<web_sys::HtmlElement> {
    let element = window().document()?.active_element()?;
    if !element.is_instance_of::<web_sys::HtmlTextAreaElement>() {
        return None;
    }
    element.dyn_into().ok()
}

fn keyboard_dismissed() -> bool {
    let window = window();
    let (Some(viewport), Some(root)) = (
        window.visual_viewport(),
        window
            .document()
            .and_then(|document| document.document_element()),
    ) else {
        return false;
    };
    (viewport.scale() - 1.).abs() < 0.001
        && (viewport.height() - f64::from(root.client_height())).abs() < 1.
        && (viewport.width() - f64::from(root.client_width())).abs() < 1.
}
