package app.volt.media;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.NetworkCapabilities;
import android.os.Build;
import android.os.SystemClock;
import android.util.Log;
import android.webkit.CookieManager;
import android.webkit.WebSettings;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import org.json.JSONException;
import org.json.JSONObject;

/** Fetches the waiting titles one after another. A download service gives it its lifetime. */
final class DownloadWorker extends Thread {
    /** The server prepares videos in this order, so only the next few are asked for. */
    private static final int LOOK_AHEAD = 3;
    private static final int TIMEOUT_MS = 30_000;
    private static final int MAX_FAILURES = 8;
    private static final long LONGEST_WAIT_MS = 60_000;
    private static final long SPARE_BYTES = 200L << 20;
    private static final int NOT_SATISFIABLE = 416, UNPROCESSABLE = 422;
    private static final String NO_WIFI = "Waiting for Wi-Fi", NO_CONNECTION = "Waiting for a connection";
    private static final String TAG = "VoltDownloads";

    interface Host {
        /** Called on this thread whenever something moved. */
        void progress();
        /** Nothing is left that can be fetched now. {@code retry} asks to be started again later. */
        void finished(boolean retry);
    }

    private final Context context;
    private final Downloads downloads;
    private final Host host;
    private final Map<String, Long> notBefore = new HashMap<>();
    /** The same as the page has, because the server ties a sign-in to it. */
    private static volatile String userAgent;
    private int failures;
    private volatile boolean stopped;
    private volatile HttpURLConnection connection;

    DownloadWorker(Context context, Host host) {
        super("volt-downloads");
        this.context = context;
        this.host = host;
        downloads = Downloads.get(context);
        userAgent = WebSettings.getDefaultUserAgent(context);
    }

    /** From any thread. The part that was fetched stays for the next time. */
    void end() {
        stopped = true;
        wake();
        HttpURLConnection current = connection;
        // Closing the connection can wait on the network.
        if (current != null) new Thread(current::disconnect, "volt-downloads-stop").start();
    }

    synchronized void wake() { notifyAll(); }

    private synchronized void pause(long ms) throws InterruptedException {
        if (!stopped && ms > 0) wait(ms);
    }

    @Override public void run() {
        boolean retry = false;
        try {
            while (!stopped) {
                List<Downloads.Item> waiting = downloads.waiting();
                if (waiting.isEmpty()) break;
                if (showNetwork(context)) {
                    host.progress();
                    retry = true;
                    // The system starts a job again once the connection it asked for is back.
                    if (Build.VERSION.SDK_INT >= 34) break;
                    pause(LONGEST_WAIT_MS / 4);
                    continue;
                }
                retry = false;
                Downloads.Item next = next(waiting);
                if (next == null) pause(1_000);
                else fetch(next);
            }
        } catch (InterruptedException e) {
            retry = true;
        } finally {
            host.finished(retry || (stopped && !downloads.waiting().isEmpty()));
        }
    }

    private Downloads.Item next(List<Downloads.Item> waiting) {
        long now = SystemClock.elapsedRealtime();
        for (Downloads.Item item : waiting.subList(0, Math.min(LOOK_AHEAD, waiting.size()))) {
            Long at = notBefore.get(item.url);
            if (at == null || at <= now) return item;
        }
        return null;
    }

    /** Says on every waiting title whether a connection is missing, and returns that. */
    static boolean showNetwork(Context context) {
        Downloads downloads = Downloads.get(context);
        String reason = canUseNetwork(context) ? null : downloads.isWifiOnly() ? NO_WIFI : NO_CONNECTION;
        for (Downloads.Item item : downloads.waiting()) {
            boolean outdated = NO_WIFI.equals(item.message) || NO_CONNECTION.equals(item.message);
            if (reason == null ? outdated : !reason.equals(item.message)) downloads.setState(item, Downloads.QUEUED, reason);
        }
        return reason != null;
    }

