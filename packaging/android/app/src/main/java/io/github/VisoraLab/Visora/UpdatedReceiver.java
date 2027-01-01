package io.github.VisoraLab.Visora;

import android.Manifest;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Build;
import android.util.Log;
import androidx.core.app.NotificationCompat;

/**
 * Tells that the app replaced itself with its update, with a notification that opens it again: the
 * system ends the app to install the update, and opens it again only after the user confirmed the
 * installation. The app cannot open itself, as Android refuses activities started from the
 * background. Only after an update the app installed itself, which it marks first ({@link
 * #expect}): an APK installed by the user or adb is not told.
 */
public class UpdatedReceiver extends BroadcastReceiver {
    private static final String TAG = "visora";
    private static final String PREFERENCES = "updates";
    /** When the app gave its update to the package installer, in milliseconds. */
    private static final String INSTALLING_SINCE = "installing_since";
    /** Longer than any installation, short enough not to open the app for a later one. */
    private static final long INSTALLING_FOR_AT_MOST = 10 * 60 * 1000;
    private static final String CHANNEL = "installed";
    /** Cancelled by MainActivity once it is open again. */
    static final int NOTIFICATION = 2;

    /** Marks the update about to be installed, before it is: the process may end any time after. */
    static void expect(Context context) {
        preferences(context)
                .edit()
                .putLong(INSTALLING_SINCE, System.currentTimeMillis())
                .commit();
    }

    /** The update was not installed: a later replacement of the app is not one. */
    static void forget(Context context) {
        preferences(context).edit().remove(INSTALLING_SINCE).commit();
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        if (!Intent.ACTION_MY_PACKAGE_REPLACED.equals(intent.getAction())) {
            return;
        }
        SharedPreferences preferences = preferences(context);
        long since = preferences.getLong(INSTALLING_SINCE, -1);
        forget(context);
        long elapsed = System.currentTimeMillis() - since;
        if (since < 0 || elapsed < 0 || elapsed > INSTALLING_FOR_AT_MOST) {
            return;
        }
        Log.i(TAG, "updated by itself: telling it");
        notifyUpdated(context);
    }

    /**
     * A notification that opens the app, named with its new version, shown over the screen. The
     * app cancels it once open, the user having come back another way.
     */
    private static void notifyUpdated(Context context) {
        if (Build.VERSION.SDK_INT >= 33
                && context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                        != PackageManager.PERMISSION_GRANTED) {
            return;
        }
        NotificationManager notifications = context.getSystemService(NotificationManager.class);
        if (notifications == null) {
            return;
        }
        // High: over the screen, not only in the status bar.
        notifications.createNotificationChannel(
                new NotificationChannel(
                        CHANNEL,
                        context.getString(R.string.channel_updates),
                        NotificationManager.IMPORTANCE_HIGH));
        CharSequence name = context.getApplicationInfo().loadLabel(context.getPackageManager());
        String version = "";
        try {
            version =
                    context.getPackageManager()
                            .getPackageInfo(context.getPackageName(), 0)
                            .versionName;
        } catch (PackageManager.NameNotFoundException error) {
            Log.w(TAG, "cannot read the version of the app", error);
        }
        PendingIntent open =
                PendingIntent.getActivity(
                        context,
                        0,
                        new Intent(context, MainActivity.class),
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        notifications.notify(
                NOTIFICATION,
                new NotificationCompat.Builder(context, CHANNEL)
                        .setSmallIcon(R.drawable.ic_notification)
                        .setColor(context.getColor(R.color.brand))
                        .setContentTitle(context.getString(R.string.updated_title, name, version))
                        .setContentText(context.getString(R.string.updated_about, name))
                        .setContentIntent(open)
                        .setCategory(NotificationCompat.CATEGORY_STATUS)
                        .setAutoCancel(true)
                        .build());
    }

    private static SharedPreferences preferences(Context context) {
        return context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE);
    }
}
