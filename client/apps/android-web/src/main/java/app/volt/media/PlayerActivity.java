package app.volt.media;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Typeface;
import android.net.Uri;
import android.net.http.SslError;
import android.os.Build;
import android.os.Bundle;
import android.text.InputType;
import android.util.Log;
import android.view.Gravity;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.inputmethod.InputMethodManager;
import android.webkit.CookieManager;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.SslErrorHandler;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;
import java.net.URI;
import java.util.Locale;

public final class PlayerActivity extends Activity {
    private FrameLayout root;
    private WebView player;
    private NativeVideo nativeVideo;
    private Alerts alerts;
    /** The page of a pressed alert, until the player opens it. */
    private String requestedLink;
    private View video;
    private WebChromeClient.CustomViewCallback videoCallback;
    private Bitmap televisionPoster;
    private ValueCallback<Uri[]> fileCallback;
    private boolean phoneFullscreen;
    private Runnable detachDownloads;
    private Button downloadsButton;
    private final Runnable offerDownloads = this::offerDownloads;
    private URI server;

    private static final int CHOOSE_FILE = 1;
    /** Away from home an address can take minutes to fail, so don't wait for that. */
    private static final long SLOW_SERVER_MS = 4_000;
    private static PlayerActivity open;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        open = this;
        root = new FrameLayout(this);
        root.setFitsSystemWindows(true);
        root.setBackgroundColor(getColor(R.color.ink));
        setContentView(root);
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::handleBack);
        }
        // Android restores the last intent with the app, long after the alert was pressed.
        if (state == null) requestedLink = Alerts.checkedLink(getIntent().getStringExtra(Alerts.LINK));
        String saved = getPreferences(MODE_PRIVATE).getString("server", "");
        try {
            openServer(parseServer(saved));
        } catch (IllegalArgumentException e) {
            showSetup(saved, "");
        }
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        String link = Alerts.checkedLink(intent.getStringExtra(Alerts.LINK));
        if (link == null) return;
        if (player == null) { requestedLink = link; return; }
        String path = org.json.JSONObject.quote(link);
        // The page moves there by itself when it can, without loading again.
        player.evaluateJavascript("window.__voltOpenAlert ? window.__voltOpenAlert(" + path + ") : location.assign(" + path + ")", null);
    }

    @Override public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        if (request == Alerts.REQUEST_PERMISSION && alerts != null) alerts.finishEnabling();
    }

    static URI parseServer(String input) {
        String value = input.trim();
        if (value.isEmpty() || value.contains("\\")) throw new IllegalArgumentException();
        URI address = URI.create(value.contains("://") ? value : defaultScheme(value) + "://" + value);
        if (address.getScheme() == null) throw new IllegalArgumentException();
        String scheme = address.getScheme().toLowerCase(Locale.ROOT);
        if ((!scheme.equals("http") && !scheme.equals("https")) || address.getHost() == null
                // Passwords and session tokens must never cross the internet unencrypted.
                || (scheme.equals("http") && !isHomeNetworkHost(address.getHost()))
                || address.getRawUserInfo() != null || address.getRawQuery() != null
                || address.getRawFragment() != null || address.getPort() > 65535
                || address.getPort() == 0 || address.getRawAuthority().endsWith(":")) {
            throw new IllegalArgumentException();
        }
        String path = address.getRawPath();
        if (!(path.isEmpty() || path.equals("/") || path.equals("/player") || path.equals("/player/"))) {
            throw new IllegalArgumentException();
        }
        return URI.create(scheme + "://" + address.getRawAuthority() + "/player/");
    }

    /** A bare address uses HTTP only on the home network, otherwise HTTPS. */
    private static String defaultScheme(String value) {
        try {
            String host = URI.create("http://" + value).getHost();
            return host != null && isHomeNetworkHost(host) ? "http" : "https";
        } catch (IllegalArgumentException e) {
            return "https";
        }
    }

    /**
     * This device, a private, link-local or VPN-overlay IP address, or a home-network
     * name (no dots, or .local, .lan, .home.arpa, .internal).
     */
    static boolean isHomeNetworkHost(String rawHost) {
        String host = rawHost.toLowerCase(Locale.ROOT);
        if (host.startsWith("[") && host.endsWith("]")) host = host.substring(1, host.length() - 1);
        while (host.endsWith(".")) host = host.substring(0, host.length() - 1);
        if (host.equals("localhost") || host.endsWith(".localhost")) return true;
        if (host.contains(":")) {
            return host.equals("::1") || host.startsWith("fe80:") || host.startsWith("fc") || host.startsWith("fd");
        }
        String[] parts = host.split("\\.", -1);
        if (parts.length == 4 && host.matches("[0-9.]+")) {
            int[] octets = new int[4];
            for (int i = 0; i < 4; i++) {
                if (parts[i].isEmpty() || parts[i].length() > 3) return false;
                octets[i] = Integer.parseInt(parts[i]);
                if (octets[i] > 255) return false;
            }
            int a = octets[0], b = octets[1];
            return a == 127 || a == 10 || (a == 172 && b >= 16 && b <= 31) || (a == 192 && b == 168)
                    || (a == 169 && b == 254) || (a == 100 && b >= 64 && b <= 127);
        }
        if (!host.contains(".")) return true;
        for (String suffix : new String[] {".local", ".lan", ".home.arpa", ".internal"}) {
            if (host.endsWith(suffix)) return true;
        }
        return false;
    }

    private void showSetup(String saved, String message) {
        closePlayer();
        updateTelevisionWindow();
        root.removeAllViews();
        root.setBackgroundColor(getColor(R.color.ink));
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        int pad = Look.dp(this, 24);
        form.setPadding(pad, pad, pad, pad);
        form.setClipToPadding(false);
        int width = Math.min(getResources().getDisplayMetrics().widthPixels, pad * 25);
        root.addView(form, new FrameLayout.LayoutParams(width, -2, Gravity.CENTER));
        TextView heading = new TextView(this);
        heading.setText("Connect to Volt");
        Look.title(heading, 24);
        if (Build.VERSION.SDK_INT >= 28) heading.setAccessibilityHeading(true);
        form.addView(heading);
        TextView label = new TextView(this);
        label.setText("Volt server address");
        label.setTextSize(13);
        label.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        label.setTextColor(getColor(R.color.fog));
        label.setPadding(0, pad, 0, Look.dp(this, 8));
        form.addView(label);
        EditText address = new EditText(this);
        address.setId(View.generateViewId());
        label.setLabelFor(address.getId());
        Look.field(address);
        address.setSingleLine();
        address.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        address.setHint("https://volt.example.com");
        address.setText(saved);
        form.addView(address);
        TextView error = new TextView(this);
        error.setText(message);
        error.setTextColor(getColor(R.color.amber));
        error.setPadding(0, Look.dp(this, 12), 0, 0);
        error.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        error.setVisibility(message.isEmpty() ? View.GONE : View.VISIBLE);
        form.addView(error);
        // A button leaves room for its focus ring, so it starts that much further to the left.
        LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(-2, -2);
        place.setMargins(-Look.dp(this, Look.RING_DP), Look.dp(this, 14), 0, 0);
        Button connect = Look.button(this, "Connect", true);
        form.addView(connect, place);
        connect.setOnClickListener(v -> {
            try {
                URI selected = parseServer(address.getText().toString());
                getPreferences(MODE_PRIVATE).edit().putString("server", selected.toString()).apply();
                openServer(selected);
            } catch (IllegalArgumentException e) {
                error.setText("Enter the server address, including its port if needed. Servers outside your home network need https://.");
                error.setVisibility(View.VISIBLE);
            }
        });
        Button watch = OfflineTitles.button(this);
        if (watch != null) {
            LinearLayout.LayoutParams below = new LinearLayout.LayoutParams(-2, -2);
            below.setMargins(-Look.dp(this, Look.RING_DP), 0, 0, 0);
            form.addView(watch, below);
        }
        address.setOnEditorActionListener((v, action, event) -> { connect.performClick(); return true; });
        if (saved.isEmpty()) address.requestFocus(); else connect.requestFocus();
    }

    private void openServer(URI selected) {
        View focused = getCurrentFocus();
        if (focused != null) {
            getSystemService(InputMethodManager.class).hideSoftInputFromWindow(focused.getWindowToken(), 0);
        }
        server = selected;
        root.removeAllViews();
        player = new WebView(this);
        WebSettings settings = player.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setUseWideViewPort(true);
        settings.setLoadWithOverviewMode(true);
        // Playback starts after the shared player asynchronously prepares its stream.
        settings.setMediaPlaybackRequiresUserGesture(false);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        CookieManager.getInstance().setAcceptThirdPartyCookies(player, false);
        if (isTelevision()) settings.setUserAgentString(settings.getUserAgentString() + " Android TV");
        player.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                try {
                    URI target = URI.create(request.getUrl().toString());
                    boolean webUrl = "https".equalsIgnoreCase(target.getScheme())
                            || "http".equalsIgnoreCase(target.getScheme());
                    if (!request.isForMainFrame()) {
                        return !webUrl;
                    }
                    if (!webUrl || target.getHost() == null || target.getRawUserInfo() != null) {
                        return true;
                    }
                    if (server.getScheme().equalsIgnoreCase(target.getScheme())
                            && server.getHost().equalsIgnoreCase(target.getHost()) && port(server) == port(target)) {
                        return false;
                    }
                    if (request.hasGesture() && !request.isRedirect()) {
                        Intent browser = new Intent(Intent.ACTION_VIEW, request.getUrl());
                        browser.addCategory(Intent.CATEGORY_BROWSABLE);
                        try {
                            startActivity(browser);
                        } catch (ActivityNotFoundException | SecurityException e) {
                            Toast.makeText(PlayerActivity.this, "No app can open this link.", Toast.LENGTH_LONG).show();
                        }
                    }
                    return true;
                } catch (IllegalArgumentException e) { return true; }
            }
            @Override public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
                if (request.isForMainFrame()) view.post(() -> {
                    if (player == view) showSetup(server.toString(), error.getDescription().toString());
                });
            }
            @Override public void onPageStarted(WebView view, String url, Bitmap favicon) {
                // A reload replaces the page without telling its player to stop.
                if (player == view && nativeVideo != null) nativeVideo.pageStarted();
            }
            // Android can end the app at any moment, not only after onPause.
            @Override public void onPageFinished(WebView view, String url) { saveSignIn(); }
            @Override public void onPageCommitVisible(WebView view, String url) { if (player == view) withdrawDownloads(); }
            @Override public void doUpdateVisitedHistory(WebView view, String url, boolean isReload) { saveSignIn(); }
            @Override public void onReceivedSslError(WebView view, SslErrorHandler handler, SslError error) {
                handler.cancel();
                // A refused certificate otherwise leaves a blank page with no way to recover.
                if (isServerPage(error.getUrl())) view.post(() -> {
                    if (player == view) showSetup(server.toString(),
                            "This server's security certificate isn't trusted by this device.");
                });
            }
            @Override public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
                // Low-memory TVs reclaim the page's process. Unhandled, that ends the whole app.
                view.post(() -> {
                    if (player == view) showSetup(server.toString(), "The player ran out of memory and closed. Choose Connect to reopen it.");
                });
                return true;
            }
        });
        nativeVideo = new NativeVideo(this, root, player, new NativeVideo.Host() {
            @Override public boolean isServerPage(String url) { return PlayerActivity.this.isServerPage(url); }
            @Override public void setFullscreen(boolean active) { setPhoneFullscreen(active); }
        }, isTelevision());
        player.addJavascriptInterface(nativeVideo, NativeVideo.JS_NAME);
        detachDownloads = OfflineTitles.attach(this, player, server.getScheme() + "://" + server.getRawAuthority());
        root.postDelayed(offerDownloads, SLOW_SERVER_MS);
        if (!isTelevision()) {
            WebView page = player;
            alerts = new Alerts(this, this::isServerPage, state -> page.evaluateJavascript(
                    "window.__voltAlertsChanged && window.__voltAlertsChanged('" + state + "')", null));
            alerts.serverOpened();
            player.addJavascriptInterface(alerts, Alerts.JS_NAME);
        }
        player.setWebChromeClient(new WebChromeClient() {
            @Override public boolean onConsoleMessage(android.webkit.ConsoleMessage message) {
                Log.d("VoltWeb", message.messageLevel() + " " + message.message());
                return true;
            }
            @Override public Bitmap getDefaultVideoPoster() {
                if (!isTelevision()) return super.getDefaultVideoPoster();
                if (televisionPoster == null) {
                    // Cover the video surface until its first frame without Android's stock play graphic.
                    televisionPoster = Bitmap.createBitmap(2, 2, Bitmap.Config.RGB_565);
                    televisionPoster.eraseColor(Color.BLACK);
                }
                return televisionPoster;
            }

            @Override public void onShowCustomView(View view, CustomViewCallback callback) {
                if (video != null) { callback.onCustomViewHidden(); return; }
                video = view;
                videoCallback = callback;
                root.addView(video, new FrameLayout.LayoutParams(-1, -1));
                if (!isTelevision()) {
                    video.setSystemUiVisibility(View.SYSTEM_UI_FLAG_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
                }
                video.requestFocus();
            }
            @Override public void onHideCustomView() { hideVideo(); }

            @Override public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> callback,
                    FileChooserParams params) {
                finishFileChoice(null);
                fileCallback = callback;
                try {
                    startActivityForResult(params.createIntent(), CHOOSE_FILE);
                } catch (ActivityNotFoundException | SecurityException e) {
                    finishFileChoice(null);
                    Toast.makeText(PlayerActivity.this, "No app can choose a file.", Toast.LENGTH_LONG).show();
                }
                return true;
            }
        });
        root.addView(player);
        updateTelevisionWindow();
        player.requestFocus();
        player.loadUrl(requestedLink == null ? server.toString() : server.resolve(requestedLink).toString());
        requestedLink = null;
    }

    private void offerDownloads() {
        if (player == null || downloadsButton != null) return;
        downloadsButton = OfflineTitles.button(this);
        if (downloadsButton == null) return;
        FrameLayout.LayoutParams place = new FrameLayout.LayoutParams(-2, -2, Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        place.bottomMargin = (int) (48 * getResources().getDisplayMetrics().density);
        root.addView(downloadsButton, place);
    }

    private void withdrawDownloads() {
        root.removeCallbacks(offerDownloads);
        if (downloadsButton != null) root.removeView(downloadsButton);
        downloadsButton = null;
    }

    /** A downloaded title is about to play, and the page would not notice that its video ended. */
    static void stopVideo() {
        if (open == null || open.nativeVideo == null || !open.nativeVideo.playsInBackground()) return;
        open.nativeVideo.pageStarted();
        open.player.reload();
    }

    /** WebView opens no further file pickers until the last one has an answer. */
    private void finishFileChoice(Uri[] files) {
        if (fileCallback == null) return;
        fileCallback.onReceiveValue(files);
        fileCallback = null;
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == CHOOSE_FILE) finishFileChoice(WebChromeClient.FileChooserParams.parseResult(result, data));
    }

    private boolean isServerPage(String url) {
        try {
            URI target = URI.create(url);
            return server.getScheme().equalsIgnoreCase(target.getScheme())
                    && server.getHost().equalsIgnoreCase(target.getHost()) && port(server) == port(target);
        } catch (IllegalArgumentException e) { return false; }
    }

    private static int port(URI uri) {
        if (uri.getPort() != -1) return uri.getPort();
        return "https".equalsIgnoreCase(uri.getScheme()) ? 443 : 80;
    }

    private void hideVideo() {
        if (video == null) return;
        root.removeView(video);
        video = null;
        if (!isTelevision()) root.setSystemUiVisibility(View.SYSTEM_UI_FLAG_VISIBLE);
        videoCallback.onCustomViewHidden();
        videoCallback = null;
        player.requestFocus();
    }

    /**
     * Native video sits beneath the page, so fullscreen hides the system bars around both
     * instead of moving the page's element into its own view.
     */
    private void setPhoneFullscreen(boolean active) {
        if (isTelevision() || phoneFullscreen == active) return;
        phoneFullscreen = active;
        setRequestedOrientation(active ? ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                : ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED);
        applyPhoneFullscreen();
    }

    private void applyPhoneFullscreen() {
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController controller = getWindow().getInsetsController();
            if (controller == null) return;
            controller.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            if (phoneFullscreen) controller.hide(WindowInsets.Type.systemBars());
            else controller.show(WindowInsets.Type.systemBars());
        } else {
            getWindow().getDecorView().setSystemUiVisibility(phoneFullscreen
                    ? View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    : View.SYSTEM_UI_FLAG_VISIBLE);
        }
    }

    private void closePlayer() {
        finishFileChoice(null);
        hideVideo();
        setPhoneFullscreen(false);
        withdrawDownloads();
        if (detachDownloads != null) { detachDownloads.run(); detachDownloads = null; }
        if (nativeVideo != null) { nativeVideo.close(); nativeVideo = null; }
        if (player != null) {
            root.removeView(player);
            player.destroy();
            player = null;
        }
    }

    private void playerMenu() {
        new AlertDialog.Builder(this).setItems(new String[]{"Continue watching", "Change server", "Exit Volt"},
                (dialog, item) -> {
                    if (item == 1) showSetup(server.toString(), "");
                    if (item == 2) finish();
                }).show();
    }

    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        String direction;
        switch (event.getKeyCode()) {
            case KeyEvent.KEYCODE_DPAD_UP: direction = "ArrowUp"; break;
            case KeyEvent.KEYCODE_DPAD_DOWN: direction = "ArrowDown"; break;
            case KeyEvent.KEYCODE_DPAD_LEFT: direction = "ArrowLeft"; break;
            case KeyEvent.KEYCODE_DPAD_RIGHT: direction = "ArrowRight"; break;
            case KeyEvent.KEYCODE_DPAD_CENTER:
            case KeyEvent.KEYCODE_ENTER:
            case KeyEvent.KEYCODE_NUMPAD_ENTER: direction = "Enter"; break;
            default: return super.dispatchKeyEvent(event);
        }
        WebView current = player;
        int action = event.getAction();
        InputDevice device = event.getDevice();
        Log.d("VoltKeys", direction + " action=" + action + " device=" + (device == null ? "none" : device.getName())
                + " webFocus=" + (current != null && current.hasFocus()) + " video=" + (video != null));
        if (current != null && video == null && !current.hasFocus()) current.requestFocus();
        // Some Bluetooth remotes (Xiaomi RC) never reach the page as DOM keys when handed
        // to WebView, so every D-pad press is delivered to the page as a DOM event.
        if ((action != KeyEvent.ACTION_DOWN && action != KeyEvent.ACTION_UP)
                || !event.hasNoModifiers() || !acceptsWebDirection(current)) {
            return super.dispatchKeyEvent(event);
        }
        if (direction.equals("Enter")) {
            String type = action == KeyEvent.ACTION_DOWN ? "keydown" : "keyup";
            current.evaluateJavascript(enterScript(type, event.getDownTime(), event.getRepeatCount() > 0),
                    useNative -> {
                        if ("true".equals(useNative) && acceptsWebDirection(current)) {
                            super.dispatchKeyEvent(new KeyEvent(event));
                        }
                    });
            return true;
        }

        // Chromium does not consistently turn remote D-pad input into DOM arrow events.
        // Dispatch a single DOM event, or replay the original for controls with native defaults.
        KeyEvent original = new KeyEvent(event);
        String type = action == KeyEvent.ACTION_DOWN ? "keydown" : "keyup";
        current.evaluateJavascript(directionScript(type, direction, event.getDownTime(),
                event.getRepeatCount() > 0), useNative -> {
            if (!"false".equals(useNative) && acceptsWebDirection(current)) {
                super.dispatchKeyEvent(original);
            }
        });
        return true;
    }

    private boolean acceptsWebDirection(WebView current) {
        return isTelevision() && current != null && current == player && video == null
                && hasWindowFocus() && current.hasFocus();
    }

    static String directionScript(String type, String key, long downTime, boolean repeat) {
        return "(() => {"
                + "const target = document.activeElement || document.body;"
                + "if (!target) return true;"
                + "const type = '" + type + "', key = '" + key + "', downTime = " + downTime + ";"
                + "const slot = Symbol.for('volt.android.directions');"
                + "const held = document[slot] || (document[slot] = new Map());"
                + "const press = held.get(key);"
                + "const samePress = !!press && press.downTime === downTime;"
                + "const horizontal = key === 'ArrowLeft' || key === 'ArrowRight';"
                + "const nativeControl = target.isContentEditable ||"
                + " target.matches('iframe, select, textarea, input[type=radio]') ||"
                + " (horizontal && target.matches('input:not([type]), input:is([type=text], [type=search],"
                + " [type=password], [type=number], [type=url], [type=email], [type=tel])')) ||"
                + " (target.matches('input[type=range]') && !target.closest('.watch-stage, .live-tv-player'));"
                + "const useNative = samePress ? press.useNative : nativeControl;"
                + "if (type === 'keydown') held.set(key, { downTime, useNative });"
                + "else if (samePress) held.delete(key);"
                + "if (useNative) return true;"
                + "target.dispatchEvent(new KeyboardEvent(type, { key, code: key,"
                + " repeat: type === 'keydown' && (" + repeat + " || samePress),"
                + " bubbles: true, cancelable: true, composed: true }));"
                + "return false;"
                + "})()";
    }

    /**
     * OK on the remote: a DOM Enter keydown/keyup pair. Controls the page did not claim
     * (preventDefault) are activated on keyup, since script Enter has no default action.
     * Text fields and selects keep the native key so the IME and pickers still open.
     */
    static String enterScript(String type, long downTime, boolean repeat) {
        return "(() => {"
                + "const target = document.activeElement || document.body;"
                + "if (target.isContentEditable || target.matches('iframe, select, textarea, input:not([type=checkbox]):not([type=radio]):not([type=range])')) return true;"
                + "const slot = Symbol.for('volt.android.enter');"
                + "const press = document[slot];"
                + "const type = '" + type + "', downTime = " + downTime + ";"
                + "if (type === 'keydown') {"
                + " const claimed = !target.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', code: 'Enter',"
                + "  repeat: " + repeat + " || (!!press && press.downTime === downTime), bubbles: true, cancelable: true, composed: true }));"
                + " if (!press || press.downTime !== downTime) document[slot] = { downTime, target, claimed };"
                + " else if (claimed) press.claimed = true;"
                + " return false; }"
                + "const claimed = !target.dispatchEvent(new KeyboardEvent('keyup', { key: 'Enter', code: 'Enter', bubbles: true, cancelable: true, composed: true }));"
                + "document[slot] = null;"
                + "if (press && !press.claimed && !claimed && press.target === target && target.isConnected &&"
                + " target.matches('a[href], button:not(:disabled), summary, [role=button], [role=link], [role=menuitem], [role=tab], [role=option], input[type=checkbox], input[type=radio], [tabindex]:not([tabindex=\"-1\"])')) target.click();"
                + "return false;"
                + "})()";
    }

    @Override public boolean onKeyUp(int key, KeyEvent event) {
        if (key == KeyEvent.KEYCODE_MENU && player != null) { playerMenu(); return true; }
        return super.onKeyUp(key, event);
    }

    // Android 13 and later use the callback registered in onCreate.
    @SuppressLint("GestureBackNavigation")
    @Override public void onBackPressed() { handleBack(); }

    private boolean isTelevision() {
        return getPackageName().endsWith(".tv") ||
                (getResources().getConfiguration().uiMode & Configuration.UI_MODE_TYPE_MASK)
                        == Configuration.UI_MODE_TYPE_TELEVISION;
    }

    private void updateTelevisionWindow() {
        if (!isTelevision()) return;
        // Keep the inline WebView immersive so the web player's own controls stay over the video.
        boolean immersive = player != null;
        root.setFitsSystemWindows(!immersive);
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(!immersive);
            WindowInsetsController controller = getWindow().getInsetsController();
            if (controller != null) {
                if (immersive) {
                    controller.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                    controller.hide(WindowInsets.Type.systemBars());
                } else {
                    controller.show(WindowInsets.Type.systemBars());
                }
            }
        } else {
            getWindow().getDecorView().setSystemUiVisibility(immersive
                    ? View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    : View.SYSTEM_UI_FLAG_VISIBLE);
        }
    }

    @Override public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) updateTelevisionWindow();
        if (hasFocus && phoneFullscreen) applyPhoneFullscreen();
    }

    private void handleBack() {
        if (video != null) hideVideo();
        else if (phoneFullscreen) {
            setPhoneFullscreen(false);
            nativeVideo.fullscreenEnded();
        } else if (player == null) finish();
        else {
            WebView current = player;
            // The shared player can consume Back to dismiss an overlay before traversing history.
            current.evaluateJavascript("(() => {" +
                    "const home = /^\\/player\\/?$/.test(location.pathname);" +
                    "const overlay = document.fullscreenElement || document.querySelector(" +
                    "'dialog[open],[role=dialog],details[open]');" +
                    "delete document.documentElement.dataset.voltBackHandled;" +
                    "const unhandled = (document.activeElement || document).dispatchEvent(" +
                    "new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));" +
                    // Current players flag Back they used (closing the menu, leaving playback).
                    "if (document.documentElement.dataset.voltBackHandled) {" +
                    "delete document.documentElement.dataset.voltBackHandled; return 'handled'; }" +
                    // Earlier server players cancel Escape at home even when no overlay is open.
                    "return home && !overlay ? 'home' : unhandled ? 'history' : 'handled'; })()",
                    result -> {
                        if (player != current || "\"handled\"".equals(result)) return;
                        if (!"\"home\"".equals(result) && current.canGoBack()) current.goBack();
                        else if (isTelevision()) finish();
                        else playerMenu();
                    });
        }
    }

    /** Writing takes a moment, so it stays off the main thread while the page is in use. */
    private static void saveSignIn() {
        new Thread(() -> CookieManager.getInstance().flush(), "volt-cookies").start();
    }

    @Override protected void onPause() {
        if (nativeVideo != null) nativeVideo.onPause();
        // A paused page could not follow along or start the next episode.
        if (player != null && (nativeVideo == null || !nativeVideo.playsInBackground())) player.onPause();
        // Sign-in tokens change on every visit. Save now, or an app killed in the background signs out.
        CookieManager.getInstance().flush();
        super.onPause();
    }

    @Override protected void onResume() {
        super.onResume();
        OfflineTitles.resume(this);
        if (player != null) player.onResume();
    }

    @Override protected void onDestroy() {
        closePlayer();
        if (open == this) open = null;
        super.onDestroy();
    }
}
