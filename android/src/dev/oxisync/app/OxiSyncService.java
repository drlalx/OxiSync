package dev.oxisync.app;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.ServiceInfo;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.IBinder;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileReader;
import java.io.InputStreamReader;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.ArrayDeque;
import java.util.Deque;

/**
 * Foreground service hosting the bundled native {@code liboxisync.so} daemon.
 *
 * Complies with Google Play / Android 15+ rules:
 * - No dynamic downloading of executable binaries (runs only bundled nativeLibraryDir binary)
 * - Uses {@code FOREGROUND_SERVICE_DATA_SYNC}
 * - Evaluates {@link RunConditions} and pauses/resumes the local daemon via REST
 * - Implements {@link #onTimeout(int, int)} for graceful Android 15+ FGS shutdown
 */
public class OxiSyncService extends Service {
    static final String PREFS_NAME = "oxisync_prefs";
    static final String PREF_WIFI_ONLY = "wifi_only";
    static final String PREF_CHARGING_ONLY = "charging_only";
    static final String ACTION_UPDATE_CONDITIONS = "dev.oxisync.app.UPDATE_CONDITIONS";

    private static final String CHANNEL_ID = "oxisync_sync";
    private static final int NOTIFICATION_ID = 1001;
    private static final int MAX_LOG_LINES = 400;
    private static final String API_BASE = "http://127.0.0.1:8384";

    static final Deque<String> LOG_BUFFER = new ArrayDeque<>();
    private Process nativeProcess;
    private WifiManager.MulticastLock multicastLock;
    private volatile boolean running;
    private Thread conditionMonitor;
    private Boolean lastPausedState;

