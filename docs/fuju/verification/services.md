# Files, Git and reviews

[Original behavior and acceptance steps](../services-map.md) · [Environments and status definitions](README.md) · [Gallery](../../fuju-comparison/README.md)

### G01

**Live exercise** · Directory browsing expands the host home, normalizes absolute paths and returns the parent and sorted folders including directory links.

G01–G02 · HostFilesTests.BrowsingSortsHostFoldersAndKeepsTheParentOfAFolderLink and LegacyAbsoluteFoldersAreNormalizedOnlyForLocalOperations used a real symlink, parent traversal, absolute path normalization and rejection of relative paths.

**Limits** · Project creation and daily scratch rollover use SessionModule. No second machine.

Implementation · [HostFiles.cs](../../../src/Host/SourceControl/HostFiles.cs)

Checks · [HostFilesTests.cs](../../../tests/Host/SourceControl/HostFilesTests.cs)

### G02

**Live exercise** · Project creation and scratch space accept a single folder name and use the host's Documents/Tcode directory for dated scratch folders.

OpenProjectDraftRestoreAndScratchUseTheirOwnRoots opened a project, restored a draft and verified the scratch working directory against the configured root.

**Limits** · No two-day rollover or second machine in this check.

Implementation · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs)

Checks · [SessionCommandTests.cs](../../../tests/Host/Sessions/SessionCommandTests.cs)

### G03

**Live exercise** · Workspace listings include tracked files, unignored new files and parent directories. The non-Git walk skips build caches and reports unreadable entries and truncation.

G03 · GitActionsTests.WorkspaceAndCheckoutRespectIgnoreFilesAndUntrackedWork and WorkspaceStatusTests.APlainWorkspaceReportsUnreadableSubdirectoriesAndBoundsEntries exercised Git tracked and ignored paths, a plain folder, unreadable Unix directory and more than 8,000 entries.

**Limits** · Windows ACL behavior untested.

Implementation · [WorkspaceListing.cs](../../../src/Host/SourceControl/WorkspaceListing.cs) · [GitStatus.cs](../../../src/Host/SourceControl/GitStatus.cs)

Checks · [GitActionsTests.cs](../../../tests/Host/SourceControl/GitActionsTests.cs) · [WorkspaceStatusTests.cs](../../../tests/Host/SourceControl/WorkspaceStatusTests.cs)

### G04

**Live exercise** · Project configuration reads `iconPath` from `tcode.json` and falls back to `t3.json` only when the primary file is absent.

G04–G05 · HostFilesTests.ProjectIconFollowsThePrimaryConfigurationAndExplicitOverride, IconAntialiasingKeepsColorAtTransparentEdges and directory browsing covered legacy t3.json, primary tcode.json, malformed input, overrides, folders before pictures and PNG alpha at six sizes.

**Limits** · SessionModule owns setting, persisting and clearing project overrides from the UI.

Implementation · [HostFiles.cs](../../../src/Host/SourceControl/HostFiles.cs) · [ImagePreviews.cs](../../../src/Host/SourceControl/ImagePreviews.cs)

Checks · [HostFilesTests.cs](../../../tests/Host/SourceControl/HostFilesTests.cs)

### G05

**Live exercise** · Icon browsing and overrides return folders before supported images, scale thumbnails and prefer a manually chosen PNG over the configured icon.

G04–G05 · HostFilesTests.ProjectIconFollowsThePrimaryConfigurationAndExplicitOverride, IconAntialiasingKeepsColorAtTransparentEdges and directory browsing covered legacy t3.json, primary tcode.json, malformed input, overrides, folders before pictures and PNG alpha at six sizes.

**Limits** · SessionModule owns setting, persisting and clearing project overrides from the UI.

Implementation · [HostFiles.cs](../../../src/Host/SourceControl/HostFiles.cs) · [ImagePreviews.cs](../../../src/Host/SourceControl/ImagePreviews.cs)

Checks · [HostFilesTests.cs](../../../tests/Host/SourceControl/HostFilesTests.cs)

### G06

**Controlled case** · File and attachment reads and writes apply preview, byte and attachment limits and path permissions.

G06–G07 · SharedClientCanOnlyReadItsWorkspaceAndManageItsOwnAttachments and UploadsAreThreadOwnedOffsetCheckedAndRemovedWithTheirThread used scoped HostPeer, view-only rejection, file limits, symlink isolation, duplicate uploads, offsets, wrong-thread writes, discard and thread cleanup.

**Limits** · End-to-end paired-device access belongs to RemoteModule.

Implementation · [WorkspaceAccess.cs](../../../src/Host/SourceControl/WorkspaceAccess.cs) · [HostFiles.cs](../../../src/Host/SourceControl/HostFiles.cs)

Checks · [HostFilesTests.cs](../../../tests/Host/SourceControl/HostFilesTests.cs)

### G07

**Controlled case** · Chunked uploads reserve unique paths owned by a thread, enforce offsets and allow discard and thread cleanup.

G06–G07 · SharedClientCanOnlyReadItsWorkspaceAndManageItsOwnAttachments and UploadsAreThreadOwnedOffsetCheckedAndRemovedWithTheirThread used scoped HostPeer, view-only rejection, file limits, symlink isolation, duplicate uploads, offsets, wrong-thread writes, discard and thread cleanup.

**Limits** · End-to-end paired-device access belongs to RemoteModule.

Implementation · [WorkspaceAccess.cs](../../../src/Host/SourceControl/WorkspaceAccess.cs) · [HostFiles.cs](../../../src/Host/SourceControl/HostFiles.cs)

Checks · [HostFilesTests.cs](../../../tests/Host/SourceControl/HostFilesTests.cs)

### G08

**Live exercise** · Item images support originals and previews by index. Preview caching accounts for dimensions, orientation and source changes and preserves transparency.

G08 · ItemPreviewsRotateExifAndReuseCachedCoverDimensions and PreviewKeepsSourceRatioTransparencyAndInvalidatesOnReplacement checked JPEG EXIF, PNG transparency, dimensions, fit and cover modes, changed files, concurrent cache generation and reuse.

**Limits** · HistoryModule owns event image index selection and streaming originals.

Implementation · [ImagePreviews.cs](../../../src/Host/SourceControl/ImagePreviews.cs)

Checks · [HostFilesTests.cs](../../../tests/Host/SourceControl/HostFilesTests.cs)

### G09

**Live exercise** · Status distinguishes no repository from Git errors and reports the branch, upstream, staged, unstaged and new files with change counts. Refreshes track the current request.

G09–G11 · WorkspaceStatusTests.StatusSeparatesNoRepoUnbornDetachedAndDamagedIndex, PublishesPushesFastForwardsAndRefusesAnUnrelatedLocalCommit and GitActionsTests.WorkspaceAndCheckoutRespectIgnoreFilesAndUntrackedWork used real Git status, branch loads, dirty checkout refusal, switch, detached and divergent tips, and a damaged disposable index.

