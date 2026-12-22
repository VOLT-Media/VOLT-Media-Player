package app.volt.media;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.job.JobParameters;
import android.app.job.JobService;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.os.Build;
import android.util.Log;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.Collections;
import java.util.LinkedHashSet;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Asks the server for alerts and shows them, while the app is closed. */
public final class AlertsJob extends JobService {
    private static final String SHOWN = "shown";
    private static final int TIMEOUT_MS = 15_000;
    private static final int MAX_ANSWER_BYTES = 256 * 1024;

    private volatile Thread worker;

    @Override public boolean onStartJob(JobParameters job) {
        worker = new Thread(() -> {
            try {
                check(this);
            } catch (IOException | JSONException e) {
                // The server is away from this network or switched off. The next check may find it.
                Log.i("VoltAlerts", "The server did not answer: " + e);
            }
            jobFinished(job, false);
        }, "volt-alerts");
        worker.start();
        return true;
    }

    @Override public boolean onStopJob(JobParameters job) {
        if (worker != null) worker.interrupt();
        return false;
    }

    private static void check(Context context) throws IOException, JSONException {
        SharedPreferences stored = Alerts.stored(context);
        String server = stored.getString(Alerts.SERVER, null);
        String key = stored.getString(Alerts.KEY, null);
        if (server == null || key == null) return;
        Set<String> shown = new LinkedHashSet<>(stored.getStringSet(SHOWN, Collections.emptySet()));
        JSONObject question = new JSONObject().put("token", key).put("shown", new JSONArray(shown));

        HttpURLConnection connection = (HttpURLConnection) new URL(server + "/api/volt/notifications/feed").openConnection();
        JSONArray alerts;
        try {
            connection.setConnectTimeout(TIMEOUT_MS);
            connection.setReadTimeout(TIMEOUT_MS);
            // The key goes to this server only.
            connection.setInstanceFollowRedirects(false);
            connection.setDoOutput(true);
            connection.setRequestProperty("Content-Type", "application/json");
            try (OutputStream body = connection.getOutputStream()) {
                body.write(question.toString().getBytes(StandardCharsets.UTF_8));
            }
            int status = connection.getResponseCode();
            if (status == HttpURLConnection.HTTP_UNAUTHORIZED) {
                // Signed out, or turned off elsewhere.
                Alerts.disable(context);
                return;
            }
            if (status != HttpURLConnection.HTTP_OK) throw new IOException("HTTP " + status);
            alerts = new JSONObject(read(connection.getInputStream())).getJSONArray("notifications");
        } finally {
            connection.disconnect();
        }

        // The server forgets what it was told was shown, so only this answer's alerts are kept.
        Set<String> current = new LinkedHashSet<>();
        for (int i = 0; i < alerts.length(); i++) {
            JSONObject alert = alerts.getJSONObject(i);
            String id = alert.getString("id");
            if (!shown.contains(id)) show(context, alert);
            current.add(id);
        }
        // Alerts may have been turned off, or on for someone else, in the meantime.
        if (key.equals(stored.getString(Alerts.KEY, null))) stored.edit().putStringSet(SHOWN, current).apply();
    }

    private static String read(InputStream input) throws IOException {
        ByteArrayOutputStream answer = new ByteArrayOutputStream();
        byte[] part = new byte[8192];
        for (int length; (length = input.read(part)) != -1; ) {
            answer.write(part, 0, length);
            if (answer.size() > MAX_ANSWER_BYTES) throw new IOException("The answer is too long");
        }
        return new String(answer.toByteArray(), StandardCharsets.UTF_8);
    }

    private static void show(Context context, JSONObject alert) throws JSONException {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        String channel = channel(manager, alert.optString("kind"));
        String group = alert.getString("group");
        Intent open = new Intent(context, PlayerActivity.class)
                .setAction(Intent.ACTION_VIEW)
                // Makes each alert's intent its own, or a later one would replace its link.
                .setData(new Uri.Builder().scheme("volt-alert").opaquePart(group).build())
                .putExtra(Alerts.LINK, alert.getString("link"))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        String body = alert.optString("body");
        Notification.Builder notification = Build.VERSION.SDK_INT >= 26
                ? new Notification.Builder(context, channel) : new Notification.Builder(context);
        // A newer alert about the same thing takes the place of the old one.
        manager.notify(group, 0, notification
                .setSmallIcon(R.drawable.ic_alert)
                .setContentTitle(alert.getString("title"))
                .setContentText(body)
                .setStyle(new Notification.BigTextStyle().bigText(body))
                .setAutoCancel(true)
                .setContentIntent(PendingIntent.getActivity(context, 0, open,
                        PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE))
                .build());
    }

    /** People can silence each kind in Android's own settings. */
    private static String channel(NotificationManager manager, String kind) {
        String id, name;
        switch (kind) {
            case "recording": id = "recordings"; name = "Recordings"; break;
            case "server_problem": id = "server"; name = "Server problems"; break;
            default: id = "new_titles"; name = "New episodes and movies";
        }
        if (Build.VERSION.SDK_INT >= 26) {
            manager.createNotificationChannel(new NotificationChannel(id, name, NotificationManager.IMPORTANCE_DEFAULT));
        }
        return id;
    }
}
