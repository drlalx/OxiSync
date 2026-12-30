package dev.oxisync.app;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.IBinder;

import java.io.BufferedReader;
import java.io.File;
import java.io.InputStreamReader;
import java.util.ArrayDeque;
import java.util.Deque;

/**
 * Foreground service hosting the bundled native {@code liboxisync.so} binary.
 *
 * Complies with Google Play / Android 15+ rules:
 * - No dynamic downloading of executable binaries (runs only bundled nativeLibraryDir binary)
 * - Uses {@code FOREGROUND_SERVICE_DATA_SYNC}
 * - Implements {@link #onTimeout(int, int)} for graceful Android 15+ FGS shutdown
 */
public class OxiSyncService extends Service {
    private static final String CHANNEL_ID = "oxisync_sync";
    private static final int NOTIFICATION_ID = 1001;
    private static final int MAX_LOG_LINES = 400;

    static final Deque<String> LOG_BUFFER = new ArrayDeque<>();
    private Process nativeProcess;
    private WifiManager.MulticastLock multicastLock;

    @Override
    public void onCreate() {
        super.onCreate();
        ensureChannel();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        Notification notification = buildNotification("OxiSync running (127.0.0.1:8384)");
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        } else {
            startForeground(NOTIFICATION_ID, notification);
        }
        acquireMulticastLock();
        startNativeEngine();
        return START_STICKY;
    }

    // Omit @Override so compilation succeeds against android-34 SDKs as well
    // as android-35; Android 15+ (API 35+) still dispatches this exact callback.
    public void onTimeout(int startId, int fgsType) {
        appendLog("Android 15+ FGS dataSync timeout reached; stopping cleanly.");
        stopNativeEngine();
        stopSelf(startId);
    }

    @Override
    public void onDestroy() {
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
                    "--gui-addr", "127.0.0.1:8384"
            );
            pb.redirectErrorStream(true);
            pb.directory(getFilesDir());
            nativeProcess = pb.start();
            appendLog("Started bundled oxisync engine.");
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