**Limits** · Quick-action menu and local-mode presentation are client checks. No deterministic delayed-response injection.

Implementation · [GitStatus.cs](../../../src/Host/SourceControl/GitStatus.cs) · [GitActions.cs](../../../src/Host/SourceControl/GitActions.cs)

Checks · [WorkspaceStatusTests.cs](../../../tests/Host/SourceControl/WorkspaceStatusTests.cs) · [GitActionsTests.cs](../../../tests/Host/SourceControl/GitActionsTests.cs)

### G10

**Build or source** · Quick actions, menus and explanations follow busy, detached, unborn, dirty, published, ahead, behind and diverged states. Local controls omit remote operations.

G09–G11 · WorkspaceStatusTests.StatusSeparatesNoRepoUnbornDetachedAndDamagedIndex, PublishesPushesFastForwardsAndRefusesAnUnrelatedLocalCommit and GitActionsTests.WorkspaceAndCheckoutRespectIgnoreFilesAndUntrackedWork used real Git status, branch loads, dirty checkout refusal, switch, detached and divergent tips, and a damaged disposable index.

**Limits** · Quick-action menu and local-mode presentation are client checks. No deterministic delayed-response injection.

Implementation · [GitStatus.cs](../../../src/Host/SourceControl/GitStatus.cs) · [GitActions.cs](../../../src/Host/SourceControl/GitActions.cs)

Checks · [WorkspaceStatusTests.cs](../../../tests/Host/SourceControl/WorkspaceStatusTests.cs) · [GitActionsTests.cs](../../../tests/Host/SourceControl/GitActionsTests.cs)

### G11

**Live exercise** · Branch listing and checkout require a clean tree to switch branches.

G09–G11 · WorkspaceStatusTests.StatusSeparatesNoRepoUnbornDetachedAndDamagedIndex, PublishesPushesFastForwardsAndRefusesAnUnrelatedLocalCommit and GitActionsTests.WorkspaceAndCheckoutRespectIgnoreFilesAndUntrackedWork used real Git status, branch loads, dirty checkout refusal, switch, detached and divergent tips, and a damaged disposable index.

**Limits** · Quick-action menu and local-mode presentation are client checks. No deterministic delayed-response injection.

Implementation · [GitStatus.cs](../../../src/Host/SourceControl/GitStatus.cs) · [GitActions.cs](../../../src/Host/SourceControl/GitActions.cs)

Checks · [WorkspaceStatusTests.cs](../../../tests/Host/SourceControl/WorkspaceStatusTests.cs) · [GitActionsTests.cs](../../../tests/Host/SourceControl/GitActionsTests.cs)

### G12

**Live exercise** · Commit selection distinguishes all files, some files and none. Selected paths use literal repository-relative names.

G12–G15 · GitSelectionTests and GitActionsTests ran selection from nested cwd with Unicode and brackets, staged and unstaged unrelated changes, bounded UTF-8 prompts, empty selection, explicitly added ignored files, unresolved conflict refusal, simultaneous writes, a failed offline commit and safe retry, stale tip refusal and Control access. WorkspaceStatusTests ran two real checkouts and a bare remote through publish, fast-forward pull, push and blocked divergent pull.

**Limits** · Real Claude generation, blank model output, editing and feature-branch suggestions need provider or UI checks.

Implementation · [GitActions.cs](../../../src/Host/SourceControl/GitActions.cs) · [ControlGit.cs](../../../src/Host/SourceControl/ControlGit.cs)

Checks · [GitSelectionTests.cs](../../../tests/Host/SourceControl/GitSelectionTests.cs) · [GitActionsTests.cs](../../../tests/Host/SourceControl/GitActionsTests.cs) · [WorkspaceStatusTests.cs](../../../tests/Host/SourceControl/WorkspaceStatusTests.cs)

### G13

**Live exercise** · Message generation uses the configured Claude binary with selected changes and a bounded patch. The dialog supports regeneration, editing and a subject-derived feature branch on the default branch.

G12–G15 · GitSelectionTests and GitActionsTests ran selection from nested cwd with Unicode and brackets, staged and unstaged unrelated changes, bounded UTF-8 prompts, empty selection, explicitly added ignored files, unresolved conflict refusal, simultaneous writes, a failed offline commit and safe retry, stale tip refusal and Control access. WorkspaceStatusTests ran two real checkouts and a bare remote through publish, fast-forward pull, push and blocked divergent pull.

**Limits** · Real Claude generation, blank model output, editing and feature-branch suggestions need provider or UI checks.

Implementation · [GitActions.cs](../../../src/Host/SourceControl/GitActions.cs) · [ControlGit.cs](../../../src/Host/SourceControl/ControlGit.cs)

Checks · [GitSelectionTests.cs](../../../tests/Host/SourceControl/GitSelectionTests.cs) · [GitActionsTests.cs](../../../tests/Host/SourceControl/GitActionsTests.cs) · [WorkspaceStatusTests.cs](../../../tests/Host/SourceControl/WorkspaceStatusTests.cs)

### G14

**Live exercise** · Repository operations initialize, commit, commit and push, publish to origin with tracking, push and pull by fast-forward only.

G12–G15 · GitSelectionTests and GitActionsTests ran selection from nested cwd with Unicode and brackets, staged and unstaged unrelated changes, bounded UTF-8 prompts, empty selection, explicitly added ignored files, unresolved conflict refusal, simultaneous writes, a failed offline commit and safe retry, stale tip refusal and Control access. WorkspaceStatusTests ran two real checkouts and a bare remote through publish, fast-forward pull, push and blocked divergent pull.

**Limits** · Real Claude generation, blank model output, editing and feature-branch suggestions need provider or UI checks.

Implementation · [GitActions.cs](../../../src/Host/SourceControl/GitActions.cs) · [ControlGit.cs](../../../src/Host/SourceControl/ControlGit.cs)

Checks · [GitSelectionTests.cs](../../../tests/Host/SourceControl/GitSelectionTests.cs) · [GitActionsTests.cs](../../../tests/Host/SourceControl/GitActionsTests.cs) · [WorkspaceStatusTests.cs](../../../tests/Host/SourceControl/WorkspaceStatusTests.cs)

### G15

**Live exercise** · Action progress and retries serialize actions per thread, report detailed failures, refresh status and retain the original request.

G12–G15 · GitSelectionTests and GitActionsTests ran selection from nested cwd with Unicode and brackets, staged and unstaged unrelated changes, bounded UTF-8 prompts, empty selection, explicitly added ignored files, unresolved conflict refusal, simultaneous writes, a failed offline commit and safe retry, stale tip refusal and Control access. WorkspaceStatusTests ran two real checkouts and a bare remote through publish, fast-forward pull, push and blocked divergent pull.

**Limits** · Real Claude generation, blank model output, editing and feature-branch suggestions need provider or UI checks.

Implementation · [GitActions.cs](../../../src/Host/SourceControl/GitActions.cs) · [ControlGit.cs](../../../src/Host/SourceControl/ControlGit.cs)

