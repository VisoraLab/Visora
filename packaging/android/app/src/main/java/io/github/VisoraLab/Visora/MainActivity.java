package io.github.VisoraLab.Visora;

import android.Manifest;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.PictureInPictureParams;
import android.content.BroadcastReceiver;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.database.Cursor;
import android.graphics.PixelFormat;
import android.media.AudioManager;
import android.net.ConnectivityManager;
import android.net.Uri;
import android.os.BatteryManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.PowerManager;
import android.provider.DocumentsContract;
import android.provider.MediaStore;
import android.provider.Settings;
import android.service.quicksettings.TileService;
import android.support.v4.media.MediaMetadataCompat;
import android.support.v4.media.session.MediaSessionCompat;
import android.support.v4.media.session.PlaybackStateCompat;
import android.util.Log;
import android.util.Rational;
import android.view.KeyEvent;
import android.view.OrientationEventListener;
import android.view.View;
import android.view.ViewTreeObserver;
import android.view.WindowManager;
import android.widget.Toast;
import androidx.activity.result.ActivityResultLauncher;
import androidx.activity.result.contract.ActivityResultContracts;
import androidx.core.app.NotificationCompat;
import androidx.core.app.NotificationManagerCompat;
import androidx.core.content.ContextCompat;
import androidx.core.content.IntentCompat;
import androidx.core.view.WindowCompat;
import androidx.core.view.WindowInsetsCompat;
import androidx.core.view.WindowInsetsControllerCompat;
import androidx.media.app.NotificationCompat.MediaStyle;
import com.google.androidgamesdk.GameActivity;
import com.google.androidgamesdk.SelectionReportingConnection;
import com.journeyapps.barcodescanner.ScanContract;
import com.journeyapps.barcodescanner.ScanOptions;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.Map;

/**
 * The activity of the application. GameActivity loads libvisora.so (the android.app.lib_name
 * of the manifest), whose android_main runs GPUI; everything else is in Rust, apart from what
 * only Java can do: the pickers and the permissions, the window, the volume, the media
 * session, the service that shares the library and the installation of updates. Every public method is called by Rust (app/src/mobile/java.rs), from any thread.
 */
public class MainActivity extends GameActivity {
    private static final String TAG = "visora";
    /** The notification of the media session. */
    private static final String CHANNEL = "playback";
    private static final int NOTIFICATION = 1;
    /** Sent by the buttons of the notification, before Android 13 draws them from the session. */
    private static final String ACTION_TOGGLE = "io.github.VisoraLab.Visora.TOGGLE";
    private static final String ACTION_CLOSE = "io.github.VisoraLab.Visora.CLOSE";
    /** Opens the activity from the notification, to show the player over the whole window. */
    private static final String ACTION_SHOW_PLAYER = "io.github.VisoraLab.Visora.SHOW_PLAYER";
    /** Opens the activity from the notification of sharing or its tile, to show its page. */
    static final String ACTION_SHOW_SHARING = "io.github.VisoraLab.Visora.SHOW_SHARING";
    /** Sent by the package installer once it has installed an update, or not. */
    private static final String ACTION_INSTALLED = "io.github.VisoraLab.Visora.INSTALLED";

    /** What the media session tells Rust: see `Command` in java.rs. */
    private static final int COMMAND_PLAY = 0;
    private static final int COMMAND_PAUSE = 1;
    private static final int COMMAND_SEEK = 2;
    private static final int COMMAND_STOP = 3;
    private static final int COMMAND_NEXT = 4;
    private static final int COMMAND_PREVIOUS = 5;
    private static final int COMMAND_SHOW = 6;

    /** The system pickers. Registered before the activity starts, as Android requires. */
    private final ActivityResultLauncher<Uri> folderPicker =
            registerForActivityResult(
                    new ActivityResultContracts.OpenDocumentTree(), this::folderPicked);
    private final ActivityResultLauncher<String[]> subtitlesPicker =
            registerForActivityResult(
                    new ActivityResultContracts.OpenDocument(), this::subtitlesPicked);
    /** The QR code scanner of ZXing, which asks for the camera itself. */
    private final ActivityResultLauncher<ScanOptions> scanner =
            registerForActivityResult(
                    new ScanContract(), result -> onCodeScanned(result.getContents()));
    private final ActivityResultLauncher<String[]> permissions =
            registerForActivityResult(
                    new ActivityResultContracts.RequestMultiplePermissions(), this::permitted);
    /** The page of the system settings that lets the app install others: its updates. */
    private final ActivityResultLauncher<Intent> installPermission =
            registerForActivityResult(
                    new ActivityResultContracts.StartActivityForResult(),
                    result -> onInstallPermission(canInstallPackages()));

    /** The widest and the tallest shapes Android accepts for picture in picture. */
    private static final float WIDEST = 2.39f;

    /** How long to wait for the window to be laid out again before turning the screen anyway. */
    private static final long LAYOUT_TIMEOUT_MS = 250;

