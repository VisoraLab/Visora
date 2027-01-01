package io.github.VisoraLab.Visora;

import android.annotation.SuppressLint;
import android.app.PendingIntent;
import android.content.Intent;
import android.os.Build;
import android.service.quicksettings.Tile;
import android.service.quicksettings.TileService;
import android.util.Log;

/**
 * The tile of the Quick Settings that shares the library, or stops sharing it, without opening
 * the app. Runs in the process of ShareService (":share" in the manifest), which tells it what
 * the server is through show.
 */
public class ShareTileService extends TileService {
    private static final String TAG = "visora-share";

    /** The tile on screen, or null. Like the rest, only touched by the main thread. */
    private static ShareTileService shown;

    /** What the tile says: see show. */
    private static int state = Tile.STATE_INACTIVE;
    private static String detail;

    /**
     * Shows whether the library is shared, as a state of Tile (unavailable while it stops, not to
     * be tapped), and detail under the name of the tile, or null.
     */
    static void show(int state, String detail) {
        ShareTileService.state = state;
        ShareTileService.detail = detail;
        if (shown != null) {
            shown.update();
        }
    }

    @Override
    public void onStartListening() {
        shown = this;
        update();
    }

    @Override
    public void onStopListening() {
        if (shown == this) {
            shown = null;
        }
    }

    @Override
    public void onDestroy() {
        onStopListening();
        super.onDestroy();
    }

    /**
     * Acts at once, even on a locked phone: Android lets an app in the background start a service
     * in front only for a moment after the tap, which unlocking the phone may outlast.
     */
    @Override
    public void onClick() {
        if (state == Tile.STATE_ACTIVE) {
            ShareService.stop(this);
            return;
        }
        if (state == Tile.STATE_UNAVAILABLE) {
            return;
        }
        // Without the media permission, which only the activity can ask for, nothing is shared.
        if (!MainActivity.canReadMedia(this)) {
            openApp();
            return;
        }
        try {
            ShareService.start(this);
        } catch (IllegalStateException e) {
            Log.w(TAG, "cannot share from the tile", e);
            openApp();
        }
    }

    private void update() {
        Tile tile = getQsTile();
        if (tile == null) {
            return;
        }
        // Otherwise read by the system, in its own language rather than that of the app.
        tile.setLabel(getString(R.string.share_tile));
        tile.setState(state);
        tile.setSubtitle(detail);
        tile.updateTile();
    }

    /** Opens the app on its page of sharing. */
    @SuppressLint("StartActivityAndCollapseDeprecated")
    private void openApp() {
        Intent intent =
                new Intent(this, MainActivity.class)
                        .setAction(MainActivity.ACTION_SHOW_SHARING)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        if (Build.VERSION.SDK_INT >= 34) {
            startActivityAndCollapse(
                    PendingIntent.getActivity(
                            this,
                            0,
                            intent,
                            PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        } else {
            startActivityAndCollapse(intent);
        }
    }
}
