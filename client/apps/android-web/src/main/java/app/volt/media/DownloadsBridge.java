package app.volt.media;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.webkit.JavascriptInterface;
import android.webkit.WebView;
import java.io.IOException;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** What the page can do with the titles on this phone. The other side is downloads.ts. */
final class DownloadsBridge {
    static final String JS_NAME = "VoltDownloads";

    private final Activity activity;
    private final WebView web;
    private final String server;
    private final Downloads downloads;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable push = this::push;
    private boolean closed;

    /** {@code server} is where this page came from, without a path. */
    DownloadsBridge(Activity activity, WebView web, String server) {
        this.activity = activity;
        this.web = web;
        this.server = server;
        downloads = Downloads.get(activity);
        downloads.addListener(push);
    }

    void close() {
        closed = true;
        downloads.removeListener(push);
    }

    private void push() {
        if (closed) return;
        web.evaluateJavascript("window.__voltDownloads&&window.__voltDownloads(" + downloads.pageState() + ")", null);
    }

    // ---- JavaScript API (called on a binder thread) ----

    @JavascriptInterface public void setAccount(String account) {
        attempt(() -> {
            if (account == null || account.equals("null")) { downloads.setAccount(null, ""); return; }
            JSONObject value = new JSONObject(account);
            downloads.setAccount(value.getString("id"), value.optString("name"));
        });
    }

    @JavascriptInterface public void start(String request) {
        attempt(() -> {
            downloads.start(server, new JSONObject(request));
            main.post(() -> {
                if (closed) return;
                DownloadHost.run(activity);
                // Downloads work without it, but their progress would stay out of sight.
                if (Build.VERSION.SDK_INT >= 33 && activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                        != PackageManager.PERMISSION_GRANTED) {
                    activity.requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, 0);
                }
            });
        });
    }

    @JavascriptInterface public void remove(String itemRefs) {
        attempt(() -> downloads.removeRefs(new JSONArray(itemRefs)));
    }

    @JavascriptInterface public void synced(String progress) {
        attempt(() -> downloads.synced(new JSONArray(progress)));
    }

    @JavascriptInterface public void refresh() { main.post(push); }

    @JavascriptInterface public void open() {
        main.post(() -> { if (!closed) activity.startActivity(new Intent(activity, DownloadsActivity.class)); });
    }

    private interface Work { void run() throws JSONException, IOException; }

    private static void attempt(Work work) {
        try { work.run(); }
        catch (JSONException | IOException e) { Log.w("VoltDownloads", "Ignored an invalid request from the page", e); }
    }
}
