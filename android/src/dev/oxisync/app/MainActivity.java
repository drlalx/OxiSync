package dev.oxisync.app;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.provider.Settings;
import android.view.View;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.Switch;
import android.widget.TextView;

import java.net.HttpURLConnection;
import java.net.URL;

/**
 * Main Android activity hosting:
 * 1) Syncthing-compatible Web UI (WebView -> 127.0.0.1:8384, loaded after health check)
 * 2) Native Status, Run Conditions (persisted in SharedPreferences), and Dual-Storage controls
 * 3) Live Logs viewer
 */
public class MainActivity extends Activity {
    private static final int REQ_SAF_TREE = 4201;
    private static final String GUI_URL = "http://127.0.0.1:8384/";
    private static final String HEALTH_URL = "http://127.0.0.1:8384/rest/noauth/health";

    private WebView webView;
    private LinearLayout statusPane;
    private ScrollView logPane;
    private TextView logView;
    private TextView storageStatus;
    private Switch wifiSwitch;
    private Switch chargingSwitch;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);

        LinearLayout tabs = new LinearLayout(this);
        tabs.setOrientation(LinearLayout.HORIZONTAL);
        Button btnWeb = new Button(this);
        btnWeb.setText("Web UI");
        Button btnStatus = new Button(this);
        btnStatus.setText("Status");
        Button btnLogs = new Button(this);
        btnLogs.setText("Logs");
        tabs.addView(btnWeb);
        tabs.addView(btnStatus);
        tabs.addView(btnLogs);
        root.addView(tabs);

        webView = new WebView(this);
        webView.getSettings().setJavaScriptEnabled(true);
        webView.getSettings().setDomStorageEnabled(true);
        webView.setWebViewClient(new WebViewClient());
        webView.loadData(
                "<html><body style='font-family:sans-serif;padding:24px'><h3>Starting OxiSync daemon…</h3></body></html>",
                "text/html",
                "utf-8"
        );
        root.addView(webView, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f));

        statusPane = buildStatusPane();
        statusPane.setVisibility(View.GONE);
        root.addView(statusPane, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f));

        logPane = new ScrollView(this);
        logView = new TextView(this);
        logView.setPadding(24, 24, 24, 24);
        logPane.addView(logView);
        logPane.setVisibility(View.GONE);
        root.addView(logPane, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f));

        btnWeb.setOnClickListener(v -> showTab(0));
        btnStatus.setOnClickListener(v -> {
            updateStorageStatus();
            showTab(1);
        });
        btnLogs.setOnClickListener(v -> {
            logView.setText(OxiSyncService.snapshotLogs());
            showTab(2);
        });

        setContentView(root);
        startSyncService();
        waitForDaemonAndLoadUi();
    }

    private LinearLayout buildStatusPane() {
        SharedPreferences prefs = getSharedPreferences(OxiSyncService.PREFS_NAME, MODE_PRIVATE);

        LinearLayout pane = new LinearLayout(this);
        pane.setOrientation(LinearLayout.VERTICAL);
        pane.setPadding(32, 32, 32, 32);

        TextView title = new TextView(this);
        title.setText("OxiSync Status & Run Conditions");
        title.setTextSize(18f);
        pane.addView(title);

        storageStatus = new TextView(this);
        pane.addView(storageStatus);

        wifiSwitch = new Switch(this);
        wifiSwitch.setText("Sync only on unmetered Wi-Fi");
        wifiSwitch.setChecked(prefs.getBoolean(OxiSyncService.PREF_WIFI_ONLY, true));
        wifiSwitch.setOnCheckedChangeListener((b, checked) -> {
            prefs.edit().putBoolean(OxiSyncService.PREF_WIFI_ONLY, checked).apply();
            notifyConditionsChanged();
            updateStorageStatus();
        });
        pane.addView(wifiSwitch);

        chargingSwitch = new Switch(this);
        chargingSwitch.setText("Sync only while charging");
        chargingSwitch.setChecked(prefs.getBoolean(OxiSyncService.PREF_CHARGING_ONLY, false));
        chargingSwitch.setOnCheckedChangeListener((b, checked) -> {
            prefs.edit().putBoolean(OxiSyncService.PREF_CHARGING_ONLY, checked).apply();
            notifyConditionsChanged();
            updateStorageStatus();
        });
        pane.addView(chargingSwitch);

        Button btnSaf = new Button(this);
        btnSaf.setText("Select folder via SAF (no All-Files access needed)");
        btnSaf.setOnClickListener(v -> launchSafPicker());
        pane.addView(btnSaf);

        Button btnAllFiles = new Button(this);
        btnAllFiles.setText("Enable All-Files Access (with disclosure)");
        btnAllFiles.setOnClickListener(v -> showAllFilesDisclosure());
        pane.addView(btnAllFiles);

        Button btnRestart = new Button(this);
        btnRestart.setText("Restart Sync Service");
        btnRestart.setOnClickListener(v -> {
            stopService(new Intent(this, OxiSyncService.class));
            startSyncService();
            waitForDaemonAndLoadUi();
        });
        pane.addView(btnRestart);

        return pane;
    }

    private void showTab(int idx) {
        webView.setVisibility(idx == 0 ? View.VISIBLE : View.GONE);
        statusPane.setVisibility(idx == 1 ? View.VISIBLE : View.GONE);
        logPane.setVisibility(idx == 2 ? View.VISIBLE : View.GONE);
    }

    private void startSyncService() {
        Intent svc = new Intent(this, OxiSyncService.class);
        if (Build.VERSION.SDK_INT >= 26) {
            startForegroundService(svc);
        } else {
            startService(svc);
        }
    }

    private void notifyConditionsChanged() {
        Intent svc = new Intent(this, OxiSyncService.class);
        svc.setAction(OxiSyncService.ACTION_UPDATE_CONDITIONS);
        startService(svc);
    }

    private void waitForDaemonAndLoadUi() {
        Thread poller = new Thread(() -> {
            for (int i = 0; i < 40; i++) {
                HttpURLConnection conn = null;
                try {
                    conn = (HttpURLConnection) new URL(HEALTH_URL).openConnection();
                    conn.setConnectTimeout(400);
                    conn.setReadTimeout(400);
                    if (conn.getResponseCode() == 200) {
                        runOnUiThread(() -> webView.loadUrl(GUI_URL));
                        return;
                    }
                } catch (Exception ignored) {
                } finally {
                    if (conn != null) {
                        conn.disconnect();
                    }
                }
                try {
                    Thread.sleep(500L);
                } catch (InterruptedException ignored) {
                    return;
                }
            }
            runOnUiThread(() -> webView.loadUrl(GUI_URL));
        }, "oxisync-health-poller");
        poller.setDaemon(true);
        poller.start();
    }

    private void updateStorageStatus() {
        boolean allFiles = Build.VERSION.SDK_INT >= 30 && Environment.isExternalStorageManager();
        RunConditions rc = new RunConditions(wifiSwitch.isChecked(), chargingSwitch.isChecked(), 15);
        storageStatus.setText("All-Files Access: " + (allFiles ? "granted" : "not granted (SAF active)")
                + "\nRun conditions satisfied: " + rc.isSatisfied(this));
    }

    private void launchSafPicker() {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION
                | Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
        startActivityForResult(intent, REQ_SAF_TREE);
    }

    /**
     * Google Play Prominent Disclosure dialog shown before requesting MANAGE_EXTERNAL_STORAGE.
     */
    private void showAllFilesDisclosure() {
        new AlertDialog.Builder(this)
                .setTitle("All Files Access for Synchronization")
                .setMessage(
                        "OxiSync is a continuous peer-to-peer file synchronization app. "
                                + "To synchronize user-chosen folders (including documents, notes, "
                                + "and external directories) identically to Syncthing, Android "
                                + "requires All Files Access. Alternatively, cancel and use the "
                                + "Storage Access Framework (SAF) folder picker.")
                .setPositiveButton("Continue to Settings", (d, w) -> {
                    if (Build.VERSION.SDK_INT >= 30) {
                        Intent intent = new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION);
                        intent.setData(Uri.parse("package:" + getPackageName()));
                        startActivity(intent);
                    }
                })
                .setNegativeButton("Use SAF instead", (d, w) -> launchSafPicker())
                .show();
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQ_SAF_TREE && resultCode == RESULT_OK && data != null) {
            Uri uri = data.getData();
            if (uri != null) {
                int flags = Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION;
                getContentResolver().takePersistableUriPermission(uri, flags);
                OxiSyncService.appendLog("SAF folder granted: " + uri);
            }
        }
    }
}
