use super::*;
use crate::scene::fraction;
use fuju::Color;
use tcode_protocol::{AccountDiskUsage, DiskUsage, ProviderDiskUsage};

use crate::thread_export::format_size;

const BAR_HEIGHT: f32 = 6.;
const KEY: f32 = 8.;

impl SettingsPage {
    pub(super) fn disk_usage_groups(
        &self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Vec<Widget> {
        let compact = self.window_state.read(cx).compact;
        let state = self.store.read(cx).disk_usage().clone();
        let Some(usage) = state.last else {
            let card = crate::material::group(cx)
                .dbg("disk-usage-measuring")
                .child(crate::material::empty_row(
                    tr!("settings.disk_usage.measuring"),
                    cx,
                ));
            return vec![
                kids!(
                    vstack(),
                    self.disk_usage_header(true, None, compact, cx),
                    card
                )
                .widget(),
            ];
        };
        let mut groups = vec![
            kids!(
                vstack(),
                self.disk_usage_header(state.measuring, Some(&usage), compact, cx),
                crate::material::grouped(vec![self.tcode_usage(&usage, compact, cx)], cx,),
                crate::settings_rows::footnote(
                    tr_s!("settings.disk_usage.caption", dir = usage.tcode.dir.clone()),
                    compact,
                    cx,
                )
            )
            .widget(),
        ];
        if !usage.providers.is_empty() {
            let rows = usage
                .providers
                .iter()
                .map(|provider| self.provider_usage(provider, compact, window, cx))
                .collect();
            groups.push(
                kids!(
                    vstack(),
                    crate::material::group_caption(
                        tr!("settings.disk_usage.providers_section"),
                        cx,
                    ),
                    crate::material::grouped(rows, cx)
                )
                .widget(),
            );
        }
        groups
    }

    fn disk_usage_header(
        &self,
        measuring: bool,
        usage: Option<&DiskUsage>,
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let status = usage.map(|usage| {
            if measuring {
                kids!(
                    hstack().gap(4.0).dbg("disk-usage-remeasuring"),
                    crate::widgets::spinner::Spinner::new().xsmall(),
                    fade_text(tr!("settings.disk_usage.measuring"))
                )
            } else {
                let ago = humanize_ago(
                    self.store
                        .read(cx)
                        .host_now_secs(cx)
                        .saturating_sub(usage.measured_at),
                );
                hstack().child(fade_text(tr!("settings.disk_usage.measured", ago = ago)))
            }
        });
        kids!(
            hstack()
                .fill_width()
                .items_end()
                .justify_between()
                .gap(12.0)
                .pad_bottom(cx.theme().tokens.spacing.sm),
            crate::material::group_caption(tr!("settings.disk_usage.section"), cx).pad_bottom(0.0),
            kids!(hstack()
            .items_center()
            .gap(8.0)
            .text_secondary(compact, cx), ..status, if usage.is_some() => Button::new("disk-usage-measure-again")
                        .ghost_xs()
                        .label(tr!("settings.disk_usage.measure_again"))
                        .disabled(measuring)
                        .on_activate(cx.handler(|this, _, _, cx| {
                            this.store.update(cx, |store, _| store.measure_disk_usage());
                        })))
        )
    }

    fn tcode_usage(&self, usage: &DiskUsage, compact: bool, cx: &ClientUi) -> Widget {
        let theme = cx.theme();
        let tcode = &usage.tcode;
        let parts: [(&str, SmolStr, u64, Color); 4] = [
            (
                "conversations",
                tr!("settings.disk_usage.conversations").into(),
                tcode.conversations,
                theme.primary,
            ),
            (
                "images",
                tr!("settings.disk_usage.images").into(),
                tcode.images,
                theme.warning,
            ),
            (
                "worktrees",
                tr!("settings.disk_usage.worktrees").into(),
                tcode.worktrees,
                theme.success,
            ),
            (
                "other",
                tr!("settings.disk_usage.other").into(),
                tcode.other,
                theme.muted_foreground,
            ),
        ];
        let total = tcode.total();
        let height = BAR_HEIGHT;
        let bar =
            block()
                .fill_width()
                .height(height)
                .round(height / 2.)
                .clip()
                .background(theme.muted)
                .child(hstack().fill().children(
                    parts.iter().filter(|(_, _, bytes, _)| *bytes > 0).map(
                        |(_, _, bytes, color)| {
                            block()
                                .fill_height()
                                .width(fraction(*bytes as f32 / total.max(1) as f32))
                                .background(*color)
                        },
                    ),
                ));
        let legend = hstack()
            .fill_width()
            .flex_wrap()
            .gap_x(16.0)
            .gap_y(4.0)
            .children(parts.into_iter().map(|(key, label, bytes, color)| {
                kids!(
                    hstack()
                        .dbg(format!("disk-usage-tcode-{key}"))
                        .gap(6.0)
                        .items_center()
                        .text_secondary(compact, cx),
                    block().fixed().size(KEY).pill().background(color),
                    fade_text(format!("{label} {}", format_size(bytes)))
                )
            }));
        kids!(
            crate::material::group_row_stacked(cx).dbg("disk-usage-tcode"),
            kids!(
                hstack()
                    .fill_width()
                    .justify_between()
                    .gap(12.0)
                    .text_body(compact, cx),
                fade_text(tr!("settings.disk_usage.tcode")),
                block().fixed().child(format_size(total))
            ),
            bar,
            legend
        )
        .widget()
    }

    fn provider_usage(
        &self,
        provider: &ProviderDiskUsage,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let kind = provider.provider;
        let several = provider.accounts.len() > 1;
        let only = provider.accounts.first().filter(|_| !several);
        let detail = match only {
            Some(account) => account.dirs.join(", "),
            None => tr_s!(
                "settings.disk_usage.accounts",
                count = provider.accounts.len()
            ),
        };
        let unfolds = several || only.is_some_and(|account| !account.parts.is_empty());
        let open = unfolds && self.disk_usage_open.contains(&kind);
        let key = tcode_core::settings::provider_key(kind);
        let name = kind.display_name();
        let header = kids!(
            hstack().fill_width().gap(12.0).items_center(),
            block().fixed().width(16.).when(unfolds, |slot| {
                slot.child(
                    crate::widgets::Chevron::owned_icon(
                        &self.motion,
                        ss!("disk-usage-chevron-{key}"),
                        open,
                        window,
                        cx,
                    )
                    .muted_fg(cx),
                )
            }),
            crate::settings_rows::row_labels(name, Some(detail.into()), None, compact, cx,),
            block()
                .fixed()
                .text_body(compact, cx)
                .child(format_size(provider.bytes))
        );
        let header = if unfolds {
            crate::material::accessible_clickable(
                header,
                ss!("disk-usage-provider-{key}"),
                Role::Button,
                name,
                cx,
            )
            .pointer()
            .on_activate(cx.handler(move |this, _, _, cx| {
                if !this.disk_usage_open.remove(&kind) {
                    this.disk_usage_open.insert(kind);
                }
                cx.changed();
            }))
            .widget()
        } else {
            header.widget()
        };
        let lines: Vec<(SmolStr, Option<String>, u64)> = if several {
            let settings = self.store.read(cx).settings();
            provider
                .accounts
                .iter()
                .map(|account| {
                    (
                        settings.profile_display_name(&account.profile_id).into(),
                        Some(account.dirs.join(", ")),
                        account.bytes,
                    )
                })
                .collect()
        } else {
            only.map(parts).unwrap_or_default()
        };
        let spacing = cx.theme().tokens.spacing.sm;
        let lines = vstack()
            .fill_width()
            .pad_top(spacing)
            .children(lines.into_iter().map(|(label, detail, bytes)| {
                kids!(
                    hstack()
                        .fill_width()
                        .gap(12.0)
                        .pad_y(4.0)
                        .pad_left(16. + cx.theme().tokens.spacing.md)
                        .items_center(),
                    crate::settings_rows::row_labels(
                        label,
                        detail.map(SmolStr::from),
                        None,
                        compact,
                        cx,
                    ),
                    block()
                        .fixed()
                        .text_secondary(compact, cx)
                        .child(format_size(bytes))
                )
            }));
        kids!(
            crate::material::group_row_stacked(cx).dbg(format!("disk-usage-provider-{key}")),
            header,
            crate::widgets::Collapsible::new(ss!("disk-usage-fold-{key}"), open)
                .motion(&self.motion)
                .fill_width()
                .content(lines)
        )
        .widget()
    }
}

fn parts(account: &AccountDiskUsage) -> Vec<(SmolStr, Option<String>, u64)> {
    let mut lines: Vec<_> = account
        .parts
        .iter()
        .map(|part| (SmolStr::from(part.name.clone()), None, part.bytes))
        .collect();
    let named: u64 = account.parts.iter().map(|part| part.bytes).sum();
    let rest = account.bytes.saturating_sub(named);
    if rest > 0 {
        lines.push((tr!("settings.disk_usage.rest").into(), None, rest));
    }
    lines
}
