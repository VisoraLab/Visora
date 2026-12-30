package com.google.androidgamesdk;

import android.view.inputmethod.EditorInfo;
import com.google.androidgamesdk.gametextinput.InputConnection;
import com.google.androidgamesdk.gametextinput.Settings;

/**
 * GameTextInput's connection to the soft keyboard, which also tells the app when the keyboard
 * moves the selection without an edit: GameTextInput only does at the end of a batch of edits,
 * so the caret that a slide on the space bar moves stayed still until the finger let go. Its
 * report of a state given by the app also tells the app that the keyboard has it.
 *
 * <p>In the package of GameActivity, to take the place of the connection of its view.
 */
public final class SelectionReportingConnection extends InputConnection {
    /** The batches of edits begun by the keyboard and not yet ended. */
    private int batches;

    private SelectionReportingConnection(GameActivity activity, GameActivity.InputEnabledSurfaceView view) {
        super(activity, view, settings(activity.getImeEditorInfo()));
        setListener(activity);
    }

    /** Puts it in place of the connection that GameActivity made for `view`, as it is made. */
    public static void install(GameActivity activity, GameActivity.InputEnabledSurfaceView view) {
        view.mInputConnection = new SelectionReportingConnection(activity, view);
    }

    /** As GameActivity's view makes them: key events go to the app when the text has no type. */
    private static Settings settings(EditorInfo info) {
        return new Settings(info, info.inputType == 0);
    }

    @Override
    public boolean beginBatchEdit() {
        batches++;
        return super.beginBatchEdit();
    }

    @Override
    public boolean endBatchEdit() {
        batches = Math.max(0, batches - 1);
        return super.endBatchEdit();
    }

    /** Also called by GameTextInput as it takes a state from the app. */
    @Override
    public boolean setSelection(int start, int end) {
        boolean set = super.setSelection(start, end);
        if (batches == 0) {
            // GameTextInput reports its state at the end of each batch of edits.
            super.endBatchEdit();
        }
        return set;
    }
}
