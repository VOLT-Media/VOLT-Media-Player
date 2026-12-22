package app.volt.media;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import android.util.AtomicFile;
import android.util.Base64;
import android.util.Log;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.UUID;
import java.util.regex.Pattern;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Titles kept on this phone, and what was watched of them without the server. The list is
 * one small file; each title has its video and artwork beside it in the app's own storage,
 * which other apps can't read. Any thread may use it.
 */
final class Downloads {
    static final String QUEUED = "queued", PREPARING = "preparing", DOWNLOADING = "downloading",
            PAUSED = "paused", DONE = "done", FAILED = "failed", EXPIRED = "expired",
            /** Deleted here, and kept only until the server knows how far it was watched. */
            REMOVED = "removed";
    /** A title counts as watched from here on, as it does on the server. */
    private static final double WATCHED = 0.95;
    private static final Pattern LINK = Pattern.compile("/media/downloads/[0-9a-f]{64}/file");
    private static final Pattern CONTAINER = Pattern.compile("[a-z0-9]{1,8}");
    private static final String TAG = "VoltDownloads";

    static final class Item {
        String key, account, itemRef, server, url, title, seriesRef, seriesTitle, container, quality;
        String state = QUEUED, message, etag, poster;
        int season = -1, episode = -1;
        /** How far the server is with preparing the file, or -1. */
        int preparing = -1;
        long durationMs, estimatedBytes, totalBytes = -1, bytes, positionMs, addedAtMs;
        /** When it was last played here, until the server has been told. 0 otherwise. */
        long watchedAtMs;
        boolean played;

        boolean isActive() {
            return state.equals(QUEUED) || state.equals(PREPARING) || state.equals(DOWNLOADING) || state.equals(EXPIRED);
        }

        /** 0 to 100, or -1 before the first byte. */
        int percent() {
            if (state.equals(DONE)) return 100;
            long total = totalBytes > 0 ? totalBytes : estimatedBytes;
            return bytes <= 0 || total <= 0 ? -1 : (int) Math.min(99, bytes * 100 / total);
        }

        String subtitle() {
            if (episode < 0) return "";
            return season < 0 ? "Episode " + episode : "Season " + season + ", episode " + episode;
        }
    }

    private static Downloads instance;

    static synchronized Downloads get(Context context) {
        if (instance == null) instance = new Downloads(context.getApplicationContext());
        return instance;
    }

    private final File folder;
    private final AtomicFile list;
    private final List<Item> items = new ArrayList<>();
    private final List<Runnable> listeners = new ArrayList<>();
    private final Handler main = new Handler(Looper.getMainLooper());
    private String account;
    private String accountName = "";
    private boolean wifiOnly = true;
    private boolean announced;

    private Downloads(Context context) {
        folder = new File(context.getFilesDir(), "downloads");
        if (!folder.isDirectory() && !folder.mkdirs()) Log.w(TAG, "The downloads folder can't be made");
        list = new AtomicFile(new File(folder, "downloads.json"));
        load();
    }

    // ---- What the page and the screens ask for ----

    /** The signed-in person's titles: films and shows by name, episodes in order. */
    synchronized List<Item> visible() {
        List<Item> mine = new ArrayList<>();
        for (Item item : mine()) if (!item.state.equals(REMOVED)) mine.add(item);
        mine.sort(Comparator.comparing((Item item) -> name(item), String.CASE_INSENSITIVE_ORDER)
                .thenComparingInt(item -> item.season).thenComparingInt(item -> item.episode));
        return mine;
    }

    private List<Item> mine() {
        List<Item> mine = new ArrayList<>();
        for (Item item : items) if (item.account.equals(account)) mine.add(item);
        return mine;
    }

    /** The finished episodes of the same show from this one on, or only this film. */
    synchronized List<Item> playable(String key) {
        List<Item> playable = new ArrayList<>();
        Item first = null;
        for (Item item : visible()) {
            if (item.key.equals(key)) first = item;
            if (first == null || !item.state.equals(DONE)) continue;
            if (item == first || (first.seriesRef != null && first.seriesRef.equals(item.seriesRef))) playable.add(item);
        }
        return playable;
    }

    private static String name(Item item) { return item.seriesTitle == null ? item.title : item.seriesTitle; }

    synchronized Item find(String key) {
        for (Item item : items) if (item.key.equals(key)) return item;
        return null;
    }

    synchronized boolean isWifiOnly() { return wifiOnly; }

    synchronized void setWifiOnly(boolean value) { wifiOnly = value; changed(true); }

    synchronized boolean isSignedIn() { return account != null; }

    /** Someone else's downloads stay on the phone, unseen, until they sign in again. */
    synchronized void setAccount(String id, String name) {
        if (java.util.Objects.equals(account, id) && accountName.equals(name)) return;
        account = id;
        accountName = name;
        changed(true);
    }

