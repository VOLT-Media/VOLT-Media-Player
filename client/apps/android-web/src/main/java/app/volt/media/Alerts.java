package app.volt.media;

import android.Manifest;
import android.app.Activity;
import android.app.NotificationManager;
import android.app.job.JobInfo;
import android.app.job.JobScheduler;
import android.content.ComponentName;
import android.content.Context;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Build;
import android.util.Log;
import android.webkit.JavascriptInterface;
import java.util.function.Consumer;
import java.util.function.Predicate;

/**
 * Alerts for new episodes, recordings and server problems while the app is closed; see
 * web/src/notifications/device-alerts.ts. The page turns them on with a key that can only
 * collect alerts. {@link AlertsJob} then asks the server for news from time to time, so
 * no push service has to know about the server.
 */
final class Alerts {
    static final String JS_NAME = "VoltAlerts";
    static final String LINK = "app.volt.media.LINK";
    static final int REQUEST_PERMISSION = 2;

    static final String SERVER = "server";
    static final String KEY = "key";
    private static final String REFUSED = "refused";

    private static final int JOB = 1;
    private static final long INTERVAL_MS = 15 * 60_000;

    private final Activity activity;
    private final Predicate<String> isServerPage;
    private final Consumer<String> report;

    /** {@code report} tells the page the new state after a change. */
    Alerts(Activity activity, Predicate<String> isServerPage, Consumer<String> report) {
        this.activity = activity;
        this.isServerPage = isServerPage;
        this.report = report;
        // Android forgets the job when someone force-stops the app.
        if (stored(activity).contains(KEY)
                && activity.getSystemService(JobScheduler.class).getPendingJob(JOB) == null) schedule(activity);
    }

    static SharedPreferences stored(Context context) {
        return context.getSharedPreferences("alerts", Context.MODE_PRIVATE);
    }

    private static boolean allowed(Context context) {
        return context.getSystemService(NotificationManager.class).areNotificationsEnabled();
    }

    @JavascriptInterface public String state() {
        SharedPreferences stored = stored(activity);
        if (allowed(activity)) return stored.contains(KEY) ? "on" : "off";
        // Before the first question it is not known whether alerts are allowed.
        return stored.contains(KEY) || stored.getBoolean(REFUSED, Build.VERSION.SDK_INT < 33) ? "blocked" : "off";
    }

    @JavascriptInterface public void enable(String server, String key) {
        activity.runOnUiThread(() -> {
            // Frames inside the page can call this too, so only the open server is accepted.
            if (key.isEmpty() || !isServerPage.test(server)) return;
            stored(activity).edit().putString(SERVER, server).putString(KEY, key).apply();
            if (Build.VERSION.SDK_INT >= 33 && activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                    != PackageManager.PERMISSION_GRANTED) {
                activity.requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, REQUEST_PERMISSION);
            } else {
                finishEnabling();
            }
        });
    }

    @JavascriptInterface public void disable() { disable(activity); }

    /** Runs once Android has an answer to the permission question. */
    void finishEnabling() {
        if (allowed(activity)) {
            stored(activity).edit().remove(REFUSED).apply();
            schedule(activity);
        } else {
            disable(activity);
            stored(activity).edit().putBoolean(REFUSED, true).apply();
        }
        report.accept(state());
    }

    /** Alerts belong to one server and end when the app moves to another. */
    void serverOpened() {
        String current = stored(activity).getString(SERVER, null);
        if (current != null && !isServerPage.test(current)) disable(activity);
    }

    static void disable(Context context) {
        stored(context).edit().clear().apply();
        context.getSystemService(JobScheduler.class).cancel(JOB);
    }

    private static void schedule(Context context) {
        JobInfo job = new JobInfo.Builder(JOB, new ComponentName(context, AlertsJob.class))
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .setPeriodic(INTERVAL_MS)
                .setPersisted(true)
                .build();
        if (context.getSystemService(JobScheduler.class).schedule(job) != JobScheduler.RESULT_SUCCESS) {
            Log.w("VoltAlerts", "Android refused the background check");
        }
    }

    /** The page an alert opens. Other apps can start this one too, so nothing else is accepted. */
    static String checkedLink(String link) {
        boolean known = link != null && (link.startsWith("/player/") || link.startsWith("/admin/"));
        return known && !link.contains("\\") && !link.contains("..") ? link : null;
    }
}
