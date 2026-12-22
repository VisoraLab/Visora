package io.github.VisoraLab.Visora;

import android.os.Bundle;
import androidx.core.view.WindowCompat;
import com.google.androidgamesdk.GameActivity;

/**
 * The activity of the application. GameActivity loads libapp_mobile.so (the android.app.lib_name
 * of the manifest), whose android_main runs GPUI; everything else is in Rust.
 */
public class MainActivity extends GameActivity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // Draw behind the system bars, as Android 15 does by default: GPUI gets their insets.
        WindowCompat.setDecorFitsSystemWindows(getWindow(), false);
        super.onCreate(savedInstanceState);
    }
}