    @Override
    public void onCreate() {
        super.onCreate();
        ensureChannel();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && ACTION_UPDATE_CONDITIONS.equals(intent.getAction())) {
            Thread once = new Thread(this::applyRunConditions, "oxisync-cond-once");
            once.setDaemon(true);
            once.start();
            return START_STICKY;
        }
        Notification notification = buildNotification("OxiSync running (127.0.0.1:8384)");
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        } else {
            startForeground(NOTIFICATION_ID, notification);
        }
        acquireMulticastLock();
        startNativeEngine();
        startConditionMonitor();
        return START_STICKY;
    }

    // Omit @Override so compilation succeeds against android-34 SDKs as well
    // as android-35; Android 15+ (API 35+) still dispatches this exact callback.
    public void onTimeout(int startId, int fgsType) {
        appendLog("Android 15+ FGS dataSync timeout reached; stopping cleanly.");
        stopConditionMonitor();
        stopNativeEngine();
        stopSelf(startId);
    }

    @Override
    public void onDestroy() {
        stopConditionMonitor();
        stopNativeEngine();
        releaseMulticastLock();
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    private void startNativeEngine() {
        if (nativeProcess != null) {
            return;
        }
        File bin = new File(getApplicationInfo().nativeLibraryDir, "liboxisync.so");
        if (!bin.exists()) {
            appendLog("Bundled liboxisync.so not found at " + bin.getAbsolutePath());
            return;
        }
        try {
            ProcessBuilder pb = new ProcessBuilder(
                    bin.getAbsolutePath(),
                    "serve",
                    "--home", getFilesDir().getAbsolutePath(),
                    "--gui-addr", "127.0.0.1:8384"
            );
            pb.redirectErrorStream(true);
            pb.directory(getFilesDir());
            nativeProcess = pb.start();
            lastPausedState = null;
            appendLog("Started bundled oxisync daemon (--home " + getFilesDir().getAbsolutePath() + ").");
            Thread reader = new Thread(() -> {
                try (BufferedReader br = new BufferedReader(new InputStreamReader(nativeProcess.getInputStream()))) {
                    String line;
                    while ((line = br.readLine()) != null) {
                        appendLog(line);
                    }
                } catch (Exception ignored) {
                }
            }, "oxisync-log-reader");
            reader.setDaemon(true);
            reader.start();
        } catch (Exception e) {
            appendLog("Failed to start liboxisync.so: " + e.getMessage());
        }
    }

    private void stopNativeEngine() {
        if (nativeProcess != null) {
            nativeProcess.destroy();
            nativeProcess = null;
            appendLog("Stopped oxisync engine.");
        }
    }

    private void startConditionMonitor() {
        if (conditionMonitor != null && running) {
            return;
        }
        running = true;
        conditionMonitor = new Thread(() -> {
            while (running) {
                applyRunConditions();
                try {
                    Thread.sleep(15_000L);
                } catch (InterruptedException ignored) {
                    if (!running) {
                        break;
                    }
                }
            }
        }, "oxisync-run-conditions");
        conditionMonitor.setDaemon(true);
        conditionMonitor.start();
    }

    private void stopConditionMonitor() {
        running = false;
        if (conditionMonitor != null) {
            conditionMonitor.interrupt();
            conditionMonitor = null;
        }
    }

    private void applyRunConditions() {
        SharedPreferences prefs = getSharedPreferences(PREFS_NAME, MODE_PRIVATE);
        boolean wifiOnly = prefs.getBoolean(PREF_WIFI_ONLY, true);
        boolean chargingOnly = prefs.getBoolean(PREF_CHARGING_ONLY, false);
        RunConditions rc = new RunConditions(wifiOnly, chargingOnly, 15);
        boolean satisfied = rc.isSatisfied(this);
        boolean shouldPause = !satisfied;
        if (lastPausedState != null && lastPausedState.booleanValue() == shouldPause) {
            return;
        }
        String endpoint = shouldPause ? "/rest/system/pause" : "/rest/system/resume";
        if (postRest(endpoint)) {
            lastPausedState = Boolean.valueOf(shouldPause);
            String msg = shouldPause
                    ? "OxiSync paused (waiting for run conditions)"
                    : "OxiSync running (127.0.0.1:8384)";
            appendLog(msg);
            NotificationManager nm = getSystemService(NotificationManager.class);
            if (nm != null) {
                nm.notify(NOTIFICATION_ID, buildNotification(msg));
            }
        }
    }

    private boolean postRest(String path) {
        HttpURLConnection conn = null;
        try {
            URL url = new URL(API_BASE + path);
            conn = (HttpURLConnection) url.openConnection();
            conn.setRequestMethod("POST");
            conn.setConnectTimeout(2_000);
            conn.setReadTimeout(2_000);
            String key = readApiKeyFromConfig();
            if (!key.isEmpty()) {
                conn.setRequestProperty("X-API-Key", key);
            }
            int code = conn.getResponseCode();
            return code >= 200 && code < 300;
        } catch (Exception ignored) {
            return false;
        } finally {
            if (conn != null) {
                conn.disconnect();
            }
        }
    }

    private String readApiKeyFromConfig() {
        File cfg = new File(getFilesDir(), "config.xml");
        if (!cfg.exists()) {
            return "";
        }
        try (BufferedReader br = new BufferedReader(new FileReader(cfg))) {
            String line;
            while ((line = br.readLine()) != null) {
                int start = line.indexOf("<apikey>");
                int end = line.indexOf("</apikey>");
                if (start >= 0 && end > start + 8) {
                    return line.substring(start + 8, end).trim();
                }
            }
        } catch (Exception ignored) {
        }
        return "";
    }

    private void acquireMulticastLock() {
        WifiManager wifi = (WifiManager) getApplicationContext().getSystemService(WIFI_SERVICE);
        if (wifi != null && multicastLock == null) {
            multicastLock = wifi.createMulticastLock("oxisync-local-discovery");
            multicastLock.setReferenceCounted(false);
            multicastLock.acquire();
        }
    }

    private void releaseMulticastLock() {
        if (multicastLock != null && multicastLock.isHeld()) {
            multicastLock.release();
        }
        multicastLock = null;
    }

    private void ensureChannel() {
        NotificationManager nm = getSystemService(NotificationManager.class);
        if (nm != null) {
            NotificationChannel ch = new NotificationChannel(
                    CHANNEL_ID,
                    "OxiSync File Synchronization",
                    NotificationManager.IMPORTANCE_LOW
            );
            nm.createNotificationChannel(ch);
        }
    }

    private Notification buildNotification(String text) {
        return new Notification.Builder(this, CHANNEL_ID)
                .setContentTitle("OxiSync")
                .setContentText(text)
                .setSmallIcon(android.R.drawable.stat_notify_sync)
                .setOngoing(true)
                .build();
    }

    static synchronized void appendLog(String line) {
        if (LOG_BUFFER.size() >= MAX_LOG_LINES) {
            LOG_BUFFER.removeFirst();
        }
        LOG_BUFFER.addLast(line);
    }

    static synchronized String snapshotLogs() {
        StringBuilder sb = new StringBuilder();
        for (String line : LOG_BUFFER) {
            sb.append(line).append('\n');
        }
        return sb.length() == 0 ? "No logs yet.\n" : sb.toString();
    }
}