    File file(Item item) { return new File(folder, item.key + "." + item.container); }
    File partial(Item item) { return new File(folder, item.key + ".part"); }
    File poster(Item item) { return item.poster == null ? null : new File(folder, item.poster); }
    long freeBytes() { return folder.getUsableSpace(); }

    /**
     * Adds what the server agreed to send. A title that is already here gets the new link
     * and continues, unless another quality was chosen.
     */
    synchronized void start(String server, JSONObject request) throws JSONException, IOException {
        String owner = request.getString("account");
        String quality = request.getString("quality");
        String picture = savePoster(request.isNull("poster") ? null : request.optString("poster"));
        JSONArray added = request.getJSONArray("items");
        for (int i = 0; i < added.length(); i++) {
            JSONObject value = added.getJSONObject(i);
            String url = value.getString("url");
            String container = value.getString("container");
            // The page can only name files of its own server, and never a path on this phone.
            if (!LINK.matcher(url).matches() || !CONTAINER.matcher(container).matches()) continue;
            Item item = null;
            for (Item known : items) {
                if (known.account.equals(owner) && known.itemRef.equals(value.getString("itemRef"))) item = known;
            }
            if (item != null && item.state.equals(DONE)) continue;
            if (item == null) {
                item = new Item();
                item.key = UUID.randomUUID().toString();
                item.account = owner;
                item.itemRef = value.getString("itemRef");
                item.addedAtMs = System.currentTimeMillis();
                item.positionMs = value.optLong("positionMs");
                item.played = value.optBoolean("played");
                items.add(item);
            } else if (!quality.equals(item.quality) || item.state.equals(REMOVED)) {
                delete(partial(item));
                item.etag = null;
                item.bytes = 0;
            }
            item.server = server;
            item.url = url;
            item.container = container;
            item.quality = quality;
            item.title = value.getString("title");
            item.seriesRef = text(value, "seriesRef");
            item.seriesTitle = text(value, "seriesTitle");
            item.season = value.isNull("seasonNumber") ? -1 : value.optInt("seasonNumber", -1);
            item.episode = value.isNull("episodeNumber") ? -1 : value.optInt("episodeNumber", -1);
            item.durationMs = value.isNull("durationMs") ? 0 : value.optLong("durationMs");
            item.estimatedBytes = value.optLong("estimatedBytes");
            item.totalBytes = -1;
            item.preparing = -1;
            item.message = null;
            item.state = QUEUED;
            if (picture != null) item.poster = picture;
        }
        changed(true);
    }

    synchronized void remove(List<String> keys) {
        for (String key : keys) {
            Item item = find(key);
            if (item == null) continue;
            // The server may be keeping a prepared copy for a download that was cancelled.
            if (!item.state.equals(DONE) && !item.state.equals(REMOVED)) DownloadWorker.release(item.server, item.url);
            // An episode watched on the way and deleted at once still counts as watched.
            if (item.watchedAtMs > 0) item.state = REMOVED;
            else items.remove(item);
            delete(file(item));
            delete(partial(item));
        }
        removeUnusedPosters();
        changed(true);
    }

    synchronized void removeRefs(JSONArray itemRefs) throws JSONException {
        List<String> keys = new ArrayList<>();
        for (int i = 0; i < itemRefs.length(); i++) {
            for (Item item : visible()) if (item.itemRef.equals(itemRefs.getString(i))) keys.add(item.key);
        }
        remove(keys);
    }

    synchronized void pause(String key) {
        Item item = find(key);
        if (item == null || !item.isActive()) return;
        setState(item, PAUSED, null);
    }

    /** Continues a paused title, or tries a failed one again. */
    synchronized void resume(String key) {
        Item item = find(key);
        if (item != null && (item.state.equals(PAUSED) || item.state.equals(FAILED))) setState(item, QUEUED, null);
    }

    // ---- Watching ----

    synchronized void watched(String key, long positionMs, long durationMs) {
        Item item = find(key);
        if (item == null || positionMs < 0) return;
        if (durationMs > 0) item.durationMs = durationMs;
        boolean finished = item.durationMs > 0 && positionMs >= item.durationMs * WATCHED;
        // The server needs the real position to see that the title was finished.
        item.positionMs = positionMs;
        if (finished) item.played = true;
        item.watchedAtMs = System.currentTimeMillis();
        changed(true);
    }

    /** Where to begin: the start again for something that was watched to the end. */
    static long startPosition(Item item) {
        return item.durationMs > 0 && item.positionMs >= item.durationMs * WATCHED ? 0 : item.positionMs;
    }

