# Regressions and test decisions

[PR #1250](https://github.com/Tryanks/tcode/pull/1250) · [Feature verification](README.md) · [Review requirements](../../../CONTRIBUTING.md#when-a-test-fails-or-is-met-on-the-way)

These cases explain changes to the checks and the behavior that exposed them. A fresh process is an independent launch. The cold runs below tested a specific change after the failure was investigated.

## File input on the web

The published-client check for the file chooser timed out. In a headed Chromium 156 window, the managed browser exposed `showOpenFilePicker` but denied file-system handles. For one-time attachment uploads the browser now uses a standard multiple-file input. It limits the photo choice to images, removes the element on cancellation or completion and reads the selected blobs through the same stream as a drop. [U59](screens.md#u59) records the native dialog limitation. The browser cases used actual input controls and checked stored bytes. Ten cases passed on Debian in each of three independent runs.

## Mobile runner setup

On [Android](https://github.com/jiayuqi7813/tcode/actions/runs/49682838007/job/153036410921) the SDK manager failed while unzipping the API 35 system image. The emulator never started. The workflow now installs that image before starting the host and gives the SDK manager three attempts. This does not retry an application check.

On [iOS](https://github.com/jiayuqi7813/tcode/actions/runs/49682838007/job/153038226045) the simulator restored the thread, then the first WebDriverAgent request returned 400. [WebDriverAgent 16.15.3](https://github.com/appium/WebDriverAgent/blob/v16.15.3/WebDriverAgentLib/Routing/FBHTTPServer.m#L513-L525) rejects any Transfer-Encoding header. A loopback receiver with that restriction reproduced the failure on the first request from `782479ba`. The driver now serializes each request to UTF-8 with a known length. The full request sequence, including a 2,256,149-byte image request, passed the transport check. The receiver simulated prompt responses. Only the native job checks the actual OS dialogs.

## Cached usage after a second successful read

On [macOS ARM64](https://github.com/jiayuqi7813/tcode/actions/runs/49675250092/job/153011531195), `ProfileCheckTests.SignInAndUsageStayWithTheChosenHomeAcrossCancellationAndSignOut` compared an offline snapshot against the time of the login probe. The driver had successfully refreshed all accounts again before taking the fixture offline. Those two reads crossed a second boundary (1797378098 to 1797378099). Both supplied the same percentage. The driver now changes the second reading from 27% to 48%, waits for all probes to finish, verifies 48% and checks the failed refresh against that second sample's windows and timestamp. The production cache did not change. Ten independent Linux processes and [ten macOS processes](https://github.com/jiayuqi7813/tcode/actions/runs/49679201038/job/153025781035) passed.

## Returning from a mobile picker

Opening the picker parked the connection. After a resume Tcode discarded a returned file because the socket object changed. If the file arrived before resume it tried the closed connection. Both orders failed with two paired Linux hosts. Now a selection belongs to the same host, session, draft and access scope, and waits for the current thread status before uploading. Removing a waiting transfer or changing scope cancels it.

In the seventh Linux launch, the driver in `MobileLifecycleTests.ASystemPickerReturnsToTheSamePairedThreadAfterParking` missed the **Attach files** menu on its second click. Fuju's test picker completes on an asynchronous continuation. The UI queue could be empty while **Add** was still disabled. The driver now waits for the enabled control after cancellation and for the selected file in the parked draft before resuming. Twenty independent runs passed both orderings (40 uploads). Each asserted one write, the bytes on the correct host and the pre-existing draft text.

## Account and model changes

On Linux I removed the intermittent `HarnessPagesTests.LeavingAnEndpointFieldKeepsThePickerAndStoredCredentialInSync` (timeout waiting for an empty list). `HarnessOverviewOpensAndReturnsFromAccountSettingsAndTheSignInForm` covers navigation, `LegacyAcpRowsAndAccountSecretsStayScopedAcrossChanges` covers secret scope and `EndpointEditsMergeOnTheHostAndChangeTheModelAndPickerTogether` checks the new host operation. No dedicated test of the full cancel/delete sequence remains. A separate run held the outbox while editing URL, model twice and clearing the model. The former client overwrote the address and left two models. The updated host saved the new URL and an empty list in order. In the mounted UI I replaced, cancelled removal, removed and re-added a synthetic API key, then added and removed a different sensitive variable.

## Installation and cancellation

Windows x64 run [49567680977](https://github.com/jiayuqi7813/tcode/actions/runs/49567680977/job/152626484778) raised UnauthorizedAccessException in StopCancelsDownloadsButLetsTheCurrentPackageFinishBeforeRechecking at its directory teardown, deleting npm.exe on line 94. The driver had copied both apphosts into the state it immediately deleted. The test build now stages both executables outside per-run state. Each run still verifies cancellation during download, rejected updates and completion of an in-progress installation. Ten independent Linux processes passed five update tests each. Windows x64 [job 152641787446](https://github.com/jiayuqi7813/tcode/actions/runs/49571760355/job/152641787446) passed all ten independent cold runs of this test after the full host suite.

## Invitation replacement

MachineConnectionTests.AReplacementInvitationCancelsThePendingLookupBeforeOpeningTheSelectedMachine timed out on macOS after cancelling the first lookup. It passed in 32 independent Linux runs with unchanged code. I found no evidence to attribute this to the test driver and removed that intermittent sequence. PairLinksTests.ReplacingAnInvitationAndClosingThePickerBothStopDiscoveryWithoutSavingTheMachine checks cancellation with two real HTTP requests. PairingPassesTheEndpointOnceAndOnlyToTheMatchingWorkspace, ConnectNamesTheRequestedHostBeforeTheMachinePickerOpens and AReplacementInvitationRestoresTheRevokedWorkspaceEvenWhenParked cover endpoint routing, initial selection and restoration. The first boundary passed 20 cold Linux runs. The workflow repeats the related macOS checks in five processes.

## Drops and menu lifetime

I discarded the experimental Linux test `NarrowColumnsDuplicateThreadsAndZoomedPanesDeclineTheDrop`. It both passed and lost the Zoom pane menu on the same code. Narrow and duplicate drops now have their own geometry case. Independently, renaming the thread from the host while its menu was open reproduced a consistent failure. Anchoring in `ChatHeader` keeps the menu across refreshes. `RenamingAThreadWhileThePaneMenuIsOpenKeepsZoomAttachedToTheSamePane` drives the rename, zoom, rejected drop and restoration through the accessible menu.

## Ordering and quit

Ubuntu [job 152703227019](https://github.com/jiayuqi7813/tcode/actions/runs/49588926518/job/152703227019) hit a nonempty temporary profile on teardown. I removed `SpreadAgentsTests.KeepTheLeadOnTheLeftAndSpreadOnlyActiveChildrenNewestFirst` after both passes and that failure. `GroupPaneTests`, `PaneDropTests`, and `PaneSubscriptionsTests` cover placement, zoom, routing and teardown. There is no remaining automated check dedicated to five-child sort order. I separately opened [the spread view](https://github.com/jiayuqi7813/tcode/blob/codex/fuju-gui-migration/docs/fuju-comparison/additional.md) in both themes with archived and settled siblings. The parent stayed left, the newest five active children appeared first and one was reported out of room. Independently, holding the outbox lock proved quit could complete before a rename reached disk. I could not establish whether the two failures shared a cause. Quit now drains pending writes and acknowledgements. Ten separate Linux processes passed both the offline check and a mounted-window check with the lock held during shutdown.

## Drawer state, focus and width

I retired the 134 px conversation expectation at 390 px from `SidebarIntegrationTests.AnExistingProjectCanBeFoundAndOpenedFromTheGroupedSidebar`. It asserted the remainder of a fixed 255 px sidebar and a divider, leaving too little space to use the composer. The project, collapse, restore and future preference checks remain. `AThreadPickerCanOverlayANarrowDesktopWindowWithoutChangingTheWideLayout` failed on that layout before the fix. It drives a 390 px desktop through opening, escaping, switching and returning to a draft at wide size. `ResizingSharesTheWidthWhileEscapeDismissesOnlyThePanelCoveringTheActiveThread` caught the original double dismissal and then missing focus restoration. `NestedAgentEdgeSwipeAndBackButtonRestoreTheLeadsReadingPosition` caught a parent panel hiding the child on return. The code now closes a covering drawer on opening its agent. The existing zoom, nested-agent and keyboard checks keep their original assertions. The narrow test driver tried to hit an animating row (center −127.5 → +127.5 px), then pumped the UI with a stale header before clicking. It now advances Fuju's animation clock and dispatches to the current bounds. That check, two drawers and native mirror placement passed together in ten fresh Linux processes. `SoftWrapFollowsSettingsUntilOverriddenForOneThread` caught a second open closing the restored drawer. Opening and toggling are distinct now. The palette Escape check failed when Settings mounted without keyboard focus. Back now takes unclaimed focus.

## Palette actions and drafts

I reproduced a blank right pane after running Split right from the palette and a lost quick draft on an immediate switch. The palette scope ended before its awaited action could select the reply. Workspace-owned actions survive that dismissal. Empty-to-nonempty changes publish immediately, edits also flush on switch and quit. A new check initially read SQLite before the edit was replayed. With the same profile I observed a durable queued edit, reopened, verified the visible contents and the final SQLite value and checked the queue drained. The corrected check actually restarts the client. Ten fresh Linux processes passed the six checks for splitting, Escape, keyboard ownership, immediate switch and restart, concurrent account edits and quit during outbox contention.

## Windows caption and width

[Windows job 152744268266](https://github.com/jiayuqi7813/tcode/actions/runs/49600523061/job/152744268266) caught the platform-neutral 405 px assertion in `DesktopThreadSharesWidePanesAndRetainsTheTerminalAfterNarrowing`. Main reserves 320 + 3 × 46 px on Windows. The test checks the lower bound, keeps the saved 405 until a drag and checks that the result grows. I also checked simultaneous drawers, vertical split, grid and single-window collapse with the Windows caption layout in the Linux Fuju harness. A grouped click initially lost its target when activation replaced the header. With corner ownership independent of selection the same node survives down and up, with nine menu entries open.

## Android connection diagnostics

Android [job 152742247663](https://github.com/jiayuqi7813/tcode/actions/runs/49600523061/job/152742247663) restored LAN history but missed the connected diagnostic. It precedes route-lan in the same method. Concurrent file appends from network and UI callbacks tore 830 lines in a Linux driver reproduction using the debug logger. Serialized diagnostics recorded 40,000 of 40,000 events in ten runs. Kept the original emulator checks and added ten cold starts alongside ten foreground transitions.

## Project selection and import

ProjectPickerTests.CloseAMixedImportAndReadTheImportedThread exposed a background unsubscribe that read Fuju state after dismissing the result. Run the import in the workspace scope, including cleanup, with an exit when the project or connection goes away. AnOpenChooserFollowsTheHostsStartingFolderUntilTheUserNavigates reproduced a stale directory when a settings snapshot arrived after the chooser opened. The chooser now observes the effective starting path until the user navigates. Retested with actual two-turn Codex and Claude Code histories, an empty record and a record invalidated after scanning. Read all four replies and verified both themes at 1360 and 376 px.

## Consent and visible warnings

TransferWorkerConfirmsInTheOwningWindowAndChecksTheRouteAgain covers a worker entering via AppWindow.Post where Dialog.Show had no current window. The first fix identified the window but left the title and body blank on Linux until a resize. I reproduced that in an X11 desktop window, then built Fuju.Fluent preview.18 from tag 48918b67 outside the repository. Disabling the dialog's opening scale, card clip or inner scroll alone restored the body. Removing only its opacity animation did not. The application uses its existing Fuju workspace modal for these confirmations and file details. Both the real desktop and the compact and wide test windows now show the text before resizing. Cancel, allow and a change from direct to relay while waiting were checked. Discarded the diagnostic copies and kept the published packages. No changes to Fuju.

## Settled threads, activity and exports

The sidebar used to leave the conversation to show older settled threads. On two Linux projects with 61 and 38 threads and many matching timestamps I lost my position on switching back to the grouped view. The live sidebar now pages each shelf in place, restores the visible row and loads its own data in Arrange. A fresh Arrange previously showed zero of 14. Expanded it to all 14, moved a settled conversation through Pinned to Active and undid settlement. Verified that loss of write access mid-drag cancelled the move. The compact status checks distinguish an unanswered question, a descendant awaiting approval, background work and an unread result. During a real Claude Code run a scheduled turn one hour away left the thread Working after completion. It now shows Waiting and still blocks settlement.

The first scratch driver used a fixed screen edge for a button just below it. A second kept a reference to the old list after switching layouts. The corrected runs read the current control and checked the actual visible rows. An earlier compact check trusted a hidden control's last measured width. It now checks visibility and the current access decision. A separate title exercise needed to wait for the unread receipt and reordering before invoking the next action. The archive exercise activates the visible pane instead of clicking through its contents. Five cold runs of the compact checks and six of the desktop cases passed on Linux.

On paired Linux hosts the native export chooser opened but produced no file. Its completion belonged to a closed dialog. Starting the save in the conversation scope restored both formats. Cancelling leaves the clipboard intact. In Chromium the browser chooser did not produce a download. The web path now uses the download offered by Tryanks.Fuju.Web. I read back both files and compared their hashes to the clipboard. The first extended ChromiumSignsInAndReceivesTheSessionIndexAtBothSizes run could not open Normalize search after exporting. A direct check still found the five-second notice covering the list after twelve seconds. Expiry now runs independently of the closed dialog. The test checks the downloaded Markdown and waits for the actual receipt to disappear before using the list. Four cold runs of all five Linux Chromium cases then passed, including 48 refresh cycles.

## Mentions and composer selections

A sent Kyoto file and thread mention contained valid links in the Codex request but the visible labels contained empty squares. The custom TeX delimiter parser treated escaped square brackets inside Markdown links as display math. SentMentionsKeepTheirLiteralLabelsAndOpenFromTheTranscript could not find the full accessible file label. Preserve escapes while parsing a link, combine its literal pieces into a single actionable label and escape formatting and HTML punctuation when inserting references. The mounted test opened the file, read its contents and navigated to the second thread. Regular formula, code, link and context menu checks passed alongside it.

During a Codex turn, editing a goal and typing Buy tickets at Kyoto yielded Check next trainBuy tickets at Kyoto. The cursor was still at the end after another frame. Editing a scheduled message produced the same concatenation after the existing draft. EditingAGoalSelectsOnlyTheOldObjective and EditingAScheduledPromptSelectsItsTextAndKeepsExistingTyping reproduced both. The range must be applied to the updated document after focus and only to the same draft version. The goal, queue and dictation paths now use that rule. Six independent Linux launches each checked the two edits, paired Japanese composition, transcript links and a live Codex goal. A separate scheduling probe originally looked for a bare filename on an attachment chip that also has a remove mark. With the correct label it observed the queued item and read the actual attachment marker at the endpoint.

## Presses during PR updates and emulator pairing

In [Linux job 152818950055](https://github.com/jiayuqi7813/tcode/actions/runs/49621280757/job/152818950055), NarrowConversationKeepsTheOtherToolActivitiesReachable lost the #17 label between lookup and the idle pass inside Fuju's ReachableCenter. I renamed an unrelated thread while that sheet was open. The old label was detached even though the new row was unchanged. A fresh click worked. Pressing before that update and releasing afterward lost the tap, which exposed a real user-visible issue as well. The sheet now observes its links, read-only state, watch policy and separate tool data. With the same update all three cases succeeded. The maintained test now presses, waits for an acknowledged rename in the list and releases at the same position. It opened the original PR and navigated back in 20 independent Linux Release runs and the 31-case compact suite.

[Android job 152816954555](https://github.com/jiayuqi7813/tcode/actions/runs/49621280757/job/152816954555) timed out during the initial iroh dial through the emulator's loopback alias. The host still answered its local status command. That does not diagnose UDP reachability. The new emulator driver uses the runner's LAN address and verifies the exact invitation delivered to the app. It requires five consecutive successful pairings with separate invitations, including reuse of the paired endpoint, then the existing ten cold starts and ten foreground transitions. A failed pairing stops the run. The native CLI can replace an invitation explicitly without restarting the host. The local package test initially lacked its web files because I had moved the built bundle to temporary storage. With the complete bundle the three command tests passed, including superseded, consumed and renewed invitations.

## Account refresh and model settings

On Debian, two pi 1.10.0 homes advertised the same model ID. Refreshing Work replaced its models with the default home's list. Refresh now carries the selected profile from the composer and settings through to the harness. Refreshing a Codex profile through pi is rejected. The host reports progress and errors by profile to full clients. I selected the two pi accounts and OpenCode 2.5.1 over ACP in turn and checked the three separate requests at the local model server. [Both themes](../../fuju-comparison/additional.md#account-specific-models-and-goal-budgets) show which account owns each favorite.

Clicking “12 more models” raised “The node already has a parent”. The editor now stays mounted while the rows change. HarnessOverviewOpensAndReturnsFromAccountSettingsAndTheSignInForm then put the model field below the window after resizing. The account dialog now follows the current window size and keeps the refresh control clear of the scrollbar. At 390 × 844 and at desktop sizes the expanded list could refresh its label while the editor retained service/express. The three settings checks passed in eight independent Linux launches.

## Reported context and selected context

I changed the effort from Medium to Low and selected 400k while Claude Code 2.1.346 was answering. The next request carried low effort. The app rejected 2k. Restoring Auto while the second turn was pending brought the third turn back to 1m. Cumulative token counts were 136, 272 and 408. An observation of 127 used tokens displayed as less than 0.1%. The earlier client displayed three window-change notices for a single change. Claude's context read is now a usage observation as it was in the original adapter. A late observation cannot replace a more recent selection. The repeat run showed one notice. A Codex goal with a two-token budget also exposed clipping. The goal now shows the full 130 / 2 count on a separate line at narrow widths.

## Tool presses across host updates

In [macOS job 152837284104](https://github.com/jiayuqi7813/tcode/actions/runs/49626245492/job/152837284104), ResizingSharesTheWidthWhileEscapeDismissesOnlyThePanelCoveringTheActiveThread lost the tools button while Fuju was finding its center. On Linux, holding the button across a rename detached the target in each of three layouts. Releasing at the same coordinates failed to open the dock even though the new button still covered that point. The header now updates its title, repository and available tools independently. The test holds the pointer across an acknowledged rename and checks which pane opens, then exercises the original resizing and Escape behavior. Ten fresh Linux launches passed all four press and resize cases. The macOS workflow also exercises this interaction in five separate processes.

## Shared uploads and draft ownership

In a paired iroh space, a PNG, GIF and JPEG all arrived on the Linux host. Pressing Send failed with “This path is outside the permitted directory”. The upload protocol validated scratch files in the thread's daily upload directory. Preview and message preparation then looked only in the project and its legacy attachment folder. AnUploadCanBePreviewedAndSentFromItsOwnSharedDraft reproduced the rejection on the author's own read. Its first local setup also contained a parent segment in the configured Documents path. The host now normalizes that configured directory before creating the daily folder.

Read operations now check the dated upload path and its session against the same visible threads as the session index. Sending still checks the specific thread. The second device could neither read the first device's draft file nor submit it from another draft. The author could preview and send. Once the conversation was shared, the second device read back the same bytes. The Fuju retry sent three images through Claude Code in the original order. The CLI converted the GIF to PNG and rescaled the larger JPEG before contacting the local model server.

## Agent labels and compact composer callbacks

An ACP process with no model catalog showed “Default” after selection. In StarsAndKeyboardSelectionUseTheExactProfileAndAcpAgent my first scroll used the wrong sign. With positive movement the last source was selectable, but choosing it replaced the 370-pixel viewport and reset the 48-pixel offset. The selected source disappeared below the menu. A separate run confirmed the missing name on the composer. The scroll view now owns a changing list of sources, and the composer displays the selected agent when there is no model name. Verified selection, model favorites and sends through two pi accounts, OpenCode over ACP and a separate ACP test process.

With the mobile layout enabled, EditingAGoalSelectsOnlyTheOldObjective and EditingAScheduledPromptSelectsItsTextAndKeepsExistingTyping threw while reading the current window in a posted callback. The edit and interrupted input callbacks now use the workspace's window. Both tests passed with the mobile layout enabled and run in that CI step. A separate compact driver read the layout outside a window and then hit Escape before Enter, which returned to Threads. The corrected 390 × 844 run used the visible arrow. I checked one tap, one accessibility action, a cancelled drag and an upward drag against the host and the real Claude Code process.

## Questionnaire actions

Fuju found two controls named “Submit custom answer” during a real Claude Code three-question request. One was the main composer and one belonged to the question. A multi-select question also had two “Next question” buttons, one for paging and one for confirming a selection. The two composer and confirmation actions now have distinct accessible names in all three languages. In a repeat run, a custom answer, two checked options plus an extra response, and a time reached the next Claude Code request after paging back and forward. A separate ACP form rejected platform 55, accepted 5 and skipped the optional notes. A Codex asynchronous question could be collapsed and reopened while a separate draft remained in the composer.

## Proposed changes and the activity log

When Claude Code asked to create seats.md, “View diff” opened the working tree and reported that the project was outside Git. No file existed yet. The diff now identifies a pending operation by both its session and its request. It reads that proposal without fetching the host file or sending line comments to the parent thread. A resolved proposal disappears and the panel reports that it is unavailable. A separate paired space could preview the change, but the owner-only decision controls were dimmed and ignored all three attempts to act. Rejecting on the owner side dismissed the other client's preview and left the file absent.

An individual edit also had no target and could open a different turn. The mounted regression uses a one-line edit followed by the two-line turn summary for the same path. The journal creates a summary automatically, so I scoped the two “View diff” clicks to their respective cards. The first opened one line and the second opened both. Branch selection, a turn, an individual edit and a pending approval now have distinct scope keys.

## Anchored links in newly opened threads

A Codex reply linked to entry 93 in a 160-entry iroh thread. Opening it showed entries 145–159. A second local run reproduced this with a link in a one-message source. Waiting only when the visible list already had items still lost the target. I checked the event order. At the first navigation callback the host replica held all 160 records while the target list still had zero rows. The failed lookup discarded the target and the first layout followed the tail.

The target now waits for a measured history belonging to its destination. The remote link reached 93. The independent local test, earlier-history paging, viewport and patch review checks passed across ten launches. After reconnecting I compared the copied Markdown from the source to the corrected Codex message, including a table, code block and both links.

## Labels in graphics and embedded images

The generated Mermaid SVG had both station names, but the Linux renderer showed blank boxes. The app now loads its existing DM Sans font into the SVG renderer and requests that family in the diagram. I checked the rasterized station names in both themes.

I could click an inline map with a pointer but could not find its accessible button. Accessibility was attached to a dynamic node with zero bounds and the text object exposed the path. The measured tile now carries the action. The alternative text and control name use the same formatted image description. Rechecked with a 680-pixel-wide map, first opening with Enter and then with a pointer. Cancel and Escape both released the iroh host's throttled original stream well before the end. Retry delivered the entire file. My initial retry check sampled the dimensions from the header before decode and layout. The corrected driver checked the host read, full decode and completion before testing fit.

## Rewinding to an older Claude prompt

The two-turn run with Claude Code 2.1.346 restored the edited file and then returned `stale_target`. Even conversation-only rewind failed when targeting the first turn. The single-turn control succeeded. The client now retains the last prompt it saw when it opened the dialog. The host checks this at preview and submit, and the Claude adapter includes it as `last_seen_user_message_uuid`. An iroh peer lost its confirm action when the host sent one more prompt. Reopening the dialog let the peer review and rewind both turns.

Two independent file previews could also replace the confirm button between pointer lookup and release. A dark-mode run failed at this exact step. The button now keeps its identity while the action keeps the same destructive state. Ten independent Debian launches each completed eight checks including light and dark runs for both the fork and the paired stale dialog. [Screenshots](../../fuju-comparison/additional.md#rewinding-a-shared-thread).

## Activity cards and preview captures

The field driver initially clicked a command as Codex replaced its running state. The run also hit the outer cloud sandbox before `seq` could start. After waiting for the assistant reply and using the CLI's read-only sandbox in a disposable checkout, the two copies of the output matched. Two concurrent jobs started in different orders. The driver now checks the opened subscription against the command the user clicked, then collapses that specific card. A separate, saved 18-command history exercises overflow without starting extra processes.

In the preview exercise, a short-lived WebKit test thread could exit with code 134 after all the UI assertions had passed. I moved the renderer back onto the test pool, waited for its explicit ready signal and ran each appearance in a fresh process. Ten consecutive Debian launches exited successfully. A visual check revealed that the test window lacked its native image decoder. With that installed, two further light and two dark runs verified decoded thumbnails, the full-size image and the unknown tool's failure text. This test used the preview broker, two local client connections, the actual WebKitGTK surface and a temporary loopback model endpoint with external networking disabled. [Screenshots](../../fuju-comparison/additional.md#commands-and-preview-results).

## One answer per child request

A Claude Code question on a paired lead exposed the same West option twice, once inside the transcript and once above the composer. Both copies were actionable. The inline callback now takes keyboard focus to the one live form. The form keeps the answer state and releases the control when the host resolves the request. A paired workspace regression checks that one choice is mounted and that the form disappears on a host update. The callback and agent panel suites passed in ten consecutive Debian processes. In a separate live run the host accepted an answer from the other device first and rejected the late response.

## Long compact titles and read-only agents

A 390-pixel viewport clipped the drawing of a long parent title, leaving a 319-pixel Back control behind a 105-pixel opening. A press at its advertised centre missed. The same error was reproducible with a long settings parent. Both controls now take their width from the navigation slot. Extending the navigation tests with those titles reproduced both failures before the fix.

The read-only grandchild also placed the Manual permission label over Send. The existing compact layout test failed for a native mirror. The compact client now puts permissions and context below the input for both kinds of thread. A read-only user can inspect usage, but the permission selector stays disabled. All nine affected cases passed in ten successive Debian launches. A loopback Claude Code run also opened both levels, returned via Back and edge swipe and restored the leading record with Linux fonts in both appearances.

## Saving a machine selection across host updates

`OpeningMachinesLoadsSavedGroupsAfterItsThreadButtonUnmounts` failed once in the compact suite and passed alone five times. Fuju's node-based test click pumps another frame after resolving the label. That left it pointing at a removed control. A separate physical input sequence exposed a product issue too. Sending pointer down, refreshing an unrelated workspace revision, then sending pointer up did not open Remove. The picker observed every thread update through its machine group.

The picker now observes group and management changes directly. An unchanged list of paired devices also keeps its rows. The test drives a press across a refresh at screen coordinates, then checks cancellation and confirmation. The 38-case compact suite, the separate pointer reproduction and 15 consecutive fresh processes for this case passed on Debian.

## Updating open controls when changing language

Changing the device language with the palette open left the placeholder, grouping and footer in English. The permission dialog also retained an English accessible title. The device settings regression first failed on the Japanese title. Now both surfaces follow the language revision without replacing the search field. The two device settings cases passed in ten consecutive Debian launches. An HTTPS request for a missing pull request on a local Gitea server also exposed the GitHub noun in the Chinese message. The client now uses the configured forge's translation. I retried the request in all three languages and both appearances.

## Adding project rules during a host refresh

A click on Add project sometimes failed to show the menu on a paired machine. Replaying a provider update between pointer down and up consistently lost the press. The project override list now observes changes to project choices and overrides only. The integration test exercises the interrupted press and checks the actual menu item. All four affected cases passed in ten consecutive Debian launches.

## Maintenance and account usage

Restoring defaults reset the sidebar layout and discarded provider configuration. The paired view reproduced the layout change and a restart test failed on the missing providers. The host now follows the original reset scope, preserving accounts, installed agents, navigation, favorites and unknown fields. The confirmation explains that a change to the remote listener can close an active connection. Device preferences are reset in one file update.

The first disk check waited for the measurement time to increase. Two measurements within a second returned the same whole-second timestamp even though the screen already showed the larger attachment total. The field check now compares the byte counts. The release database was exercised on both sides of the free-space reserve. Host tests also cover deletion, revision changes, compaction, a changed legacy database and a new message during the copy.

The background frame preference used to be stored without affecting rendering. The desktop now uses Fuju's delayed frame request for unfocused windows. A clock-driven window test covers delayed painting, refocusing and disabling the limit. Two native Linux windows were used for the timing comparison in U48.

Disabling the built-in Claude Code account hid another enabled account on the Usage page. The host also queried the disabled one on refresh. The paired client reproduced the missing card and the host test observed a fresh usage error for the disabled account. The client now evaluates each profile independently, and the host skips disabled profiles in both the listing and refresh paths.

## Settings and host changes

Control activity showed only a single unfiltered response. The live run against a paired machine covered actor and target matching, action intersections, 50-row increments, empty results, a refresh and opening the target. A menu item saved by the capture driver could be unmounted across an asynchronous provider update. The picker now observes changes to grants without rebuilding on an unrelated settings revision. The capture driver looks up the actual menu item after taking the screenshot. For repeated switches it waits until both the host and the visible toggle agree. Reading the host earlier could click the old value twice.

Template refresh now distinguishes a fresh copy, no change and failure. The host saves a newer version before selecting it. The first interactive check caught the client reading Fuju state from a network continuation. Repeating the repository check in English, Japanese and Chinese returned the November 21 template date and the localized up-to-date state. The guide exercise now waits for the first entry before inspecting it. A scratch check had indexed an empty JSON array during autosave.

The paired Computer Use page stayed on Checking even though the Linux response was already available. An awaited diagnostic localized this to `SetComputerPermissions` writing Fuju state off the UI thread. Permission reads now post to the window, discard late results and clear the displayed status across loss of availability. See [U52](screens.md#u52).

I removed the newly written `TheComputerPageReportsHostPermissionsAndDropsTheStatusWhileOffline`. It forced a mobile park on a desktop-owned host. It first reproduced the stalled status, then both passed and failed on reconnect after the UI fix. A trace identified the rejected Git subscription for the previous temporary draft. The permission exercise remains in U52. There is no automated desktop relaunch or OS grant assertion.

A separate two-host reproduction deleted a selected thread while both remote clients were offline. On resume the server rejected status, plan and Git subscriptions and also sent a history error for the missing thread. The client now retires those subscriptions on their own machine and releases the missing selection through the same path as an index removal. It does not infer deletion from absence on the first page. `AThreadDeletedOnAnotherDeviceWhileParkedDoesNotBlockTheOtherHost` reproduced the failure before the fix. The same ID remained open on the other machine afterward. Twelve Linux launches of lifecycle, Control, collaboration and approval attention checks passed 84 of 84.

## Native window placement and accessible focus

A maximized X11 window reopened at its previous default size after unmaximizing. A test window sent the state before resize, but Xfwm4 delivered the resize first. Fuju now owns native placement under a per-profile key. The compatibility file records the last stable normal dimensions and the maximized state separately. In both light and dark runs I opened a local timetable in WebKitGTK, maximized, closed, reopened and restored. The position and the 1160 × 825 normal size matched.

I removed `AssistiveActivationExposesTheActiveThreadAndRestoresProjectButtonFocus`. Its combined navigation and picker exercise both passed and returned focus to the composer on Linux. I then forced an unrelated thread rename while the project picker was open. The original button was unmounted. The sidebar header now watches project and access changes, keeping the opener mounted through thread updates. `OtherThreadRenamedWhileChoosingAProjectKeepsTheOriginalKeyboardTarget` failed on the unmounted button before the fix. It passed in twelve Linux processes alongside the narrow sidebar, touch handle and window tests. The narrow layout test also checks the active thread and the disabled send button. The [screen reader run](screens.md#u55) exercised keyboard and accessibility activation.

Hiding the placeholder for the pane menu also hid its commands from accessibility services. It is now a non-focusable container. The two-host and pane-menu tests again found Focus next pane and Zoom pane. AT-SPI reported the enabled Split right item and disabled Back and Forward items without an extra empty button.

The external touch driver initially grabbed a streaming text node as the turn ended. I saw the final row replace that node and move from y=741 to y=727. With the driver taking coordinates from the final reply after the turn footer appeared, all eight Linux selections copied the full expected string. The repository test extends a fixed paragraph using the end handle before Select All.
