package app.volt.media;

import android.app.Activity;
import android.content.Context;
import android.webkit.WebView;
import android.widget.Button;

/** The TV app keeps nothing on the device; see the phone app's class of this name. */
final class OfflineTitles {
    private OfflineTitles() { }

    static Runnable attach(Activity activity, WebView web, String server) { return () -> { }; }
    static void resume(Context context) { }
    static Button button(Activity activity) { return null; }
}
