package rs.fuju;

import android.content.ClipData;
import android.content.ClipboardManager;
import android.graphics.Insets;
import android.os.SystemClock;
import android.test.ActivityInstrumentationTestCase2;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsAnimation;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.ExtractedTextRequest;
import android.view.inputmethod.InputConnection;
import com.tryanks.tcode.TcodeActivity;
import java.util.ArrayList;
import java.util.List;

@SuppressWarnings("deprecation")
public final class FujuInputTest extends ActivityInstrumentationTestCase2<TcodeActivity> {
    private record Edit(String text, int anchor, int cursor, int from, int to) {}
    private final ArrayList<Edit> sent = new ArrayList<>();
    private final ArrayList<String> pasted = new ArrayList<>();
    private final ArrayList<Integer> heights = new ArrayList<>();
    private InputConnection input;
    private FujuInput client;
    private long session;

    public FujuInputTest() {
        super(TcodeActivity.class);
    }

    @Override protected void setUp() throws Exception {
        super.setUp();
        TcodeActivity activity = getActivity();
        long deadline = SystemClock.uptimeMillis() + 15000;
        while (activity.waitingForFirstFrame() && SystemClock.uptimeMillis() < deadline) {
            SystemClock.sleep(30);
        }
        assertFalse("This activity must present its own first frame", activity.waitingForFirstFrame());
        client = new FujuInput(activity, (id, kind, text, anchor, cursor, from, to) -> {
            if (kind == 0) {
                assertEquals(session, id);
                sent.add(new Edit(text, anchor, cursor, from, to));
            } else if (kind == 2) {
                heights.add(to);
            } else if (kind == 3) {
                assertEquals(session, id);
                pasted.add(text);
            }
        });
    }

    @Override protected void tearDown() throws Exception {
        if (client != null) client.close();
        super.tearDown();
    }

    private void bind(String value, int caret) {
        client.bind(++session, value, caret, caret, -1, -1, 0, 0, true, true, false);
        getInstrumentation().waitForIdleSync();
        getInstrumentation().runOnMainSync(() -> {
            View focused = getActivity().getCurrentFocus();
            assertNotNull(focused);
            input = focused.onCreateInputConnection(new EditorInfo());
            assertNotNull(input);
        });
        sent.clear();
    }

    public void testComposerReceivesTheKeyboardPositionBeforeTheDestination() throws Throwable {
        bind("", 0);
        runTestOnUiThread(() -> {
            View field = getActivity().getCurrentFocus();
            int ime = WindowInsets.Type.ime();
            WindowInsetsAnimation slide = new WindowInsetsAnimation(ime, null, 260);
            Insets end = Insets.of(0, 0, 0, 1100);
            WindowInsets target = new WindowInsets.Builder().setInsets(ime, end).build();
            heights.clear();
            field.dispatchWindowInsetsAnimationPrepare(slide);
            field.dispatchApplyWindowInsets(target);
            field.dispatchWindowInsetsAnimationStart(slide, new WindowInsetsAnimation.Bounds(Insets.NONE, end));
            List<Integer> steps = List.of(104, 491, 733, 580, 1100);
            for (int height : steps) {
                WindowInsets frame = new WindowInsets.Builder().setInsets(ime, Insets.of(0, 0, 0, height)).build();
                field.dispatchWindowInsetsAnimationProgress(frame, List.of(slide));
            }
            field.dispatchWindowInsetsAnimationEnd(slide);
            assertEquals(steps, heights);
            field.dispatchApplyWindowInsets(new WindowInsets.Builder().build());
            assertEquals(Integer.valueOf(0), heights.get(heights.size() - 1));
        });
    }

    public void testImeEditPanelActionsEditTheDraftAndClipboard() throws Throwable {
        bind("hello 世界", 0);
        runTestOnUiThread(() -> {
            ClipboardManager clipboard = getActivity().getSystemService(ClipboardManager.class);
            clipboard.clearPrimaryClip();
            input.performContextMenuAction(android.R.id.paste);
            assertTrue(pasted.isEmpty());
            assertFalse(input.performContextMenuAction(android.R.id.copy));
            assertTrue(sent.isEmpty());
            assertTrue(input.performContextMenuAction(android.R.id.selectAll));
            assertEquals(new Edit("hello 世界", 0, 8, -1, -1), sent.get(0));
            assertTrue(input.performContextMenuAction(android.R.id.copy));
            assertEquals("hello 世界", clipboard.getPrimaryClip().getItemAt(0).getText().toString());
            assertEquals(1, sent.size());
            input.setSelection(6, 8);
            assertTrue(input.performContextMenuAction(android.R.id.cut));
            assertEquals("世界", clipboard.getPrimaryClip().getItemAt(0).getText().toString());
            assertEquals(new Edit("hello ", 6, 6, -1, -1), sent.get(sent.size() - 1));
            clipboard.setPrimaryClip(ClipData.newPlainText(null, "again"));
            assertTrue(input.performContextMenuAction(android.R.id.paste));
            assertEquals(1, pasted.size());
            assertEquals("again", pasted.get(0));
        });
    }

    public void testAutocompletePublishesTheCompleteReplacementOnce() throws Throwable {
        for (boolean composing : new boolean[] {false, true}) {
            bind("an exmple here", 9);
            runTestOnUiThread(() -> {
                input.beginBatchEdit();
                if (composing) {
                    input.setComposingRegion(3, 9);
                } else {
                    input.deleteSurroundingText(6, 0);
                }
                input.commitText("example", 1);
                assertTrue(sent.isEmpty());
                input.endBatchEdit();
                assertEquals(1, sent.size());
                assertEquals(new Edit("an example here", 10, 10, -1, -1), sent.get(0));
            });
        }
    }

    public void testRetiredConnectionCannotChangeTheNextDraft() throws Throwable {
        bind("old", 3);
        InputConnection retired = input;
        bind("new", 3);
        runTestOnUiThread(() -> {
            retired.commitText("stale suggestion", 1);
            assertEquals("new", input.getExtractedText(new ExtractedTextRequest(), 0).text.toString());
            assertTrue(sent.isEmpty());
        });
    }
}
