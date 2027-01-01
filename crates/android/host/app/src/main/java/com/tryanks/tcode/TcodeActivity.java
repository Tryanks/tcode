package com.tryanks.tcode;

import android.Manifest;
import android.app.NativeActivity;
import android.app.PendingIntent;
import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ComponentName;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Color;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.provider.MediaStore;
import android.provider.Settings;
import android.util.Log;
import android.view.HapticFeedbackConstants;
import android.view.Window;
import android.view.WindowInsetsController;
import android.webkit.MimeTypeMap;
import android.widget.FrameLayout;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.util.HashSet;
import java.util.Locale;
import java.util.Objects;
import java.util.Set;

public final class TcodeActivity extends NativeActivity {
    private static final int REQUEST_CAMERA = 6102;
    private static final int REQUEST_IMAGES = 6103;
    private static final int REQUEST_MICROPHONE = 6104;
    private static final int HOST_OK = 0;
    private static final int HOST_CANCELLED = 1;
    private static final int HOST_ERROR = 2;

    public PreviewHost previewHost;
    private ScrollCaptureBridge scrollCapture;
    private Boolean appBackgroundDark;
    private long cameraRequest;
    private long imageRequest;
    private long microphoneRequest;
    private ConnectivityManager.NetworkCallback networkCallback;
    private android.net.wifi.WifiManager.MulticastLock multicastLock;

    private void watchDefaultNetwork() {
        ConnectivityManager connectivity = (ConnectivityManager)
            getApplicationContext().getSystemService(Context.CONNECTIVITY_SERVICE);
        if (connectivity == null) return;
        networkCallback = new ConnectivityManager.NetworkCallback() {
            @Override public void onAvailable(Network network) {
                defaultNetwork.available(network);
                nativeNetworkChanged();
            }

            @Override public void onLost(Network network) {
                defaultNetwork.lost(network);
                nativeNetworkChanged();
            }

            @Override public void onCapabilitiesChanged(Network network, NetworkCapabilities capabilities) {
                if (defaultNetwork.capabilities(capabilities)) nativeNetworkChanged();
            }

            @Override public void onLinkPropertiesChanged(Network network, LinkProperties properties) {
                if (defaultNetwork.addresses(properties)) nativeNetworkChanged();
            }
        };
        connectivity.registerDefaultNetworkCallback(networkCallback);
    }

    private static final class DefaultNetwork {
        private Network network;
        private int transports = -1;
        private boolean validated;
        private Set<LinkAddress> addresses;

        synchronized void available(Network network) {
            this.network = network;
            transports = -1;
            addresses = null;
        }

        synchronized void lost(Network network) {
            if (network.equals(this.network)) this.network = null;
        }

        synchronized boolean capabilities(NetworkCapabilities capabilities) {
            int bits = transportBits(capabilities);
            boolean valid = capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED);
            if (bits == transports && valid == validated) return false;
            boolean first = transports == -1;
            transports = bits;
            validated = valid;
            return !first;
        }

        synchronized boolean addresses(LinkProperties properties) {
            Set<LinkAddress> current = new HashSet<>(properties.getLinkAddresses());
            if (current.equals(addresses)) return false;
            boolean first = addresses == null;
            addresses = current;
            return !first;
        }