    /** How long the launch screen waits for the interface, should it never be drawn. */
    private static final long LAUNCH_TIMEOUT_MS = 3000;

    /** Within that many degrees of upright, the phone is held upright. */
    private static final int UPRIGHT_WITHIN = 30;

    /**
     * Gives the rotation back to the system once the phone is held upright, after the screen was
     * kept from turning as the phone does: see {@link #setRotation}. Null when it does not wait.
     */
    private OrientationEventListener untilUpright;
    /**
     * Waits for the window to be laid out with its new attributes, while it is not yet: see
     * {@link #changeAttributes}. Null otherwise.
     */
    private ViewTreeObserver.OnPreDrawListener layingOut;
    /** What waits for the window to be laid out with its new attributes. */
    private final ArrayList<Runnable> afterLayout = new ArrayList<>();
    private final Runnable laidOut = this::laidOut;

    /** Keeps the launch screen until the interface is drawn. Null once it is. */
    private ViewTreeObserver.OnPreDrawListener launching;
    private final Runnable launched = this::launched;

    /**
     * What the activity was launched for, a media to open or the page of sharing, until Rust
     * asks for it with {@link #openLaunched}: its interface starts after the activity.
     */
    private Intent launchedFor;
    /** Rust asked for it: the next intents are given to it at once. */
    private boolean followingIntents;

