package rs.fuju;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.graphics.Matrix;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputType;
import android.text.Selection;
import android.text.SpannableStringBuilder;
import android.text.TextUtils;
import android.view.Display;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowInsetsAnimation;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.CursorAnchorInfo;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.ExtractedText;
import android.view.inputmethod.ExtractedTextRequest;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

public final class FujuInput {
    private final Handler main = new Handler(Looper.getMainLooper());
    interface Output {
        void send(long session, int kind, String text, int anchor, int cursor, int from, int to);
    }

    private final Output output;
    private Client view;
    private Runnable removeBack;
    private Runnable restoreBars;

    private static native void deliver(long route, long session, int kind, String value,
                                       int start, int end, int from, int to);

    public FujuInput(Activity activity, long route) {
        this(activity, (session, kind, text, anchor, cursor, from, to) ->
                deliver(route, session, kind, text, anchor, cursor, from, to));
    }

    FujuInput(Activity activity, Output output) {
        this.output = output;
        main.post(() -> {
            view = new Client(activity);
            activity.addContentView(view, new ViewGroup.LayoutParams(1, 1));
            view.requestApplyInsets();
        });
    }

    public void bind(long session, String value, int anchor, int cursor, int from, int to,
                     int purpose, int action, boolean autocorrect, boolean multiline, boolean show) {
        main.post(() -> {
            if (view == null) return;
            view.retire();
            view.session = session;
            view.state = new Batch(value, anchor, cursor, from, to);
            view.purpose = purpose;
            view.action = action;
            view.autocorrect = autocorrect;
            view.multiline = multiline;
            view.setFocusableInTouchMode(true);
            view.requestFocus();
            view.ime.restartInput(view);
            if (show) view.show();
        });
    }

    public void caret(float left, float top, float height) {
        main.post(() -> {
            if (view == null) return;
            view.left = left;
            view.top = top;
            view.height = height;
            view.anchor();
        });
    }

    public void show() {
        main.post(() -> {
            if (view != null && view.state != null) view.show();
        });
    }

    public void blur() { main.post(() -> { if (view != null) view.blur(); }); }

    public void back(boolean enabled) {
        if (Build.VERSION.SDK_INT < 33) return;
        main.post(() -> {
            if (view == null || enabled == (removeBack != null)) return;
            if (enabled) {
                removeBack = Back.install((Activity) view.getContext(), () ->
                    output.send(0, 4, null, 0, 0, 0, 0));
            } else {
                removeBack.run();
                removeBack = null;
            }
        });
    }

    private static final class Back {
        static Runnable install(Activity activity, Runnable take) {
            android.window.OnBackInvokedDispatcher dispatcher = activity.getOnBackInvokedDispatcher();
            android.window.OnBackInvokedCallback callback = take::run;
            dispatcher.registerOnBackInvokedCallback(
                android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, callback);
            return () -> dispatcher.unregisterOnBackInvokedCallback(callback);
        }
    }

