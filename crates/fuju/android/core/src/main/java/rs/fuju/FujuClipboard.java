package rs.fuju;

import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ContentProvider;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.UUID;

/** The application opts into copying files by registering this read-only
 * provider under its own authority. Pasting needs no provider registration. */
public final class FujuClipboard extends ContentProvider {
    private static String authority(Context app) {
        return app.getPackageName() + ".fuju.clipboard";
    }

    private static File directory(Context app) {
        return new File(app.getCacheDir(), "fuju-clipboard");
    }

    // A new name for every item of every write. An earlier URI cannot
    // point at the data from a subsequent copy, even with the same title.
    private static final String ITEM = "[0-9a-f-]{36}-[0-9]+";

    private File lookup(Uri uri) {
        Context app = getContext();
        List<String> parts = uri.getPathSegments();
        if (app == null || !authority(app).equals(uri.getAuthority())
                || parts.size() != 2 || !parts.get(0).matches(ITEM)) return null;
        File file = new File(directory(app), parts.get(0));
        return file.isFile() ? file : null;
    }

    @Override public boolean onCreate() { return true; }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        File file = lookup(uri);
        if (file == null || !"r".equals(mode)) throw new FileNotFoundException();
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override public String getType(Uri uri) {
        if (lookup(uri) == null) return null;
        String name = uri.getLastPathSegment();
        int dot = name.lastIndexOf('.');
        String type = dot < 0 ? null : MimeTypeMap.getSingleton()
            .getMimeTypeFromExtension(name.substring(dot + 1).toLowerCase(Locale.ROOT));
        return type != null ? type : "application/octet-stream";
    }

    @Override public Cursor query(Uri uri, String[] projection, String selection,
                                  String[] selectionArgs, String orderBy) {
        File file = lookup(uri);
        if (file == null) return null;
        if (projection == null) {
            projection = new String[] { OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE };
        }
        MatrixCursor result = new MatrixCursor(projection, 1);
        MatrixCursor.RowBuilder row = result.newRow();
        for (String column : projection) {
            if (OpenableColumns.DISPLAY_NAME.equals(column)) row.add(uri.getLastPathSegment());
            else if (OpenableColumns.SIZE.equals(column)) row.add(file.length());
            else row.add(null);
        }
        return result;
    }

    @Override public Uri insert(Uri uri, ContentValues values) { return null; }
    @Override public int update(Uri uri, ContentValues values, String where, String[] args) { return 0; }
    @Override public int delete(Uri uri, String where, String[] args) { return 0; }

    private static synchronized boolean copy(Context app, byte[] png, String[] paths) {
        File folder = directory(app);
        String owner = authority(app);
        if (app.getPackageManager().resolveContentProvider(owner, 0) == null) return false;
        String prefix = UUID.randomUUID().toString() + "-";
        boolean sent = false;
        try {
            if (!folder.isDirectory() && !folder.mkdirs()) return false;
            ContentResolver resolver = app.getContentResolver();
            ClipData clip = null;
            int count = png == null ? paths.length : 1;
            for (int i = 0; i < count; i++) {
                String id = prefix + i;
                String title = "clipboard.png";
                File item = new File(folder, id);
                if (png != null) {
                    Files.write(item.toPath(), png);
                } else {
                    File original = new File(paths[i]);
                    if (!original.isFile()) return false;
                    title = original.getName();
                    Files.copy(original.toPath(), item.toPath());
                }
                Uri uri = new Uri.Builder().scheme("content").authority(owner)
                    .appendPath(id).appendPath(title).build();
                if (clip == null) clip = ClipData.newUri(resolver, title, uri);
                else clip.addItem(resolver, new ClipData.Item(uri));
            }
            if (clip == null) return false;
            app.getSystemService(ClipboardManager.class).setPrimaryClip(clip);
            sent = true;
            return true;
        } catch (IOException | RuntimeException ignored) {
            return false;
        } finally {
            // Retain the previous copy if preparing this one failed.
            File[] entries = folder.listFiles();
            if (entries != null) for (File item : entries) {
                String id = item.getName();
                if (id.matches(ITEM) && sent != id.startsWith(prefix)) item.delete();
            }
        }
    }

    private static String displayName(ContentResolver resolver, Uri uri) {
        String[] columns = { OpenableColumns.DISPLAY_NAME };
        try (Cursor cursor = resolver.query(uri, columns, null, null, null)) {
            if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0)) return cursor.getString(0);
        } catch (RuntimeException ignored) {}
        String name = uri.getLastPathSegment();
        return name == null ? "" : name;
    }

    private static String[] documents(Context app) {
        ClipData clip = app.getSystemService(ClipboardManager.class).getPrimaryClip();
        if (clip == null) return null;
        ContentResolver resolver = app.getContentResolver();
        List<String> rows = new ArrayList<>();
        for (int i = 0; i < clip.getItemCount(); i++) {
            Uri uri = clip.getItemAt(i).getUri();
            if (uri == null || !"content".equals(uri.getScheme())) continue;
            try {
                String type = resolver.getType(uri);
                String name = displayName(resolver, uri);
                rows.add(uri.toString());
                rows.add(name);
                rows.add(type != null ? type : "application/octet-stream");
            } catch (RuntimeException ignored) {}
        }
        return rows.toArray(new String[0]);
    }

    private static byte[] read(Context app, String value, int limit) throws IOException {
        Uri uri = Uri.parse(value);
        if (!"content".equals(uri.getScheme())) return null;
        try (InputStream input = app.getContentResolver().openInputStream(uri)) {
            if (input == null) return null;
            ByteArrayOutputStream result = new ByteArrayOutputStream();
            byte[] chunk = new byte[16384];
            for (int n; (n = input.read(chunk)) != -1;) {
                if (n <= 0 || n > limit - result.size()) return null;
                result.write(chunk, 0, n);
            }
            return result.toByteArray();
        }
    }
}