Checks · [GitSelectionTests.cs](../../../tests/Host/SourceControl/GitSelectionTests.cs) · [GitActionsTests.cs](../../../tests/Host/SourceControl/GitActionsTests.cs) · [WorkspaceStatusTests.cs](../../../tests/Host/SourceControl/WorkspaceStatusTests.cs)

### G16

**Live exercise** · Diff scopes include a turn, the working tree against HEAD including untracked files, and the branch against a merge base. The base defaults to origin HEAD, main, master or another branch.

G16–G19 · DiffUsesRepositoryMetadataForBinaryAndRenamedFilesAndSeparateTextsForEachRevision checked working-tree versus branch content, untracked files, renames, binary data, ignored whitespace and a 600 KiB file. TextHunksTests compared managed histograms to git diff and replayed a generated 24-file patch with git apply.

**Limits** · Client turn history rendering, wrap, split, selection, clipboard, navigation and local review comments are separate checks.

Implementation · [GitDiff.cs](../../../src/Host/SourceControl/GitDiff.cs) · [TextHunks.cs](../../../src/Host/SourceControl/TextHunks.cs)

Checks · [TextHunksTests.cs](../../../tests/Host/SourceControl/TextHunksTests.cs) · [GitActionsTests.cs](../../../tests/Host/SourceControl/GitActionsTests.cs)

### G17

**Live exercise** · File texts account for subdirectories, additions, deletions and old rename paths. Patch fallback keeps binary and oversized changes visible and shows truncation.

G16–G19 · DiffUsesRepositoryMetadataForBinaryAndRenamedFilesAndSeparateTextsForEachRevision checked working-tree versus branch content, untracked files, renames, binary data, ignored whitespace and a 600 KiB file. TextHunksTests compared managed histograms to git diff and replayed a generated 24-file patch with git apply.

**Limits** · Client turn history rendering, wrap, split, selection, clipboard, navigation and local review comments are separate checks.

Implementation · [GitDiff.cs](../../../src/Host/SourceControl/GitDiff.cs) · [TextHunks.cs](../../../src/Host/SourceControl/TextHunks.cs)

Checks · [TextHunksTests.cs](../../../tests/Host/SourceControl/TextHunksTests.cs) · [GitActionsTests.cs](../../../tests/Host/SourceControl/GitActionsTests.cs)

### G18

**Live exercise** · Unified and bare patches support context expansion, word emphasis and source preservation. View options control split layout, wrapping, ignored whitespace and invisible characters.

G16–G19 · DiffUsesRepositoryMetadataForBinaryAndRenamedFilesAndSeparateTextsForEachRevision checked working-tree versus branch content, untracked files, renames, binary data, ignored whitespace and a 600 KiB file. TextHunksTests compared managed histograms to git diff and replayed a generated 24-file patch with git apply.

**Limits** · Client turn history rendering, wrap, split, selection, clipboard, navigation and local review comments are separate checks.

Implementation · [GitDiff.cs](../../../src/Host/SourceControl/GitDiff.cs) · [TextHunks.cs](../../../src/Host/SourceControl/TextHunks.cs)

Checks · [TextHunksTests.cs](../../../tests/Host/SourceControl/TextHunksTests.cs) · [GitActionsTests.cs](../../../tests/Host/SourceControl/GitActionsTests.cs)

### G19

**Build or source** · Line selection and copying feed local review comments with side, range, excerpt, file and section. File menus resolve against the session folder.

G16–G19 · DiffUsesRepositoryMetadataForBinaryAndRenamedFilesAndSeparateTextsForEachRevision checked working-tree versus branch content, untracked files, renames, binary data, ignored whitespace and a 600 KiB file. TextHunksTests compared managed histograms to git diff and replayed a generated 24-file patch with git apply.

**Limits** · Client turn history rendering, wrap, split, selection, clipboard, navigation and local review comments are separate checks.

Implementation · [GitDiff.cs](../../../src/Host/SourceControl/GitDiff.cs) · [TextHunks.cs](../../../src/Host/SourceControl/TextHunks.cs)

Checks · [TextHunksTests.cs](../../../tests/Host/SourceControl/TextHunksTests.cs) · [GitActionsTests.cs](../../../tests/Host/SourceControl/GitActionsTests.cs)

### G20

**Build or source** · First send prepares a draft's selected base before delivery, preserves text, attachments and author, and reports provisioning errors.

G20–G23 · WorktreeTests.DraftStartsOnItsSelectedBaseAndSeedsOnlyMatchingIgnoredFiles, NativeCheckoutIsReusedAndOnlyAnUnsharedOwnerCanRemoveIt, ASubfolderProjectOnlyAcceptsTheCorrespondingPrefixOfAnotherCheckout and StaleRegistrationsRecoverAndMovedRootsAreRepaired ran real Git registrations, selected base, ignored seeds, exclusions, symlinks, collision handling, native requests and ownership.

**Limits** · First-turn provider delivery and persistence of author and attachments belong to lifecycle and provider integration.

Implementation · [GitWorktrees.cs](../../../src/Host/SourceControl/GitWorktrees.cs) · [WorktreeSeeds.cs](../../../src/Host/SourceControl/WorktreeSeeds.cs)

Checks · [WorktreeTests.cs](../../../tests/Host/SourceControl/WorktreeTests.cs)

### G21

**Live exercise** · Provisioning groups paths by repository and uses the selected base or HEAD. Collision handling recovers stale registrations and picks an available branch.

G20–G23 · WorktreeTests.DraftStartsOnItsSelectedBaseAndSeedsOnlyMatchingIgnoredFiles, NativeCheckoutIsReusedAndOnlyAnUnsharedOwnerCanRemoveIt, ASubfolderProjectOnlyAcceptsTheCorrespondingPrefixOfAnotherCheckout and StaleRegistrationsRecoverAndMovedRootsAreRepaired ran real Git registrations, selected base, ignored seeds, exclusions, symlinks, collision handling, native requests and ownership.

**Limits** · First-turn provider delivery and persistence of author and attachments belong to lifecycle and provider integration.

Implementation · [GitWorktrees.cs](../../../src/Host/SourceControl/GitWorktrees.cs) · [WorktreeSeeds.cs](../../../src/Host/SourceControl/WorktreeSeeds.cs)

Checks · [WorktreeTests.cs](../../../tests/Host/SourceControl/WorktreeTests.cs)

### G22

**Live exercise** · Worktree seeds match ignored files against `.worktreeinclude`. Copying counts successes, skips links and existing destinations and reports skipped patterns and paths.

G20–G23 · WorktreeTests.DraftStartsOnItsSelectedBaseAndSeedsOnlyMatchingIgnoredFiles, NativeCheckoutIsReusedAndOnlyAnUnsharedOwnerCanRemoveIt, ASubfolderProjectOnlyAcceptsTheCorrespondingPrefixOfAnotherCheckout and StaleRegistrationsRecoverAndMovedRootsAreRepaired ran real Git registrations, selected base, ignored seeds, exclusions, symlinks, collision handling, native requests and ownership.

