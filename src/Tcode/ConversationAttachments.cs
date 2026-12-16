using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using Fuju.Input;
using Fuju.Platform;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private (Connection? Machine, string? Session) attachmentAccess;

    private void ResumeFileSelection()
    {
        if (!Online || !ComposerEditable || connection is not { Closed: false } machine || attachmentAccess != (machine, SessionId) ||
            !messageDrafts.TryGetValue((HostId, SessionId), out var draft)) return;
        foreach (var path in draft.PendingDiscards) _ = DiscardAttachment(machine, SessionId, path);
        draft.PendingDiscards.Clear();
        foreach (var transfer in draft.Transfers.Where(t => t.WaitingForConnection).ToArray())
            StartAttachment(HostId, SessionId, draft, transfer);
    }

    private Task<bool> AllowAttachment(Connection machine, string host, string session, string name, long size,
        long limit, CancellationToken cancel)
    {
        static string Size(long bytes)
        {
            double mib = bytes / 1048576d;
            return Math.Round(mib, 2) < mib && Math.Round(mib, 2) == Math.Truncate(mib)
                ? $"{bytes:N0} B" : $"{mib:0.##} MiB";
        }
        string? path = machine.Path;
        var decision = AttachmentUpload.Decide(path, size, limit);
        if (decision == AttachmentUpload.Decision.TooLarge)
            throw new IOException(L("attach.file_too_large").Replace("%{name}", name).Replace("%{limit}", Size(AttachmentUpload.MaximumBytes)));
        if (decision == AttachmentUpload.Decision.Send) return Task.FromResult(true);
        if (decision == AttachmentUpload.Decision.Refuse)
            throw new IOException(L(path == null ? "attach.unknown_route" : "attach.relay_rejected")
                .Replace("%{name}", name).Replace("%{size}", Size(size)).Replace("%{limit}", Size(limit)));
        return ConfirmAttachment(name, Size(size), () => machine == connection && !machine.Closed &&
            !ViewOnly && session == SessionId && host == HostId &&
            AttachmentUpload.Decide(machine.Path, size, limit) is AttachmentUpload.Decision.Send or AttachmentUpload.Decision.Confirm, cancel);
    }

    internal Task<bool> ConfirmAttachment(string name, string size, Func<bool> canSend, CancellationToken cancel)
    {
        var answer = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        window.Post(() =>
        {
            if (conversationScope is not { IsDisposed: false }) answer.TrySetResult(false);
            else RunInConversation(Ask);
        });
        return answer.Task.WaitAsync(cancel);

        async Task Ask()
        {
            try
            {
                if (cancel.IsCancellationRequested || !canSend())
                {
                    answer.TrySetResult(false);
                    return;
                }
                var confirmed = await ConfirmAction(this, conversationScope, cancel, L("settings.cancel"), L("attach.tunnel_title"),
                    L("attach.tunnel_body").Replace("%{name}", name).Replace("%{size}", size), L("attach.tunnel_confirm"), false);
                answer.TrySetResult(confirmed && !cancel.IsCancellationRequested && canSend());
            }
            catch (Exception error) { answer.TrySetException(error); }
        }
    }

    private Node AttachmentButton(string host, string session, MessageDraft draft, Action suggest)
    {
        var actions = new List<(string Label, string Icon, Action Invoke)>();
        if (FilePicker.IsSupported)
        {
            actions.Add((L("attach.attach_files"), "file", () => _ = ChooseFiles(host, session, draft)));
            actions.Add((L("attach.photo_library"), "image", () => _ = ChooseFiles(host, session, draft, true)));
        }
        if (FilePicker.CanPickFolder && IsLocalHost)
            actions.Add((L("attach.attach_folder"), "folder", () => _ = ChooseFolder(host, session, draft)));
        if (!OperatingSystem.IsBrowser() && !OperatingSystem.IsIOS() && window.Clipboard != null)
            actions.Add((L("attach.paste"), "copy", () => PasteAttachments(host, session, draft, null)));
        actions.Add((L("composer.trigger_results"), "sparkles", suggest));

        string title = L("attach.add");
        bool Enabled() => !draft.Busy.Value && !draft.SelectingFiles.Value;
        if (!Design.Compact && !OperatingSystem.IsIOS() && !OperatingSystem.IsAndroid())
            return Design.IconButton("plus", title, () => { }, 16, 32)
                .MenuFlyout(actions.Select(item => MenuFlyoutItem(item.Label, item.Invoke)).ToArray()).Enabled(Enabled);

        void ShowActions() => _ = SettingsDialog(title, close =>
        {
            var rows = Column().AlignItems(Align.Stretch).Gap(4);
            void Select(Action action)
            {
                close(true);
                if (HostId == host && SessionId == session && Enabled() && ComposerEditable &&
                    messageDrafts.GetValueOrDefault((host, session)) == draft && conversationScope is { IsDisposed: false } owner)
                    owner.Run(action);
            }
            foreach (var item in actions)
                rows.Add(Row(Design.Icon(item.Icon, 18), Text(item.Label).FontSize(16).LineHeight(22).Wrap().Grow())
                    .Style(ButtonStyles.Subtle).AlignItems(Align.Center).Gap(12).MinHeight(48)
                    .Role(SemanticRole.Button).AccessibleName(item.Label).Clickable(() => Select(item.Invoke)));
#if IOS
            rows.Add(new PasteImageButton(L("attach.paste"), providers => Select(() =>
                _ = PickAttachments(host, session, draft, _ => Task.FromResult(PhotoLibrary.Paste(providers)),
                    () => Error = L("attach.nothing_to_paste")))));
#endif
            return ScrollView(rows).MaxHeight(() => Math.Max(48, window.Size.Height - window.SafeAreaInsets.Vertical - 144));
        }, compactSheet: true);
        return Design.IconButton("plus", title, ShowActions, 16, 44).Enabled(Enabled);
    }

    private Task ChooseFiles(string host, string session, MessageDraft draft, bool images = false) =>
        PickAttachments(host, session, draft, async cancel =>
        {
#if TCODE_BROWSER
            return await BrowserAttachments.PickFiles(images, cancel);
#else
#if IOS || ANDROID
            if (images) return await PhotoLibrary.Pick(window, cancel);
#endif
            return await FilePicker.PickFiles(images ? new FilePickerOptions { Types = [FileType.Images] } : null, cancel);
#endif
        });

    private Task ChooseFolder(string host, string session, MessageDraft draft) =>
        PickAttachments(host, session, draft, async cancel =>
            await FilePicker.PickFolder(cancellationToken: cancel) is { } folder ? [folder] : []);

    private async Task PickAttachments(string host, string session, MessageDraft draft,
        Func<CancellationToken, Task<StorageItem[]>> pick, Action? emptyPaste = null)
    {
        if (draft.Busy.Value || draft.SelectingFiles.Value || connection is not { } machine ||
            !ComposerEditable) return;
        var scope = Scope;
        draft.SelectingFiles.Value = true;
        StorageItem[] items = [];
        string? reason = null;
        var cancel = Unmounted;
        try { items = await pick(cancel).ConfigureAwait(false); }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
        catch (Exception error)
        {
            MobileDiagnostics.Record("picker-failed", error);
            reason = error.Message;
        }
        window.Post(() =>
        {
            draft.SelectingFiles.Value = false;
            if (cancel.IsCancellationRequested || HostId != host || SessionId != session ||
                draft.Busy.Value || !ComposerEditable || !JsonNode.DeepEquals(scope, Scope) ||
                messageDrafts.GetValueOrDefault((host, session)) != draft) return;
            if (reason != null) Error = emptyPaste != null ? L("attach.paste_failed") : L("attach.files_failed").Replace("%{error}", reason);
            else if (items.Length == 0)
            {
                MobileDiagnostics.Record("picker-empty");
                emptyPaste?.Invoke();
            }
            foreach (var item in items)
                Attach(host, session, draft, item, connection != machine);
        });
    }

    private void PasteAttachments(string host, string session, MessageDraft draft, TextEditorNode? fallback)
    {
        if (window.Clipboard is not { } clipboard) return;
        bool native = window.NativeHandle != 0 || OperatingSystem.IsIOS() || OperatingSystem.IsAndroid();
        _ = PickAttachments(host, session, draft, cancel => AttachmentClipboard.Read(clipboard, native, cancel), () =>
        {
            if (fallback != null)
            {
                if (fallback.IsMounted && fallback.IsFocused && !fallback.IsComposing)
                    ((ITextInputTarget)fallback).OnTextCommand(TextCommand.Paste, false);
            }
            else Error = L("attach.nothing_to_paste");
        });
    }

    private void Attach(string host, string session, MessageDraft draft, StorageItem item, bool reconnected = false)
    {
        var transfer = new AttachmentTransfer(item);
        draft.Transfers.Add(transfer);
        draft.Changes.Value++;
        if (!Online || connection is not { Closed: false } || reconnected && attachmentAccess != (connection, session))
        {
            transfer.WaitingForConnection = true;
            return;
        }
        StartAttachment(host, session, draft, transfer);
    }

    private void StartAttachment(string host, string session, MessageDraft draft, AttachmentTransfer transfer)
    {
        if (transfer.Active != null || !draft.Transfers.Contains(transfer)) return;
        transfer.WaitingForConnection = false;
        if (connection is not { Closed: false } machine || host != HostId || !ComposerEditable)
        {
            transfer.Error.Value = L("attach.upload_failed");
            return;
        }
        transfer.Error.Value = "";
        transfer.Percent.Value = 0;
        transfer.Active = CancellationTokenSource.CreateLinkedTokenSource(Unmounted);
        var limit = DevicePreferences.RemoteAttachmentLimit * 1024L * 1024;
        _ = TransferAttachment(machine, host, session, draft, transfer, limit, IsLocalHost, locale, transfer.Active.Token);
    }

    private async Task TransferAttachment(Connection machine, string host, string session, MessageDraft draft,
        AttachmentTransfer transfer, long limit, bool local, Locale language, CancellationToken cancel)
    {
        var item = transfer.Item;
        var scope = Scope;
        string? abandoned = null;
        bool interrupted = false;
        bool smallWrites = !local && Environment.TickCount64 < draft.SmallWritesUntil;
        MessageFile? added = null;
        string? error = null;
        try
        {
            added = await transfer.Prepare(draft.AttachmentWorker, local, language, file => AttachmentUpload.Send(
                machine, session, file, size => AllowAttachment(machine, host, session, file.Name, size, limit, cancel),
                percent => window.Post(() =>
                {
                    if (!cancel.IsCancellationRequested) transfer.Percent.Value = percent;
                }), language, cancel, path => abandoned = path, smallWrites), cancel).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
        catch (Exception failure)
        {
            MobileDiagnostics.Record("attachment-failed", failure);
            interrupted = failure is OperationCanceledException or ObjectDisposedException or IOException and not Connection.Rejected;
            string key = failure is Meziantou.Framework.Imaging.ImageException ? "attach.decode_failed" :
                interrupted && machine.Closed ? "attach.connection_lost" : "attach.upload_failed_detail";
            error = language.Get(key).Replace("%{name}", item.Name).Replace("%{error}", failure.Message);
        }
        window.Post(() =>
        {
            transfer.Active?.Dispose();
            transfer.Active = null;
            bool current = !Unmounted.IsCancellationRequested && !ViewOnly && host == HostId &&
                JsonNode.DeepEquals(scope, Scope) && messageDrafts.GetValueOrDefault((host, session)) == draft;
            if (current && abandoned != null) draft.PendingDiscards.Add(abandoned);
            if (cancel.IsCancellationRequested || !draft.Transfers.Contains(transfer))
            {
                if (added is { Uploaded: true }) _ = DiscardAttachment(machine, session, added.Path);
                draft.Transfers.Remove(transfer);
            }
            else if (interrupted && current && !local && machine.CanRetry &&
                (machine.Closed || machine != connection) && transfer.Reconnects < 2)
            {
                if (abandoned != null && machine.HeartbeatExpired)
                    draft.SmallWritesUntil = Environment.TickCount64 + (long)TimeSpan.FromMinutes(2).TotalMilliseconds;
                MobileDiagnostics.Record("attachment-reconnecting");
                transfer.Reconnects++;
                transfer.WaitingForConnection = true;
                transfer.Percent.Value = 0;
            }
            else if (error != null) transfer.Error.Value = error;
            else
            {
                if (added != null && !draft.Files.Any(existing => existing.Path == added.Path))
                {
                    draft.Files.Add(added);
                    MobileDiagnostics.Record("attachment-ready");
                }
                draft.Transfers.Remove(transfer);
            }
            draft.Changes.Value++;
            if (transfer.WaitingForConnection || abandoned != null) ResumeFileSelection();
        });
    }

    private async Task DiscardAttachment(Connection machine, string session, string path)
    {
        try { await AttachmentUpload.Discard(machine, session, path).ConfigureAwait(false); }
        catch (Exception failure)
        {
            window.Post(() => { if (!Unmounted.IsCancellationRequested) Error = failure.Message; });
        }
    }

    private void RemoveFile(string host, string session, MessageDraft draft, MessageFile file)
    {
        if (draft.Busy.Value || host != HostId || ViewOnly || !draft.Files.Remove(file)) return;
        draft.Changes.Value++;
        if (file.Uploaded && connection is { } machine) _ = DiscardAttachment(machine, session, file.Path);
    }

    private Node TransferTile(string host, string session, MessageDraft draft, AttachmentTransfer transfer)
    {
        void Cancel()
        {
            transfer.Active?.Cancel();
            draft.Transfers.Remove(transfer);
            draft.Changes.Value++;
        }
        string name = transfer.Item.Name;
        return Row(Dynamic(() =>
        {
            if (transfer.Error.Value is { Length: > 0 } error)
            {
                var message = Text(error).Wrap().FontSize(12).Color(Design.Negative);
                var retry = SubtleButton(L("attach.retry"), () =>
                {
                    transfer.Reconnects = 0;
                    StartAttachment(host, session, draft, transfer);
                });
                if (Design.Compact)
                    return Column(message.MaxWidth(() => Math.Clamp(window.Size.Width - window.SafeAreaInsets.Horizontal - 112, 140, 240)),
                        retry.MinHeight(44)).AlignItems(Align.Start).Gap(4);
                return Row(message.MaxWidth(240), retry).AlignItems(Align.Center);
            }
            return Row(ProgressRing().Width(16).Height(16), Text(name).MaxLines(1).MaxWidth(140).FontSize(12),
                Text(() => transfer.Percent.Value > 0 ? transfer.Percent.Value + "%" : "").FontSize(12))
                .Gap(6).AlignItems(Align.Center).AccessibleName(L("attach.uploading").Replace("%{name}", name));
        }), Design.IconButton("close", L("attach.remove_file") + " " + name, Cancel, 12, Design.Compact ? 44 : 24))
            .AlignItems(Align.Center).Gap(4).Padding(4, 2).CornerRadius(6).Background(Design.Secondary);
    }

    private void AttachmentDropTarget(Node surface)
    {
#if TCODE_BROWSER
        BrowserAttachments.Register((position, files) =>
        {
            if (!surface.IsMounted || !surface.IsVisible || !HostIsVisible || Page != "chat" || SessionId.Length == 0 ||
                !ComposerEditable) return false;
            var draft = CurrentMessageDraft();
            if (draft.Busy.Value || draft.SelectingFiles.Value ||
                (position is { } point ? !surface.BoundsInWindow.Contains(point) : draft.Editor?.IsFocused != true)) return false;
            if (files.Count == 0) return true;
            var host = HostId;
            var session = SessionId;
            draft.SelectingFiles.Value = true;
            window.Post(() =>
            {
                draft.SelectingFiles.Value = false;
                if (!surface.IsMounted || host != HostId || session != SessionId || draft.Busy.Value || !ComposerEditable) return;
                foreach (var file in files)
                    if (file is BrowserAttachments.BrowserFile { Directory: true })
                        Error = L("attach.directory_remote").Replace("%{name}", file.Name);
                    else Attach(host, session, draft, file);
            });
            return true;
        }, Fuju.Scope.CurrentScope!.CancellationToken);
#else
        surface.DropTarget(DragEffects.Copy, DataFormat.Files).DragOver(style => style.Background(Design.Hover))
            .OnDrop(e =>
            {
                if (SessionId.Length == 0 || !ComposerEditable)
                {
                    e.Effect = DragEffects.None;
                    return;
                }
                var draft = CurrentMessageDraft();
                if (draft.Busy.Value || draft.SelectingFiles.Value)
                {
                    e.Effect = DragEffects.None;
                    return;
                }
                var files = e.Data;
                _ = PickAttachments(HostId, SessionId, draft, async cancel => await files.GetFilesAsync(cancel) ?? []);
            });
#endif
    }
}
