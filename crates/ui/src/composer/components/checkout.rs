use super::super::*;

#[derive(Clone, Copy)]
pub(crate) enum CheckoutRowAt {
    ComposerFoot,
    PanelsHead,
}

pub(crate) fn checkout_row(
    store: &Model<WorkspaceStore>,
    session_id: Option<&str>,
    checkout: &crate::store::ComposerCheckoutState,
    compact: bool,
    at: CheckoutRowAt,
    cx: &ClientUi,
) -> Widget {
    let checkout = checkout.clone();
    let branch = checkout.branch;
    let branches: Rc<[String]> = checkout.branches.into();
    let checkout_blocked = checkout.checkout_blocked;
    let is_draft = checkout.is_draft;
    let worktree_base = checkout.worktree_base;
    let worktree = checkout.worktree;
    let muted = cx.theme().muted_foreground;
    let picker_current = worktree_base.clone().unwrap_or_else(|| branch.clone());
    let worktree_mode = worktree_base.is_some();
    let picker_label = if worktree_mode {
        tr!(
            "composer.worktree_base_named",
            branch = picker_current.as_str()
        )
    } else {
        tr!("composer.branch_named", branch = picker_current.as_str())
    }
    .into_owned();

    let right: Widget = if store.read(cx).view_only() {
        kids!(
            hstack().min_width(0.0).gap(6.0).items_center().ink(muted),
            Icon::empty().path("icons/git-branch.svg"),
            fading(picker_current.clone())
        )
        .widget()
    } else if checkout_blocked {
        Button::new("branch-picker")
            .ghost_outline_compact()
            .disabled(true)
            .aria_label(picker_label)
            .tooltip(tr!("composer.wait_turn"))
            .child(kids!(
                hstack().min_width(0.0).gap(6.0).items_center().ink(muted),
                Icon::empty().path("icons/git-branch.svg"),
                fading(picker_current.clone())
            ))
            .widget()
    } else {
        let store_open = store.clone();
        let store_content = store.clone();
        let open_session = session_id.map(str::to_string);
        let session_id = session_id.map(str::to_string);
        let current: Rc<str> = picker_current.as_str().into();
        let trigger = Button::new("branch-picker")
            .ghost_outline_compact()
            .aria_label(picker_label)
            .child(kids!(
                hstack().min_width(0.0).gap(6.0).items_center().ink(muted),
                Icon::empty().path("icons/git-branch.svg"),
                fading(picker_current.clone()),
                Icon::new(IconName::ChevronDown)
            ));
        crate::material::overlay_popover("branch-popover", cx)
            .anchor(match at {
                CheckoutRowAt::ComposerFoot => Anchor::BottomRight,
                CheckoutRowAt::PanelsHead => Anchor::TopRight,
            })
            .trigger(trigger)
            .on_open_change(move |open, _window, cx| {
                if *open {
                    store_open.update(cx, |store, _cx| {
                        store.load_branches_for(open_session.clone().unwrap_or_default())
                    });
                }
            })
            .content(move |_state, window, cx| {
                let spacing = &cx.theme().tokens.spacing;
                let mut col = vstack()
                    .width(220.)
                    .max_height(280.)
                    .pad_top(4.0)
                    .pad_x(4.0)
                    .pad_bottom(if branches.is_empty() {
                        spacing.xs
                    } else {
                        spacing.xxs
                    })
                    .gap(2.0);
                if worktree_mode {
                    col = col.child(
                        block()
                            .fixed()
                            .pad_x(8.0)
                            .pad_y(4.0)
                            .text_caption(cx)
                            .child(fade_text(tr!("composer.worktree_base"))),
                    );
                }
                let fade = crate::motion::CrossFade::binary(
                    "branch-states",
                    !branches.is_empty(),
                    window,
                    cx,
                );
                let loading = fade.shows(0).then(|| {
                    (
                        0,
                        crate::material::empty_row(tr!("composer.loading"), cx)
                            .fixed()
                            .widget(),
                    )
                });
                if branches.is_empty() {
                    return col.child(fade.column().span().render(loading)).widget();
                }
                let branches = branches.clone();
                let current = current.clone();
                let store = store_content.clone();
                let popover = cx.owner();
                let list = crate::scroll::VirtualList::uniform(
                    "branch-list",
                    branches.len(),
                    move |range, _, cx| {
                        range
                            .map(|index| {
                                let store = store.clone();
                                let session_id = session_id.clone();
                                let popover = popover.clone();
                                branch_row(
                                    index,
                                    &branches[index],
                                    branches[index] == *current,
                                    compact,
                                    move |branch_name, window, cx| {
                                        store.update(cx, |store, _cx| {
                                            if worktree_mode {
                                                store.set_draft_workspace_for(
                                                    session_id.clone().unwrap_or_default(),
                                                    WorkspaceMode::NewWorktree {
                                                        base: branch_name,
                                                    },
                                                );
                                            } else {
                                                store.checkout_branch_for(
                                                    session_id.clone().unwrap_or_default(),
                                                    branch_name,
                                                );
                                            }
                                        });
                                        popover.update(cx, |st, cx| st.dismiss(window, cx));
                                    },
                                    cx,
                                )
                            })
                            .collect()
                    },
                )
                .fill_width()
                .min_height(0.0)
                .widget();
                col.child(
                    fade.column()
                        .span()
                        .render(loading.into_iter().chain([(1, list)])),
                )
                .widget()
            })
            .widget()
    };

    let left = workspace_chip(
        store,
        session_id,
        is_draft,
        worktree_mode,
        worktree.is_some(),
        &branch,
        compact,
        at,
        cx,
    );

    kids!(
        hstack()
            .fill_width()
            .gap(8.0)
            .items_center()
            .justify_between()
            .text_secondary(compact, cx),
        block().min_width(0.0).child(left),
        block().min_width(0.0).child(right)
    )
    .widget()
}

