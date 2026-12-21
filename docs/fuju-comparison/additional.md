# Additional Fuju captures

[All comparisons](README.md)

These are extra product states. Each image links to the original PNG.

## Preview handoff and thread switching

A paired desktop saw the existing page before taking over. After **Show here**, the same URL loaded at the host's requested 368 × 412 size. The host cancelled the old renderer's pending wait.

| Paired desktop before takeover | Paired desktop rendering the page |
| --- | --- |
| [![Page offered to the second desktop](additional/preview-offer.png)](additional/preview-offer.png) | [![Timetable on the paired desktop](additional/preview-paired.png)](additional/preview-paired.png) |

I switched threads eleven times with the keyboard. The two pages below belong to separate threads in one window. A background status request left the evening train selected.

| Notebook review at 326 × 455 | Evening train at 422 × 371 |
| --- | --- |
| [![Night trains](additional/preview-review.png)](additional/preview-review.png) | [![Last service](additional/preview-train.png)](additional/preview-train.png) |

Turning off the browser originally left the last page on screen under the disabled notice. Both captures were taken more than two seconds after changing the setting.

| Before flushing the X11 window teardown | After flushing the teardown |
| --- | --- |
| [![Stale page below the notice](additional/preview-stale.png)](additional/preview-stale.png) | [![Disabled preview clears the page](additional/preview-off.png)](additional/preview-off.png) |

| Form interaction | Closed local port | Re-enabled browser |
| --- | --- | --- |
| [![Form submitted with Japanese text](additional/preview-form.png)](additional/preview-form.png) | [![Connection refused](additional/preview-refused.png)](additional/preview-refused.png) | [![Loaded the home URL again](additional/preview-reopened.png)](additional/preview-reopened.png) |

## Preview controls and capture at different scales

These Linux runs used X11 and WebKitGTK. The first three comparisons show the Fuju client before and after fixes to the native preview. The narrow window uses the compact layout.

**Native text field before and after focus transfer**

Control of input returns to Fuju when clicking outside the native child.

| Typed characters lost while the field looked active | Keyboard input in the native field |
| --- | --- |
| [![Typed characters lost while the field looked active](additional/preview-missing-input.png)](additional/preview-missing-input.png) | [![Keyboard input in the native field](additional/preview-typed.png)](additional/preview-typed.png) |

**Command palette before and after checking view coverage**

The child window used to obscure the right side of the palette.

| Native child covering the palette | Command palette above the native page |
| --- | --- |
| [![Native child covering the palette](additional/preview-covered-old.png)](additional/preview-covered-old.png) | [![Command palette above the native page](additional/preview-covered.png)](additional/preview-covered.png) |

**One row and two rows at 390 pixels**

The new toolbar leaves room for the address and every action.

| Preview controls clipped on the right | Preview toolbar at 390 pixels |
| --- | --- |
| [![Preview controls clipped on the right](additional/preview-narrow-old.png)](additional/preview-narrow-old.png) | [![Preview toolbar at 390 pixels](additional/preview-narrow.png)](additional/preview-narrow.png) |

**Project listeners and chosen server**

The chooser shows relative directories for project listeners. Selecting a port ends discovery and opens that page.

| Listeners ranked by project and port | The selected local server |
| --- | --- |
| [![Listeners ranked by project and port](additional/preview-servers.png)](additional/preview-servers.png) | [![The selected local server](additional/preview-server-selection.png)](additional/preview-server-selection.png) |

**A paired page and a redirect after reconnect**

Both profiles resolved the same local address to different servers. The paired view showed the host's timetable. After reconnect, the redirect added the trailing slash and the forwarded external URL returned the Tokyo page.

| Paired host page on the shared port | Redirect after reconnect |
| --- | --- |
| [![Paired host page on the shared port](additional/preview-local-route.png)](additional/preview-local-route.png) | [![Redirect after reconnect](additional/preview-redirect.png)](additional/preview-redirect.png) |

**Text composition and palette at 125%**

I entered Kyoto, composed 京 and scrolled. The field retained its text after I dismissed the palette.

| GTK input committed at 125 percent | Palette at 125 percent |
| --- | --- |
| [![GTK input committed at 125 percent](additional/preview-scale-input.png)](additional/preview-scale-input.png) | [![Palette at 125 percent](additional/preview-scale-overlay.png)](additional/preview-scale-overlay.png) |

**Native element captures at 125%**

The first capture includes the edge of the wrong field. The second shows the Apply button.

| Wrong crop at 125 percent | Button at 125 percent |
| --- | --- |
| [![Wrong crop at 125 percent](additional/preview-wrong-crop.png)](additional/preview-wrong-crop.png) | [![Button at 125 percent](additional/preview-crop.png)](additional/preview-crop.png) |

**Button at the edge of the page and its cropped image**

The left 40 CSS pixels are outside the page. The second image shows the visible part at 101 × 52 physical pixels.

| Button crossing the left edge of the native viewport | Clipped button with no neighboring input |
| --- | --- |
| [![Button crossing the left edge of the native viewport](additional/preview-partial-page.png)](additional/preview-partial-page.png) | [![Clipped button with no neighboring input](additional/preview-partial-crop.png)](additional/preview-partial-crop.png) |

## Visualize on desktop and narrow screens

I loaded a chart without a CSS font family and with generic sans-serif labels on Linux. The SVG values are visible before opening a Mermaid diagram. The second card reads a separate file from the host. Copy HTML returned the original text for both cards. No request reached the local image and script server.

| Light | Dark |
| --- | --- |
| [![Chart with labels and a second file-backed page, light](additional/RailVisual-both-light.png)](additional/RailVisual-both-light.png) | [![Chart with labels and a second file-backed page, dark](additional/RailVisual-both-dark.png)](additional/RailVisual-both-dark.png) |
| [![Chart at 410 points wide, light](additional/RailVisual-narrow-light.png)](additional/RailVisual-narrow-light.png) | [![Chart at 410 points wide, dark](additional/RailVisual-narrow-dark.png)](additional/RailVisual-narrow-dark.png) |

## Withdrawing permission to settle a thread

While Claude Code waited for an answer, I opened the title menu, chose Revoke self-settle and opened the same menu again. The command disappeared. After the reply and an edit decision, the thread remained active. These are the Fuju popup windows.

| Light | Dark |
| --- | --- |
| [![Permission to settle at the end of a turn, light](additional/RailGrant-menu-light.png)](additional/RailGrant-menu-light.png) | [![Permission to settle at the end of a turn, dark](additional/RailGrant-menu-dark.png)](additional/RailGrant-menu-dark.png) |
| [![After withdrawing permission, light](additional/RailGrant-revoked-light.png)](additional/RailGrant-revoked-light.png) | [![After withdrawing permission, dark](additional/RailGrant-revoked-dark.png)](additional/RailGrant-revoked-dark.png) |

## Questions and approvals reported by Control

A second Claude Code turn inspected these conversations through Control. In the first, a person and an agent each queued a message. One was scheduled. In the second, I declined the proposed edit from the Fuju window and checked that the pending approval disappeared from Control.

