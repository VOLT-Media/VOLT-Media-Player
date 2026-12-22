package app.volt.media;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Color;
import android.os.Bundle;
import android.text.TextUtils;
import android.text.format.Formatter;
import android.util.LruCache;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.ProgressBar;
import android.widget.Switch;
import android.widget.TextView;
import java.io.File;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Locale;

/** The titles on this phone. It needs neither the server nor a connection. */
public final class DownloadsActivity extends Activity {
    private static final int TITLE = 0xFFFFFFFF, DETAIL = 0xFFB8BCC8, WARNING = 0xFFFFB4A9, BACKGROUND = 0xFF101218;

    private Downloads downloads;
    private final Rows rows = new Rows();
    private final LruCache<String, Bitmap> posters = new LruCache<>(40);
    private final Runnable changed = this::show;
    private TextView storage;
    private TextView empty;
    private Switch wifiOnly;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        downloads = Downloads.get(this);
        LinearLayout page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        page.setFitsSystemWindows(true);
        page.setBackgroundColor(BACKGROUND);
        setContentView(page);

        LinearLayout bar = new LinearLayout(this);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(dp(4), dp(8), dp(16), dp(4));
        ImageButton back = icon(R.drawable.ic_back, "Back");
        back.setOnClickListener(view -> finish());
        bar.addView(back, new LinearLayout.LayoutParams(dp(48), dp(48)));
        TextView heading = text(24, TITLE);
        heading.setText("Downloads");
        if (android.os.Build.VERSION.SDK_INT >= 28) heading.setAccessibilityHeading(true);
        bar.addView(heading, new LinearLayout.LayoutParams(0, -2, 1));
        page.addView(bar);

        storage = text(14, DETAIL);
        storage.setPadding(dp(16), 0, dp(16), dp(4));
        page.addView(storage);
        wifiOnly = new Switch(this);
        wifiOnly.setText("Download over Wi-Fi only");
        wifiOnly.setTextSize(16);
        wifiOnly.setMinHeight(dp(48));
        wifiOnly.setPadding(dp(16), 0, dp(16), 0);
        wifiOnly.setChecked(downloads.isWifiOnly());
        wifiOnly.setOnCheckedChangeListener((view, checked) -> {
            downloads.setWifiOnly(checked);
            DownloadHost.restart(this);
        });
        page.addView(wifiOnly);