    public void fullscreen(boolean enabled) {
        main.post(() -> {
            if (view == null || enabled == (restoreBars != null)) return;
            if (enabled) {
                Activity activity = (Activity) view.getContext();
                android.view.WindowInsetsController bars = activity.getWindow().getInsetsController();
                if (bars == null) return;
                int behavior = bars.getSystemBarsBehavior();
                WindowInsets insets = view.getRootWindowInsets();
                int status = WindowInsets.Type.statusBars();
                int nav = WindowInsets.Type.navigationBars();
                int shown = (insets == null || insets.isVisible(status) ? status : 0)
                          | (insets == null || insets.isVisible(nav) ? nav : 0);
                bars.setSystemBarsBehavior(
                    android.view.WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                bars.hide(status | nav);
                restoreBars = () -> {
                    bars.setSystemBarsBehavior(behavior);
                    if (shown != 0) bars.show(shown);
                };
            } else {
                restoreBars.run();
                restoreBars = null;
            }
        });
    }

    public void close() {
        main.post(() -> {
            if (restoreBars != null) {
                restoreBars.run();
                restoreBars = null;
            }
            if (removeBack != null) {
                removeBack.run();
                removeBack = null;
            }
            if (view == null) return;
            view.blur();
            if (view.getParent() instanceof ViewGroup) {
                ((ViewGroup)view.getParent()).removeView(view);
            }
            view = null;
        });
    }

    private static final class Batch {
        final String text;
        final int anchor, cursor, from, to;

        Batch(String text, int anchor, int cursor, int from, int to) {
            this.text = text;
            this.anchor = anchor;
            this.cursor = cursor;
            this.from = from;
            this.to = to;
        }

        boolean matches(Batch b) {
            return b.anchor == anchor && b.cursor == cursor && b.from == from && b.to == to
                && b.text.equals(text);
        }
    }

    private final class Client extends View {
        final InputMethodManager ime;
        long session;
        int purpose, action;
        boolean autocorrect, multiline, showPending;
        WindowInsetsAnimation keyboardAnimation;
        float left, top, height;
        Batch state;
        Connection active;

        Client(Activity activity) {
            super(activity);
            ime = activity.getSystemService(InputMethodManager.class);
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
            setFocusable(false);
            setWillNotDraw(true);
            if (Build.VERSION.SDK_INT >= 30) followKeyboard();
        }

        private void followKeyboard() {
            setWindowInsetsAnimationCallback(new WindowInsetsAnimation.Callback(
                    WindowInsetsAnimation.Callback.DISPATCH_MODE_STOP) {
                @Override public void onPrepare(WindowInsetsAnimation animation) {
                    if ((animation.getTypeMask() & WindowInsets.Type.ime()) != 0) {
                        keyboardAnimation = animation;
                    }
                }

                @Override public WindowInsets onProgress(WindowInsets frame,
                        java.util.List<WindowInsetsAnimation> running) {
                    if (keyboardAnimation != null) keyboardInsets(frame);
                    return frame;
                }

                @Override public void onEnd(WindowInsetsAnimation animation) {
                    if (animation == keyboardAnimation) {
                        keyboardAnimation = null;
                        requestApplyInsets();
                    }
                }
            });
        }

        private void keyboardInsets(WindowInsets frame) {
            android.graphics.Insets r = frame.getInsets(WindowInsets.Type.ime());
            output.send(0, 2, null, r.left, r.top, r.right, r.bottom);
        }

        void retire() {
            if (active != null) active.closeConnection();
        }

        void blur() {
            retire();
            if (state == null) return;
            state = null;
            showPending = false;
            if (hasWindowFocus()) ime.hideSoftInputFromWindow(getWindowToken(), 0);
            clearFocus();
            setFocusable(false);
        }

        void show() {
            showPending = true;
            post(() -> {
                if (showPending && hasWindowFocus() && isFocused()) {
                    showPending = false;
                    ime.showSoftInput(this, 0);
                }
            });
        }

        @Override public void onWindowFocusChanged(boolean focused) {
            super.onWindowFocusChanged(focused);
            if (!focused) return;
            if (showPending) show();
            Display display = getDisplay();
            if (display == null) return;
            Display.Mode current = display.getMode();
            float rate = current.getRefreshRate();
            for (Display.Mode candidate : display.getSupportedModes()) {
                if (candidate.getPhysicalWidth() == current.getPhysicalWidth()
                        && candidate.getPhysicalHeight() == current.getPhysicalHeight()) {
                    rate = Math.max(rate, candidate.getRefreshRate());
                }
            }
            output.send(0, 6, null, Float.floatToIntBits(rate), 0, 0, 0);
        }

        @Override public WindowInsets onApplyWindowInsets(WindowInsets insets) {
            if (Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets safe = insets.getInsets(
                        WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                output.send(0, 5, null, safe.left, safe.top, safe.right, safe.bottom);
                if (keyboardAnimation == null) keyboardInsets(insets);
            }
            return insets;
        }

        @Override public boolean onCheckIsTextEditor() { return state != null; }

        private int inputType() {
            switch (purpose) {
                case 1: return InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                        | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD;
                case 2: return InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD;
                case 3: return InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_DECIMAL
                        | InputType.TYPE_NUMBER_FLAG_SIGNED;
                case 4: return InputType.TYPE_CLASS_PHONE;
                case 5: return InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS;
                case 6: return InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI;
                default: return InputType.TYPE_CLASS_TEXT;
            }
        }

        @Override public InputConnection onCreateInputConnection(EditorInfo info) {
            retire();
            if (state == null) return null;
            info.inputType = inputType();
            if ((info.inputType & InputType.TYPE_MASK_CLASS) == InputType.TYPE_CLASS_TEXT) {
                if (multiline) info.inputType |= InputType.TYPE_TEXT_FLAG_MULTI_LINE;
                if (autocorrect) info.inputType |= InputType.TYPE_TEXT_FLAG_AUTO_CORRECT;
            }
            info.imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_EXTRACT_UI
                    | action;
            if (purpose == 2 || purpose == 1) {
                info.imeOptions |= EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING;
            }
            info.initialSelStart = state.anchor;
            info.initialSelEnd = state.cursor;
            if (Build.VERSION.SDK_INT >= 30 && purpose != 2) {
                info.setInitialSurroundingText(state.text);
            }
            active = new Connection(this);
            return active;
        }

        void anchor() {
            if (active == null || !active.tracking || height <= 0) return;
            int[] offset = new int[2];
            getRootView().getLocationOnScreen(offset);
            Matrix m = new Matrix();
            m.setTranslate(offset[0], offset[1]);
            CursorAnchorInfo.Builder info = new CursorAnchorInfo.Builder()
                .setMatrix(m).setSelectionRange(state.anchor, state.cursor)
                .setInsertionMarkerLocation(left, top, top + height, top + height,
                    CursorAnchorInfo.FLAG_HAS_VISIBLE_REGION);
            if (state.from >= 0 && purpose != 2) {
                info.setComposingText(state.from, state.text.substring(state.from, state.to));
            }
            ime.updateCursorAnchorInfo(this, info.build());
        }
    }

    private final class Connection extends BaseInputConnection {
        final Client client;
        final Editable buffer;
        int depth;
        boolean tracking, closed, pendingAction, pendingPaste;
        ExtractedTextRequest monitor;

        Connection(Client owner) {
            super(owner, true);
            client = owner;
            Batch b = owner.state;
            buffer = new SpannableStringBuilder(b.text);
            Selection.setSelection(buffer, b.anchor, b.cursor);
            if (b.from >= 0) super.setComposingRegion(b.from, b.to);
        }

        @Override public Editable getEditable() { return closed ? null : buffer; }

        @Override public void closeConnection() {
            closed = true;
            if (client.active == this) client.active = null;
        }

        @Override public boolean beginBatchEdit() {
            if (closed) return false;
            depth++;
            return true;
        }

        @Override public boolean endBatchEdit() {
            if (closed || depth == 0) return false;
            depth--;
            publish();
            if (pendingPaste && depth == 0 && client.active == this) {
                pendingPaste = false;
                paste();
            }
            if (pendingAction && depth == 0 && client.active == this) {
                pendingAction = false;
                action();
            }
            return depth > 0;
        }

        private void publish() {
            if (depth != 0 || client.active != this) return;
            int from = getComposingSpanStart(buffer);
            int to = getComposingSpanEnd(buffer);
            if (from == to) { from = -1; to = -1; }
            Batch b = new Batch(buffer.toString(), Selection.getSelectionStart(buffer),
                    Selection.getSelectionEnd(buffer), from, to);
            if (b.matches(client.state)) return;
            for (int i = 0; i < b.text.length(); i++) {
                char ch = b.text.charAt(i);
                if (Character.isSurrogate(ch)) {
                    if (i+1 == b.text.length() || !Character.isSurrogatePair(ch, b.text.charAt(i+1))) {
                        output.send(client.session, 0, "", -1, -1, -1, -1);
                        closeConnection();
                        return;
                    }
                    i++;
                }
            }
            client.state = b;
            output.send(client.session, 0, b.text, b.anchor, b.cursor, from, to);
            client.ime.updateSelection(client, b.anchor, b.cursor, from, to);
            if (monitor != null) client.ime.updateExtractedText(client, monitor.token, extract());
            client.anchor();
        }

        @Override public boolean setSelection(int start, int end) {
            if (closed || start < 0 || end < 0 || start > buffer.length() || end > buffer.length()) {
                return false;
            }
            Selection.setSelection(buffer, start, end);
            publish();
            return true;
        }

        @Override public boolean setComposingRegion(int from, int to) {
            if (closed) return false;
            boolean ok = super.setComposingRegion(from, to);
            publish();
            return ok;
        }

        @Override public boolean finishComposingText() {
            if (closed) return false;
            boolean ok = super.finishComposingText();
            publish();
            return ok;
        }

        private void action() {
            if (closed || client.active != this) return;
            if (depth > 0) pendingAction = true;
            else output.send(client.session, 1, null, 0, 0, 0, 0);
        }

        @Override public boolean performEditorAction(int action) {
            if (closed) return false;
            finishComposingText();
            action();
            return true;
        }

        @Override public boolean sendKeyEvent(KeyEvent key) {
            if (closed) return false;
            if (key.getKeyCode() != KeyEvent.KEYCODE_ENTER || !key.hasNoModifiers()) {
                return super.sendKeyEvent(key);
            }
            if (key.getAction() == KeyEvent.ACTION_DOWN && key.getRepeatCount() == 0) {
                if (getComposingSpanStart(buffer) >= 0) finishComposingText();
                else if (client.action == EditorInfo.IME_ACTION_NONE) commitText("\n", 1);
                else action();
            }
            return true;
        }

        private void paste() {
            if (closed || client.active != this) return;
            if (depth > 0) {
                pendingPaste = true;
                return;
            }
            ClipboardManager cb = client.getContext().getSystemService(ClipboardManager.class);
            ClipData data = cb.getPrimaryClip();
            if (data == null || data.getItemCount() == 0) return;
            CharSequence text = data.getItemAt(0).getText();
            output.send(client.session, 3, text == null ? null : text.toString(), 0, 0, 0, 0);
        }

        @Override public boolean performContextMenuAction(int id) {
            if (closed) return false;
            if (id == android.R.id.selectAll) return setSelection(0, buffer.length());
            if (id == android.R.id.paste || id == android.R.id.pasteAsPlainText) {
                finishComposingText();
                paste();
                return true;
            }
            ClipboardManager cb = client.getContext().getSystemService(ClipboardManager.class);
            if (client.purpose == 2 || (id != android.R.id.copy && id != android.R.id.cut)) return false;
            int a = Selection.getSelectionStart(buffer);
            int b = Selection.getSelectionEnd(buffer);
            if (a < 0 || b < 0 || a == b) return false;
            cb.setPrimaryClip(ClipData.newPlainText(null, TextUtils.substring(buffer,
                    Math.min(a,b), Math.max(a,b))));
            if (id == android.R.id.cut) {
                beginBatchEdit();
                finishComposingText();
                commitText("", 1);
                endBatchEdit();
            }
            return true;
        }

        private ExtractedText extract() {
            ExtractedText text = new ExtractedText();
            text.text = buffer.toString();
            text.selectionStart = Selection.getSelectionStart(buffer);
            text.selectionEnd = Selection.getSelectionEnd(buffer);
            text.partialStartOffset = text.partialEndOffset = -1;
            text.flags = client.multiline ? 0 : ExtractedText.FLAG_SINGLE_LINE;
            return text;
        }

        @Override public ExtractedText getExtractedText(ExtractedTextRequest request, int flags) {
            if (closed) return null;
            if ((flags & GET_EXTRACTED_TEXT_MONITOR) != 0) monitor = request;
            return extract();
        }

        @Override public boolean requestCursorUpdates(int flags) {
            if (closed || (flags & ~(CURSOR_UPDATE_IMMEDIATE | CURSOR_UPDATE_MONITOR)) != 0) return false;
            tracking = flags != 0;
            if ((flags & CURSOR_UPDATE_IMMEDIATE) != 0) client.anchor();
            tracking = (flags & CURSOR_UPDATE_MONITOR) != 0;
            return true;
        }
    }
}