| Light | Dark |
| --- | --- |
| [![Forked conversation with a question and two queued messages, light](additional/RailDetail-queued-light.png)](additional/RailDetail-queued-light.png) | [![Forked conversation with a question and two queued messages, dark](additional/RailDetail-queued-dark.png)](additional/RailDetail-queued-dark.png) |
| [![Proposed file and approval choices, light](additional/RailDetail-approval-light.png)](additional/RailDetail-approval-light.png) | [![Proposed file and approval choices, dark](additional/RailDetail-approval-dark.png)](additional/RailDetail-approval-dark.png) |

## Tools offered to the active harness

Claude Code requested the lists for four servers. The first two views show the tool count and descriptions followed by the instruction channels. In the last view the connected ACP test process reports that it cannot attach MCP servers. The warning appears before the first tool.

| Light | Dark |
| --- | --- |
| [![Claude Code tool lists, light](additional/RailListed-live-light.png)](additional/RailListed-live-light.png) | [![Claude Code tool lists, dark](additional/RailListed-live-dark.png)](additional/RailListed-live-dark.png) |
| [![Instruction channels and text, light](additional/RailListed-instructions-light.png)](additional/RailListed-instructions-light.png) | [![Instruction channels and text, dark](additional/RailListed-instructions-dark.png)](additional/RailListed-instructions-dark.png) |
| [![Tools offered to an ACP harness without HTTP MCP, light](additional/RailUnlisted-unavailable-light.png)](additional/RailUnlisted-unavailable-light.png) | [![Tools offered to an ACP harness without HTTP MCP, dark](additional/RailUnlisted-unavailable-dark.png)](additional/RailUnlisted-unavailable-dark.png) |

## Recovering a failed attachment on a narrow phone

A paired client at 320 × 712 selects a damaged photo with a long file name, retries and removes it. The typed draft stays in the composer. The same checks ran in the compact Linux harness in both themes.

| Light | Dark |
| --- | --- |
| [![Image error, Retry upload and Remove, light](additional/RailDamaged-retry-light.png)](additional/RailDamaged-retry-light.png) | [![Image error, Retry upload and Remove, dark](additional/RailDamaged-retry-dark.png)](additional/RailDamaged-retry-dark.png) |
| [![Draft after removing the failed image, light](additional/RailDamaged-draft-light.png)](additional/RailDamaged-draft-light.png) | [![Draft after removing the failed image, dark](additional/RailDamaged-draft-dark.png)](additional/RailDamaged-draft-dark.png) |

## Attachment choices on a phone

On Linux I opened a paired thread in the compact Fuju client, entered Chinese, Japanese and an emoji, then cancelled both the file and photo selections. I checked the four named actions in the accessibility tree. The portrait window used 59 and 34 point top and bottom insets. I reopened the sheet in landscape and dismissed it with the draft intact. These frames use simulated insets and a test picker.

| Light | Dark |
| --- | --- |
| [![Attachment choices above the home indicator, light](additional/RailPicker-phone-light.png)](additional/RailPicker-phone-light.png) | [![Attachment choices above the home indicator, dark](additional/RailPicker-phone-dark.png)](additional/RailPicker-phone-dark.png) |
| [![Attachment choices in landscape, light](additional/RailPicker-wide-light.png)](additional/RailPicker-wide-light.png) | [![Attachment choices in landscape, dark](additional/RailPicker-wide-dark.png)](additional/RailPicker-wide-dark.png) |
| [![Draft after both cancellations, light](additional/RailPicker-return-light.png)](additional/RailPicker-return-light.png) | [![Draft after both cancellations, dark](additional/RailPicker-return-dark.png)](additional/RailPicker-return-dark.png) |

## Answering an agent during rotation

A local ACP process asked for a platform number. I selected the answer on the tablet and kept it in focus through both width changes. The phone uses the same field throughout. These are Fuju captures on Linux with safe area and keyboard insets supplied by the test window. The area reserved for the system keyboard has no keyboard artwork. The agent received the number 5 after the turn back to portrait.

| Light | Dark |
| --- | --- |
| [![Phone before rotation, light](additional/RailRotate-portrait-light.png)](additional/RailRotate-portrait-light.png) | [![Phone before rotation, dark](additional/RailRotate-portrait-dark.png)](additional/RailRotate-portrait-dark.png) |
| [![Phone in landscape, light](additional/RailRotate-landscape-light.png)](additional/RailRotate-landscape-light.png) | [![Phone in landscape, dark](additional/RailRotate-landscape-dark.png)](additional/RailRotate-landscape-dark.png) |
| [![Phone with 162 pixels above the keyboard, light](additional/RailRotate-short-light.png)](additional/RailRotate-short-light.png) | [![Phone with 162 pixels above the keyboard, dark](additional/RailRotate-short-dark.png)](additional/RailRotate-short-dark.png) |
| [![Phone after rotating back, light](additional/RailRotate-returned-light.png)](additional/RailRotate-returned-light.png) | [![Phone after rotating back, dark](additional/RailRotate-returned-dark.png)](additional/RailRotate-returned-dark.png) |
| [![Tablet before rotation, light](additional/RailRotatePad-portrait-light.png)](additional/RailRotatePad-portrait-light.png) | [![Tablet before rotation, dark](additional/RailRotatePad-portrait-dark.png)](additional/RailRotatePad-portrait-dark.png) |
| [![Tablet with the sidebar visible, light](additional/RailRotatePad-landscape-light.png)](additional/RailRotatePad-landscape-light.png) | [![Tablet with the sidebar visible, dark](additional/RailRotatePad-landscape-dark.png)](additional/RailRotatePad-landscape-dark.png) |
| [![Tablet after resizing the wide window, light](additional/RailRotatePad-short-light.png)](additional/RailRotatePad-short-light.png) | [![Tablet after resizing the wide window, dark](additional/RailRotatePad-short-dark.png)](additional/RailRotatePad-short-dark.png) |
| [![Tablet after rotating back, light](additional/RailRotatePad-returned-light.png)](additional/RailRotatePad-returned-light.png) | [![Tablet after rotating back, dark](additional/RailRotatePad-returned-dark.png)](additional/RailRotatePad-returned-dark.png) |

## Cross-host notices, window state and touch selection

With Studio and Laptop paired, retries and cancellations go to the originating host. The native Linux window loads a local page in WebKit, reopens maximized and restores its last size. A controlled Codex turn and a Claude Code task exercise both exit warnings. The last pair shows a word selection extended across a reply from a local model.

