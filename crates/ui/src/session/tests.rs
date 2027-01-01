use super::*;
use crate::{
    scene::{Component, Container, Decorate, Interactive, IntoWidget, Shortcut, block, vstack},
    test_frames::{Driver, click, draw},
};
use std::time::Duration;

#[derive(PartialEq, Clone)]
struct Edit;

struct Conversation {
    body: Model<Reply>,
    title: Model<String>,
}

struct Reply {
    title: Model<String>,
    delivered: bool,
    editor: Focus,
}

impl Component for Conversation {
    fn view(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let title = self.title.read(cx).clone();
        vstack()
            .child(block().test_id(|| title.clone()).child(title))
            .child(self.body.clone())
    }
}

impl Component for Reply {
    fn view(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let sent = self.delivered;
        block()
            .test_id(move || if sent { "sent".into() } else { "draft".into() })
            .size(64.)
            .focus_target(&self.editor)
            .shortcuts("Reply")
            .on_action(cx.handler(|this, _: &Edit, _, cx| {
                this.title.update(cx, |title, cx| {
                    *title = "updated".into();
                    cx.changed();
                });
            }))
            .on_activate(cx.handler(|_, _, _, cx| {
                cx.spawn(async move |owner, cx| {
                    cx.clock().sleep(Duration::from_millis(50)).await;
                    let _ = owner.update(cx, |this, cx| {
                        this.delivered = true;
                        cx.changed();
                    });
                })
                .detach();
            }))
            .child("Send")
    }
}

#[test]
fn a_delayed_reply_survives_renaming_the_conversation_from_its_keyboard_shortcut() {
    let mut test = Driver::new();
    test.with_client(|cx| cx.bind_keys([Shortcut::new("ctrl-e", Edit, Some("Reply"))]));
    let (conversation, cx) = test.mount(|_, cx| {
        let title = cx.model(|_| String::from("pending"));
        let body = cx.model(|cx| Reply {
            title: title.clone(),
            delivered: false,
            editor: cx.focus_handle(),
        });
        Conversation { title, body }
    });
    draw(cx);
    click(cx, "draft");
    assert!(cx.update(|window, client| {
        conversation
            .read(client)
            .body
            .read(client)
            .editor
            .is_focused(window)
    }));
    cx.keys("ctrl-e");
    assert!(cx.bounds("updated").is_some());
    cx.advance(Duration::from_millis(49));
    assert!(cx.bounds("draft").is_some());
    cx.advance(Duration::from_millis(1));
    assert!(cx.bounds("sent").is_some());
}
