package rs.fuju;

import android.app.Activity;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.PixelFormat;
import android.os.Build;
import android.view.MotionEvent;
import android.view.WindowManager;
import android.view.inputmethod.InputMethodManager;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;

import androidx.webkit.WebMessageCompat;
import androidx.webkit.WebViewCompat;
import androidx.webkit.WebViewFeature;

import java.io.ByteArrayOutputStream;
import java.util.Collections;
import java.util.Set;
import java.util.concurrent.Executor;
import java.util.concurrent.Executors;

/** Companion for the Rust webview feature. The Activity need not extend a framework class. */
public final class FujuWebView {
    /** Optional host extension. Called on the main thread before the first load. */
    public interface Host {
        void configureBrowser(WebView page);
    }

    private static final Set<String> ORIGINS = Collections.singleton("*");
    private static final Executor ENCODER = Executors.newSingleThreadExecutor();
    private static native void deliver(long id, String kind, long request, String url, String value, byte[] data);

    private final Activity activity;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final long id;
    private final boolean listen;
    private final String script;
    private final String agent;
    private final int initialWidth;
    private final int initialHeight;

    private WebView view;
    private Panel panel;
    private boolean closed;
    private boolean loaded;
    private boolean capturing;
    private float zoom = 1;

    // NativeActivity calls this constructor on its native event thread.
    public FujuWebView(Activity activity, long id, boolean listen, String script, String agent, int width, int height) {
        this.activity = activity;
        this.id = id;
        this.listen = listen;
        this.script = script;
        this.agent = agent;
        this.initialWidth = width;
        this.initialHeight = height;
    }

    private void emit(String kind, String value) {
        if (!closed) deliver(id, kind, 0, null, value, null);
    }

    private void fail(String action, long request, String reason) {
        String kind = action.equals("capture") || action.equals("evaluate") ? action + "-error" : "error";
        deliver(id, kind, request, null, reason, null);
    }

    // NativeActivity's main input queue belongs to the renderer. A child
    // panel receives input directly and crops the full document without
    // resizing it as the containing scroll view moves.
    private final class Panel extends FrameLayout {
        private final WindowManager manager;
        private final WindowManager.LayoutParams layout;
        private boolean attached;

        Panel(WebView page) {
            super(activity);
            manager = activity.getWindowManager();
            layout = new WindowManager.LayoutParams(
                initialWidth, initialHeight, WindowManager.LayoutParams.TYPE_APPLICATION_PANEL,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE |
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL |
                WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH |
                WindowManager.LayoutParams.FLAG_HARDWARE_ACCELERATED |
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN, PixelFormat.TRANSLUCENT);
            layout.token = activity.getWindow().getDecorView().getWindowToken();
            layout.gravity = Gravity.LEFT | Gravity.TOP;
            layout.setTitle("Fuju browser");
            if (Build.VERSION.SDK_INT >= 30) layout.setFitInsetsTypes(0);
            if (Build.VERSION.SDK_INT >= 28) {
                layout.layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            }
            setVisibility(INVISIBLE);
            addView(page, new LayoutParams(initialWidth, initialHeight));
            manager.addView(this, layout);
            attached = true;
        }

        void place(int x, int y, int width, int height, int left, int top, int w, int h) {
            layout.x = left;
            layout.y = top;
            layout.width = w;
            layout.height = h;
            LayoutParams document = new LayoutParams(width, height, Gravity.TOP | Gravity.LEFT);
            document.leftMargin = x - left;
            document.topMargin = y - top;
            view.setLayoutParams(document);
            manager.updateViewLayout(this, layout);
            setVisibility(VISIBLE);
        }

        void keyboard(boolean take) {
            boolean owns = (layout.flags & WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE) == 0;
            if (owns == take || !attached) return;
            if (take) {
                layout.flags &= ~WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE;
            } else {
                activity.getSystemService(InputMethodManager.class).hideSoftInputFromWindow(getWindowToken(), 0);
                view.clearFocus();
                layout.flags |= WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE;
            }
            manager.updateViewLayout(this, layout);
            if (take) view.requestFocus();
        }

        @Override public boolean dispatchTouchEvent(MotionEvent event) {
            if (event.getActionMasked() == MotionEvent.ACTION_DOWN) keyboard(true);
            if (event.getActionMasked() == MotionEvent.ACTION_OUTSIDE) keyboard(false);
            return super.dispatchTouchEvent(event);
        }

        @Override public void onWindowFocusChanged(boolean focus) {
            super.onWindowFocusChanged(focus);
            if (focus) post(() -> {
                if (view != null && view.hasWindowFocus() && view.onCheckIsTextEditor())
                    activity.getSystemService(InputMethodManager.class).showSoftInput(view, 0);
            });
        }

        void detach() {
            if (!attached) return;
            attached = false;
            manager.removeViewImmediate(this);
        }
    }

