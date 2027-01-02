#![cfg(target_os = "linux")]

mod common;

use common::page::*;
use common::{HEIGHT, WIDTH};
use wayland_nest::modifier;

#[test]
fn a_webkit_page_on_the_nest() {
    // SAFETY: This test runs in its own process before starting GTK or the compositor.
    unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
    let mut page = Page::open();

    place(&page.nest, 2, 0.5);
    page.until_shown(
        "the CSS marker halfway through its fade",
        WIDTH - 12,
        HEIGHT - 12,
        |[r, g, b]| (100..=230).contains(&b) && b.saturating_sub(r.max(g)) > 64,
    );
    place(&page.nest, 2, 1.);
    page.until_shown(
        "the 2x CSS pixel marker",
        WIDTH - 12,
        HEIGHT - 12,
        |shown| shown == [0, 0, 255],
    );

    let below_select = (60, 120);
    page.click(60, 24);
    page.until_shown(
        "the select's menu",
        below_select.0,
        below_select.1,
        |shown| shown != BACKGROUND,
    );
    page.click(700, 500);
    page.until_shown(
        "the menu to close",
        below_select.0,
        below_select.1,
        |shown| shown == BACKGROUND,
    );

    let middle = (WIDTH / 2, HEIGHT / 2);
    page.click(40, 410);
    page.until_shown("the file chooser", middle.0, middle.1, |shown| {
        shown != BACKGROUND
    });
    page.press(&[], "escape");
    page.until_shown("the file chooser to close", middle.0, middle.1, |shown| {
        shown == BACKGROUND
    });

    page.focus_field();
    page.press(&[], "a");
    page.press(&[], "B");
    page.run_until("typed keys", |state| state["value"] == "aB");
    page.nest.compose_text("にほ".into(), Some(6..6));
    page.run_until("a composition", |state| {
        state["composed"]
            .as_array()
            .is_some_and(|composed| composed.iter().any(|text| text == "にほ"))
    });
    page.nest.commit_text("日本".into());
    page.nest.commit_text("é漢字".into());
    page.run_until("committed text", |state| state["value"] == "aB日本é漢字");
    let typed = " Ünïcödé 漢字!";
    page.type_mixed(typed);
    let expected = format!("aB日本é漢字{typed}");
    page.run_until("the mixed text", |state| {
        state["value"]
            .as_str()
            .is_some_and(|value| value.chars().count() >= expected.chars().count())
    });
    assert_eq!(page.state()["value"], expected.as_str());

    let state = page.state();
    let keys = state["keys"]
        .as_array()
        .map(|keys| &keys[..keys.len().min(3)]);
    assert_eq!(
        keys,
        Some(&["a".into(), "Shift".into(), "B".into()][..]),
        "keys: {}",
        state["keys"]
    );

    place(&page.nest, 1, 1.);
    page.until_shown("the 1x page again", WIDTH - 12, HEIGHT - 12, |shown| {
        shown == BACKGROUND
    });

    page.clipboard = Some("pasted ✓".into());
    page.press(&[modifier::CONTROL], "a");
    page.press(&[modifier::CONTROL], "v");
    page.run_until("the pasted text", |state| state["value"] == "pasted ✓");
    for (typed, value) in [("!", "pasted ✓!"), ("?", "pasted ✓!?")] {
        page.press(&[], "end");
        page.press(&[], typed);
        page.run_until("the typed text", |state| state["value"] == value);
        page.press(&[modifier::CONTROL], "a");
        page.press(&[modifier::CONTROL], "c");
        assert_eq!(page.next_copy(), value);
    }
    page.clipboard = Some("from the host".into());
    page.press(&[modifier::CONTROL], "a");
    page.press(&[modifier::CONTROL], "v");
    page.run_until("the host's text", |state| state["value"] == "from the host");
}
