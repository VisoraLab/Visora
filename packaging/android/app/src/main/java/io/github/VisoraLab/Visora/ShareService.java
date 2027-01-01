package io.github.VisoraLab.Visora;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.content.res.Configuration;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.LocaleList;
import android.os.Looper;
import android.os.PowerManager;
import android.provider.Settings;
import android.service.quicksettings.Tile;
import android.util.Log;
import androidx.core.app.NotificationCompat;
import androidx.core.app.NotificationManagerCompat;
import androidx.core.app.ServiceCompat;
import androidx.core.content.ContextCompat;
import io.crates.keyring.Keyring;

/**
 * Shares the library with the other devices of the user, in a process of its own (":share" in
 * the manifest): closing the app, or a crash of it, does not stop sharing. Runs the server of
 * libvisora.so on a thread (crates/mobile/src/share_service.rs), and shows it in its
 * notification, whose buttons let in the devices that ask. The app follows the server through
 * its socket, as on the desktop.
 */
public class ShareService extends Service {
    private static final String TAG = "visora-share";
    /** The notification of the service, while it shares. */
    private static final String CHANNEL = "sharing";
    private static final int NOTIFICATION = 3;
    /** A device that asks to come in, which the user is to see at once. */
    private static final String ASKING_CHANNEL = "asking";
    private static final int ASKING_NOTIFICATION = 4;

    /** Sent by the buttons of the notifications. */
    private static final String ACTION_ACCEPT = "io.github.VisoraLab.Visora.share.ACCEPT";
    private static final String ACTION_REFUSE = "io.github.VisoraLab.Visora.share.REFUSE";
    private static final String ACTION_STOP = "io.github.VisoraLab.Visora.share.STOP";
    private static final String EXTRA_ID = "id";

    /** What the buttons tell Rust: see `on_choice` in share_service.rs. */
    private static final int CHOICE_ACCEPT = 0;
    private static final int CHOICE_REFUSE = 1;
    private static final int CHOICE_STOP = 2;

    static {
        System.loadLibrary("visora");
    }

    private final Handler main = new Handler(Looper.getMainLooper());
    /** The thread of the server, while it runs. */
    private Thread server;
    /**
     * Keep the phone and its Wi-Fi awake while a device reads the library, screen off, and for a
     * while after (sharing.awake_unread): see keepAwake.
     */
    private PowerManager.WakeLock wakeLock;
    private WifiManager.WifiLock wifiLock;
    /** What the notification of the service says: see show. */
    private boolean on;
    private int connected;
    /** How many devices ask to come in, and the first, or nulls: see show. */
    private int asking;
    private String askingName;
    private String askingId;
    /** The languages of what is shown. */
    private LocaleList languages;
    /** Told to stop by the user, which takes the server a few seconds. */
    private boolean stopping;

    /** To be called before runServer, on the main thread: onChoice is for that server from then on. */
    private native void prepare();

    /**
     * Runs the server, with the files of the app in folder, under name. Blocks until it stops.
     */
    private native void runServer(String folder, String name);

    /** A button of a notification, about the device id (null for stop). */
    private native void onChoice(int choice, String id);

    /** Starts sharing, from the app in front or a tap on the tile: nothing if it already shares. */
    static void start(Context context) {
        ContextCompat.startForegroundService(context, new Intent(context, ShareService.class));
    }

    /** Stops sharing: nothing if it does not share. */
    static void stop(Context context) {
        context.startService(new Intent(context, ShareService.class).setAction(ACTION_STOP));
    }

    /** What the user named the phone in its settings, or else its model: shown to other devices. */
    static String deviceName(Context context) {
        String name =
                Settings.Global.getString(context.getContentResolver(), Settings.Global.DEVICE_NAME);
        return name == null || name.isEmpty() ? Build.MODEL : name;
    }