**Limits** · First-turn provider delivery and persistence of author and attachments belong to lifecycle and provider integration.

Implementation · [GitWorktrees.cs](../../../src/Host/SourceControl/GitWorktrees.cs) · [WorktreeSeeds.cs](../../../src/Host/SourceControl/WorktreeSeeds.cs)

Checks · [WorktreeTests.cs](../../../tests/Host/SourceControl/WorktreeTests.cs)

### G23

**Live exercise** · Harness requests create, reuse and remove thread-owned checkouts. Native moves retain other owned paths and refresh the branch.

G20–G23 · WorktreeTests.DraftStartsOnItsSelectedBaseAndSeedsOnlyMatchingIgnoredFiles, NativeCheckoutIsReusedAndOnlyAnUnsharedOwnerCanRemoveIt, ASubfolderProjectOnlyAcceptsTheCorrespondingPrefixOfAnotherCheckout and StaleRegistrationsRecoverAndMovedRootsAreRepaired ran real Git registrations, selected base, ignored seeds, exclusions, symlinks, collision handling, native requests and ownership.

**Limits** · First-turn provider delivery and persistence of author and attachments belong to lifecycle and provider integration.

Implementation · [GitWorktrees.cs](../../../src/Host/SourceControl/GitWorktrees.cs) · [WorktreeSeeds.cs](../../../src/Host/SourceControl/WorktreeSeeds.cs)

Checks · [WorktreeTests.cs](../../../tests/Host/SourceControl/WorktreeTests.cs)

### G24

**Live exercise** · Merge back requires both sides clean and the destination attached, fast-forwards descendants, merges divergent histories and aborts conflicts.

G24–G26 · WorktreeTests.MergeRefusesDirtyTreesFastForwardsMergesDivergenceAndAbortsConflicts, ExplicitDeletionOfALegacyOwnedWorktreeRequiresAnActualRegistrationInTheProject and StartupSweepPreservesRecentRetainedSharedAndDirtyCheckoutsInBothLayouts covered merge, abort, removal policy, branch preservation, moved roots and both storage layouts.

**Limits** · No external projects or user checkouts touched.

Implementation · [GitWorktrees.cs](../../../src/Host/SourceControl/GitWorktrees.cs) · [WorktreeCommands.cs](../../../src/Host/SourceControl/WorktreeCommands.cs)

Checks · [WorktreeTests.cs](../../../tests/Host/SourceControl/WorktreeTests.cs)

### G25

**Live exercise** · Deletion choices protect shared or deliberately retained checkouts. Repair and removal reconnect moved roots, prune stale entries and preserve branches with independent commits.

G24–G26 · WorktreeTests.MergeRefusesDirtyTreesFastForwardsMergesDivergenceAndAbortsConflicts, ExplicitDeletionOfALegacyOwnedWorktreeRequiresAnActualRegistrationInTheProject and StartupSweepPreservesRecentRetainedSharedAndDirtyCheckoutsInBothLayouts covered merge, abort, removal policy, branch preservation, moved roots and both storage layouts.

**Limits** · No external projects or user checkouts touched.

Implementation · [GitWorktrees.cs](../../../src/Host/SourceControl/GitWorktrees.cs) · [WorktreeCommands.cs](../../../src/Host/SourceControl/WorktreeCommands.cs)

Checks · [WorktreeTests.cs](../../../tests/Host/SourceControl/WorktreeTests.cs)

### G26

**Live exercise** · Orphan recovery checks both storage layouts and age, registration and ownership before cleanup.

G24–G26 · WorktreeTests.MergeRefusesDirtyTreesFastForwardsMergesDivergenceAndAbortsConflicts, ExplicitDeletionOfALegacyOwnedWorktreeRequiresAnActualRegistrationInTheProject and StartupSweepPreservesRecentRetainedSharedAndDirtyCheckoutsInBothLayouts covered merge, abort, removal policy, branch preservation, moved roots and both storage layouts.

**Limits** · No external projects or user checkouts touched.

Implementation · [GitWorktrees.cs](../../../src/Host/SourceControl/GitWorktrees.cs) · [WorktreeCommands.cs](../../../src/Host/SourceControl/WorktreeCommands.cs)

Checks · [WorktreeTests.cs](../../../tests/Host/SourceControl/WorktreeTests.cs)

### G27

**Controlled case** · Host rules distinguish six kinds, public defaults, custom domains, allowed ports and paths and Azure organizations. Settings let users add, disable, select an account and remove a host while keeping its kind fixed.

G27–G29 · PullRequestLinkTests.ResolvesNamesAndUrlsWithoutConfusingForgeMountsAndNestedProjects covers custom ports, mounted paths, nested GitLab groups, Azure organizations and invalid URLs. ForgeAccountTests used temporary account records and inert values, isolated settings, verification fingerprints, removal and rejection before sending writes.

**Limits** · Logged-in CLI selection, real accepted or rejected account verification, API scopes and GitHub Enterprise access remain untested.

Implementation · [PullRequestLinks.cs](../../../src/Host/SourceControl/PullRequestLinks.cs) · [ForgeAccounts.cs](../../../src/Host/SourceControl/Forges/ForgeAccounts.cs)

Checks · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs) · [ForgeAccountTests.cs](../../../tests/Host/SourceControl/ForgeAccountTests.cs)

### G28

**Controlled case** · Credential settings identify accounts and support saving, removing or verifying a token. Verification saves accepted credentials and refreshes source and problem details.

G27–G29 · PullRequestLinkTests.ResolvesNamesAndUrlsWithoutConfusingForgeMountsAndNestedProjects covers custom ports, mounted paths, nested GitLab groups, Azure organizations and invalid URLs. ForgeAccountTests used temporary account records and inert values, isolated settings, verification fingerprints, removal and rejection before sending writes.

**Limits** · Logged-in CLI selection, real accepted or rejected account verification, API scopes and GitHub Enterprise access remain untested.

Implementation · [PullRequestLinks.cs](../../../src/Host/SourceControl/PullRequestLinks.cs) · [ForgeAccounts.cs](../../../src/Host/SourceControl/Forges/ForgeAccounts.cs)

Checks · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs) · [ForgeAccountTests.cs](../../../tests/Host/SourceControl/ForgeAccountTests.cs)

### G29

**Controlled case** · GitHub and Enterprise use saved credentials, host-specific environment variables and the selected `gh` account in order. GitHub supports native viewed marks, reverts and the full action set subject to permissions.

G27–G29 · PullRequestLinkTests.ResolvesNamesAndUrlsWithoutConfusingForgeMountsAndNestedProjects covers custom ports, mounted paths, nested GitLab groups, Azure organizations and invalid URLs. ForgeAccountTests used temporary account records and inert values, isolated settings, verification fingerprints, removal and rejection before sending writes.

**Limits** · Logged-in CLI selection, real accepted or rejected account verification, API scopes and GitHub Enterprise access remain untested.