| Light | Dark |
| --- | --- |
| [![Grok plugin installation, light](additional/RailOperations-install-light.png)](additional/RailOperations-install-light.png) | [![Grok plugin installation, dark](additional/RailOperations-install-dark.png)](additional/RailOperations-install-dark.png) |
| [![Pull failed on Studio, light](additional/RailOperations-failure-light.png)](additional/RailOperations-failure-light.png) | [![Pull failed on Studio, dark](additional/RailOperations-failure-dark.png)](additional/RailOperations-failure-dark.png) |
| [![Git error details, light](additional/RailOperations-details-light.png)](additional/RailOperations-details-light.png) | [![Git error details, dark](additional/RailOperations-details-dark.png)](additional/RailOperations-details-dark.png) |
| [![Studio notices while viewing Laptop, light](additional/RailOperations-laptop-light.png)](additional/RailOperations-laptop-light.png) | [![Studio notices while viewing Laptop, dark](additional/RailOperations-laptop-dark.png)](additional/RailOperations-laptop-dark.png) |
| [![Cancelled plugin change, light](additional/RailOperations-cancel-light.png)](additional/RailOperations-cancel-light.png) | [![Cancelled plugin change, dark](additional/RailOperations-cancel-dark.png)](additional/RailOperations-cancel-dark.png) |
| [![Pull succeeded after retry on Studio, light](additional/RailOperations-success-light.png)](additional/RailOperations-success-light.png) | [![Pull succeeded after retry on Studio, dark](additional/RailOperations-success-dark.png)](additional/RailOperations-success-dark.png) |
| [![Embedded WebKit preview on X11, light](additional/RailWindow-preview-light.png)](additional/RailWindow-preview-light.png) | [![Embedded WebKit preview on X11, dark](additional/RailWindow-preview-dark.png)](additional/RailWindow-preview-dark.png) |
| [![Maximized window on restart, light](additional/RailWindow-reopened-light.png)](additional/RailWindow-reopened-light.png) | [![Maximized window on restart, dark](additional/RailWindow-reopened-dark.png)](additional/RailWindow-reopened-dark.png) |
| [![Last normal window after restore, light](additional/RailWindow-restored-light.png)](additional/RailWindow-restored-light.png) | [![Last normal window after restore, dark](additional/RailWindow-restored-dark.png)](additional/RailWindow-restored-dark.png) |
| [![Exit with an active turn, light](additional/RailWindow-confirm-light.png)](additional/RailWindow-confirm-light.png) | [![Exit with an active turn, dark](additional/RailWindow-confirm-dark.png)](additional/RailWindow-confirm-dark.png) |
| [![Cancelled exit leaves the turn running, light](additional/RailWindow-cancel-light.png)](additional/RailWindow-cancel-light.png) | [![Cancelled exit leaves the turn running, dark](additional/RailWindow-cancel-dark.png)](additional/RailWindow-cancel-dark.png) |
| [![Claude Code command can move to the background, light](additional/RailQuit-move-light.png)](additional/RailQuit-move-light.png) | [![Claude Code command can move to the background, dark](additional/RailQuit-move-dark.png)](additional/RailQuit-move-dark.png) |
| [![Background command after turn completion, light](additional/RailQuit-running-light.png)](additional/RailQuit-running-light.png) | [![Background command after turn completion, dark](additional/RailQuit-running-dark.png)](additional/RailQuit-running-dark.png) |
| [![Exit with background work, light](additional/RailQuit-prompt-light.png)](additional/RailQuit-prompt-light.png) | [![Exit with background work, dark](additional/RailQuit-prompt-dark.png)](additional/RailQuit-prompt-dark.png) |
| [![Long press on a word, light](additional/RailTouch-held-light.png)](additional/RailTouch-held-light.png) | [![Long press on a word, dark](additional/RailTouch-held-dark.png)](additional/RailTouch-held-dark.png) |
| [![Selection extended using the right handle, light](additional/RailTouch-drag-light.png)](additional/RailTouch-drag-light.png) | [![Selection extended using the right handle, dark](additional/RailTouch-drag-dark.png)](additional/RailTouch-drag-dark.png) |

## Control activity, collaboration and host permissions

These Linux captures use paired Tcode hosts. The activity list reads a 154-entry fixture. The plan, guide, research draft and settings are real writes to the selected test host. The permissions view reports the platform it found, including the transition offline.

| Light | Dark |
| --- | --- |
| [![Control model allowlist, light](additional/RailControl-model-light.png)](additional/RailControl-model-light.png) | [![Control model allowlist, dark](additional/RailControl-model-dark.png)](additional/RailControl-model-dark.png) |
| [![Allowed Claude model and ACP agent, light](additional/RailControl-grants-light.png)](additional/RailControl-grants-light.png) | [![Allowed Claude model and ACP agent, dark](additional/RailControl-grants-dark.png)](additional/RailControl-grants-dark.png) |
| [![History across threads and days, light](additional/RailControl-initial-light.png)](additional/RailControl-initial-light.png) | [![History across threads and days, dark](additional/RailControl-initial-dark.png)](additional/RailControl-initial-dark.png) |
| [![Terminal actions without their payloads, light](additional/RailControl-filter-light.png)](additional/RailControl-filter-light.png) | [![Terminal actions without their payloads, dark](additional/RailControl-filter-dark.png)](additional/RailControl-filter-dark.png) |
| [![An empty intersection of the two filters, light](additional/RailControl-empty-light.png)](additional/RailControl-empty-light.png) | [![An empty intersection of the two filters, dark](additional/RailControl-empty-dark.png)](additional/RailControl-empty-dark.png) |
| [![Checking the collaboration template version, light](additional/RailPlanner-updated-light.png)](additional/RailPlanner-updated-light.png) | [![Checking the collaboration template version, dark](additional/RailPlanner-updated-dark.png)](additional/RailPlanner-updated-dark.png) |
| [![Editing the decision and reviewer instructions, light](additional/RailPlanner-mandate-light.png)](additional/RailPlanner-mandate-light.png) | [![Editing the decision and reviewer instructions, dark](additional/RailPlanner-mandate-dark.png)](additional/RailPlanner-mandate-dark.png) |
| [![Saved collaboration plan, light](additional/RailPlanner-saved-light.png)](additional/RailPlanner-saved-light.png) | [![Saved collaboration plan, dark](additional/RailPlanner-saved-dark.png)](additional/RailPlanner-saved-dark.png) |
| [![Guide saved on the host, light](additional/RailPlanner-guide-saved-light.png)](additional/RailPlanner-guide-saved-light.png) | [![Guide saved on the host, dark](additional/RailPlanner-guide-saved-dark.png)](additional/RailPlanner-guide-saved-dark.png) |
| [![Unsent model research in a new draft, light](additional/RailPlanner-research-light.png)](additional/RailPlanner-research-light.png) | [![Unsent model research in a new draft, dark](additional/RailPlanner-research-dark.png)](additional/RailPlanner-research-dark.png) |
| [![Picking the saved plan in chat, light](additional/RailPlanner-picker-light.png)](additional/RailPlanner-picker-light.png) | [![Picking the saved plan in chat, dark](additional/RailPlanner-picker-dark.png)](additional/RailPlanner-picker-dark.png) |
| [![Reopening a saved plan, light](additional/RailPlanner-edit-light.png)](additional/RailPlanner-edit-light.png) | [![Reopening a saved plan, dark](additional/RailPlanner-edit-dark.png)](additional/RailPlanner-edit-dark.png) |
| [![Preview home URL with evaluation disabled, light](additional/RailPrivileges-browser-light.png)](additional/RailPrivileges-browser-light.png) | [![Preview home URL with evaluation disabled, dark](additional/RailPrivileges-browser-dark.png)](additional/RailPrivileges-browser-dark.png) |
| [![Computer use on an unsupported host, light](additional/RailPrivileges-computer-light.png)](additional/RailPrivileges-computer-light.png) | [![Computer use on an unsupported host, dark](additional/RailPrivileges-computer-dark.png)](additional/RailPrivileges-computer-dark.png) |
| [![Offline permission status, light](additional/RailPrivileges-offline-light.png)](additional/RailPrivileges-offline-light.png) | [![Offline permission status, dark](additional/RailPrivileges-offline-dark.png)](additional/RailPrivileges-offline-dark.png) |
| [![Template check in Japanese, light](additional/RailPrivileges-refresh-ja-light.png)](additional/RailPrivileges-refresh-ja-light.png) | [![Template check in Japanese, dark](additional/RailPrivileges-refresh-ja-dark.png)](additional/RailPrivileges-refresh-ja-dark.png) |
| [![Template check in Chinese, light](additional/RailPrivileges-refresh-zh-CN-light.png)](additional/RailPrivileges-refresh-zh-CN-light.png) | [![Template check in Chinese, dark](additional/RailPrivileges-refresh-zh-CN-dark.png)](additional/RailPrivileges-refresh-zh-CN-dark.png) |