    /** The server's answer. What was watched while it was on its way is kept for the next time. */
    synchronized void synced(JSONArray progress) throws JSONException {
        List<String> denied = new ArrayList<>();
        boolean forgotten = false;
        for (int i = 0; i < progress.length(); i++) {
            JSONObject value = progress.getJSONObject(i);
            for (Item item : mine()) {
                if (!item.itemRef.equals(value.getString("itemRef"))) continue;
                if (!value.optBoolean("allowed", true)) { item.watchedAtMs = 0; denied.add(item.key); continue; }
                long sent = value.isNull("sentWatchedAtMs") ? 0 : value.optLong("sentWatchedAtMs");
                if (item.watchedAtMs != sent) continue;
                item.watchedAtMs = 0;
                if (item.state.equals(REMOVED)) { items.remove(item); forgotten = true; continue; }
                if (value.optLong("updatedAtMs") > 0) {
                    item.positionMs = value.optLong("positionMs");
                    item.played = value.optBoolean("played");
                }
            }
        }
        if (forgotten) removeUnusedPosters();
        if (denied.isEmpty()) changed(true); else remove(denied);
    }

    /** The state the page knows; see downloads.ts. */
    synchronized JSONObject pageState() {
        try {
            JSONArray all = new JSONArray();
            for (Item item : mine()) {
                int percent = item.percent();
                all.put(new JSONObject()
                        .put("itemRef", item.itemRef)
                        .put("state", item.state)
                        .put("percent", percent < 0 ? JSONObject.NULL : percent)
                        .put("quality", item.quality)
                        .put("message", item.message == null ? JSONObject.NULL : item.message)
                        .put("positionMs", item.positionMs)
                        .put("durationMs", item.durationMs > 0 ? item.durationMs : JSONObject.NULL)
                        .put("watchedAtMs", item.watchedAtMs > 0 ? item.watchedAtMs : JSONObject.NULL));
            }
            return new JSONObject().put("items", all).put("freeBytes", freeBytes());
        } catch (JSONException e) { throw new IllegalStateException(e); }
    }

    // ---- For the worker ----

    /** Titles still to fetch, whoever asked for them, in the order they were asked for. */
    synchronized List<Item> waiting() {
        List<Item> waiting = new ArrayList<>();
        for (Item item : items) if (item.isActive() && !item.state.equals(EXPIRED)) waiting.add(item);
        waiting.sort(Comparator.comparingLong((Item item) -> item.addedAtMs)
                .thenComparingInt(item -> item.season).thenComparingInt(item -> item.episode));
        return waiting;
    }

    /** Whether the worker should go on: not paused, removed or given another link meanwhile. */
    synchronized boolean isWanted(Item item, String url) {
        return items.contains(item) && item.isActive() && url.equals(item.url);
    }

    synchronized void setState(Item item, String state, String message) {
        if (!items.contains(item)) return;
        if (!state.equals(item.state)) Log.i(TAG, item.key + " " + state);
        item.state = state;
        item.message = message;
        changed(true);
    }

    synchronized void preparing(Item item, int percent) {
        item.preparing = percent;
        if (item.isActive()) setState(item, PREPARING, null);
    }

    synchronized void begin(Item item, String etag, long bytes, long totalBytes) {
        item.etag = etag;
        item.bytes = bytes;
        item.totalBytes = totalBytes;
        item.preparing = -1;
        if (item.isActive()) setState(item, DOWNLOADING, null);
    }

    /** Often called, so the list is not written: the size of the partial file says the same. */
    synchronized void progress(Item item, long bytes) {
        item.bytes = bytes;
        changed(false);
    }

    synchronized boolean finish(Item item, String url) throws IOException {
        if (!isWanted(item, url)) return false;
        File target = file(item);
        delete(target);
        if (!partial(item).renameTo(target)) throw new IOException("The finished file can't be renamed");
        item.bytes = target.length();
        item.totalBytes = item.bytes;
        setState(item, DONE, null);
        return true;
    }

    // ---- Listeners ----

    /** Called on the main thread, at most a few times a second. */
    synchronized void addListener(Runnable listener) { listeners.add(listener); }
    synchronized void removeListener(Runnable listener) { listeners.remove(listener); }

    private void changed(boolean save) {
        if (save) save();
        if (announced) return;
        announced = true;
        main.postDelayed(() -> {
            List<Runnable> all;
            synchronized (this) { announced = false; all = new ArrayList<>(listeners); }
            for (Runnable listener : all) listener.run();
        }, 300);
    }

    // ---- Storage ----