Implementation · [PullRequestLinks.cs](../../../src/Host/SourceControl/PullRequestLinks.cs) · [ForgeAccounts.cs](../../../src/Host/SourceControl/Forges/ForgeAccounts.cs)

Checks · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs) · [ForgeAccountTests.cs](../../../tests/Host/SourceControl/ForgeAccountTests.cs)

### G30

**Controlled case** · Forgejo and Gitea share a client with saved credentials, `GITEA_TOKEN` and `tea`. Both support reactions, labels, change requests, reopening and branch updates. Replies and resolution depend on Gitea detection.

G30–G33 · ForgejoReviewTests, GitLabReviewTests, BitbucketReviewTests and AzureReviewTests cover response mapping, capability differences, review locations, fork references, votes, labels, comment grouping, policy and merge fields, partial reviewer outcomes, upload links and pagination. ForgejoReviewTests also decoded a real Git diff with octal paths, renames and binary data.

**Limits** · These are data and local Git tests. No live Forgejo, Gitea, GitLab, Bitbucket Cloud or Azure project was used.

Implementation · [ForgejoReads.cs](../../../src/Host/SourceControl/Forges/ForgejoReads.cs) · [GitLabReads.cs](../../../src/Host/SourceControl/Forges/GitLabReads.cs) · [AzureReads.cs](../../../src/Host/SourceControl/Forges/AzureReads.cs) · [BitbucketReads.cs](../../../src/Host/SourceControl/Forges/BitbucketReads.cs)

Checks · [ForgejoReviewTests.cs](../../../tests/Host/SourceControl/ForgejoReviewTests.cs) · [GitLabReviewTests.cs](../../../tests/Host/SourceControl/GitLabReviewTests.cs) · [AzureReviewTests.cs](../../../tests/Host/SourceControl/AzureReviewTests.cs) · [BitbucketReviewTests.cs](../../../tests/Host/SourceControl/BitbucketReviewTests.cs)

### G31

**Controlled case** · GitLab uses saved credentials, a host-specific environment token and `glab`. Merge requests support discussions, reactions, labels, drafts, reopen and auto-merge. Branch updates use rebase.

G30–G33 · ForgejoReviewTests, GitLabReviewTests, BitbucketReviewTests and AzureReviewTests cover response mapping, capability differences, review locations, fork references, votes, labels, comment grouping, policy and merge fields, partial reviewer outcomes, upload links and pagination. ForgejoReviewTests also decoded a real Git diff with octal paths, renames and binary data.

**Limits** · These are data and local Git tests. No live Forgejo, Gitea, GitLab, Bitbucket Cloud or Azure project was used.

Implementation · [ForgejoReads.cs](../../../src/Host/SourceControl/Forges/ForgejoReads.cs) · [GitLabReads.cs](../../../src/Host/SourceControl/Forges/GitLabReads.cs) · [AzureReads.cs](../../../src/Host/SourceControl/Forges/AzureReads.cs) · [BitbucketReads.cs](../../../src/Host/SourceControl/Forges/BitbucketReads.cs)

Checks · [ForgejoReviewTests.cs](../../../tests/Host/SourceControl/ForgejoReviewTests.cs) · [GitLabReviewTests.cs](../../../tests/Host/SourceControl/GitLabReviewTests.cs) · [AzureReviewTests.cs](../../../tests/Host/SourceControl/AzureReviewTests.cs) · [BitbucketReviewTests.cs](../../../tests/Host/SourceControl/BitbucketReviewTests.cs)

### G32

**Controlled case** · Bitbucket Cloud accepts email plus token, bearer or environment credentials. Actions include replies, resolution, draft, reviewers, decline and direct merge. Reviews allow requesting changes.

G30–G33 · ForgejoReviewTests, GitLabReviewTests, BitbucketReviewTests and AzureReviewTests cover response mapping, capability differences, review locations, fork references, votes, labels, comment grouping, policy and merge fields, partial reviewer outcomes, upload links and pagination. ForgejoReviewTests also decoded a real Git diff with octal paths, renames and binary data.

**Limits** · These are data and local Git tests. No live Forgejo, Gitea, GitLab, Bitbucket Cloud or Azure project was used.

Implementation · [ForgejoReads.cs](../../../src/Host/SourceControl/Forges/ForgejoReads.cs) · [GitLabReads.cs](../../../src/Host/SourceControl/Forges/GitLabReads.cs) · [AzureReads.cs](../../../src/Host/SourceControl/Forges/AzureReads.cs) · [BitbucketReads.cs](../../../src/Host/SourceControl/Forges/BitbucketReads.cs)

Checks · [ForgejoReviewTests.cs](../../../tests/Host/SourceControl/ForgejoReviewTests.cs) · [GitLabReviewTests.cs](../../../tests/Host/SourceControl/GitLabReviewTests.cs) · [AzureReviewTests.cs](../../../tests/Host/SourceControl/AzureReviewTests.cs) · [BitbucketReviewTests.cs](../../../tests/Host/SourceControl/BitbucketReviewTests.cs)

### G33

**Controlled case** · Azure DevOps resolves an organization-specific saved or environment PAT or `az` account. File diffs use change entries and file texts. Actions include thread replies, labels, draft, abandon, reactivate and auto-complete.

G30–G33 · ForgejoReviewTests, GitLabReviewTests, BitbucketReviewTests and AzureReviewTests cover response mapping, capability differences, review locations, fork references, votes, labels, comment grouping, policy and merge fields, partial reviewer outcomes, upload links and pagination. ForgejoReviewTests also decoded a real Git diff with octal paths, renames and binary data.

**Limits** · These are data and local Git tests. No live Forgejo, Gitea, GitLab, Bitbucket Cloud or Azure project was used.

Implementation · [ForgejoReads.cs](../../../src/Host/SourceControl/Forges/ForgejoReads.cs) · [GitLabReads.cs](../../../src/Host/SourceControl/Forges/GitLabReads.cs) · [AzureReads.cs](../../../src/Host/SourceControl/Forges/AzureReads.cs) · [BitbucketReads.cs](../../../src/Host/SourceControl/Forges/BitbucketReads.cs)

Checks · [ForgejoReviewTests.cs](../../../tests/Host/SourceControl/ForgejoReviewTests.cs) · [GitLabReviewTests.cs](../../../tests/Host/SourceControl/GitLabReviewTests.cs) · [AzureReviewTests.cs](../../../tests/Host/SourceControl/AzureReviewTests.cs) · [BitbucketReviewTests.cs](../../../tests/Host/SourceControl/BitbucketReviewTests.cs)

### G34

**Controlled case** · References accept a URL or positive number with optional `#`. Repository lookup reads fetch remotes and prefers upstream over origin in the shared resolver.

G34–G36 · PullRequestLinkTests and ReviewIntegrationTests cover fork and upstream URL/number lookup, duplicate agent versus manual sources, obsolete discovered records, dismissed stack relinking, native-subagent refusal, disabled host sync and repeated-read failure.