## Per-account usage and app releases

Two local Claude Code test accounts provide controlled limits. Disabling one leaves the other visible. When refresh fails, the last limits remain on screen.

| Light | Dark |
| --- | --- |
| [![Both Claude Code accounts, light](additional/RailUsage-checked-light.png)](additional/RailUsage-checked-light.png) | [![Both Claude Code accounts, dark](additional/RailUsage-checked-dark.png)](additional/RailUsage-checked-dark.png) |
| [![Remaining enabled profile, light](additional/RailUsage-one-light.png)](additional/RailUsage-one-light.png) | [![Remaining enabled profile, dark](additional/RailUsage-one-dark.png)](additional/RailUsage-one-dark.png) |
| [![No account with usage enabled, light](additional/RailUsage-off-light.png)](additional/RailUsage-off-light.png) | [![No account with usage enabled, dark](additional/RailUsage-off-dark.png)](additional/RailUsage-off-dark.png) |
| [![Offline refresh with last limits preserved, light](additional/RailUsage-offline-light.png)](additional/RailUsage-offline-light.png) | [![Offline refresh with last limits preserved, dark](additional/RailUsage-offline-dark.png)](additional/RailUsage-offline-dark.png) |
| [![Release link for v0.5.8, light](additional/RailUsage-release-light.png)](additional/RailUsage-release-light.png) | [![Release link for v0.5.8, dark](additional/RailUsage-release-dark.png)](additional/RailUsage-release-dark.png) |

## Storage, disk use and resetting preferences

A previous release wrote the conversation database. The new host kept it readable while waiting for space. The second measurement includes an additional 512 KiB of attachments.

| Light | Dark |
| --- | --- |
| [![Maintenance with migration paused for free space, light](additional/RailMaintenance-waiting-light.png)](additional/RailMaintenance-waiting-light.png) | [![Maintenance with migration paused for free space, dark](additional/RailMaintenance-waiting-dark.png)](additional/RailMaintenance-waiting-dark.png) |
| [![Category totals after adding attachments, light](additional/RailMaintenance-measured-light.png)](additional/RailMaintenance-measured-light.png) | [![Category totals after adding attachments, dark](additional/RailMaintenance-measured-dark.png)](additional/RailMaintenance-measured-dark.png) |
| [![Restoring defaults on a remote machine, light](additional/RailMaintenance-restore-light.png)](additional/RailMaintenance-restore-light.png) | [![Restoring defaults on a remote machine, dark](additional/RailMaintenance-restore-dark.png)](additional/RailMaintenance-restore-dark.png) |

## Device preferences, machine settings and localization

The first profile owns two machines and can read a shared workspace. The final three pairs show how an unavailable pull request appears on a private Gitea server.

| Light | Dark |
| --- | --- |
| [![Device preferences in a shared space, light](additional/RailDevices-reader-light.png)](additional/RailDevices-reader-light.png) | [![Device preferences in a shared space, dark](additional/RailDevices-reader-dark.png)](additional/RailDevices-reader-dark.png) |
| [![Advanced machine settings, light](additional/RailDevices-advanced-light.png)](additional/RailDevices-advanced-light.png) | [![Advanced machine settings, dark](additional/RailDevices-advanced-dark.png)](additional/RailDevices-advanced-dark.png) |
| [![Chinese command palette with an existing query, light](additional/RailLanguages-palette-zh-CN-light.png)](additional/RailLanguages-palette-zh-CN-light.png) | [![Chinese command palette with an existing query, dark](additional/RailLanguages-palette-zh-CN-dark.png)](additional/RailLanguages-palette-zh-CN-dark.png) |
| [![Japanese Claude Code permissions, light](additional/RailLanguages-permission-ja-light.png)](additional/RailLanguages-permission-ja-light.png) | [![Japanese Claude Code permissions, dark](additional/RailLanguages-permission-ja-dark.png)](additional/RailLanguages-permission-ja-dark.png) |
| [![Japanese palette retaining the same query, light](additional/RailLanguages-palette-ja-light.png)](additional/RailLanguages-palette-ja-light.png) | [![Japanese palette retaining the same query, dark](additional/RailLanguages-palette-ja-dark.png)](additional/RailLanguages-palette-ja-dark.png) |
| [![Chinese Claude Code permissions, light](additional/RailLanguages-permission-zh-CN-light.png)](additional/RailLanguages-permission-zh-CN-light.png) | [![Chinese Claude Code permissions, dark](additional/RailLanguages-permission-zh-CN-dark.png)](additional/RailLanguages-permission-zh-CN-dark.png) |
| [![Project exempt from age limits, light](additional/RailRules-never-light.png)](additional/RailRules-never-light.png) | [![Project exempt from age limits, dark](additional/RailRules-never-dark.png)](additional/RailRules-never-dark.png) |
| [![Project with a custom age limit, light](additional/RailRules-specific-light.png)](additional/RailRules-specific-light.png) | [![Project with a custom age limit, dark](additional/RailRules-specific-dark.png)](additional/RailRules-specific-dark.png) |
| [![Title generation model selector, light](additional/RailBehavior-models-light.png)](additional/RailBehavior-models-light.png) | [![Title generation model selector, dark](additional/RailBehavior-models-dark.png)](additional/RailBehavior-models-dark.png) |
| [![Project chooser at the configured start folder, light](additional/RailBehavior-picker-light.png)](additional/RailBehavior-picker-light.png) | [![Project chooser at the configured start folder, dark](additional/RailBehavior-picker-dark.png)](additional/RailBehavior-picker-dark.png) |
| [![Bulk deletion counts an active child, light](additional/RailArchive-family-light.png)](additional/RailArchive-family-light.png) | [![Bulk deletion counts an active child, dark](additional/RailArchive-family-dark.png)](additional/RailArchive-family-dark.png) |
| [![Unavailable Gitea request in Chinese, light](additional/RailMissing-missing-zh-CN-light.png)](additional/RailMissing-missing-zh-CN-light.png) | [![Unavailable Gitea request in Chinese, dark](additional/RailMissing-missing-zh-CN-dark.png)](additional/RailMissing-missing-zh-CN-dark.png) |
| [![Unavailable Gitea request in Japanese, light](additional/RailMissing-missing-ja-light.png)](additional/RailMissing-missing-ja-light.png) | [![Unavailable Gitea request in Japanese, dark](additional/RailMissing-missing-ja-dark.png)](additional/RailMissing-missing-ja-dark.png) |
| [![Unavailable Gitea request in English, light](additional/RailMissing-missing-en-light.png)](additional/RailMissing-missing-en-light.png) | [![Unavailable Gitea request in English, dark](additional/RailMissing-missing-en-dark.png)](additional/RailMissing-missing-en-dark.png) |

## Child sessions and large records

A paired client handles a Claude Code questionnaire, opens its source and follows two levels of native agents. The last two views use imported history with a large attachment record and a quota reset.