        ListView list = new ListView(this);
        list.setDivider(null);
        list.setAdapter(rows);
        list.setOnItemClickListener((parent, view, position, id) -> {
            Object row = rows.getItem(position);
            if (!(row instanceof Downloads.Item)) return;
            Downloads.Item item = (Downloads.Item) row;
            if (item.state.equals(Downloads.DONE)) play(item, false); else menu(item);
        });
        page.addView(list, new LinearLayout.LayoutParams(-1, 0, 1));
        empty = text(16, DETAIL);
        empty.setGravity(Gravity.CENTER);
        empty.setPadding(dp(32), dp(32), dp(32), dp(32));
        page.addView(empty, new LinearLayout.LayoutParams(-1, 0, 1));
        list.setEmptyView(empty);
    }

    @Override protected void onStart() {
        super.onStart();
        downloads.addListener(changed);
        show();
        // Anything left over from the last time goes on while the app is open.
        DownloadHost.run(this);
    }

    @Override protected void onStop() {
        downloads.removeListener(changed);
        super.onStop();
    }

    private void show() {
        List<Downloads.Item> items = downloads.visible();
        long used = 0;
        for (Downloads.Item item : items) used += item.bytes;
        storage.setText(size(used) + " used, " + size(downloads.freeBytes()) + " free");
        empty.setText(downloads.isSignedIn()
                ? "Nothing here yet. Open a film or a season in Volt and choose Download to watch it without a connection."
                : "Connect to your server and sign in to see your downloads.");
        rows.show(items);
    }

    private void play(Downloads.Item item, boolean fromStart) {
        startActivity(new Intent(this, OfflinePlayerActivity.class)
                .putExtra(OfflinePlayerActivity.KEY, item.key).putExtra(OfflinePlayerActivity.FROM_START, fromStart));
    }

    private void menu(Downloads.Item item) {
        List<String> names = new ArrayList<>();
        List<Runnable> actions = new ArrayList<>();
        if (item.state.equals(Downloads.DONE)) {
            names.add(Downloads.startPosition(item) > 0 ? "Continue watching" : "Play");
            actions.add(() -> play(item, false));
            if (Downloads.startPosition(item) > 0) {
                names.add("Play from the beginning");
                actions.add(() -> play(item, true));
            }
        } else if (item.state.equals(Downloads.PAUSED) || item.state.equals(Downloads.FAILED)) {
            names.add(item.state.equals(Downloads.PAUSED) ? "Resume" : "Try again");
            actions.add(() -> { downloads.resume(item.key); DownloadHost.run(this); });
        } else {
            names.add("Pause");
            actions.add(() -> downloads.pause(item.key));
        }
        names.add(item.state.equals(Downloads.DONE) ? "Delete" : "Cancel download");
        actions.add(() -> delete(item.title, Collections.singletonList(item)));
        new AlertDialog.Builder(this).setTitle(item.title)
                .setItems(names.toArray(new String[0]), (dialog, which) -> actions.get(which).run()).show();
    }

    private void delete(String name, List<Downloads.Item> items) {
        List<String> keys = new ArrayList<>();
        for (Downloads.Item item : items) keys.add(item.key);
        new AlertDialog.Builder(this)
                .setMessage(items.size() == 1 ? "Delete " + name + " from this device?"
                        : "Delete " + items.size() + " episodes of " + name + " from this device?")
                .setNegativeButton("Keep", null)
                .setPositiveButton("Delete", (dialog, which) -> downloads.remove(keys)).show();
    }

    private String detail(Downloads.Item item) {
        if (!item.state.equals(Downloads.DONE)) return DownloadHost.describe(item);
        long left = item.durationMs - Downloads.startPosition(item);
        String time = item.durationMs <= 0 ? "" : item.played && Downloads.startPosition(item) == 0 ? "Watched, "
                : Downloads.startPosition(item) > 0 ? length(left) + " left, " : length(left) + ", ";
        return time + size(item.bytes);
    }

    private static String length(long ms) {
        long minutes = Math.max(1, Math.round(ms / 60_000.0));
        return minutes < 60 ? minutes + " min" : String.format(Locale.getDefault(), "%d h %d min", minutes / 60, minutes % 60);
    }

    private String size(long bytes) { return Formatter.formatShortFileSize(this, bytes); }
    private int dp(int value) { return Math.round(value * getResources().getDisplayMetrics().density); }

    private TextView text(int size, int color) {
        TextView text = new TextView(this);
        text.setTextSize(size);
        text.setTextColor(color);
        return text;
    }

    private ImageButton icon(int picture, String name) {
        ImageButton button = new ImageButton(this);
        button.setImageResource(picture);
        button.setBackgroundResource(borderless(this));
        button.setContentDescription(name);
        return button;
    }

    static int borderless(Context context) {
        android.util.TypedValue value = new android.util.TypedValue();
        context.getTheme().resolveAttribute(android.R.attr.selectableItemBackgroundBorderless, value, true);
        return value.resourceId;
    }

    private Bitmap poster(Downloads.Item item) {
        File file = downloads.poster(item);
        if (file == null) return null;
        Bitmap known = posters.get(file.getName());
        if (known != null) return known;
        Bitmap picture = BitmapFactory.decodeFile(file.getPath());
        if (picture != null) posters.put(file.getName(), picture);
        return picture;
    }

    /** A show, followed by its episodes. */
    private static final class Show {
        final List<Downloads.Item> episodes = new ArrayList<>();
        String name() { return episodes.get(0).seriesTitle; }
    }

    private static final class Row {
        ImageView poster;
        TextView title, detail;
        ProgressBar progress;
        ImageButton more;
    }

    private final class Rows extends BaseAdapter {
        private final List<Object> rows = new ArrayList<>();

        void show(List<Downloads.Item> items) {
            rows.clear();
            Show show = null;
            String last = null;
            for (Downloads.Item item : items) {
                if (item.seriesTitle == null) { rows.add(item); last = null; continue; }
                String series = item.seriesRef == null ? item.seriesTitle : item.seriesRef;
                if (!series.equals(last)) rows.add(show = new Show());
                last = series;
                show.episodes.add(item);
                rows.add(item);
            }
            notifyDataSetChanged();
        }

        @Override public int getCount() { return rows.size(); }
        @Override public Object getItem(int position) { return rows.get(position); }
        @Override public long getItemId(int position) { return position; }
        @Override public boolean areAllItemsEnabled() { return false; }
        @Override public boolean isEnabled(int position) { return rows.get(position) instanceof Downloads.Item; }

        @Override public View getView(int position, View old, ViewGroup parent) {
            View view = old == null ? create() : old;
            Row row = (Row) view.getTag();
            Object value = rows.get(position);
            if (value instanceof Show) {
                Show show = (Show) value;
                row.poster.setVisibility(View.VISIBLE);
                row.poster.setImageBitmap(poster(show.episodes.get(show.episodes.size() - 1)));
                row.title.setText(show.name());
                row.title.setTextSize(20);
                long bytes = 0;
                for (Downloads.Item item : show.episodes) bytes += item.bytes;
                row.detail.setText((show.episodes.size() == 1 ? "1 episode, " : show.episodes.size() + " episodes, ") + size(bytes));
                row.detail.setTextColor(DETAIL);
                row.progress.setVisibility(View.GONE);
                row.more.setImageResource(R.drawable.ic_delete);
                row.more.setContentDescription("Delete " + show.name());
                row.more.setOnClickListener(button -> delete(show.name(), show.episodes));
                return view;
            }
            Downloads.Item item = (Downloads.Item) value;
            boolean episode = item.seriesTitle != null;
            row.poster.setVisibility(episode ? View.GONE : View.VISIBLE);
            if (!episode) row.poster.setImageBitmap(poster(item));
            row.title.setTextSize(episode ? 16 : 18);
            row.title.setText(item.title);
            String place = item.subtitle();
            row.detail.setText(place.isEmpty() ? detail(item) : place + "\n" + detail(item));
            row.detail.setTextColor(item.state.equals(Downloads.FAILED) ? WARNING : DETAIL);
            boolean done = item.state.equals(Downloads.DONE);
            int percent = done ? item.durationMs <= 0 ? 0 : (int) (Downloads.startPosition(item) * 100 / item.durationMs)
                    : item.state.equals(Downloads.PREPARING) ? item.preparing : item.percent();
            row.progress.setVisibility(percent > 0 && !item.state.equals(Downloads.FAILED) ? View.VISIBLE : View.GONE);
            row.progress.setProgress(Math.max(0, percent));
            row.more.setImageResource(R.drawable.ic_more);
            row.more.setContentDescription("More for " + item.title);
            row.more.setOnClickListener(button -> menu(item));
            return view;
        }

        private View create() {
            Row row = new Row();
            LinearLayout line = new LinearLayout(DownloadsActivity.this);
            line.setGravity(Gravity.CENTER_VERTICAL);
            line.setPadding(dp(16), dp(8), dp(4), dp(8));
            line.setMinimumHeight(dp(64));
            // A focusable button inside would otherwise take the tap away from the row.
            line.setDescendantFocusability(ViewGroup.FOCUS_BLOCK_DESCENDANTS);
            row.poster = new ImageView(DownloadsActivity.this);
            row.poster.setScaleType(ImageView.ScaleType.CENTER_CROP);
            row.poster.setBackgroundColor(Color.DKGRAY);
            LinearLayout.LayoutParams picture = new LinearLayout.LayoutParams(dp(56), dp(84));
            picture.setMarginEnd(dp(16));
            line.addView(row.poster, picture);
            LinearLayout words = new LinearLayout(DownloadsActivity.this);
            words.setOrientation(LinearLayout.VERTICAL);
            row.title = text(16, TITLE);
            row.title.setMaxLines(2);
            row.title.setEllipsize(TextUtils.TruncateAt.END);
            words.addView(row.title);
            row.detail = text(14, DETAIL);
            words.addView(row.detail);
            row.progress = new ProgressBar(DownloadsActivity.this, null, android.R.attr.progressBarStyleHorizontal);
            words.addView(row.progress, new LinearLayout.LayoutParams(-1, dp(12)));
            line.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
            row.more = icon(R.drawable.ic_more, "More");
            line.addView(row.more, new LinearLayout.LayoutParams(dp(48), dp(48)));
            line.setTag(row);
            return line;
        }
    }

    /** Offered wherever the server can't be reached, if there is something to watch. */
    static Button button(Activity activity) {
        if (Downloads.get(activity).visible().isEmpty()) return null;
        Button button = new Button(activity);
        button.setText("Watch downloads");
        button.setOnClickListener(view -> activity.startActivity(new Intent(activity, DownloadsActivity.class)));
        return button;
    }
}