**Limits** · Remote state transitions, real host throttling and client badges require integration checks.

Implementation · [PullRequestLinks.cs](../../../src/Host/SourceControl/PullRequestLinks.cs) · [PullSync.cs](../../../src/Host/SourceControl/PullSync.cs)

Checks · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs)

### G35

**Controlled case** · Thread links detect duplicates, persist manual or agent links and refuse native subagent edits. Unlinking remembers dismissed stack layers until explicitly restored.

G34–G36 · PullRequestLinkTests and ReviewIntegrationTests cover fork and upstream URL/number lookup, duplicate agent versus manual sources, obsolete discovered records, dismissed stack relinking, native-subagent refusal, disabled host sync and repeated-read failure.

**Limits** · Remote state transitions, real host throttling and client badges require integration checks.

Implementation · [PullRequestLinks.cs](../../../src/Host/SourceControl/PullRequestLinks.cs) · [PullSync.cs](../../../src/Host/SourceControl/PullSync.cs)

Checks · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs)

### G36

**Controlled case** · Summary synchronization groups duplicate links, respects archived and settled threads and backs off per project and host. Merge or close commands trigger refresh at a turn boundary. Badges combine state and count.

G34–G36 · PullRequestLinkTests and ReviewIntegrationTests cover fork and upstream URL/number lookup, duplicate agent versus manual sources, obsolete discovered records, dismissed stack relinking, native-subagent refusal, disabled host sync and repeated-read failure.

**Limits** · Remote state transitions, real host throttling and client badges require integration checks.

Implementation · [PullRequestLinks.cs](../../../src/Host/SourceControl/PullRequestLinks.cs) · [PullSync.cs](../../../src/Host/SourceControl/PullSync.cs)

Checks · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs)

### G37

**Controlled case** · Paged file lists discard pages from a different head and clear viewer state on account changes. File reads distinguish incomplete listings, renames, binary, oversized, withheld and missing text.

G37–G41 · ReviewStorageTests use Git commits and real viewed-marks.json reload across accounts and revisions. MediaTargetsOnlyFollowTheExpectedHostAndRepositoryRoutes and MediaLinksAreBoundToTheCurrentPullAndAccountIncludingLoadedReplies check allowed URLs and account isolation. LongReviewThreadsKeepOnlyNewRepliesAfterTheVisiblePage exercises reply page merging.

**Limits** · Host page races during a live push and HTTP 304 media responses untested. Client review navigation and filters need UI exercise.

Implementation · [ReviewFiles.cs](../../../src/Host/SourceControl/Forges/ReviewFiles.cs) · [ForgeMedia.cs](../../../src/Host/SourceControl/Forges/ForgeMedia.cs)

Checks · [ReviewStorageTests.cs](../../../tests/Host/SourceControl/ReviewStorageTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs)

### G38

**Controlled case** · File review supports collapse, split, wrap, jump, selection and inline and off-diff threads. Filtering and context expansion help navigate long patches.

G37–G41 · ReviewStorageTests use Git commits and real viewed-marks.json reload across accounts and revisions. MediaTargetsOnlyFollowTheExpectedHostAndRepositoryRoutes and MediaLinksAreBoundToTheCurrentPullAndAccountIncludingLoadedReplies check allowed URLs and account isolation. LongReviewThreadsKeepOnlyNewRepliesAfterTheVisiblePage exercises reply page merging.

**Limits** · Host page races during a live push and HTTP 304 media responses untested. Client review navigation and filters need UI exercise.

Implementation · [ReviewFiles.cs](../../../src/Host/SourceControl/Forges/ReviewFiles.cs) · [ForgeMedia.cs](../../../src/Host/SourceControl/Forges/ForgeMedia.cs)

Checks · [ReviewStorageTests.cs](../../../tests/Host/SourceControl/ReviewStorageTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs)

### G39

**Controlled case** · Viewed changes batch per-file marks. Local marks for non-GitHub hosts track account, PR, path and revision with viewed, unviewed and dismissed states.

G37–G41 · ReviewStorageTests use Git commits and real viewed-marks.json reload across accounts and revisions. MediaTargetsOnlyFollowTheExpectedHostAndRepositoryRoutes and MediaLinksAreBoundToTheCurrentPullAndAccountIncludingLoadedReplies check allowed URLs and account isolation. LongReviewThreadsKeepOnlyNewRepliesAfterTheVisiblePage exercises reply page merging.

**Limits** · Host page races during a live push and HTTP 304 media responses untested. Client review navigation and filters need UI exercise.

Implementation · [ReviewFiles.cs](../../../src/Host/SourceControl/Forges/ReviewFiles.cs) · [ForgeMedia.cs](../../../src/Host/SourceControl/Forges/ForgeMedia.cs)

Checks · [ReviewStorageTests.cs](../../../tests/Host/SourceControl/ReviewStorageTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs)

### G40

**Controlled case** · Conversation and replies carry descriptions, authors, review verdicts, edits, thread anchors, outdated and resolved state and reply cursors.

G37–G41 · ReviewStorageTests use Git commits and real viewed-marks.json reload across accounts and revisions. MediaTargetsOnlyFollowTheExpectedHostAndRepositoryRoutes and MediaLinksAreBoundToTheCurrentPullAndAccountIncludingLoadedReplies check allowed URLs and account isolation. LongReviewThreadsKeepOnlyNewRepliesAfterTheVisiblePage exercises reply page merging.

**Limits** · Host page races during a live push and HTTP 304 media responses untested. Client review navigation and filters need UI exercise.

Implementation · [ReviewFiles.cs](../../../src/Host/SourceControl/Forges/ReviewFiles.cs) · [ForgeMedia.cs](../../../src/Host/SourceControl/Forges/ForgeMedia.cs)

Checks · [ReviewStorageTests.cs](../../../tests/Host/SourceControl/ReviewStorageTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs)

### G41

**Controlled case** · Review media carries image bytes, validators and expiry or an external or unsupported result. GitHub image handling distinguishes avatars, raw files and uploads.

G37–G41 · ReviewStorageTests use Git commits and real viewed-marks.json reload across accounts and revisions. MediaTargetsOnlyFollowTheExpectedHostAndRepositoryRoutes and MediaLinksAreBoundToTheCurrentPullAndAccountIncludingLoadedReplies check allowed URLs and account isolation. LongReviewThreadsKeepOnlyNewRepliesAfterTheVisiblePage exercises reply page merging.

**Limits** · Host page races during a live push and HTTP 304 media responses untested. Client review navigation and filters need UI exercise.

Implementation · [ReviewFiles.cs](../../../src/Host/SourceControl/Forges/ReviewFiles.cs) · [ForgeMedia.cs](../../../src/Host/SourceControl/Forges/ForgeMedia.cs)

Checks · [ReviewStorageTests.cs](../../../tests/Host/SourceControl/ReviewStorageTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs)

### G42

**Controlled case** · Comments and replies support quote, edit, reactions, resolve and reopen under viewer and host permissions.