| Light | Dark |
| --- | --- |
| [![One child question on the lead, light](additional/RailChildren-question-light.png)](additional/RailChildren-question-light.png) | [![One child question on the lead, dark](additional/RailChildren-question-dark.png)](additional/RailChildren-question-dark.png) |
| [![Settled answer and source conversation, light](additional/RailChildren-result-light.png)](additional/RailChildren-result-light.png) | [![Settled answer and source conversation, dark](additional/RailChildren-result-dark.png)](additional/RailChildren-result-dark.png) |
| [![Two native agents beside the lead, light](additional/RailNested-nested-light.png)](additional/RailNested-nested-light.png) | [![Two native agents beside the lead, dark](additional/RailNested-nested-dark.png)](additional/RailNested-nested-dark.png) |
| [![Compact grandchild with a long parent title, light](additional/RailFamilyPhone-nested-light.png)](additional/RailFamilyPhone-nested-light.png) | [![Compact grandchild with a long parent title, dark](additional/RailFamilyPhone-nested-dark.png)](additional/RailFamilyPhone-nested-dark.png) |
| [![Fetching the original withheld record, light](additional/RailRecords-progress-light.png)](additional/RailRecords-progress-light.png) | [![Fetching the original withheld record, dark](additional/RailRecords-progress-dark.png)](additional/RailRecords-progress-dark.png) |
| [![Queued recovery after a quota error, light](additional/RailRecords-scheduled-light.png)](additional/RailRecords-scheduled-light.png) | [![Queued recovery after a quota error, dark](additional/RailRecords-scheduled-dark.png)](additional/RailRecords-scheduled-dark.png) |

## Commands and preview results

Codex ran two tasks at once. In a separate Claude Code session, the browser preview showed two successive departures. The viewer opens the second capture, with train 825 at 08:15.

| Light | Dark |
| --- | --- |
| [![Running commands and individual stop controls, light](additional/RailBusy-running-light.png)](additional/RailBusy-running-light.png) | [![Running commands and individual stop controls, dark](additional/RailBusy-running-dark.png)](additional/RailBusy-running-dark.png) |
| [![Both preview steps with the latest screenshot, light](additional/RailSnapshots-steps-light.png)](additional/RailSnapshots-steps-light.png) | [![Both preview steps with the latest screenshot, dark](additional/RailSnapshots-steps-dark.png)](additional/RailSnapshots-steps-dark.png) |
| [![Original image from the second preview call, light](additional/RailSnapshots-image-light.png)](additional/RailSnapshots-image-light.png) | [![Original image from the second preview call, dark](additional/RailSnapshots-image-dark.png)](additional/RailSnapshots-image-dark.png) |

## Rewinding a shared thread

Claude Code previewed a change to one file across two turns. In a separate run, another participant sent a message during the preview. The client replaced the stale confirmation with a notice.

| Light | Dark |
| --- | --- |
| [![Two-turn rewind with a file to restore, light](additional/RailRewind-changed-light.png)](additional/RailRewind-changed-light.png) | [![Two-turn rewind with a file to restore, dark](additional/RailRewind-changed-dark.png)](additional/RailRewind-changed-dark.png) |
| [![Rewind withdrawn after another message, light](additional/RailStale-warning-light.png)](additional/RailStale-warning-light.png) | [![Rewind withdrawn after another message, dark](additional/RailStale-warning-dark.png)](additional/RailStale-warning-dark.png) |

## Formulas and diagrams during streaming

A Claude Code reply updates the formula and diagram over several chunks. The last complete graph stays visible while an edge is unfinished. When the block closes without a destination, the source and the parser's diagnostic replace the graph.

| Light | Dark |
| --- | --- |
| [![Last drawable diagram while the next edge is arriving, light](additional/RailGraph-unclosed-light.png)](additional/RailGraph-unclosed-light.png) | [![Last drawable diagram while the next edge is arriving, dark](additional/RailGraph-unclosed-dark.png)](additional/RailGraph-unclosed-dark.png) |
| [![Final diagram error and source, light](additional/RailGraph-error-light.png)](additional/RailGraph-error-light.png) | [![Final diagram error and source, dark](additional/RailGraph-error-dark.png)](additional/RailGraph-error-dark.png) |

## Answering a request in a conversation

Claude Code ran against a local model endpoint. The proposed edit is visible before any write. In a shared space the host owner can answer it while the paired reviewer can inspect the details.

| Light | Dark |
| --- | --- |
| [![Return to a multi-select answer with custom text, light](additional/TravellerTrip-choices-light.png)](additional/TravellerTrip-choices-light.png) | [![Return to a multi-select answer with custom text, dark](additional/TravellerTrip-choices-dark.png)](additional/TravellerTrip-choices-dark.png) |
| [![Inspect the proposed change before accepting or declining, light](additional/TravellerTrip-diff-light.png)](additional/TravellerTrip-diff-light.png) | [![Inspect the proposed change before accepting or declining, dark](additional/TravellerTrip-diff-dark.png)](additional/TravellerTrip-diff-dark.png) |
| [![Restricted approval from the paired client, light](additional/SpaceReview-approval-light.png)](additional/SpaceReview-approval-light.png) | [![Restricted approval from the paired client, dark](additional/SpaceReview-approval-dark.png)](additional/SpaceReview-approval-dark.png) |
| [![Send feedback on a plan, light](additional/NorthPlan-proposal-light.png)](additional/NorthPlan-proposal-light.png) | [![Send feedback on a plan, dark](additional/NorthPlan-proposal-dark.png)](additional/NorthPlan-proposal-dark.png) |

## Account-specific models and goal budgets

On Linux, two pi homes served the same model ID. The favorites here belong to the Work account and to OpenCode over ACP. Codex followed the file and thread mentions against a local model endpoint and reported a two-token goal budget. Both layouts use the Fuju workspace.

| Light | Dark |
| --- | --- |
| [![Favorite models for Work and an ACP agent, light](additional/RailAccount-favorites-light.png)](additional/RailAccount-favorites-light.png) | [![Favorite models for Work and an ACP agent, dark](additional/RailAccount-favorites-dark.png)](additional/RailAccount-favorites-dark.png) |
| [![Kyoto file and thread links and the reached token budget, light](additional/RailGoal-budget-light.png)](additional/RailGoal-budget-light.png) | [![Kyoto file and thread links and the reached token budget, dark](additional/RailGoal-budget-dark.png)](additional/RailGoal-budget-dark.png) |

## Quit with one running thread

Claude Code 2.1.346 has one live turn against the local endpoint. A scheduled message in a second thread is waiting for its due time. The quit prompt counts the running turn once. These are mounted Linux desktop views.

| Light | Dark |
| --- | --- |
| [![Quit while the agent is working, light](additional/agent-shelf-quit-light.png)](additional/agent-shelf-quit-light.png) | [![Quit while the agent is working, dark](additional/agent-shelf-quit-dark.png)](additional/agent-shelf-quit-dark.png) |

## Session status on a phone

The first row shows an unread conversation, a request in progress in Claude Code 2.1.346 and a message scheduled for an hour later. The CLI used a local model endpoint. The second row uses controlled host updates for nested approvals, questions and background work. Both use the compact layout on Linux at 393 × 820.