        synchronized boolean differs(Network network, NetworkCapabilities capabilities, LinkProperties properties) {
            boolean changed = !Objects.equals(network, this.network);
            this.network = network;
            if (capabilities != null) {
                int bits = transportBits(capabilities);
                boolean valid = capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED);
                changed |= bits != transports || valid != validated;
                transports = bits;
                validated = valid;
            }
            if (properties != null) {
                Set<LinkAddress> current = new HashSet<>(properties.getLinkAddresses());
                changed |= !current.equals(addresses);
                addresses = current;
            }
            return changed;
        }
    }

    private final DefaultNetwork defaultNetwork = new DefaultNetwork();

    private void checkDefaultNetwork() {
        ConnectivityManager connectivity = (ConnectivityManager)
            getApplicationContext().getSystemService(Context.CONNECTIVITY_SERVICE);
        if (connectivity == null) return;
        Network network = connectivity.getActiveNetwork();
        NetworkCapabilities capabilities = network == null ? null : connectivity.getNetworkCapabilities(network);
        LinkProperties properties = network == null ? null : connectivity.getLinkProperties(network);
        if (defaultNetwork.differs(network, capabilities, properties)) nativeNetworkChanged();
    }

    private static int transportBits(NetworkCapabilities capabilities) {
        int bits = 0;
        for (int transport = 0; transport < 32; transport++) {
            if (capabilities.hasTransport(transport)) bits |= 1 << transport;
        }
        return bits;
    }

    private void unwatchDefaultNetwork() {
        if (networkCallback == null) return;
        ConnectivityManager connectivity = (ConnectivityManager)
            getApplicationContext().getSystemService(Context.CONNECTIVITY_SERVICE);
        if (connectivity != null) connectivity.unregisterNetworkCallback(networkCallback);
        networkCallback = null;
    }

    public synchronized void tcodeMulticastLock(boolean acquire) {
        if (acquire) {
            if (multicastLock == null) {
                android.net.wifi.WifiManager wifi = (android.net.wifi.WifiManager)
                    getApplicationContext().getSystemService(Context.WIFI_SERVICE);
                if (wifi == null) return;
                multicastLock = wifi.createMulticastLock("tcode-lan-lookup");
                multicastLock.setReferenceCounted(true);
            }
            multicastLock.acquire();
        } else if (multicastLock != null && multicastLock.isHeld()) {
            multicastLock.release();
        }
    }

    private native void nativeOnBack();
    private native void nativeQrScanCompleted(long requestId, int status, String value);
    private native void nativeImagePicked(long requestId, String name, String mime, byte[] bytes);
    private native void nativeImagePickFinished(long requestId, int status, String error);
    private native void nativeSaveFinished(long requestId, String error);
    private native void nativeNetworkChanged();
    private native void nativeMicrophoneAnswered(long requestId, boolean allowed);
    private native void nativeScrollCaptureSearch(long request);
    private native void nativeScrollCaptureStart();
    private native void nativeScrollCaptureImage(long request, int top);
    private native void nativeScrollCaptureEnd();

    private volatile boolean firstFrame;

    public void tcodeFirstFrameRendered() {
        firstFrame = true;
    }

    public boolean waitingForFirstFrame() {
        return !firstFrame;
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        androidx.core.splashscreen.SplashScreen splash =
                androidx.core.splashscreen.SplashScreen.installSplashScreen(this);
        ensureNativeLibraryVisibleToJvm();
        super.onCreate(savedInstanceState);
        splash.setKeepOnScreenCondition(this::waitingForFirstFrame);
        configureEdgeToEdgeWindow();

        previewHost = new PreviewHost(this);
        if (Build.VERSION.SDK_INT >= 31) {
            scrollCapture = new ScrollCaptureBridge(this, getWindow(), new ScrollCaptureBridge.Host() {
                @Override public void search(long request) { nativeScrollCaptureSearch(request); }
                @Override public void start() { nativeScrollCaptureStart(); }
                @Override public void image(long request, int top) { nativeScrollCaptureImage(request, top); }
                @Override public void end() { nativeScrollCaptureEnd(); }
            });
            addContentView(scrollCapture, new FrameLayout.LayoutParams(
                    FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        }

        watchDefaultNetwork();
    }

    @Override
    protected void onDestroy() {
        unwatchDefaultNetwork();
        super.onDestroy();
    }

    @Override
    protected void onResume() {
        super.onResume();
        checkDefaultNetwork();
    }

    private void ensureNativeLibraryVisibleToJvm() {
        try {
            ActivityInfo info = getPackageManager().getActivityInfo(
                    new ComponentName(this, getClass()), PackageManager.GET_META_DATA);
            String library = info.metaData == null
                    ? null : info.metaData.getString("android.app.lib_name");
            if (library == null || library.isEmpty()) {
                throw new IllegalStateException("android.app.lib_name is required");
            }
            System.loadLibrary(library);
        } catch (PackageManager.NameNotFoundException error) {
            throw new IllegalStateException("Unable to resolve Tcode activity metadata", error);
        }
    }

    @SuppressWarnings("deprecation")
    private void configureEdgeToEdgeWindow() {
        Window window = getWindow();
        boolean lightAppearance = appBackgroundDark != null ? !appBackgroundDark
                : (getResources().getConfiguration().uiMode
                    & Configuration.UI_MODE_NIGHT_MASK) != Configuration.UI_MODE_NIGHT_YES;
        window.setStatusBarColor(Color.TRANSPARENT);
        window.setNavigationBarColor(Color.TRANSPARENT);
        window.setStatusBarContrastEnforced(false);
        window.setNavigationBarContrastEnforced(false);
        window.setDecorFitsSystemWindows(false);
        WindowInsetsController controller = window.getInsetsController();
        if (controller != null) {
            int lightBars = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                    | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
            controller.setSystemBarsAppearance(lightAppearance ? lightBars : 0, lightBars);
        }
    }

    public void tcodeSetAppBackgroundDark(boolean dark) {
        appBackgroundDark = dark;
        Configuration configuration = new Configuration(getResources().getConfiguration());
        configuration.uiMode = (configuration.uiMode & ~Configuration.UI_MODE_NIGHT_MASK)
                | (dark ? Configuration.UI_MODE_NIGHT_YES : Configuration.UI_MODE_NIGHT_NO);
        int canvas = createConfigurationContext(configuration).getColor(R.color.canvas);
        getWindow().setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(canvas));
        configureEdgeToEdgeWindow();
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() { nativeOnBack(); }

    public void tcodeHapticLongPress() {
        getWindow().getDecorView().performHapticFeedback(HapticFeedbackConstants.LONG_PRESS);
    }

    public void tcodeHapticThreshold() {
        getWindow().getDecorView().performHapticFeedback(Build.VERSION.SDK_INT >= 34
                ? HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE
                : HapticFeedbackConstants.CONTEXT_CLICK);
    }

    public void tcodeHapticSelection() {
        getWindow().getDecorView().performHapticFeedback(Build.VERSION.SDK_INT >= 34
                ? HapticFeedbackConstants.SEGMENT_TICK
                : HapticFeedbackConstants.CLOCK_TICK);
    }

    public void tcodeOpenUrl(String url) {
        try {
            startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
        } catch (ActivityNotFoundException error) {
            Log.w("Tcode", "No application can open this URL", error);
        }
    }

    private static final String INSTALL_STATUS = "com.tryanks.tcode.INSTALL_STATUS";

    public void tcodeInstallApk(String path) {
        if (!getPackageManager().canRequestPackageInstalls()) {
            try {
                startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                        Uri.parse("package:" + getPackageName())));
            } catch (ActivityNotFoundException error) {
                Log.w("Tcode", "No settings screen allows installing the update", error);
            }
            return;
        }
        new Thread(() -> commitInstall(new File(path)), "tcode-install").start();
    }

    private void commitInstall(File apk) {
        PackageInstaller installer = getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(
                PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        params.setAppPackageName(getPackageName());
        try {
            int id = installer.createSession(params);
            try (PackageInstaller.Session session = installer.openSession(id)) {
                try (InputStream in = new FileInputStream(apk);
                     OutputStream out = session.openWrite("tcode.apk", 0, apk.length())) {
                    byte[] buffer = new byte[1 << 16];
                    int read;
                    while ((read = in.read(buffer)) != -1) out.write(buffer, 0, read);
                    session.fsync(out);
                }
                Intent status = new Intent(this, TcodeActivity.class).setAction(INSTALL_STATUS);
                PendingIntent sender = PendingIntent.getActivity(this, id, status,
                        PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE);
                session.commit(sender.getIntentSender());
            }
        } catch (IOException | RuntimeException error) {
            Log.e("Tcode", "Could not hand the update to the package installer", error);
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (!INSTALL_STATUS.equals(intent.getAction())) return;
        int status = intent.getIntExtra(
                PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            @SuppressWarnings("deprecation")
            Intent confirm = intent.getParcelableExtra(Intent.EXTRA_INTENT);
            if (confirm != null) startActivity(confirm);
        } else if (status != PackageInstaller.STATUS_SUCCESS) {
            Log.w("Tcode", "The update was not installed: "
                    + intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE));
        }
    }

    public String tcodeDataDir() {
        return getFilesDir().getAbsolutePath();
    }

    public String tcodeCacheDir() {
        return getCacheDir().getAbsolutePath();
    }

    public String tcodeDeviceModel() {
        String name = Settings.Global.getString(getContentResolver(), "device_name");
        if (name != null && !name.trim().isEmpty()) return name.trim();
        name = marketName();
        if (name != null && !name.trim().isEmpty()) return name.trim();
        String manufacturer = Build.MANUFACTURER == null ? "" : Build.MANUFACTURER.trim();
        String model = Build.MODEL == null ? "" : Build.MODEL.trim();
        if (model.isEmpty()) return manufacturer.isEmpty() ? "Android" : manufacturer;
        if (manufacturer.isEmpty() || model.toLowerCase(Locale.ROOT).startsWith(manufacturer.toLowerCase(Locale.ROOT))) {
            return model;
        }
        return manufacturer + " " + model;
    }

    public String tcodeDevicePlatform() {
        String release = Build.VERSION.RELEASE == null ? "" : Build.VERSION.RELEASE.trim();
        return release.isEmpty() ? "Android" : "Android " + release;
    }

    private static String marketName() {
        try {
            Class<?> properties = Class.forName("android.os.SystemProperties");
            Object value = properties.getMethod("get", String.class).invoke(null, "ro.product.marketname");
            return value instanceof String ? (String) value : null;
        } catch (Exception | LinkageError error) {
            return null;
        }
    }

    public int[] tcodeWordBreaks(String text) {
        android.icu.text.BreakIterator iterator = android.icu.text.BreakIterator.getWordInstance();
        iterator.setText(text);
        int[] breaks = new int[text.length() + 1];
        int count = 0;
        for (int boundary = iterator.first();
                boundary != android.icu.text.BreakIterator.DONE && count < breaks.length;
                boundary = iterator.next()) {
            breaks[count++] = boundary;
        }
        return java.util.Arrays.copyOf(breaks, count);
    }

    public String tcodeSystemLocale() {
        android.os.LocaleList locales = getResources().getConfiguration().getLocales();
        Locale locale = locales.isEmpty() ? Locale.getDefault() : locales.get(0);
        return locale.toLanguageTag();
    }

    public void tcodeStartCameraScan(long requestId, String cancel, String hint) {
        if (cameraRequest != 0) {
            nativeQrScanCompleted(requestId, HOST_ERROR, "busy");
            return;
        }
        cameraRequest = requestId;
        try {
            Intent intent = new Intent(this, QrScannerActivity.class);
            intent.putExtra(QrScannerActivity.EXTRA_CANCEL, cancel);
            intent.putExtra(QrScannerActivity.EXTRA_HINT, hint);
            startActivityForResult(intent, REQUEST_CAMERA);
        } catch (RuntimeException error) {
            cameraRequest = 0;
            nativeQrScanCompleted(requestId, HOST_ERROR, errorMessage(error));
        }
    }

    public void tcodeRequestMicrophone(long requestId) {
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                == PackageManager.PERMISSION_GRANTED) {
            nativeMicrophoneAnswered(requestId, true);
            return;
        }
        if (microphoneRequest != 0) {
            nativeMicrophoneAnswered(microphoneRequest, false);
        }
        microphoneRequest = requestId;
        requestPermissions(new String[] {Manifest.permission.RECORD_AUDIO}, REQUEST_MICROPHONE);
    }

    @Override
    public void onRequestPermissionsResult(
            int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode != REQUEST_MICROPHONE || microphoneRequest == 0) {
            return;
        }
        long request = microphoneRequest;
        microphoneRequest = 0;
        nativeMicrophoneAnswered(request, grantResults.length > 0
                && grantResults[0] == PackageManager.PERMISSION_GRANTED);
    }

    public void tcodePickImages(long requestId) {
        if (imageRequest != 0) {
            nativeImagePickFinished(requestId, HOST_ERROR, "busy");
            return;
        }
        imageRequest = requestId;
        try {
            Intent intent;
            if (Build.VERSION.SDK_INT >= 33) {
                intent = new Intent(android.provider.MediaStore.ACTION_PICK_IMAGES);
                intent.putExtra(android.provider.MediaStore.EXTRA_PICK_IMAGES_MAX,
                        android.provider.MediaStore.getPickImagesMaxLimit());
            } else {
                intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                intent.addCategory(Intent.CATEGORY_OPENABLE);
                intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
            }
            intent.setType("image/*");
            startActivityForResult(intent, REQUEST_IMAGES);
        } catch (RuntimeException error) {
            imageRequest = 0;
            nativeImagePickFinished(requestId, HOST_ERROR, errorMessage(error));
        }
    }

    public void tcodePickFiles(long requestId) {
        if (imageRequest != 0) {
            nativeImagePickFinished(requestId, HOST_ERROR, "busy");
            return;
        }
        imageRequest = requestId;
        try {
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            intent.addCategory(Intent.CATEGORY_OPENABLE);
            intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
            intent.setType("*/*");
            startActivityForResult(intent, REQUEST_IMAGES);
        } catch (RuntimeException error) {
            imageRequest = 0;
            nativeImagePickFinished(requestId, HOST_ERROR, errorMessage(error));
        }
    }

    private void deliverPickedImages(long request, int resultCode, Intent data) {
        java.util.ArrayList<Uri> uris = new java.util.ArrayList<>();
        if (resultCode == Activity.RESULT_OK && data != null) {
            ClipData clip = data.getClipData();
            if (clip != null) {
                for (int i = 0; i < clip.getItemCount(); i++) {
                    Uri uri = clip.getItemAt(i).getUri();
                    if (uri != null) uris.add(uri);
                }
            } else if (data.getData() != null) {
                uris.add(data.getData());
            }
        }
        if (uris.isEmpty()) {
            nativeImagePickFinished(request, HOST_CANCELLED, null);
            return;
        }
        new Thread(() -> {
            try {
                for (Uri uri : uris) {
                    byte[] bytes = readAll(uri);
                    String mime = getContentResolver().getType(uri);
                    nativeImagePicked(request, displayName(uri), mime, bytes);
                }
                nativeImagePickFinished(request, HOST_OK, null);
            } catch (Exception error) {
                nativeImagePickFinished(request, HOST_ERROR, errorMessage(error));
            }
        }, "tcode-image-pick").start();
    }

    private interface Contents {
        void writeTo(OutputStream out) throws IOException;
    }

    public void tcodeSaveImage(long requestId, String name, String mime, byte[] bytes) {
        save(requestId,
                MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY),
                Environment.DIRECTORY_PICTURES + "/Tcode", name, mime, out -> out.write(bytes));
    }

    public void tcodeSaveFile(long requestId, String path) {
        File file = new File(path);
        String name = file.getName();
        String extension = name.substring(name.lastIndexOf('.') + 1).toLowerCase(Locale.ROOT);
        String known = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension);
        save(requestId,
                MediaStore.Downloads.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY),
                Environment.DIRECTORY_DOWNLOADS, name,
                known == null ? "application/octet-stream" : known,
                out -> Files.copy(file.toPath(), out));
    }

    private void save(long requestId, Uri collection, String directory, String name, String mime,
            Contents contents) {
        new Thread(() -> {
            Uri saved = null;
            try {
                ContentValues values = new ContentValues();
                values.put(MediaStore.MediaColumns.DISPLAY_NAME, name);
                values.put(MediaStore.MediaColumns.MIME_TYPE, mime);
                values.put(MediaStore.MediaColumns.RELATIVE_PATH, directory);
                values.put(MediaStore.MediaColumns.IS_PENDING, 1);
                saved = getContentResolver().insert(collection, values);
                if (saved == null) throw new IOException("MediaStore");
                try (OutputStream out = getContentResolver().openOutputStream(saved)) {
                    if (out == null) throw new IOException("cannot open " + saved);
                    contents.writeTo(out);
                }
                values.clear();
                values.put(MediaStore.MediaColumns.IS_PENDING, 0);
                getContentResolver().update(saved, values, null, null);
                nativeSaveFinished(requestId, null);
            } catch (IOException | RuntimeException error) {
                if (saved != null) getContentResolver().delete(saved, null, null);
                nativeSaveFinished(requestId, errorMessage(error));
            }
        }, "tcode-save").start();
    }

    private byte[] readAll(Uri uri) throws java.io.IOException {
        try (java.io.InputStream input = getContentResolver().openInputStream(uri)) {
            if (input == null) throw new java.io.IOException("cannot open " + uri);
            java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
            byte[] buffer = new byte[64 * 1024];
            int read;
            while ((read = input.read(buffer)) != -1) out.write(buffer, 0, read);
            return out.toByteArray();
        }
    }

    private String displayName(Uri uri) {
        try (android.database.Cursor cursor = getContentResolver().query(
                uri, new String[] {android.provider.OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst()) {
                String name = cursor.getString(0);
                if (name != null && !name.isEmpty()) return name;
            }
        } catch (RuntimeException ignored) {
        }
        String segment = uri.getLastPathSegment();
        return segment == null || segment.isEmpty() ? "file" : segment;
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQUEST_IMAGES) {
            long request = imageRequest;
            imageRequest = 0;
            if (request != 0) deliverPickedImages(request, resultCode, data);
            return;
        }
        if (requestCode != REQUEST_CAMERA) {
            return;
        }
        long request = cameraRequest;
        cameraRequest = 0;
        String value = data == null ? null : data.getStringExtra(QrScannerActivity.EXTRA_VALUE);
        String error = data == null ? null : data.getStringExtra(QrScannerActivity.EXTRA_ERROR);
        if (resultCode == Activity.RESULT_OK && value != null) {
            nativeQrScanCompleted(request, HOST_OK, value);
        } else if (error != null) {
            nativeQrScanCompleted(request, HOST_ERROR, error);
        } else {
            nativeQrScanCompleted(request, HOST_CANCELLED, null);
        }
    }

    public void tcodeScrollCaptureBounds(long request, int left, int top, int right, int bottom) {
        if (scrollCapture != null) scrollCapture.onBounds(request, left, top, right, bottom);
    }

    public void tcodeScrollCaptureRendered(long request, boolean ok, int scrolled) {
        if (scrollCapture != null) scrollCapture.onRendered(request, ok, scrolled);
    }

    private static String errorMessage(Throwable error) {
        String message = error.getMessage();
        return message == null || message.isEmpty() ? error.getClass().getSimpleName() : message;
    }

}