G42–G45 · MovingAReviewAcrossRealCommitsPreservesMatchingLinesAndFlagsOthers uses old and new anchors, live Git text at two revisions, serialized draft restore, invalid lines, partial listings and a changed head. PartialSubmissionPreservesUnsentAndConcurrentlyEditedReviewText and BitbucketReviewTests.ReviewerRefusalsReportOnlyConfirmedChanges exercise partial and uncertain outcomes.

**Limits** · No comments, replies, reviews, reactions, labels or reviewers were sent to an external PR.

Implementation · [ReviewDrafts.cs](../../../src/Host/SourceControl/Forges/ReviewDrafts.cs) · [PullCommands.cs](../../../src/Host/SourceControl/PullCommands.cs)

Checks · [ReviewStorageTests.cs](../../../tests/Host/SourceControl/ReviewStorageTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs) · [BitbucketReviewTests.cs](../../../tests/Host/SourceControl/BitbucketReviewTests.cs)

### G43

**Controlled case** · Title and description edits and staged label and reviewer changes use available candidates, including users and teams.

G42–G45 · MovingAReviewAcrossRealCommitsPreservesMatchingLinesAndFlagsOthers uses old and new anchors, live Git text at two revisions, serialized draft restore, invalid lines, partial listings and a changed head. PartialSubmissionPreservesUnsentAndConcurrentlyEditedReviewText and BitbucketReviewTests.ReviewerRefusalsReportOnlyConfirmedChanges exercise partial and uncertain outcomes.

**Limits** · No comments, replies, reviews, reactions, labels or reviewers were sent to an external PR.

Implementation · [ReviewDrafts.cs](../../../src/Host/SourceControl/Forges/ReviewDrafts.cs) · [PullCommands.cs](../../../src/Host/SourceControl/PullCommands.cs)

Checks · [ReviewStorageTests.cs](../../../tests/Host/SourceControl/ReviewStorageTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs) · [BitbucketReviewTests.cs](../../../tests/Host/SourceControl/BitbucketReviewTests.cs)

### G44

**Controlled case** · Review drafts store a summary and editable range comments per PR and account. Anchor checks reject invalid lines and stale heads. Moving a draft to a new head keeps unmatched comments unplaced.

G42–G45 · MovingAReviewAcrossRealCommitsPreservesMatchingLinesAndFlagsOthers uses old and new anchors, live Git text at two revisions, serialized draft restore, invalid lines, partial listings and a changed head. PartialSubmissionPreservesUnsentAndConcurrentlyEditedReviewText and BitbucketReviewTests.ReviewerRefusalsReportOnlyConfirmedChanges exercise partial and uncertain outcomes.

**Limits** · No comments, replies, reviews, reactions, labels or reviewers were sent to an external PR.

Implementation · [ReviewDrafts.cs](../../../src/Host/SourceControl/Forges/ReviewDrafts.cs) · [PullCommands.cs](../../../src/Host/SourceControl/PullCommands.cs)

Checks · [ReviewStorageTests.cs](../../../tests/Host/SourceControl/ReviewStorageTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs) · [BitbucketReviewTests.cs](../../../tests/Host/SourceControl/BitbucketReviewTests.cs)

### G45

**Controlled case** · Review submission offers allowed comment, approve or request changes verdicts. Partial and uncertain submissions clear only confirmed items and retain pending text.

G42–G45 · MovingAReviewAcrossRealCommitsPreservesMatchingLinesAndFlagsOthers uses old and new anchors, live Git text at two revisions, serialized draft restore, invalid lines, partial listings and a changed head. PartialSubmissionPreservesUnsentAndConcurrentlyEditedReviewText and BitbucketReviewTests.ReviewerRefusalsReportOnlyConfirmedChanges exercise partial and uncertain outcomes.

**Limits** · No comments, replies, reviews, reactions, labels or reviewers were sent to an external PR.

Implementation · [ReviewDrafts.cs](../../../src/Host/SourceControl/Forges/ReviewDrafts.cs) · [PullCommands.cs](../../../src/Host/SourceControl/PullCommands.cs)

Checks · [ReviewStorageTests.cs](../../../tests/Host/SourceControl/ReviewStorageTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs) · [BitbucketReviewTests.cs](../../../tests/Host/SourceControl/BitbucketReviewTests.cs)

### G46

**Controlled case** · PR lifecycle controls mark ready or draft, close with confirmation, reopen, update by merge or rebase and ask the agent to fix conflicts or checks. Revert links the newly opened PR.

G46–G48 · DisabledForgeAppliesToReadsDraftChangesAndWritesWithoutDroppingUserContent exercised rejection through HostRuntime. GitHubCheckRerunsReplaceObsoleteFailuresAndDisambiguateWorkflows covered CI reruns. AgentCreditRemovalPreservesFencesQuotedExamplesAndHumanCoauthors checked merge-credit removal and preserved human text and code.

**Limits** · Close, reopen, ready, draft, branch updates, revert, actual merging, auto-merge and queue transitions require disposable forge permissions. Per-project defaults belong to client settings.

Implementation · [GitHubActions.cs](../../../src/Host/SourceControl/Forges/GitHubActions.cs) · [MergeCredits.cs](../../../src/Host/SourceControl/Forges/MergeCredits.cs)

Checks · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs) · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs)

### G47

**Controlled case** · Merge, squash and rebase controls account for permissions, checks, conflicts, draft state, behind status, queue position and auto-merge. Writes carry the expected head and distinguish stale, rejected, queued and uncertain results.

G46–G48 · DisabledForgeAppliesToReadsDraftChangesAndWritesWithoutDroppingUserContent exercised rejection through HostRuntime. GitHubCheckRerunsReplaceObsoleteFailuresAndDisambiguateWorkflows covered CI reruns. AgentCreditRemovalPreservesFencesQuotedExamplesAndHumanCoauthors checked merge-credit removal and preserved human text and code.

**Limits** · Close, reopen, ready, draft, branch updates, revert, actual merging, auto-merge and queue transitions require disposable forge permissions. Per-project defaults belong to client settings.

Implementation · [GitHubActions.cs](../../../src/Host/SourceControl/Forges/GitHubActions.cs) · [MergeCredits.cs](../../../src/Host/SourceControl/Forges/MergeCredits.cs)

Checks · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs) · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs)

### G48

**Controlled case** · Project merge defaults persist separately from the preference to strip agent credits. Credit removal preserves quoted code and human authors.

G46–G48 · DisabledForgeAppliesToReadsDraftChangesAndWritesWithoutDroppingUserContent exercised rejection through HostRuntime. GitHubCheckRerunsReplaceObsoleteFailuresAndDisambiguateWorkflows covered CI reruns. AgentCreditRemovalPreservesFencesQuotedExamplesAndHumanCoauthors checked merge-credit removal and preserved human text and code.

**Limits** · Close, reopen, ready, draft, branch updates, revert, actual merging, auto-merge and queue transitions require disposable forge permissions. Per-project defaults belong to client settings.

