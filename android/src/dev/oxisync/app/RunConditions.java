package dev.oxisync.app;

import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.net.ConnectivityManager;
import android.net.NetworkCapabilities;
import android.os.BatteryManager;

/**
 * Evaluates Android run conditions (unmetered Wi-Fi, charging, battery level)
 * before allowing background synchronization.
 */
final class RunConditions {
    final boolean wifiOnly;
    final boolean chargingOnly;
    final int minBatteryPct;

    RunConditions(boolean wifiOnly, boolean chargingOnly, int minBatteryPct) {
        this.wifiOnly = wifiOnly;
        this.chargingOnly = chargingOnly;
        this.minBatteryPct = minBatteryPct;
    }

    boolean isSatisfied(Context ctx) {
        if (wifiOnly && !isOnUnmeteredWifi(ctx)) {
            return false;
        }
        Intent battery = ctx.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        if (battery != null) {
            if (chargingOnly) {
                int plugged = battery.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0);
                if (plugged == 0) {
                    return false;
                }
            }
            int level = battery.getIntExtra(BatteryManager.EXTRA_LEVEL, 100);
            int scale = battery.getIntExtra(BatteryManager.EXTRA_SCALE, 100);
            int pct = scale > 0 ? (level * 100) / scale : 100;
            if (pct < minBatteryPct) {
                return false;
            }
        }
        return true;
    }

    static boolean isOnUnmeteredWifi(Context ctx) {
        ConnectivityManager cm = (ConnectivityManager) ctx.getSystemService(Context.CONNECTIVITY_SERVICE);
        if (cm == null) {
            return false;
        }
        NetworkCapabilities caps = cm.getNetworkCapabilities(cm.getActiveNetwork());
        return caps != null
                && caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                && caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED);
    }
}