| Light | Dark |
| --- | --- |
| [![Unread, running and scheduled conversations, light](additional/agent-shelf-light.png)](additional/agent-shelf-light.png) | [![Unread, running and scheduled conversations, dark](additional/agent-shelf-dark.png)](additional/agent-shelf-dark.png) |
| [![Questions from agents, background work and watches, light](additional/thread-flags-en-light.png)](additional/thread-flags-en-light.png) | [![Questions from agents, background work and watches, dark](additional/thread-flags-en-dark.png)](additional/thread-flags-en-dark.png) |

## Project import in the compact client

I used the project button on the Threads page at 376 × 812 and the same host commands as on desktop. These Linux compact captures also show a transfer prompt after a resize to 320 × 568.

| Light | Dark |
| --- | --- |
| [![Mobile project picker and agent counts, light](additional/narrow-external-chooser-light.png)](additional/narrow-external-chooser-light.png) | [![Mobile project picker and agent counts, dark](additional/narrow-external-chooser-dark.png)](additional/narrow-external-chooser-dark.png) |
| [![Mobile import result, light](additional/narrow-external-result-light.png)](additional/narrow-external-result-light.png) | [![Mobile import result, dark](additional/narrow-external-result-dark.png)](additional/narrow-external-result-dark.png) |
| [![Large attachment on a narrow screen, light](additional/narrow-direct-transfer-light.png)](additional/narrow-direct-transfer-light.png) | [![Large attachment on a narrow screen, dark](additional/narrow-direct-transfer-dark.png)](additional/narrow-direct-transfer-dark.png) |
| [![Large attachment at 320 by 568, light](additional/narrow-direct-resize-light.png)](additional/narrow-direct-resize-light.png) | [![Large attachment at 320 by 568, dark](additional/narrow-direct-resize-dark.png)](additional/narrow-direct-resize-dark.png) |

## Importing external threads and sending large files

The project picker scanned two real agent histories and two test files on Linux. One file became unreadable after the scan, and the other was empty. After closing the summary I opened both conversations. The final pair shows the transfer worker requesting consent for a 2 MiB file above a 1 MiB cap. I simulated a direct route, also checked cancelling, and switched to a relay while the prompt was open to verify that consent could no longer start the upload.

| Light | Dark |
| --- | --- |
| [![Choosing a recent project with histories from several sources, light](additional/external-chooser-light.png)](additional/external-chooser-light.png) | [![Choosing a recent project with histories from several sources, dark](additional/external-chooser-dark.png)](additional/external-chooser-dark.png) |
| [![Import, skip and a file that changed after scanning, light](additional/external-result-light.png)](additional/external-result-light.png) | [![Import, skip and a file that changed after scanning, dark](additional/external-result-dark.png)](additional/external-result-dark.png) |
| [![Large attachment consent on a direct route, light](additional/direct-transfer-light.png)](additional/direct-transfer-light.png) | [![Large attachment consent on a direct route, dark](additional/direct-transfer-dark.png)](additional/direct-transfer-dark.png) |

## Narrow windows and independent drawers

The Linux desktop keeps the composer usable at 390 px. Widening the same window shows the plan for the first thread and a local Git diff for the second. At 1120 px Escape dismisses the right overlay and returns input there. The first conversation replays a Claude Code 2.1.346 run against a controlled endpoint. The second uses a sample itinerary and a temporary Git repository.

| Light | Dark |
| --- | --- |
| [![Chat and an unsent edit at 390 px, light](additional/narrow-window-chat-light.png)](additional/narrow-window-chat-light.png) | [![Chat and an unsent edit at 390 px, dark](additional/narrow-window-chat-dark.png)](additional/narrow-window-chat-dark.png) |
| [![Thread list above the same draft, light](additional/narrow-window-list-light.png)](additional/narrow-window-list-light.png) | [![Thread list above the same draft, dark](additional/narrow-window-list-dark.png)](additional/narrow-window-list-dark.png) |
| [![Plan and local changes in two threads, light](additional/two-drawers-light.png)](additional/two-drawers-light.png) | [![Plan and local changes in two threads, dark](additional/two-drawers-dark.png)](additional/two-drawers-dark.png) |
| [![Right composer after pressing Escape, light](additional/escape-drawer-light.png)](additional/escape-drawer-light.png) | [![Right composer after pressing Escape, dark](additional/escape-drawer-dark.png)](additional/escape-drawer-dark.png) |

## Claude Code tasks after a restart

Fuju on Linux replaying a local Claude Code 2.1.346 session with scripted model responses. After the restart Claude starts the ferry reservation and removes the completed tide check. Both the plan card and the expanded panel show the one remaining task.

| Light | Dark |
| --- | --- |
| [![Current step in the plan card, light](additional/claude-task-card-light.png)](additional/claude-task-card-light.png) | [![Current step in the plan card, dark](additional/claude-task-card-dark.png)](additional/claude-task-card-dark.png) |
| [![Expanded plan next to the same conversation, light](additional/claude-task-panel-light.png)](additional/claude-task-panel-light.png) | [![Expanded plan next to the same conversation, dark](additional/claude-task-panel-dark.png)](additional/claude-task-panel-dark.png) |

## Pane placement and recovery

Linux with Fuju’s native text and image backends. The first three views use two independent hosts connected over iroh on loopback, both with a thread named `review` internally. The last view uses a local host with six active children, one archived child and one settled child. The conversations are examples.

| Light | Dark |
| --- | --- |
| [![Drop preview between paired machines, light](additional/drop-beside-light.png)](additional/drop-beside-light.png) | [![Drop preview between paired machines, dark](additional/drop-beside-dark.png)](additional/drop-beside-dark.png) |
| [![Two hosts, identical thread IDs and separate drafts, light](additional/two-hosts-light.png)](additional/two-hosts-light.png) | [![Two hosts, identical thread IDs and separate drafts, dark](additional/two-hosts-dark.png)](additional/two-hosts-dark.png) |
| [![Both conversations after narrowing and restoring the window, light](additional/restored-hosts-light.png)](additional/restored-hosts-light.png) | [![Both conversations after narrowing and restoring the window, dark](additional/restored-hosts-dark.png)](additional/restored-hosts-dark.png) |
| [![Lead and the five most recent active subagents, light](additional/spread-agents-light.png)](additional/spread-agents-light.png) | [![Lead and the five most recent active subagents, dark](additional/spread-agents-dark.png)](additional/spread-agents-dark.png) |

## Android

