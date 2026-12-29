package io.crates.keyring;

import android.content.Context;

/**
 * The Java side that the crate android-native-keyring-store expects, under the name of its
 * Kotlin class: its native method is the symbol
 * Java_io_crates_keyring_Keyring_00024Companion_initializeNdkContext of libvisora.so. Only the
 * process of ShareService calls it, which has no android-activity to give ndk-context the app.
 */
public final class Keyring {
    public static final Companion Companion = new Companion();

    private Keyring() {}

    public static final class Companion {
        private Companion() {}

        /** Gives the context of the app to the store of secrets, once, before any is read. */
        public native void initializeNdkContext(Context context);
    }
}