    private static boolean canUseNetwork(Context context) {
        Downloads downloads = Downloads.get(context);
        ConnectivityManager manager = context.getSystemService(ConnectivityManager.class);
        NetworkCapabilities network = manager.getNetworkCapabilities(manager.getActiveNetwork());
        // A server at home works without the internet, so only the kind of network matters.
        return network != null && (!downloads.isWifiOnly()
                || network.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED));
    }

    private void fetch(Downloads.Item item) throws InterruptedException {
        String url = item.url;
        try {
            if (request(item, url)) failures = 0;
        } catch (IOException e) {
            if (stopped || !downloads.isWanted(item, url)) return;
            Log.w(TAG, "A download was interrupted", e);
            if (++failures >= MAX_FAILURES) {
                failures = 0;
                downloads.setState(item, Downloads.PAUSED, "The server can't be reached. Resume when it's back.");
            } else {
                downloads.setState(item, Downloads.QUEUED, "Trying to reach the server");
                host.progress();
                pause(Math.min(LONGEST_WAIT_MS, 2_000L << failures));
            }
        } finally {
            HttpURLConnection current = connection;
            connection = null;
            if (current != null) current.disconnect();
        }
        host.progress();
    }

    /** False when the server answered that it is not ready. */
    private boolean request(Downloads.Item item, String url) throws IOException {
        File partial = downloads.partial(item);
        long have = item.etag == null ? 0 : partial.length();
        HttpURLConnection http = open(item.server, url);
        connection = http;
        if (have > 0) {
            http.setRequestProperty("Range", "bytes=" + have + "-");
            http.setRequestProperty("If-Range", item.etag);
        }
        int status = http.getResponseCode();
        if (stopped) return true;
        switch (status) {
            case HttpURLConnection.HTTP_OK:
                have = 0;
                break;
            case HttpURLConnection.HTTP_PARTIAL:
                String range = http.getHeaderField("Content-Range");
                if (range == null || !range.startsWith("bytes " + have + "-")) throw new IOException("Unexpected range " + range);
                break;
            case HttpURLConnection.HTTP_UNAVAILABLE:
                JSONObject answer = answer(http);
                downloads.preparing(item, answer.optInt("percent", -1));
                int seconds = http.getHeaderFieldInt("Retry-After", 15);
                notBefore.put(url, SystemClock.elapsedRealtime() + Math.max(2, Math.min(60, seconds)) * 1_000L);
                return true;
            case NOT_SATISFIABLE:
                // Everything is here already, or what is here isn't part of this file.
                if (item.totalBytes > 0 && have == item.totalBytes) { complete(item, url); return true; }
                if (!partial.delete()) throw new IOException("The unfinished file can't be removed");
                item.etag = null;
                return true;
            case UNPROCESSABLE:
                String message = answer(http).optString("message", "The server couldn't prepare this video.");
                downloads.setState(item, Downloads.FAILED, message);
                return true;
            case HttpURLConnection.HTTP_UNAUTHORIZED:
            case HttpURLConnection.HTTP_FORBIDDEN:
            case HttpURLConnection.HTTP_NOT_FOUND:
                // The page asks for a new link, or finds out that there isn't one any more.
                downloads.setState(item, Downloads.EXPIRED, "Open Volt to continue");
                return true;
            default:
                throw new IOException("HTTP " + status);
        }

        long length = http.getContentLengthLong();
        if (length < 0) throw new IOException("The server didn't say how large the file is");
        long total = have + length;
        if (downloads.freeBytes() < length + SPARE_BYTES) {
            downloads.setState(item, Downloads.FAILED, "There isn't enough space on this phone.");
            return true;
        }
        downloads.begin(item, http.getHeaderField("ETag"), have, total);
        host.progress();
        long shown = SystemClock.elapsedRealtime();
        try (InputStream in = http.getInputStream(); FileOutputStream out = new FileOutputStream(partial, have > 0)) {
            byte[] buffer = new byte[128 * 1024];
            for (int read; (read = in.read(buffer)) > 0; ) {
                if (stopped || !downloads.isWanted(item, url)) return true;
                out.write(buffer, 0, read);
                have += read;
                if (SystemClock.elapsedRealtime() - shown < 1_000) continue;
                shown = SystemClock.elapsedRealtime();
                downloads.progress(item, have);
                host.progress();
                if (!canUseNetwork(context)) return true;
            }
            out.getFD().sync();
        }
        if (have != total) throw new IOException("The connection closed early");
        complete(item, url);
        return true;
    }

    private void complete(Downloads.Item item, String url) throws IOException {
        if (!downloads.finish(item, url)) return;
        release(item.server, url);
    }

    /** Lets the server delete the copy it made. Without this it does so after a while. */
    static void release(String server, String url) {
        new Thread(() -> {
            try {
                HttpURLConnection http = open(server, url.substring(0, url.length() - "/file".length()));
                http.setRequestMethod("DELETE");
                http.getResponseCode();
                http.disconnect();
            } catch (IOException e) { Log.i(TAG, "The server wasn't told that a download ended", e); }
        }, "volt-downloads-release").start();
    }

    private static HttpURLConnection open(String server, String path) throws IOException {
        HttpURLConnection http = (HttpURLConnection) new URL(server + path).openConnection();
        http.setConnectTimeout(TIMEOUT_MS);
        http.setReadTimeout(TIMEOUT_MS);
        http.setInstanceFollowRedirects(false);
        if (userAgent != null) http.setRequestProperty("User-Agent", userAgent);
        // Compressed answers have no usable length, and video doesn't get smaller.
        http.setRequestProperty("Accept-Encoding", "identity");
        String cookies = CookieManager.getInstance().getCookie(server + path);
        if (cookies != null) http.setRequestProperty("Cookie", cookies);
        return http;
    }

    private static JSONObject answer(HttpURLConnection http) {
        try (InputStream in = http.getErrorStream()) {
            if (in == null) return new JSONObject();
            byte[] buffer = new byte[4096];
            int length = 0;
            for (int read; length < buffer.length && (read = in.read(buffer, length, buffer.length - length)) > 0; ) length += read;
            return new JSONObject(new String(buffer, 0, length, StandardCharsets.UTF_8));
        } catch (IOException | JSONException e) { return new JSONObject(); }
    }
}
