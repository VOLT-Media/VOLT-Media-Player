package app.volt.media;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.PowerManager;
import android.util.Log;
import androidx.annotation.RequiresApi;
import java.util.List;

/**
 * Keeps downloads going while the app is closed. Android 14 and later have a kind of job made
 * for this, which also waits for Wi-Fi; earlier versions need a foreground service.
 */
final class DownloadHost {
    private static final int NOTIFICATION = 20, JOB = 20;
    private static final String CHANNEL = "downloads";
    private static DownloadWorker worker;

    private DownloadHost() { }

    /** Starts or continues the queue. Call it while the app is open: Android refuses otherwise. */
    static synchronized void run(Context context) {
        if (worker != null) { worker.wake(); return; }
        if (Downloads.get(context).waiting().isEmpty()) return;
        try {
            if (Build.VERSION.SDK_INT >= 34) schedule(context);
            else if (Build.VERSION.SDK_INT >= 26) context.startForegroundService(new Intent(context, Older.class));
            else context.startService(new Intent(context, Older.class));
        } catch (IllegalStateException e) {
            Log.w("VoltDownloads", "Downloads continue when the app is opened again", e);
        }
    }

    /** After the choice of network changed: the job has to ask for the other one. */
    static synchronized void restart(Context context) {
        if (Build.VERSION.SDK_INT < 34 || Downloads.get(context).waiting().isEmpty()) { run(context); return; }
        schedule(context);
    }

    @RequiresApi(34)
    private static void schedule(Context context) {
        Downloads downloads = Downloads.get(context);
        DownloadWorker.showNetwork(context);
        long bytes = 0;
        for (Downloads.Item item : downloads.waiting()) bytes += Math.max(0, item.estimatedBytes - item.bytes);
        NetworkRequest.Builder network = new NetworkRequest.Builder()
                // A server at home can be reached without the internet.
                .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .removeCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
                // Many people reach their server through a VPN such as Tailscale.
                .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN);
        if (downloads.isWifiOnly()) network.addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED);
        int result = context.getSystemService(JobScheduler.class).schedule(
                new JobInfo.Builder(JOB, new ComponentName(context, Job.class))
                        .setUserInitiated(true)
                        .setRequiredNetwork(network.build())
                        .setEstimatedNetworkBytes(Math.max(1, bytes), 0)
                        .build());
        if (result != JobScheduler.RESULT_SUCCESS) Log.w("VoltDownloads", "Android didn't accept the downloads");
    }

    private static synchronized DownloadWorker begin(Context context, DownloadWorker.Host host) {
        // A job that replaces another starts before the old worker has noticed.
        if (worker != null) worker.end();
        worker = new DownloadWorker(context, host);
        worker.start();
        return worker;
    }

    private static synchronized void ended(DownloadWorker finished) {
        if (worker == finished) worker = null;
    }

    private static Notification notification(Context context) {
        if (Build.VERSION.SDK_INT >= 26) {
            NotificationChannel channel = new NotificationChannel(CHANNEL, "Downloads", NotificationManager.IMPORTANCE_LOW);
            channel.setShowBadge(false);
            context.getSystemService(NotificationManager.class).createNotificationChannel(channel);
        }
        List<Downloads.Item> waiting = Downloads.get(context).waiting();
        Downloads.Item current = waiting.isEmpty() ? null : waiting.get(0);
        for (Downloads.Item item : waiting) if (item.state.equals(Downloads.DOWNLOADING)) { current = item; break; }
        int percent = current == null ? -1 : current.state.equals(Downloads.PREPARING) ? current.preparing : current.percent();
        String title = current == null ? "Downloads" : current.seriesTitle == null ? current.title
                : current.seriesTitle + ": " + current.title;
        Notification.Builder builder = Build.VERSION.SDK_INT >= 26
                ? new Notification.Builder(context, CHANNEL) : new Notification.Builder(context);
        return builder.setSmallIcon(android.R.drawable.stat_sys_download)
                .setContentTitle(title)
                .setContentText(current == null ? null : describe(current) + (waiting.size() > 1 ? ", " + (waiting.size() - 1) + " more" : ""))
                .setProgress(100, Math.max(0, percent), percent < 0)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setContentIntent(PendingIntent.getActivity(context, 0, new Intent(context, DownloadsActivity.class),
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT))
                .build();
    }

    static String describe(Downloads.Item item) {
        switch (item.state) {
            case Downloads.PREPARING: return item.preparing < 0 ? "Waiting for the server" : "Server is preparing it, " + item.preparing + "%";
            case Downloads.DOWNLOADING: return "Downloading, " + Math.max(0, item.percent()) + "%";
            case Downloads.PAUSED: return item.message == null ? "Paused" : item.message;
            default: return item.message == null ? "Waiting to download" : item.message;
        }
    }

    @RequiresApi(34)
    public static final class Job extends JobService {
        private DownloadWorker mine;

        @Override public boolean onStartJob(JobParameters parameters) {
            setNotification(parameters, NOTIFICATION, notification(this), JOB_END_NOTIFICATION_POLICY_REMOVE);
            DownloadWorker[] self = new DownloadWorker[1];
            self[0] = mine = begin(this, new DownloadWorker.Host() {
                private boolean current() { return self[0] == null || mine == self[0]; }
                @Override public void progress() {
                    if (current()) setNotification(parameters, NOTIFICATION, notification(Job.this), JOB_END_NOTIFICATION_POLICY_REMOVE);
                }
                @Override public void finished(boolean retry) {
                    ended(self[0]);
                    // A title may have been added after the worker looked for the last time.
                    if (current()) jobFinished(parameters, retry || !Downloads.get(Job.this).waiting().isEmpty());
                }
            });
            return true;
        }

        /** The network went away, or Android needs the phone for something else. */
        @Override public boolean onStopJob(JobParameters parameters) {
            DownloadWorker stopping = mine;
            mine = null;
            if (stopping != null) stopping.end();
            return !Downloads.get(this).waiting().isEmpty();
        }
    }

    public static final class Older extends Service {
        private DownloadWorker mine;
        private PowerManager.WakeLock awake;
        private WifiManager.WifiLock wifi;

        @Override public void onCreate() {
            super.onCreate();
            awake = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "volt:downloads");
            awake.acquire(6 * 60 * 60 * 1_000L);
            wifi = ((WifiManager) getApplicationContext().getSystemService(WIFI_SERVICE))
                    .createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "volt:downloads");
            wifi.acquire();
        }

        @Override public int onStartCommand(Intent intent, int flags, int startId) {
            Notification shown = notification(this);
            if (Build.VERSION.SDK_INT >= 29) startForeground(NOTIFICATION, shown, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
            else startForeground(NOTIFICATION, shown);
            if (mine != null) { mine.wake(); return START_NOT_STICKY; }
            mine = begin(this, new DownloadWorker.Host() {
                @Override public void progress() {
                    getSystemService(NotificationManager.class).notify(NOTIFICATION, notification(Older.this));
                }
                @Override public void finished(boolean retry) {
                    new Handler(getMainLooper()).post(() -> {
                        if (mine == null) return;
                        ended(mine);
                        mine = null;
                        stopForeground(true);
                        stopSelf();
                        // Something may have been added in the meantime.
                        run(Older.this);
                    });
                }
            });
            return START_NOT_STICKY;
        }

        @Override public void onDestroy() {
            if (mine != null) { mine.end(); ended(mine); mine = null; }
            if (awake.isHeld()) awake.release();
            if (wifi.isHeld()) wifi.release();
            super.onDestroy();
        }

        @Override public IBinder onBind(Intent intent) { return null; }
    }
}