Implementation · [GitHubActions.cs](../../../src/Host/SourceControl/Forges/GitHubActions.cs) · [MergeCredits.cs](../../../src/Host/SourceControl/Forges/MergeCredits.cs)

Checks · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs) · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs)

### G49

**Controlled case** · Watch controls support manual and agent watches, thread-wide pause, resume and removal. Subagents, archived or settled threads and merged PRs cannot start a watch.

G49–G51 · PullRequestLinkTests and StackAndWatchTests covered archived, settled, subagent and merged refusals, pause, prefix acknowledgements, checks, late required jobs, equal-time and edited remarks, duplicate suppression, head changes and feedback limits. RepeatedReadFailurePersistsOneFinalWakeAndPausingDefersIt ran eight host-disabled failures.

**Limits** · Lifecycle handles accepted steering, queue fallback and withdrawal. Live provider delivery and Control subscribers were not exercised here.

Implementation · [PullRequestWatches.cs](../../../src/Host/SourceControl/PullRequestWatches.cs) · [WatchReport.cs](../../../src/Host/SourceControl/Forges/WatchReport.cs)

Checks · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs) · [StackAndWatchTests.cs](../../../tests/Host/SourceControl/StackAndWatchTests.cs)

### G50

**Controlled case** · Watch changes distinguish required checks, new failures, passing checks, conflicts and other people's new or edited remarks. Limits bound feedback loops and persistent read errors, closure and merge end watches.

G49–G51 · PullRequestLinkTests and StackAndWatchTests covered archived, settled, subagent and merged refusals, pause, prefix acknowledgements, checks, late required jobs, equal-time and edited remarks, duplicate suppression, head changes and feedback limits. RepeatedReadFailurePersistsOneFinalWakeAndPausingDefersIt ran eight host-disabled failures.

**Limits** · Lifecycle handles accepted steering, queue fallback and withdrawal. Live provider delivery and Control subscribers were not exercised here.

Implementation · [PullRequestWatches.cs](../../../src/Host/SourceControl/PullRequestWatches.cs) · [WatchReport.cs](../../../src/Host/SourceControl/Forges/WatchReport.cs)

Checks · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs) · [StackAndWatchTests.cs](../../../tests/Host/SourceControl/StackAndWatchTests.cs)

### G51

**Controlled case** · Pending watch notifications survive until acknowledged, notify control subscribers and steer a running turn or queue a server message.

G49–G51 · PullRequestLinkTests and StackAndWatchTests covered archived, settled, subagent and merged refusals, pause, prefix acknowledgements, checks, late required jobs, equal-time and edited remarks, duplicate suppression, head changes and feedback limits. RepeatedReadFailurePersistsOneFinalWakeAndPausingDefersIt ran eight host-disabled failures.

**Limits** · Lifecycle handles accepted steering, queue fallback and withdrawal. Live provider delivery and Control subscribers were not exercised here.

Implementation · [PullRequestWatches.cs](../../../src/Host/SourceControl/PullRequestWatches.cs) · [WatchReport.cs](../../../src/Host/SourceControl/Forges/WatchReport.cs)

Checks · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs) · [StackAndWatchTests.cs](../../../tests/Host/SourceControl/StackAndWatchTests.cs)

### G52

**Controlled case** · Stack routing blocks single-PR operations for stack layers and unknown stacks. The stack map distinguishes dismissed, linked and missing layers, merged predecessors, blockers and the selected merge scope.

G52–G54 · StackScopeValidatesEveryUnmergedPredecessorAndEveryHeadBeforeWriting checked merged, closed and draft layers, stale heads, denied push access and queued outcomes. RestartOfAnExpiredAdoptedMergeChecksTheTargetBeforeAcceptingALateResult restored a serialized expired adopted operation in two threads with the host disabled, verified unconfirmed state and a single late resolution on a matching merged snapshot.

**Limits** · No live GitHub stack was adopted, merged or polled. Missing global Git identity and full UI scope blocking need environment-specific exercise.

Implementation · [StackCommands.cs](../../../src/Host/SourceControl/StackCommands.cs) · [GitHubStacks.cs](../../../src/Host/SourceControl/Forges/GitHubStacks.cs)

Checks · [StackAndWatchTests.cs](../../../tests/Host/SourceControl/StackAndWatchTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs)

### G53

**Controlled case** · Stack actions compare current heads, fresh layer state and push access and Git identity. Operation tracking prevents competing writes.

G52–G54 · StackScopeValidatesEveryUnmergedPredecessorAndEveryHeadBeforeWriting checked merged, closed and draft layers, stale heads, denied push access and queued outcomes. RestartOfAnExpiredAdoptedMergeChecksTheTargetBeforeAcceptingALateResult restored a serialized expired adopted operation in two threads with the host disabled, verified unconfirmed state and a single late resolution on a matching merged snapshot.

**Limits** · No live GitHub stack was adopted, merged or polled. Missing global Git identity and full UI scope blocking need environment-specific exercise.

Implementation · [StackCommands.cs](../../../src/Host/SourceControl/StackCommands.cs) · [GitHubStacks.cs](../../../src/Host/SourceControl/Forges/GitHubStacks.cs)

Checks · [StackAndWatchTests.cs](../../../tests/Host/SourceControl/StackAndWatchTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs)

### G54

**Controlled case** · Stack merges can adopt a running merge. Polling records pending or unconfirmed results and resumes and reconciles after restart.

G52–G54 · StackScopeValidatesEveryUnmergedPredecessorAndEveryHeadBeforeWriting checked merged, closed and draft layers, stale heads, denied push access and queued outcomes. RestartOfAnExpiredAdoptedMergeChecksTheTargetBeforeAcceptingALateResult restored a serialized expired adopted operation in two threads with the host disabled, verified unconfirmed state and a single late resolution on a matching merged snapshot.

**Limits** · No live GitHub stack was adopted, merged or polled. Missing global Git identity and full UI scope blocking need environment-specific exercise.

Implementation · [StackCommands.cs](../../../src/Host/SourceControl/StackCommands.cs) · [GitHubStacks.cs](../../../src/Host/SourceControl/Forges/GitHubStacks.cs)

Checks · [StackAndWatchTests.cs](../../../tests/Host/SourceControl/StackAndWatchTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs)

### G55

**Live exercise** · Stack rebase applies each layer onto its new parent in a temporary checkout and pushes with a lease. Progress and stop distinguish current, pushed, failed, unconfirmed and untouched layers.

G55 · StackAndWatchTests used three real layers and a local bare remote. Ran successful stack rebase, changed remote between fetch and push to trigger a lease failure, forced a middle conflict, stopped a later run, verified unchanged upper refs and clean original checkout.

**Limits** · GitHub credentialed transport and remote permission gating were not exercised.

Implementation · [StackRebase.cs](../../../src/Host/SourceControl/Forges/StackRebase.cs)

Checks · [StackAndWatchTests.cs](../../../tests/Host/SourceControl/StackAndWatchTests.cs)