On the [API 35 emulator](https://github.com/jiayuqi7813/tcode/actions/runs/49712234706/job/153135308050), the Files and Photos pickers each uploaded on the first attempt. I checked both files on the paired Linux host against their originals (8,982 and 1,500,650 bytes).

[Android emulator, API 35](https://github.com/jiayuqi7813/tcode/actions/runs/49679201038/job/153023645858). The malformed link tests rejection. A fresh invitation then connects over iroh. In a thread with 24 earlier messages I opened Capture more from the system screenshot menu. Tcode delivered 15 tiles. The foreground and returned images have the same SHA-256. System Back then returned to the thread list.

| Android start · 320 × 640 | Android pair · 320 × 640 |
| --- | --- |
| [![Android start](additional/android-start.png)](additional/android-start.png) | [![Android pair](additional/android-pair.png)](additional/android-pair.png) |

| Android connected · 320 × 640 | Android history · 320 × 640 |
| --- | --- |
| [![Android connected](additional/android-connected.png)](additional/android-connected.png) | [![Android history](additional/android-history.png)](additional/android-history.png) |

| Android foreground · 320 × 640 | Android back · 320 × 640 |
| --- | --- |
| [![Android foreground](additional/android-foreground.png)](additional/android-foreground.png) | [![Android back](additional/android-back.png)](additional/android-back.png) |

| Android system long screenshot editor | Same reading position on returning |
| --- | --- |
| [![Android system long screenshot editor](additional/android-long.png)](additional/android-long.png) | [![Same reading position on returning](additional/android-returned.png)](additional/android-returned.png) |

| Android document picker | Document in the draft |
| --- | --- |
| [![Android document picker](additional/android-document.png)](additional/android-document.png) | [![Document in the draft](additional/android-file-attached.png)](additional/android-file-attached.png) |

| Android photo picker | Both files in the draft |
| --- | --- |
| [![Android photo picker](additional/android-photos.png)](additional/android-photos.png) | [![Both files in the draft](additional/android-photos-attached.png)](additional/android-photos-attached.png) |

## iOS

On an [iPhone 17 simulator running iOS 27.2](https://github.com/Tryanks/tcode/actions/runs/49718299945/job/153157009699), the driver opened and dismissed Files and Photos five times each. It used the system Paste control, verified the one new image on the paired host at 1,024 × 1,024 and compared 15,355 pixels. [Both picker and paste checks](../fuju/verification/regressions.md#pasting-an-image-on-ios) passed on two independent runners. The final two screenshots show the incomplete link `tcode://pair?v=1` reaching Add a machine with the app already running and after termination. The error below the field is expected for that link.

[iOS Simulator, Xcode 27](https://github.com/jiayuqi7813/tcode/actions/runs/49679201038/job/153025781035). Opening the link on a running simulator brings up the system confirmation. Pairing uses a separate launch with a fresh invitation. The connected view, selected thread and foreground history come from a separate host.

| iOS start · 1206 × 2622 | iOS pair · 1206 × 2622 |
| --- | --- |
| [![iOS start](additional/ios-start.png)](additional/ios-start.png) | [![iOS pair](additional/ios-pair.png)](additional/ios-pair.png) |

| iOS system open · 1206 × 2622 | iOS connected · 1206 × 2622 |
| --- | --- |
| [![iOS system open](additional/ios-system-open.png)](additional/ios-system-open.png) | [![iOS connected](additional/ios-connected.png)](additional/ios-connected.png) |

| iOS history · 1206 × 2622 | iOS foreground · 1206 × 2622 |
| --- | --- |
| [![iOS history](additional/ios-history.png)](additional/ios-history.png) | [![iOS foreground](additional/ios-foreground.png)](additional/ios-foreground.png) |

| iPhone Files picker | iPhone Photos picker |
| --- | --- |
| [![iPhone Files picker](additional/ios-document.png)](additional/ios-document.png) | [![iPhone Photos picker](additional/ios-photos.png)](additional/ios-photos.png) |

| System Paste control | Image attached |
| --- | --- |
| [![System Paste control](additional/ios-paste-control.png)](additional/ios-paste-control.png) | [![Image attached](additional/ios-pasted.png)](additional/ios-pasted.png) |

| Link opened while running | Link opened after termination |
| --- | --- |
| [![Link opened while running](additional/ios-warm-link.png)](additional/ios-warm-link.png) | [![Link opened after termination](additional/ios-cold-link.png)](additional/ios-cold-link.png) |

## Review and merge

The Chromium client connected to disposable repositories on a local Gitea server. Review, labels and merge operated on fixture PRs there. The merge confirmation and completed view are from a fresh repository after the dialog lifetime fix.

| Local review note · 1200 × 800 | Local approval · 1200 × 800 |
| --- | --- |
| [![Local review note](additional/local-review-note.png)](additional/local-review-note.png) | [![Local approval](additional/local-approval.png)](additional/local-approval.png) |

| Local approved · 1200 × 800 | Labels applied · 1200 × 800 |
| --- | --- |
| [![Local approved](additional/local-approved.png)](additional/local-approved.png) | [![Labels applied](additional/labels-applied.png)](additional/labels-applied.png) |

| Merge confirm · 1200 × 800 | Merge success · 1200 × 800 |
| --- | --- |
| [![Merge confirm](additional/merge-confirm.png)](additional/merge-confirm.png) | [![Merge success](additional/merge-success.png)](additional/merge-success.png) |

## Claude Code

The real CLI supplied the catalog. A small local marketplace supplied the test plugin. Checks against the CLI verified installation, disable, enable and removal in the isolated account.

| Plugin browser · 1200 × 844 | Plugin last · 1200 × 844 |
| --- | --- |
| [![Plugin browser](additional/plugin-browser.png)](additional/plugin-browser.png) | [![Plugin last](additional/plugin-last.png)](additional/plugin-last.png) |

| Plugin install · 1200 × 844 | Plugin installed · 1200 × 844 |
| --- | --- |
| [![Plugin install](additional/plugin-install.png)](additional/plugin-install.png) | [![Plugin installed](additional/plugin-installed.png)](additional/plugin-installed.png) |

The [same install dialog at 376 × 844](additional/plugin-install-narrow.png) shows how the scope, command and account wrap in a narrow browser. Cancelling left the package uninstalled.

| Tag confirmed disabled · 1200 × 844 | Tag enabled · 1200 × 844 |
| --- | --- |
| [![Tag confirmed disabled](additional/tag-confirmed-disabled.png)](additional/tag-confirmed-disabled.png) | [![Tag enabled](additional/tag-enabled.png)](additional/tag-enabled.png) |

| Tag removed · 1200 × 844 |
| --- |
| [![Tag removed](additional/tag-removed.png)](additional/tag-removed.png) |

## Grok and other providers

The application loaded provider status and requested approval before the Grok CLI installed a local plugin. A pending choice survived leaving the catalog. Decline and Cancel both left the selected plugin uninstalled and produced identical stopped views.

| Live harnesses · 1200 × 844 | Grok waiting · 1200 × 844 |
| --- | --- |
| [![Live harnesses](additional/live-harnesses.png)](additional/live-harnesses.png) | [![Grok waiting](additional/grok-waiting.png)](additional/grok-waiting.png) |

| Grok pending list · 1200 × 844 | Grok accepted · 1200 × 844 |
| --- | --- |
| [![Grok pending list](additional/grok-pending-list.png)](additional/grok-pending-list.png) | [![Grok accepted](additional/grok-accepted.png)](additional/grok-accepted.png) |

| Grok stopped · 1200 × 844 | Grok cancelled · 1200 × 844 |
| --- | --- |
| [![Grok stopped](additional/grok-stopped.png)](additional/grok-stopped.png) | [![Grok cancelled](additional/grok-cancelled.png)](additional/grok-cancelled.png) |

## Touch gestures in the thread list

Chromium on Linux, 390 × 844, with touch input and a signed-in browser profile. The host starts with two active threads and one settled thread. Swiping the pinned thread moves it into the settled list. Undo puts the pin back. Cancelling the next swipe leaves it in place. Swiping the other settled thread reopens it. The action labels were captured while the finger was down.

| Step | Light | Dark |
| --- | --- | --- |
| Reveal Settle | [![Reveal Settle, light](additional/swipe-settle-light.png)](additional/swipe-settle-light.png) | [![Reveal Settle, dark](additional/swipe-settle-dark.png)](additional/swipe-settle-dark.png) |
| Undo offered | [![Undo offered, light](additional/swipe-undo-light.png)](additional/swipe-undo-light.png) | [![Undo offered, dark](additional/swipe-undo-dark.png)](additional/swipe-undo-dark.png) |
| Original pin restored | [![Original pin restored, light](additional/swipe-restored-light.png)](additional/swipe-restored-light.png) | [![Original pin restored, dark](additional/swipe-restored-dark.png)](additional/swipe-restored-dark.png) |
| Reveal Un-settle | [![Reveal Un-settle, light](additional/swipe-reopen-light.png)](additional/swipe-reopen-light.png) | [![Reveal Un-settle, dark](additional/swipe-reopen-dark.png)](additional/swipe-reopen-dark.png) |
| Reopened thread in the active list | [![Reopened thread in the active list, light](additional/swipe-complete-light.png)](additional/swipe-complete-light.png) | [![Reopened thread in the active list, dark](additional/swipe-complete-dark.png)](additional/swipe-complete-dark.png) |

## Compact plugin controls

Native compact layout on Linux with the same CLI catalog. The first row uses 320 logical pixels.

| 320 px harness · 320 × 690 | 320 px browse · 320 × 690 |
| --- | --- |
| [![320 px harness](additional/compact320-harness.png)](additional/compact320-harness.png) | [![320 px browse](additional/compact320-browse.png)](additional/compact320-browse.png) |

| Claude harness · 390 × 844 | Compact browse · 390 × 844 |
| --- | --- |
| [![Claude harness](additional/claude-harness.png)](additional/claude-harness.png) | [![Compact browse](additional/compact-browse.png)](additional/compact-browse.png) |

## Remote machines and project shelves

Linux, Fuju.Testing. Two local Traverse responses exercise independent source status and an invalid manifest. The project view shows pinned, active and settled threads after a space rename on the host. The invitation contents stay off screen.

| Traverse sources · 1240 × 960 | Shared project · 1200 × 800 |
| --- | --- |
| [![Editable sources and diagnostics](additional/traverse-diagnostics.png)](additional/traverse-diagnostics.png) | [![Project with a shared badge and loaded settled threads](additional/shared-projects.png)](additional/shared-projects.png) |

## Moving a Git project

Linux, Fuju.Testing with two isolated profiles communicating over iroh on loopback. Studio initially refuses the transfer. After Studio enables receipt, the user chooses an ignored file and enters a folder which is already in use. Correcting the folder moves the repository, a live thread and an archived thread. The final view is on Studio. The source files stay on Notebook.

| Receipt disabled on Studio | Two branches and a dirty checkout |
| --- | --- |
| [![Transfer blocked](additional/move-blocked.png)](additional/move-blocked.png) | [![Transfer summary](additional/move-repository.png)](additional/move-repository.png) |

| Occupied path, selection retained | Transfer confirmed |
| --- | --- |
| [![Correct the target](additional/move-rejected.png)](additional/move-rejected.png) | [![Open Studio](additional/move-complete.png)](additional/move-complete.png) |

[![Original message and arrival notice on Studio](additional/move-open.png)](additional/move-open.png)

## Opening remote projects in Zed

On Debian 13 with X11, two Tcode host processes used separate test profiles and iroh over loopback. Both had a project called Field notes containing `notes/Agenda.md`. Zed 1.32.0 was already running, with an existing SSH entry and a comment in its settings. Reopening Atlas and switching to Boreal left the existing entry and exactly one alias per machine. The editor wrote different lines to the two files. A cold launch from another device profile read back the Atlas change.

The Zed download service was unreachable from the isolated editor. Both hosts had the matching [official remote server](https://github.com/zed-industries/zed/releases/tag/v1.32.0) installed in their temporary home directories. The client and remote server archives matched the published SHA-256 digests. No system SSH server was used.

| Saved on Atlas | Saved on Boreal |
| --- | --- |
| [![Agenda on Atlas](additional/zed-atlas.png)](additional/zed-atlas.png) | [![Agenda on Boreal](additional/zed-boreal.png)](additional/zed-boreal.png) |

| The notice remains visible on a new device | Read back the saved line after a cold launch |
| --- | --- |
| [![Zed channel notice in Fuju](additional/zed-notice.png)](additional/zed-notice.png) | [![Reading Agenda from the second device](additional/zed-read.png)](additional/zed-read.png) |

## Visualize through OpenCode and ACP

On Debian 13, OpenCode 2.5.1 connected to a local service that supplied a scripted model response. The native path advertised a direct tool. The ACP path used OpenCode's `execute` wrapper. Both calls reached Tcode's HTTP MCP service. Each tool response contained the title and `rendered: true`. Only the direct path emitted a named visualization in the agent stream.

These captures replay the resulting turn and tool events in isolated Fuju workspaces with a sample project name and timestamps. The ACP view retains the wrapper in the work log. There is one route chart in each view. Copy HTML returned the original source. The three stop labels follow the width of the chart when the window narrows.

| OpenCode native | OpenCode via ACP |
| --- | --- |
| [![Native tool on desktop](additional/open-code-visualize.png)](additional/open-code-visualize.png) | [![Wrapped tool on desktop](additional/acp-visualize.png)](additional/acp-visualize.png) |
| [![Native tool in a narrow window](additional/open-code-visualize-narrow.png)](additional/open-code-visualize-narrow.png) | [![Wrapped tool in a narrow window](additional/acp-visualize-narrow.png)](additional/acp-visualize-narrow.png) |

## Visualize through Grok and Codex

On Debian 13, Grok 1.0.112 used `use_tool` with nested `tool_input`. Codex 0.172.0-alpha.2 used its named MCP tool. The agents received scripted responses from a local model service and invoked the app's Visualize server. Each returned a successful receipt for Transit. Grok kept the title and HTML from the first update through completion.

The views replay the agents' turn, item and text events with a sample project and adjusted timestamps. Each shows the same three stops once. Copy HTML matched the source in each session. A separate regression test replays the older wrapped arguments alongside the server's fallback card.

| Grok | Codex |
| --- | --- |
| [![Grok and the route on desktop](additional/grok-visualize.png)](additional/grok-visualize.png) | [![Codex and the route on desktop](additional/codex-visualize.png)](additional/codex-visualize.png) |
| [![Grok in a narrow window](additional/grok-visualize-narrow.png)](additional/grok-visualize-narrow.png) | [![Codex in a narrow window](additional/codex-visualize-narrow.png)](additional/codex-visualize-narrow.png) |

## Visualize through Antigravity

On Debian 13, Antigravity 1.5.31 presented `call_mcp_tool` as an execution request. Tcode recovered `tcode_visualize/visualize` and its arguments from the agent's envelope. With a scripted local Gemini response, the live approval and final card had identical arguments. One server receipt and one chart remained. The following Fuju replays use the same sample project and timestamp treatment as the Grok and Codex captures. Copy HTML reproduced the input.

| Desktop | Narrow window |
| --- | --- |
| [![Antigravity and the route on desktop](additional/antigravity-visualize.png)](additional/antigravity-visualize.png) | [![Antigravity in a narrow window](additional/antigravity-visualize-narrow.png)](additional/antigravity-visualize-narrow.png) |