#[allow(clippy::too_many_arguments)]
fn workspace_chip(
    store: &Model<WorkspaceStore>,
    session_id: Option<&str>,
    is_draft: bool,
    worktree_mode: bool,
    has_worktree: bool,
    base_default: &str,
    compact: bool,
    at: CheckoutRowAt,
    cx: &ClientUi,
) -> Widget {
    let muted = cx.theme().muted_foreground;
    let worktree_selected = worktree_mode || has_worktree;
    let label = if worktree_selected {
        tr!("composer.new_worktree")
    } else {
        tr!("composer.local_checkout")
    };

    if !is_draft {
        return kids!(
            hstack().gap(6.0).items_center().ink(muted),
            Icon::empty().path("icons/folder-closed.svg"),
            fading(label)
        )
        .widget();
    }

    let store_content = store.clone();
    let session_id = session_id.map(str::to_string);
    let base_default = base_default.to_string();
    let trigger = Button::new("workspace-picker")
        .ghost_outline_compact()
        .child(kids!(
            hstack().min_width(0.0).gap(6.0).items_center().ink(muted),
            Icon::empty().path("icons/folder-closed.svg"),
            fading(label),
            Icon::new(IconName::ChevronDown)
        ));
    crate::material::overlay_popover("workspace-popover", cx)
        .anchor(match at {
            CheckoutRowAt::ComposerFoot => Anchor::BottomLeft,
            CheckoutRowAt::PanelsHead => Anchor::TopLeft,
        })
        .trigger(trigger)
        .content(move |_state, _window, cx| {
            let popover = cx.owner();
            let store_local = store_content.clone();
            let store_worktree = store_content.clone();
            let local_session = session_id.clone();
            let worktree_session = session_id.clone();
            let pop_local = popover.clone();
            let pop_worktree = popover.clone();
            let base = base_default.clone();
            let workspace_row = |label: smol_str::SmolStr,
                                 selected: bool,
                                 cx: &mut ModelCx<PopoverState>|
             -> crate::scene::Block {
                kids!(crate::material::menu_item_frame(compact, crate::material::ItemFill::Hover, cx)
                    .fill_width()
                    .items_center()
                    .pointer()
                    .text_body(compact, cx), fade_flex(label), if selected => Icon::new(IconName::Check).ink(cx.theme().primary))
            };
            kids!(vstack()
                .width(200.)
                .pad(4.0)
                .gap(2.0), block()
                        .pad_x(8.0)
                        .pad_y(4.0)
                        .text_caption(cx)
                        .child(fade_text(tr!("composer.workspace"))), workspace_row(
                        tr!("composer.local_checkout").into(),
                        !worktree_selected,
                        cx,
                    )
                    .id("workspace-local")
                    .on_activate(move |_, window, cx| {
                        store_local.update(cx, |store, _cx| {
                            store.set_draft_workspace_for(
                                local_session.clone().unwrap_or_default(),
                                WorkspaceMode::LocalCheckout,
                            );
                        });
                        pop_local.update(cx, |st, cx| st.dismiss(window, cx));
                    }), workspace_row(tr!("composer.new_worktree").into(), worktree_selected, cx)
                        .id("workspace-worktree")
                        .on_activate(move |_, window, cx| {
                            let base = base.clone();
                            store_worktree.update(cx, |store, _cx| {
                                store.set_draft_workspace_for(
                                    worktree_session.clone().unwrap_or_default(),
                                    WorkspaceMode::NewWorktree { base },
                                );
                            });
                            pop_worktree.update(cx, |st, cx| st.dismiss(window, cx));
                        }))
                .widget()
        })
        .widget()
}

fn fading(label: impl Into<smol_str::SmolStr>) -> crate::scene::Block {
    fade_box(label)
}

fn branch_row(
    index: usize,
    name: &str,
    is_current: bool,
    compact: bool,
    on_pick: impl Fn(String, &mut Surface, &mut ClientUi) + 'static,
    cx: &ClientUi,
) -> crate::scene::Widget {
    let branch_name = name.to_string();
    block()
        .pad_bottom(2.0)
        .child(
            kids!(crate::material::menu_item_frame(compact, crate::material::ItemFill::Hover, cx)
                .id(("branch-row", index))
                .fixed()
                .fill_width()
                .items_center()
                .pointer()
                .text_body(compact, cx), fade_flex(name.to_string()), if is_current => Icon::new(IconName::Check).ink(cx.theme().primary))
                .on_activate(move |_, window, cx| on_pick(branch_name.clone(), window, cx)),
        )
        .widget()
}
