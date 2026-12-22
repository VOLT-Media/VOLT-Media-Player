package app.volt.media;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.webkit.WebView;
import android.widget.Button;

/** What the shared code needs from the phone app's downloads. The TV app has none. */
final class OfflineTitles {
    private OfflineTitles() { }

    /** Lets the page use them. {@code server} is where it comes from. The result is what to run when it closes. */
    static Runnable attach(Activity activity, WebView web, String server) {
        DownloadsBridge bridge = new DownloadsBridge(activity, web, server);
        web.addJavascriptInterface(bridge, DownloadsBridge.JS_NAME);
        return bridge::close;
    }

    /** Downloads that Android ended while the app was away go on. */
    static void resume(Context context) { DownloadHost.run(context); }

    /** Offered wherever the server can't be reached. Null if there is nothing to watch. */
    static Button button(Activity activity) {
        if (Downloads.get(activity).visible().isEmpty()) return null;
        Button button = new Button(activity);
        button.setText("Watch downloads");
        button.setOnClickListener(view -> activity.startActivity(new Intent(activity, DownloadsActivity.class)));
        return button;
    }
}
