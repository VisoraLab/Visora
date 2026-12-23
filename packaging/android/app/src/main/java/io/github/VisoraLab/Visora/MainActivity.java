package io.github.VisoraLab.Visora;

import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.util.Log;
import androidx.activity.result.ActivityResultLauncher;
import androidx.activity.result.contract.ActivityResultContracts;
import androidx.core.view.WindowCompat;
import com.google.androidgamesdk.GameActivity;

/**
 * The activity of the application. GameActivity loads libapp_mobile.so (the android.app.lib_name
 * of the manifest), whose android_main runs GPUI; everything else is in Rust, apart from what
 * only Java can do: picking a file.
 */
public class MainActivity extends GameActivity {
    /** The kinds of files the picker offers. */
    private static final String[] MEDIA_TYPES = {"video/*", "audio/*"};

    /** The system file picker. Registered before the activity starts, as Android requires. */
    private final ActivityResultLauncher<String[]> picker =
            registerForActivityResult(new ActivityResultContracts.OpenDocument(), this::picked);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // Draw behind the system bars, as Android 15 does by default: GPUI gets their insets.
        WindowCompat.setDecorFitsSystemWindows(getWindow(), false);
        super.onCreate(savedInstanceState);
    }

    /**
     * Opens the file picker, from any thread. The answer comes later, through onMediaPicked.
     * Called by Rust.
     */
    public void pickMedia() {
        runOnUiThread(() -> picker.launch(MEDIA_TYPES));
    }

    /** The answer of the picker: a content:// URI, or null if the user went back. */
    private void picked(Uri uri) {
        if (uri != null) {
            try {
                // Keeps the right to read the file on later launches, which reopen it.
                getContentResolver()
                        .takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION);
            } catch (SecurityException e) {
                Log.w("visora", "cannot keep the access to " + uri, e);
            }
        }
        onMediaPicked(uri == null ? null : uri.toString());
    }

    /** Gives the answer of the picker to Rust (app_mobile/src/java.rs). */
    private native void onMediaPicked(String uri);
}