    private void open() {
        if (activity.isFinishing() || activity.isDestroyed()) throw new IllegalStateException("Activity closed");
        WebView page = new WebView(activity);
        view = page;

        WebSettings settings = page.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setSupportMultipleWindows(true);
        if (!agent.isEmpty()) settings.setUserAgentString(agent);

        page.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest request) {
                Uri uri = request.getUrl();
                String scheme = uri.getScheme();
                if (("http".equalsIgnoreCase(scheme) || "https".equalsIgnoreCase(scheme)) && uri.getHost() != null)
                    return false;
                if (uri.toString().equals("about:blank")) return false;
                emit("blocked", uri.toString());
                return true;
            }
            @Override public void onPageStarted(WebView v, String url, Bitmap icon) {
                loaded = false;
                emit("started", url);
            }
            @Override public void onPageFinished(WebView v, String url) {
                if (v != view || closed) return;
                loaded = true;
                emit("finished", url);
            }
            @Override public boolean onRenderProcessGone(WebView v, RenderProcessGoneDetail detail) {
                emit("error", "The WebView renderer exited");
                close();
                return true;
            }
        });
        page.setWebChromeClient(new WebChromeClient() {
            @Override public void onReceivedTitle(WebView v, String title) { emit("title", title); }
        });
        page.setDownloadListener((url, ua, hint, mime, size) -> emit("blocked", url));
        if (listen) {
            if (!WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER))
                throw new IllegalStateException("WebView lacks a web message listener");
            WebViewCompat.addWebMessageListener(page, "ipc", ORIGINS, (source, message, origin, top, proxy) -> {
                if (top && source == view && !closed && message.getType() == WebMessageCompat.TYPE_STRING)
                    deliver(id, "message", 0, origin.toString(), message.getData(), null);
            });
        }
        if (!script.isEmpty()) {
            if (!WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT))
                throw new IllegalStateException("WebView lacks document start scripts");
            WebViewCompat.addDocumentStartJavaScript(page, script, ORIGINS);
        }
        if (activity instanceof Host) ((Host) activity).configureBrowser(page);
        panel = new Panel(page);
    }

    public void place(int x, int y, int width, int height, int left, int top, int w, int h) {
        main.post(() -> {
            if (closed || view == null) return;
            try { panel.place(x, y, width, height, left, top, w, h); }
            catch (RuntimeException error) {
                fail("place", 0, error.toString());
                close();
            }
        });
    }

    private void close() {
        closed = true;
        if (panel != null) {
            panel.detach();
            panel = null;
        }
        WebView old = view;
        view = null;
        if (old != null) {
            if (old.getParent() instanceof ViewGroup) ((ViewGroup) old.getParent()).removeView(old);
            old.destroy();
        }
    }

    public void post(String action, long request, String payload) {
        main.post(() -> {
            if ("close".equals(action)) { close(); return; }
            if (closed) {
                if (action.equals("capture") || action.equals("evaluate"))
                    fail(action, request, "The WebView is closed");
                return;
            }
            if (view == null) {
                try { open(); }
                catch (RuntimeException e) {
                    fail(action, request, e.toString());
                    close();
                    return;
                }
            }
            try { command(action, request, payload); }
            catch (RuntimeException e) { fail(action, request, e.toString()); }
        });
    }

    private void command(String action, long request, String payload) {
        if (!loaded && (action.equals("capture") || action.equals("evaluate")))
            throw new IllegalStateException("The document is not ready");
        switch (action) {
            case "url":
                loaded = false;
                view.loadUrl(payload);
                break;
            case "html":
                loaded = false;
                view.loadDataWithBaseURL(null, payload, "text/html", "UTF-8", null);
                break;
            case "back": view.goBack(); break;
            case "forward": view.goForward(); break;
            case "reload": loaded = false; view.reload(); break;
            case "pause": view.onPause(); break;
            case "resume": view.onResume(); break;
            case "stop": view.stopLoading(); break;
            case "focus": panel.keyboard(true); break;
            case "blur": panel.keyboard(false); break;
            case "hide": panel.keyboard(false); panel.setVisibility(View.INVISIBLE); break;
            case "zoom":
                float next = Float.parseFloat(payload);
                view.zoomBy(next / zoom);
                zoom = next;
                break;
            case "run": view.evaluateJavascript(payload, null); break;
            case "evaluate":
                view.evaluateJavascript(payload, value -> {
                    if (!closed) deliver(id, "evaluated", request, null, value, null);
                });
                break;
            case "capture": capture(request); break;
            default: throw new IllegalArgumentException("Unknown WebView command");
        }
    }

    private void capture(long request) {
        int width = view.getWidth(), height = view.getHeight();
        if (width < 1 || height < 1 || (long) width * height > 16777216)
            throw new IllegalStateException("Invalid WebView frame size");
        if (capturing) throw new IllegalStateException("A WebView capture is already in progress");
        Bitmap image = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
        view.draw(new Canvas(image));
        capturing = true;
        ENCODER.execute(() -> {
            try {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                if (image.compress(Bitmap.CompressFormat.PNG, 100, bytes))
                    deliver(id, "captured", request, null, null, bytes.toByteArray());
                else fail("capture", request, "WebView PNG encoding failed");
            } catch (RuntimeException e) {
                fail("capture", request, e.toString());
            } finally {
                image.recycle();
                main.post(() -> capturing = false);
            }
        });
    }
}