    @Override
    public void onCreate() {
        super.onCreate();
        languages = getResources().getConfiguration().getLocales();
        nameChannels();
        PowerManager power = getSystemService(PowerManager.class);
        wakeLock = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "visora:share");
        wakeLock.setReferenceCounted(false);
        WifiManager wifi = getSystemService(WifiManager.class);
        wifiLock = wifi.createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "visora:share");
        wifiLock.setReferenceCounted(false);
    }

    /** The user may choose another language while the library is shared. */
    @Override
    public void onConfigurationChanged(Configuration configuration) {
        super.onConfigurationChanged(configuration);
        if (configuration.getLocales().equals(languages)) {
            return;
        }
        languages = configuration.getLocales();
        nameChannels();
        if (server != null) {
            showTile();
            showNotifications();
        }
    }

    /** Creates the channels of the notifications, or only names them again. */
    private void nameChannels() {
        NotificationManager notifications = getSystemService(NotificationManager.class);
        notifications.createNotificationChannel(
                new NotificationChannel(
                        CHANNEL,
                        getString(R.string.channel_sharing),
                        NotificationManager.IMPORTANCE_LOW));
        notifications.createNotificationChannel(
                new NotificationChannel(
                        ASKING_CHANNEL,
                        getString(R.string.channel_asking),
                        NotificationManager.IMPORTANCE_HIGH));
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent == null ? null : intent.getAction();
        if (action != null) {
            // A button of a notification left by a server that is gone does nothing.
            if (server != null) {
                choose(action, intent.getStringExtra(EXTRA_ID));
            }
            if (server == null) {
                stopSelf();
            }
            return START_NOT_STICKY;
        }
        // Each start asks for the notification within seconds, even when it already shares.
        try {
            ServiceCompat.startForeground(
                    this,
                    NOTIFICATION,
                    sharing(),
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
        } catch (IllegalStateException e) {
            // Started again by the system while the app is in the background, which Android
            // may refuse: the next start from the app shares again.
            Log.w(TAG, "cannot share in the background", e);
            if (server == null) {
                stopSelf();
            }
            return START_NOT_STICKY;
        }
        if (server == null) {
            // The store of secrets of the crate keyring finds the app through ndk-context,
            // which android-activity gives only to the process of the activity.
            Keyring.Companion.initializeNdkContext(getApplicationContext());
            String folder = getFilesDir().getAbsolutePath();
            String name = deviceName(this);
            prepare();
            server =
                    new Thread(
                            () -> {
                                runServer(folder, name);
                                main.post(this::stopped);
                            },
                            "server");
            server.start();
            showTile();
        }
        // Started again by the system if it ends the process.
        return START_STICKY;
    }

    @Override
    public void onDestroy() {
        if (server != null) {
            onChoice(CHOICE_STOP, null);
        }
        release();
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    /**
     * Shows what the server is: whether it shares, the devices that read the library now, and
     * how many ask to come in, with the name and the id of the first, or nulls. Called by Rust,
     * from the thread of the server.
     */
    public void show(boolean on, int connected, int asking, String askingName, String askingId) {
        main.post(
                () -> {
                    if (server == null) {
                        return;
                    }
                    this.on = on;
                    this.connected = connected;
                    this.asking = asking;
                    this.askingName = askingName;
                    this.askingId = askingId;
                    showTile();
                    showNotifications();
                });
    }

    private void showNotifications() {
        NotificationManagerCompat notifications = NotificationManagerCompat.from(this);
        try {
            notifications.notify(NOTIFICATION, sharing());
            if (askingId == null) {
                notifications.cancel(ASKING_NOTIFICATION);
            } else {
                notifications.notify(ASKING_NOTIFICATION, asking());
            }
        } catch (SecurityException e) {
            Log.w(TAG, "cannot show the notification", e);
        }
    }

    /**
     * Holds the locks that keep the phone and its Wi-Fi awake, or lets them go, as the server
     * decides. Called by Rust, from the thread of the server.
     */
    public void keepAwake(boolean awake) {
        main.post(
                () -> {
                    if (server == null) {
                        return;
                    }
                    if (awake) {
                        wakeLock.acquire();
                        wifiLock.acquire();
                    } else {
                        release();
                    }
                });
    }

    /** The server ended: the service with it. */
    private void stopped() {
        server = null;
        on = false;
        connected = 0;
        asking = 0;
        askingName = null;
        askingId = null;
        stopping = false;
        showTile();
        release();
        NotificationManagerCompat.from(this).cancel(ASKING_NOTIFICATION);
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    /** Tells the tile of the Quick Settings what the server is. */
    private void showTile() {
        if (server == null) {
            ShareTileService.show(Tile.STATE_INACTIVE, null);
        } else if (stopping) {
            ShareTileService.show(Tile.STATE_UNAVAILABLE, getString(R.string.sharing_stopping));
        } else {
            ShareTileService.show(Tile.STATE_ACTIVE, text());
        }
    }

    private void release() {
        if (wakeLock != null && wakeLock.isHeld()) {
            wakeLock.release();
        }
        if (wifiLock != null && wifiLock.isHeld()) {
            wifiLock.release();
        }
    }

    private void choose(String action, String id) {
        if (ACTION_ACCEPT.equals(action)) {
            onChoice(CHOICE_ACCEPT, id);
        } else if (ACTION_REFUSE.equals(action)) {
            onChoice(CHOICE_REFUSE, id);
        } else if (ACTION_STOP.equals(action)) {
            onChoice(CHOICE_STOP, null);
            stopping = true;
            showTile();
        } else {
            Log.w(TAG, "unknown action: " + action);
        }
    }

    /** What the notification and the tile say of the server. */
    private String text() {
        if (!on) {
            return getString(R.string.sharing_starting);
        } else if (connected == 0) {
            return getString(R.string.sharing_unread);
        } else {
            return getResources()
                    .getQuantityString(R.plurals.sharing_read, connected, connected);
        }
    }

    /** The notification of the service. */
    private Notification sharing() {
        return new NotificationCompat.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.ic_notification)
                .setColor(getColor(R.color.brand))
                .setContentTitle(getString(R.string.sharing_title))
                .setContentText(text())
                .setContentIntent(openApp())
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setSilent(true)
                .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
                .addAction(0, getString(R.string.sharing_stop), action(ACTION_STOP, null, 0))
                .build();
    }

    /** The notification of a device that asks to come in, and of how many others do. */
    private Notification asking() {
        int others = asking - 1;
        String text =
                others > 0
                        ? getResources().getQuantityString(R.plurals.asking_more, others, others)
                        : getString(R.string.asking_about);
        return new NotificationCompat.Builder(this, ASKING_CHANNEL)
                .setSmallIcon(R.drawable.ic_notification)
                .setColor(getColor(R.color.brand))
                .setContentTitle(getString(R.string.asking_title, askingName))
                .setContentText(text)
                .setContentIntent(openApp())
                .setOnlyAlertOnce(true)
                .setPriority(NotificationCompat.PRIORITY_HIGH)
                .setCategory(NotificationCompat.CATEGORY_MESSAGE)
                .addAction(0, getString(R.string.asking_refuse), action(ACTION_REFUSE, askingId, 1))
                .addAction(0, getString(R.string.asking_accept), action(ACTION_ACCEPT, askingId, 2))
                .build();
    }

    /** Opens the app on its page of sharing. */
    private PendingIntent openApp() {
        Intent intent =
                new Intent(this, MainActivity.class).setAction(MainActivity.ACTION_SHOW_SHARING);
        return PendingIntent.getActivity(
                this, 0, intent, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    /** Sends action to this service, about the device id. */
    private PendingIntent action(String action, String id, int request) {
        Intent intent = new Intent(this, ShareService.class).setAction(action);
        if (id != null) {
            intent.putExtra(EXTRA_ID, id);
        }
        return PendingIntent.getService(
                this,
                request,
                intent,
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }
}