    private String savePoster(String data) {
        String prefix = "data:image/jpeg;base64,";
        if (data == null || !data.startsWith(prefix)) return null;
        String name = UUID.randomUUID() + ".jpg";
        try (FileOutputStream out = new FileOutputStream(new File(folder, name))) {
            out.write(Base64.decode(data.substring(prefix.length()), Base64.DEFAULT));
            return name;
        } catch (IOException | IllegalArgumentException e) {
            Log.w(TAG, "Artwork could not be saved", e);
            return null;
        }
    }

    private void removeUnusedPosters() {
        File[] files = folder.listFiles((dir, name) -> name.endsWith(".jpg"));
        if (files == null) return;
        for (File file : files) {
            boolean used = false;
            for (Item item : items) used |= !item.state.equals(REMOVED) && file.getName().equals(item.poster);
            if (!used) delete(file);
        }
    }

    private static void delete(File file) {
        if (file.exists() && !file.delete()) Log.w(TAG, "Could not delete " + file.getName());
    }

    private static String text(JSONObject value, String name) {
        return value.isNull(name) ? null : value.optString(name);
    }

    private void load() {
        try {
            JSONObject saved = new JSONObject(new String(list.readFully(), StandardCharsets.UTF_8));
            account = text(saved, "account");
            accountName = saved.optString("accountName");
            wifiOnly = saved.optBoolean("wifiOnly", true);
            JSONArray all = saved.getJSONArray("items");
            for (int i = 0; i < all.length(); i++) items.add(read(all.getJSONObject(i)));
        } catch (FileNotFoundException ignored) {
            // Nothing was downloaded yet.
        } catch (IOException | JSONException e) {
            Log.e(TAG, "The list of downloads can't be read", e);
        }
        for (Item item : items) {
            if (item.state.equals(DONE)) {
                if (!file(item).isFile()) { item.state = FAILED; item.message = "The file is missing. Download it again."; }
            } else if (!item.state.equals(REMOVED)) {
                item.bytes = partial(item).length();
                // Whatever was running ended with the app.
                if (item.state.equals(DOWNLOADING) || item.state.equals(PREPARING)) item.state = QUEUED;
                // The server was away when this one stopped. Nobody chose that, so try again.
                if (item.state.equals(PAUSED) && item.message != null) { item.state = QUEUED; item.message = null; }
            }
        }
        removeUnusedPosters();
    }

    private static Item read(JSONObject value) throws JSONException {
        Item item = new Item();
        item.key = value.getString("key");
        item.account = value.getString("account");
        item.itemRef = value.getString("itemRef");
        item.server = value.getString("server");
        item.url = value.getString("url");
        item.title = value.getString("title");
        item.container = value.getString("container");
        item.quality = value.getString("quality");
        item.state = value.getString("state");
        item.seriesRef = text(value, "seriesRef");
        item.seriesTitle = text(value, "seriesTitle");
        item.message = text(value, "message");
        item.etag = text(value, "etag");
        item.poster = text(value, "poster");
        item.season = value.optInt("season", -1);
        item.episode = value.optInt("episode", -1);
        item.durationMs = value.optLong("durationMs");
        item.estimatedBytes = value.optLong("estimatedBytes");
        item.totalBytes = value.optLong("totalBytes", -1);
        item.bytes = value.optLong("bytes");
        item.positionMs = value.optLong("positionMs");
        item.addedAtMs = value.optLong("addedAtMs");
        item.watchedAtMs = value.optLong("watchedAtMs");
        item.played = value.optBoolean("played");
        return item;
    }

    private void save() {
        FileOutputStream out = null;
        try {
            JSONArray all = new JSONArray();
            for (Item item : items) {
                // A null leaves the name out.
                all.put(new JSONObject().put("key", item.key).put("account", item.account).put("itemRef", item.itemRef)
                        .put("server", item.server).put("url", item.url).put("title", item.title)
                        .put("container", item.container).put("quality", item.quality).put("state", item.state)
                        .put("seriesRef", item.seriesRef).put("seriesTitle", item.seriesTitle)
                        .put("message", item.message).put("etag", item.etag).put("poster", item.poster)
                        .put("season", item.season).put("episode", item.episode).put("durationMs", item.durationMs)
                        .put("estimatedBytes", item.estimatedBytes).put("totalBytes", item.totalBytes)
                        .put("bytes", item.bytes).put("positionMs", item.positionMs).put("addedAtMs", item.addedAtMs)
                        .put("watchedAtMs", item.watchedAtMs).put("played", item.played));
            }
            JSONObject saved = new JSONObject().put("account", account).put("accountName", accountName)
                    .put("wifiOnly", wifiOnly).put("items", all);
            out = list.startWrite();
            out.write(saved.toString().getBytes(StandardCharsets.UTF_8));
            list.finishWrite(out);
        } catch (IOException | JSONException e) {
            if (out != null) list.failWrite(out);
            Log.e(TAG, "The list of downloads can't be saved", e);
        }
    }
}