    private MediaSessionCompat session;
    /** Whether leaving the app shrinks it into a window over the others, a video playing. */
    private volatile boolean pictureInPicture;
    private boolean receiving;
    private final BroadcastReceiver buttons =
            new BroadcastReceiver() {
                @Override
                public void onReceive(Context context, Intent intent) {
                    if (ACTION_TOGGLE.equals(intent.getAction())) {
                        PlaybackStateCompat state = session.getController().getPlaybackState();
                        boolean playing =
                                state != null
                                        && state.getState() == PlaybackStateCompat.STATE_PLAYING;
                        onSessionCommand(playing ? COMMAND_PAUSE : COMMAND_PLAY, 0);
                    } else if (ACTION_CLOSE.equals(intent.getAction())) {
                        onSessionCommand(COMMAND_STOP, 0);
                    }
                }
            };
    /**
     * The answer of the package installer to installApk. It asks first for the user to confirm,
     * unless the app is the one that installed itself (Android 12 and later).
     */
    private final BroadcastReceiver installs =
            new BroadcastReceiver() {
                @Override
                public void onReceive(Context context, Intent intent) {
                    int status =
                            intent.getIntExtra(
                                    PackageInstaller.EXTRA_STATUS,
                                    PackageInstaller.STATUS_FAILURE);
                    if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                        Intent confirm =
                                IntentCompat.getParcelableExtra(
                                        intent, Intent.EXTRA_INTENT, Intent.class);
                        if (confirm != null) {
                            startActivity(confirm);
                            return;
                        }
                    }
                    if (status != PackageInstaller.STATUS_SUCCESS) {
                        UpdatedReceiver.forget(MainActivity.this);
                    }
                    String message = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE);
                    onInstallStatus(status, message);
                }
            };

    /**
     * GameActivity asks for its window to be resized above the keyboard, which the manifest
     * cannot change. The app moves its content above the keyboard itself, from its insets.
     */
    @Override
    protected void onSetUpWindow() {
        super.onSetUpWindow();
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING);
    }

    /**
     * The surface GPUI draws on lets what is beneath it show through where it is transparent:
     * the layer where Android's compositor shows the video's frames itself, under the window.
     * Its connection to the soft keyboard tells the app of each move of the caret.
     */
    @Override
    protected InputEnabledSurfaceView createSurfaceView() {
        InputEnabledSurfaceView view = super.createSurfaceView();
        view.getHolder().setFormat(PixelFormat.TRANSLUCENT);
        SelectionReportingConnection.install(this, view);
        return view;
    }

    /**
     * GameTextInput takes Enter from the soft keyboard as the confirm key of the text input, but
     * on its release too: the key would confirm twice, moving two fields on. Only the press is
     * kept; the release is of no use to the app.
     */
    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        boolean enter =
                event.getKeyCode() == KeyEvent.KEYCODE_ENTER
                        || event.getKeyCode() == KeyEvent.KEYCODE_NUMPAD_ENTER;
        if (enter
                && event.getAction() == KeyEvent.ACTION_UP
                && (event.getFlags() & KeyEvent.FLAG_SOFT_KEYBOARD) != 0) {
            return true;
        }
        return super.dispatchKeyEvent(event);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // Draw behind the system bars, as Android 15 does by default: GPUI gets their insets.
        WindowCompat.setDecorFitsSystemWindows(getWindow(), false);
        // Before Rust runs. Not again when Android creates the activity again, or when the user
        // comes back to it from the recent apps: the intent is then the one opened long ago.
        boolean fromRecents =
                (getIntent().getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0;
        if (savedInstanceState == null && !fromRecents) {
            follow(getIntent());
        }
        super.onCreate(savedInstanceState);
        keepLaunchScreen();
        // Open again after the update the app installed: what told it is no longer needed.
        NotificationManagerCompat.from(this).cancel(UpdatedReceiver.NOTIFICATION);
        session = new MediaSessionCompat(this, TAG);
        session.setCallback(
                new MediaSessionCompat.Callback() {
                    @Override
                    public void onPlay() {
                        onSessionCommand(COMMAND_PLAY, 0);
                    }

                    @Override
                    public void onPause() {
                        onSessionCommand(COMMAND_PAUSE, 0);
                    }

                    @Override
                    public void onSeekTo(long position) {
                        onSessionCommand(COMMAND_SEEK, position);
                    }

                    @Override
                    public void onStop() {
                        onSessionCommand(COMMAND_STOP, 0);
                    }

                    @Override
                    public void onSkipToNext() {
                        onSessionCommand(COMMAND_NEXT, 0);
                    }

                    @Override
                    public void onSkipToPrevious() {
                        onSessionCommand(COMMAND_PREVIOUS, 0);
                    }
                });
        NotificationChannel channel =
                new NotificationChannel(
                        CHANNEL,
                        getString(R.string.channel_playback),
                        NotificationManager.IMPORTANCE_LOW);
        getSystemService(NotificationManager.class).createNotificationChannel(channel);
        IntentFilter filter = new IntentFilter();
        filter.addAction(ACTION_TOGGLE);
        filter.addAction(ACTION_CLOSE);
        ContextCompat.registerReceiver(this, buttons, filter, ContextCompat.RECEIVER_NOT_EXPORTED);
        // Sent by the system, through a PendingIntent of the app: an app's own broadcast.
        ContextCompat.registerReceiver(
                this,
                installs,
                new IntentFilter(ACTION_INSTALLED),
                ContextCompat.RECEIVER_NOT_EXPORTED);
        receiving = true;
    }

    @Override
    protected void onDestroy() {
        if (receiving) {
            unregisterReceiver(buttons);
            unregisterReceiver(installs);
            receiving = false;
        }
        NotificationManagerCompat.from(this).cancel(NOTIFICATION);
        session.release();
        stopWaitingUpright();
        launched();
        super.onDestroy();
    }

    /**
     * Keeps the launch screen of the system until {@link #showInterface}: it leaves once the
     * window draws, which would show an empty surface until GPUI draws on it. The surface is
     * created all the same.
     */
    private void keepLaunchScreen() {
        View decor = getWindow().getDecorView();
        launching = () -> false;
        decor.getViewTreeObserver().addOnPreDrawListener(launching);
        decor.postDelayed(launched, LAUNCH_TIMEOUT_MS);
    }

    /** Shows the interface in place of the launch screen, now that it is drawn. */
    public void showInterface() {
        runOnUiThread(launched);
    }

    /** Lets the window draw. */
    private void launched() {
        if (launching == null) {
            return;
        }
        View decor = getWindow().getDecorView();
        decor.getViewTreeObserver().removeOnPreDrawListener(launching);
        decor.removeCallbacks(launched);
        launching = null;
        decor.invalidate();
    }

    /** Opens the folder picker. The answer comes later, through onFolderPicked. */
    public void pickFolder() {
        runOnUiThread(() -> folderPicker.launch(null));
    }

    /**
     * Opens the file picker, for subtitles. The answer comes later, through onSubtitlesPicked.
     * Any type: Android knows few of those of subtitles.
     */
    public void pickSubtitles() {
        runOnUiThread(() -> subtitlesPicker.launch(new String[] {"*/*"}));
    }

    /** Opens the camera to read a QR code: the id of a device, shown by the desktop. */
    public void scanCode() {
        ScanOptions options =
                new ScanOptions()
                        .setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                        .setPrompt(getString(R.string.scan_prompt))
                        .setBeepEnabled(false)
                        // Held as the phone is: the manifest lets its activity turn.
                        .setOrientationLocked(false);
        runOnUiThread(() -> scanner.launch(options));
    }

    /** Whether the app may read the videos and the music of the shared storage. */
    public boolean canReadMedia() {
        return canReadMedia(this);
    }

    static boolean canReadMedia(Context context) {
        for (String permission : mediaPermissions()) {
            if (context.checkSelfPermission(permission) != PackageManager.PERMISSION_GRANTED) {
                return false;
            }
        }
        return true;
    }

    /**
     * Asks to read the videos and the music of the shared storage, and to show the notification
     * of the media session. The answer comes later, through onMediaPermission.
     */
    public void requestMediaPermission() {
        ArrayList<String> asked = new ArrayList<>();
        for (String permission : mediaPermissions()) {
            asked.add(permission);
        }
        if (Build.VERSION.SDK_INT >= 33) {
            asked.add(Manifest.permission.POST_NOTIFICATIONS);
        }
        runOnUiThread(() -> permissions.launch(asked.toArray(new String[0])));
    }

    /**
     * Whether the app may download an update without asking: on a network that is not metered,
     * such as Wi-Fi, without battery saver, and with a battery that is not low.
     */
    public boolean canDownloadInBackground() {
        ConnectivityManager connectivity = getSystemService(ConnectivityManager.class);
        // Also metered without a network.
        if (connectivity == null || connectivity.isActiveNetworkMetered()) {
            Log.i(TAG, "not downloading the update by itself: the network is metered");
            return false;
        }
        PowerManager power = getSystemService(PowerManager.class);
        if (power != null && power.isPowerSaveMode()) {
            Log.i(TAG, "not downloading the update by itself: battery saver is on");
            return false;
        }
        // The last state of the battery, which the system keeps: no receiver is registered.
        Intent battery = registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        if (battery != null && battery.getBooleanExtra(BatteryManager.EXTRA_BATTERY_LOW, false)) {
            Log.i(TAG, "not downloading the update by itself: the battery is low");
            return false;
        }
        return true;
    }

    /** Whether the user lets the app install packages, its updates. */
    public boolean canInstallPackages() {
        return getPackageManager().canRequestPackageInstalls();
    }

    /**
     * Opens the page of the system settings where the user lets the app install packages. The
     * answer comes later, through onInstallPermission.
     */
    public void requestInstallPermission() {
        Intent intent =
                new Intent(
                        Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                        Uri.parse("package:" + getPackageName()));
        runOnUiThread(() -> installPermission.launch(intent));
    }

    /**
     * Gives the APK at path to the package installer, which replaces the app with it, killing
     * the process; on a thread of its own, as it copies the file. The answer comes later,
     * through onInstallStatus, if the process is still there.
     */
    public void installApk(String path) {
        new Thread(
                        () -> {
                            try {
                                install(new File(path));
                            } catch (IOException | RuntimeException error) {
                                Log.e(TAG, "cannot install " + path, error);
                                UpdatedReceiver.forget(this);
                                onInstallStatus(
                                        PackageInstaller.STATUS_FAILURE, error.getMessage());
                            }
                        })
                .start();
    }

    private void install(File apk) throws IOException {
        PackageInstaller installer = getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams params =
                new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        params.setSize(apk.length());
        if (Build.VERSION.SDK_INT >= 31) {
            // Only granted to the app that installed it: the first update is confirmed.
            params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
        }
        int id = installer.createSession(params);
        try (PackageInstaller.Session session = installer.openSession(id)) {
            try (InputStream in = new FileInputStream(apk);
                    OutputStream out = session.openWrite("visora.apk", 0, apk.length())) {
                byte[] buffer = new byte[64 * 1024];
                int read;
                while ((read = in.read(buffer)) >= 0) {
                    out.write(buffer, 0, read);
                }
                session.fsync(out);
            }
            // Mutable: the installer adds its answer to it.
            Intent answer = new Intent(ACTION_INSTALLED).setPackage(getPackageName());
            PendingIntent pending =
                    PendingIntent.getBroadcast(
                            this,
                            id,
                            answer,
                            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE);
            // Opens the app again once replaced, which ends it.
            UpdatedReceiver.expect(this);
            session.commit(pending.getIntentSender());
        }
    }

    /** Hides the system bars until they are swiped in, or shows them again. */
    public void setImmersive(boolean immersive) {
        runOnUiThread(
                () -> {
                    WindowInsetsControllerCompat controller =
                            WindowCompat.getInsetsController(getWindow(), getWindow().getDecorView());
                    controller.setSystemBarsBehavior(
                            WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                    if (immersive) {
                        controller.hide(WindowInsetsCompat.Type.systemBars());
                    } else {
                        controller.show(WindowInsetsCompat.Type.systemBars());
                    }
                });
    }

    /**
     * How the screen turns: 0 as the system says, with its rotation lock; 1 upright, either way up,
     * whatever the system says; 2 sideways, either way, the same; 3 upright until the phone is held
     * upright, then as the system says, so that the screen does not turn back sideways in the hands
     * of someone who left full screen; 4 sideways until the phone is held upright, then as the
     * system says, so that the library stays sideways when the player is minimized from there.
     */
    public void setRotation(int rotation) {
        runOnUiThread(
                () -> {
                    stopWaitingUpright();
                    int orientation;
                    switch (rotation) {
                        case 1:
                        case 3:
                            orientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT;
                            break;
                        case 2:
                        case 4:
                            orientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE;
                            break;
                        default:
                            orientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED;
                    }
                    if (rotation == 3 || rotation == 4) {
                        waitUpright();
                    }
                    int requested = orientation;
                    afterLayout(() -> setRequestedOrientation(requested));
                });
    }

    /** Gives the rotation back to the system as soon as the phone is held upright. */
    private void waitUpright() {
        untilUpright =
                new OrientationEventListener(this) {
                    @Override
                    public void onOrientationChanged(int degrees) {
                        // Lying flat, it is neither way.
                        if (degrees == ORIENTATION_UNKNOWN || !isUpright(degrees)) {
                            return;
                        }
                        stopWaitingUpright();
                        afterLayout(
                                () ->
                                        setRequestedOrientation(
                                                ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED));
                    }
                };
        if (untilUpright.canDetectOrientation()) {
            untilUpright.enable();
        } else {
            // Without a sensor, the system does not turn the screen by itself either.
            untilUpright = null;
            afterLayout(() -> setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED));
        }
    }

    private void stopWaitingUpright() {
        if (untilUpright != null) {
            untilUpright.disable();
            untilUpright = null;
        }
    }

    /**
     * Whether a phone turned by {@code degrees} from its natural orientation is upright, either way
     * up, for a phone whose natural orientation is upright.
     */
    private static boolean isUpright(int degrees) {
        int fromUpright = Math.min(degrees % 180, 180 - degrees % 180);
        return fromUpright <= UPRIGHT_WITHIN;
    }

    /**
     * Changes the window's attributes with {@code change}, which lays the window out again.
     * Android crops the window's layers to the size it is laid out at, in a transaction that can
     * be applied after those of a rotation that started meanwhile: the window would stay cropped
     * to its old size. The screen turns only once that layout is done ({@link #afterLayout}).
     */
    private void changeAttributes(Runnable change) {
        change.run();
        if (layingOut != null) {
            return;
        }
        View decor = getWindow().getDecorView();
        // Before drawing, once laid out. A hidden window does not draw: the timeout goes on.
        layingOut =
                () -> {
                    decor.post(laidOut);
                    return true;
                };
        decor.getViewTreeObserver().addOnPreDrawListener(layingOut);
        decor.postDelayed(laidOut, LAYOUT_TIMEOUT_MS);
    }

    /** Runs {@code then} once the window is laid out with its new attributes, or now if it is. */
    private void afterLayout(Runnable then) {
        if (layingOut == null) {
            then.run();
        } else {
            afterLayout.add(then);
        }
    }

    /** The window is laid out with its new attributes: runs what waited for it. */
    private void laidOut() {
        if (layingOut == null) {
            return;
        }
        View decor = getWindow().getDecorView();
        decor.getViewTreeObserver().removeOnPreDrawListener(layingOut);
        decor.removeCallbacks(laidOut);
        layingOut = null;
        ArrayList<Runnable> waiting = new ArrayList<>(afterLayout);
        afterLayout.clear();
        for (Runnable then : waiting) {
            then.run();
        }
    }

    /**
     * Lets the window shrink over the other apps when the user leaves the app, or stops it.
     * The small window takes the shape of the video, width by height, within what Android
     * accepts. Since Android 12, the system shrinks it by itself, with an animation.
     */
    public void allowPictureInPicture(boolean allowed, int width, int height) {
        runOnUiThread(
                () -> {
                    pictureInPicture = allowed;
                    setPictureInPictureParams(pictureInPictureParams(allowed, width, height));
                });
    }

    private PictureInPictureParams pictureInPictureParams(boolean allowed, int width, int height) {
        PictureInPictureParams.Builder builder = new PictureInPictureParams.Builder();
        if (width > 0 && height > 0) {
            float shape = Math.max(1 / WIDEST, Math.min(WIDEST, (float) width / height));
            builder.setAspectRatio(new Rational(Math.round(shape * 10000), 10000));
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            builder.setAutoEnterEnabled(allowed).setSeamlessResizeEnabled(true);
        }
        return builder.build();
    }

    /** The user leaves the app: before Android 12, it shrinks only if asked here. */
    @Override
    protected void onUserLeaveHint() {
        super.onUserLeaveHint();
        if (pictureInPicture && Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            try {
                enterPictureInPictureMode();
            } catch (IllegalStateException e) {
                Log.w(TAG, "cannot enter picture in picture", e);
            }
        }
    }

    @Override
    public void onPictureInPictureModeChanged(boolean shown, Configuration configuration) {
        super.onPictureInPictureModeChanged(shown, configuration);
        onPictureInPicture(shown);
    }

    /** Keeps the screen on while the window is shown, or lets it turn off. */
    public void setKeepScreenOn(boolean on) {
        runOnUiThread(
                () -> {
                    boolean kept =
                            (getWindow().getAttributes().flags
                                            & WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                                    != 0;
                    if (kept == on) {
                        return;
                    }
                    changeAttributes(
                            () -> {
                                if (on) {
                                    getWindow()
                                            .addFlags(
                                                    WindowManager.LayoutParams
                                                            .FLAG_KEEP_SCREEN_ON);
                                } else {
                                    getWindow()
                                            .clearFlags(
                                                    WindowManager.LayoutParams
                                                            .FLAG_KEEP_SCREEN_ON);
                                }
                            });
                });
    }

    /** The brightness of the window, from 0 to 1: that of the system until the app changes it. */
    public float brightness() {
        float own = getWindow().getAttributes().screenBrightness;
        if (own >= 0) {
            return own;
        }
        try {
            return Settings.System.getInt(getContentResolver(), Settings.System.SCREEN_BRIGHTNESS)
                    / 255f;
        } catch (Settings.SettingNotFoundException e) {
            return 0.5f;
        }
    }

    /**
     * Sets the brightness of the window, from 0 to 1, or gives it back to the system if < 0.
     * The attributes are only changed when the brightness does: see {@link #changeAttributes}.
     */
    public void setBrightness(float brightness) {
        runOnUiThread(
                () -> {
                    WindowManager.LayoutParams attributes = getWindow().getAttributes();
                    float wanted =
                            brightness < 0
                                    ? WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE
                                    : Math.max(0.01f, Math.min(1f, brightness));
                    if (attributes.screenBrightness == wanted) {
                        return;
                    }
                    attributes.screenBrightness = wanted;
                    changeAttributes(() -> getWindow().setAttributes(attributes));
                });
    }

    /** The volume of the media, from 0 to 1. */
    public float volume() {
        AudioManager audio = getSystemService(AudioManager.class);
        int max = audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
        return max == 0 ? 0 : (float) audio.getStreamVolume(AudioManager.STREAM_MUSIC) / max;
    }

    /**
     * Puts text in the clipboard. Since Android 13, the system shows by itself that it was
     * copied; before, a toast says so.
     */
    public void copyText(String text) {
        runOnUiThread(
                () -> {
                    ClipboardManager clipboard = getSystemService(ClipboardManager.class);
                    clipboard.setPrimaryClip(ClipData.newPlainText("Visora", text));
                    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
                        Toast.makeText(this, R.string.copied, Toast.LENGTH_SHORT).show();
                    }
                });
    }

    /**
     * The text in the clipboard, or null. Android lets only the app in front read it, and
     * shows that it was read.
     */
    public String pastedText() {
        ClipboardManager clipboard = getSystemService(ClipboardManager.class);
        ClipData clip = clipboard.getPrimaryClip();
        if (clip == null || clip.getItemCount() == 0) {
            return null;
        }
        CharSequence text = clip.getItemAt(0).coerceToText(this);
        return text == null ? null : text.toString();
    }

    /** What the user named the phone in its settings, or else its model: shown to other devices. */
    public String deviceName() {
        return ShareService.deviceName(this);
    }

    /**
     * The tags of the languages the user reads, the preferred first, between commas: the one chosen
     * for the app in the settings of the system, then those of the phone.
     */
    public String languages() {
        return getResources().getConfiguration().getLocales().toLanguageTags();
    }

    /** Starts the service that shares the library, in a process of its own. */
    public void share() {
        ShareService.start(this);
    }

    /**
     * Goes back to what was on screen before the app, which keeps running, as Android does
     * since version 12. GameActivity takes the back key from the system, which never sees it,
     * so the app calls this when it has nothing to close.
     */
    public void goBack() {
        runOnUiThread(() -> moveTaskToBack(true));
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (ACTION_SHOW_PLAYER.equals(intent.getAction())) {
            onSessionCommand(COMMAND_SHOW, 0);
        }
        follow(intent);
    }

    /**
     * Gives Rust what the activity was launched for, through onOpenMedia (Open With in another
     * app) or onShowSharing (the notification of sharing, or its tile), and the next ones from now on.
     * Returns whether it is a media.
     */
    public synchronized boolean openLaunched() {
        followingIntents = true;
        Intent intent = launchedFor;
        launchedFor = null;
        if (intent == null) {
            return false;
        }
        follow(intent);
        return opensMedia(intent);
    }

    private static boolean opensMedia(Intent intent) {
        return Intent.ACTION_VIEW.equals(intent.getAction()) && intent.getData() != null;
    }

    /** Gives Rust what intent asks for, or keeps it until Rust asks for it. */
    private synchronized void follow(Intent intent) {
        // A long press on the tile of sharing, the only one of the app, has its own action.
        boolean sharing =
                ACTION_SHOW_SHARING.equals(intent.getAction())
                        || TileService.ACTION_QS_TILE_PREFERENCES.equals(intent.getAction());
        if (!sharing && !opensMedia(intent)) {
            return;
        }
        if (!followingIntents) {
            launchedFor = intent;
        } else if (sharing) {
            onShowSharing();
        } else {
            Uri uri = intent.getData();
            // The app that gives the document may be slow to answer.
            new Thread(() -> onOpenMedia(uri.toString(), nameOf(uri), readablePathOf(uri)))
                    .start();
        }
    }

    /** What the user calls the file of uri. */
    private String nameOf(Uri uri) {
        String name = column(uri, MediaStore.MediaColumns.DISPLAY_NAME);
        if (name == null) {
            name = uri.getLastPathSegment();
        }
        return name != null ? name : uri.toString();
    }

    /**
     * The path of the file of uri, if the app can read it there: it is then a file of the library
     * like any other, with its series and the subtitles beside it. Null for a document that only
     * its URI opens, such as an attachment, or any without the media permission.
     */
    private String readablePathOf(Uri uri) {
        if ("file".equals(uri.getScheme())) {
            return uri.getPath(); // it has nothing else
        }
        String path = null;
        try {
            if (DocumentsContract.isDocumentUri(this, uri)) {
                String id = DocumentsContract.getDocumentId(uri);
                path = pathOf(uri.getAuthority(), id);
                if (path == null) {
                    path = pathOfMediaDocument(uri, id);
                }
            }
        } catch (RuntimeException error) {
            Log.w(TAG, "cannot find the file of a document", error);
        }
        if (path == null) {
            path = column(uri, MediaStore.MediaColumns.DATA);
        }
        return path != null && new File(path).canRead() ? path : null;
    }

    /** The path of a document of the media or of the downloads of the system. */
    private String pathOfMediaDocument(Uri uri, String id) {
        if ("com.android.providers.downloads.documents".equals(uri.getAuthority())) {
            if (id.startsWith("raw:")) {
                return id.substring("raw:".length());
            }
            if (id.startsWith("msf:")) {
                long media = Long.parseLong(id.substring("msf:".length()));
                return column(
                        MediaStore.Files.getContentUri(MediaStore.VOLUME_EXTERNAL, media),
                        MediaStore.MediaColumns.DATA);
            }
            return null;
        }
        if ("com.android.providers.media.documents".equals(uri.getAuthority())) {
            Uri media = MediaStore.getMediaUri(this, uri);
            return media != null ? column(media, MediaStore.MediaColumns.DATA) : null;
        }
        return null;
    }

    /** A text that the provider of uri tells of it, null if it does not. */
    private String column(Uri uri, String name) {
        try (Cursor cursor =
                getContentResolver().query(uri, new String[] {name}, null, null, null)) {
            if (cursor == null || !cursor.moveToFirst()) {
                return null;
            }
            int index = cursor.getColumnIndex(name);
            return index >= 0 ? cursor.getString(index) : null;
        } catch (RuntimeException error) {
            // Another app answers, in its own way: many do not know the path of their files.
            Log.i(TAG, "no " + name + " for the media to open: " + error);
            return null;
        }
    }

    /** Opens a web page in the browser, if the phone has one. */
    public void openUrl(String url) {
        runOnUiThread(
                () -> {
                    try {
                        startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
                    } catch (ActivityNotFoundException error) {
                        Log.w("visora", "cannot open " + url, error);
                    }
                });
    }

    /** Sets the volume of the media, from 0 to 1, without showing that of the system. */
    public void setVolume(float volume) {
        AudioManager audio = getSystemService(AudioManager.class);
        int max = audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
        int index = Math.round(Math.max(0f, Math.min(1f, volume)) * max);
        audio.setStreamVolume(AudioManager.STREAM_MUSIC, index, 0);
    }

    /**
     * Tells the system what plays: shown in the notification and on the lock screen, whose
     * buttons come back through onSessionCommand. Positions are in milliseconds.
     */
    public void updateSession(
            String title, String artist, long duration, long position, boolean playing, float speed) {
        runOnUiThread(
                () -> {
                    session.setMetadata(
                            new MediaMetadataCompat.Builder()
                                    .putString(MediaMetadataCompat.METADATA_KEY_TITLE, title)
                                    .putString(MediaMetadataCompat.METADATA_KEY_ARTIST, artist)
                                    .putLong(MediaMetadataCompat.METADATA_KEY_DURATION, duration)
                                    .build());
                    session.setPlaybackState(
                            new PlaybackStateCompat.Builder()
                                    .setActions(
                                            PlaybackStateCompat.ACTION_PLAY
                                                    | PlaybackStateCompat.ACTION_PAUSE
                                                    | PlaybackStateCompat.ACTION_PLAY_PAUSE
                                                    | PlaybackStateCompat.ACTION_SEEK_TO
                                                    | PlaybackStateCompat.ACTION_STOP
                                                    | PlaybackStateCompat.ACTION_SKIP_TO_NEXT
                                                    | PlaybackStateCompat.ACTION_SKIP_TO_PREVIOUS)
                                    .setState(
                                            playing
                                                    ? PlaybackStateCompat.STATE_PLAYING
                                                    : PlaybackStateCompat.STATE_PAUSED,
                                            position,
                                            playing ? speed : 0f)
                                    .build());
                    session.setActive(true);
                    notify(title, artist, playing);
                });
    }

    /** Removes what updateSession showed. */
    public void endSession() {
        runOnUiThread(
                () -> {
                    session.setActive(false);
                    NotificationManagerCompat.from(this).cancel(NOTIFICATION);
                });
    }

    /** The notification of the session, with its buttons. */
    private void notify(String title, String artist, boolean playing) {
        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                        != PackageManager.PERMISSION_GRANTED) {
            return;
        }
        int flags = PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT;
        PendingIntent open =
                PendingIntent.getActivity(
                        this,
                        0,
                        new Intent(this, MainActivity.class).setAction(ACTION_SHOW_PLAYER),
                        flags);
        PendingIntent toggle =
                PendingIntent.getBroadcast(
                        this, 1, new Intent(ACTION_TOGGLE).setPackage(getPackageName()), flags);
        PendingIntent close =
                PendingIntent.getBroadcast(
                        this, 2, new Intent(ACTION_CLOSE).setPackage(getPackageName()), flags);
        NotificationCompat.Builder builder =
                new NotificationCompat.Builder(this, CHANNEL)
                        .setSmallIcon(R.drawable.ic_notification)
                        .setColor(getColor(R.color.brand))
                        .setContentTitle(title)
                        .setContentText(artist)
                        .setContentIntent(open)
                        .setDeleteIntent(close)
                        .setOnlyAlertOnce(true)
                        .setSilent(true)
                        .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
                        .addAction(
                                playing
                                        ? android.R.drawable.ic_media_pause
                                        : android.R.drawable.ic_media_play,
                                getString(playing ? R.string.pause : R.string.play),
                                toggle)
                        .setStyle(
                                new MediaStyle()
                                        .setMediaSession(session.getSessionToken())
                                        .setShowActionsInCompactView(0));
        try {
            NotificationManagerCompat.from(this).notify(NOTIFICATION, builder.build());
        } catch (SecurityException e) {
            Log.w(TAG, "cannot show the notification", e);
        }
    }

    /** Those that read the shared videos and music, which depend on the version of Android. */
    private static String[] mediaPermissions() {
        if (Build.VERSION.SDK_INT >= 33) {
            return new String[] {
                Manifest.permission.READ_MEDIA_VIDEO, Manifest.permission.READ_MEDIA_AUDIO
            };
        }
        return new String[] {Manifest.permission.READ_EXTERNAL_STORAGE};
    }

    /**
     * The answer of the folder picker, as a path of the shared storage, which the media
     * permission lets the app read; null if the user went back or chose another place.
     */
    private void folderPicked(Uri tree) {
        String path = null;
        if (tree != null) {
            path = pathOf(tree.getAuthority(), DocumentsContract.getTreeDocumentId(tree));
            if (path == null) {
                Log.w(TAG, "not a folder of the shared storage: " + tree);
            }
        }
        onFolderPicked(tree != null, path);
    }

    /**
     * The answer of the subtitle file picker, as a path of the shared storage, which the media
     * permission lets the app read (MediaStore counts subtitles with the videos); null if the
     * user went back or chose another place.
     */
    private void subtitlesPicked(Uri file) {
        String path = null;
        if (file != null && DocumentsContract.isDocumentUri(this, file)) {
            path = pathOf(file.getAuthority(), DocumentsContract.getDocumentId(file));
        }
        if (file != null && path == null) {
            Log.w(TAG, "not a file of the shared storage: " + file);
        }
        onSubtitlesPicked(path);
    }

    /**
     * The path of a document of the external storage provider, from its id: `primary:Movies` is
     * `/storage/emulated/0/Movies`, `1234-5678:Movies` is on a memory card.
     */
    private static String pathOf(String authority, String id) {
        if (!"com.android.externalstorage.documents".equals(authority)) {
            return null;
        }
        int colon = id.indexOf(':');
        if (colon < 0) {
            return null;
        }
        String volume = id.substring(0, colon);
        String relative = id.substring(colon + 1);
        String root =
                "primary".equalsIgnoreCase(volume)
                        ? Environment.getExternalStorageDirectory().getPath()
                        : "/storage/" + volume;
        return relative.isEmpty() ? root : root + "/" + relative;
    }

    private void permitted(Map<String, Boolean> answers) {
        onMediaPermission(canReadMedia());
    }

    /** Gives the answer of the folder picker to Rust. */
    private native void onFolderPicked(boolean chosen, String path);

    /** Gives the answer of the subtitle file picker to Rust. */
    private native void onSubtitlesPicked(String path);

    /** Gives the text of the scanned QR code to Rust, null if the user went back. */
    private native void onCodeScanned(String text);

    /** Tells Rust whether it may now read the shared media. */
    private native void onMediaPermission(boolean granted);

    /** Gives a button of the session to Rust, with a position in milliseconds for a seek. */
    private native void onSessionCommand(int command, long position);

    /** Tells Rust whether the window is now a small one over the other apps. */
    private native void onPictureInPicture(boolean shown);

    /** Tells Rust whether it may now install packages. */
    private native void onInstallPermission(boolean granted);

    /** Gives the answer of the package installer to Rust: a STATUS_ of PackageInstaller. */
    private native void onInstallStatus(int status, String message);

    /** Tells Rust that the notification of sharing was tapped, to show its page. */
    private native void onShowSharing();

    /**
     * Gives Rust a media to open, from Open With in another app: its URI, its name, and its path
     * if the app can read it there, or else null.
     */
    private native void onOpenMedia(String uri, String name, String path);
}
