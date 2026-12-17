package app.volt.media;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.res.Configuration;
import android.graphics.Color;
import android.os.Bundle;
import android.text.InputType;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.inputmethod.InputMethodManager;
import android.webkit.CookieManager;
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
import java.net.URI;
import java.util.Locale;

public final class PlayerActivity extends Activity {
    private FrameLayout root;
    private WebView player;
    private View video;
    private WebChromeClient.CustomViewCallback videoCallback;
    private URI server;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        root = new FrameLayout(this);
        root.setFitsSystemWindows(true);
        root.setBackgroundColor(Color.BLACK);
        setContentView(root);
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::handleBack);
        }
        String saved = getPreferences(MODE_PRIVATE).getString("server", "");
        try {
            openServer(parseServer(saved));
        } catch (IllegalArgumentException e) {
            showSetup(saved, "");
        }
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
        root.removeAllViews();
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        int pad = (int) (24 * getResources().getDisplayMetrics().density);
        form.setPadding(pad, pad, pad, pad);
        int width = Math.min(getResources().getDisplayMetrics().widthPixels, pad * 25);
        root.addView(form, new FrameLayout.LayoutParams(width, -2, Gravity.CENTER));
        TextView label = new TextView(this);
        label.setText("Volt server address");
        label.setTextSize(24);
        form.addView(label);
        EditText address = new EditText(this);
        address.setSingleLine();
        address.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        address.setHint("https://volt.example.com");
        address.setText(saved);
        form.addView(address);
        if (!message.isEmpty()) {
            TextView error = new TextView(this);
            error.setText(message);
            form.addView(error);
        }
        Button connect = new Button(this);
        connect.setText("Connect");
        form.addView(connect);
        connect.setOnClickListener(v -> {
            try {
                URI selected = parseServer(address.getText().toString());
                getPreferences(MODE_PRIVATE).edit().putString("server", selected.toString()).apply();
                openServer(selected);
            } catch (IllegalArgumentException e) {
                address.setError("Enter the server address, including its port if needed. Servers outside your home network need https://.");
            }
        });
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
        boolean tv = getPackageName().endsWith(".tv") ||
                (getResources().getConfiguration().uiMode & Configuration.UI_MODE_TYPE_MASK)
                        == Configuration.UI_MODE_TYPE_TELEVISION;
        if (tv) settings.setUserAgentString(settings.getUserAgentString() + " Android TV");
        player.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                try {
                    URI target = URI.create(request.getUrl().toString());
                    if (!request.isForMainFrame()) {
                        return !("https".equalsIgnoreCase(target.getScheme())
                                || "http".equalsIgnoreCase(target.getScheme()));
                    }
                    return !server.getScheme().equalsIgnoreCase(target.getScheme())
                            || !server.getHost().equalsIgnoreCase(target.getHost())
                            || target.getRawUserInfo() != null || port(server) != port(target);
                } catch (IllegalArgumentException e) { return true; }
            }
            @Override public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
                if (request.isForMainFrame()) view.post(() -> {
                    if (player == view) showSetup(server.toString(), error.getDescription().toString());
                });
            }
        });
        player.setWebChromeClient(new WebChromeClient() {
            @Override public void onShowCustomView(View view, CustomViewCallback callback) {
                if (video != null) { callback.onCustomViewHidden(); return; }
                video = view;
                videoCallback = callback;
                root.addView(video, new FrameLayout.LayoutParams(-1, -1));
                video.setSystemUiVisibility(View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
                video.requestFocus();
            }
            @Override public void onHideCustomView() { hideVideo(); }
        });
        root.addView(player);
        player.requestFocus();
        player.loadUrl(server.toString());
    }

    private static int port(URI uri) {
        if (uri.getPort() != -1) return uri.getPort();
        return "https".equalsIgnoreCase(uri.getScheme()) ? 443 : 80;
    }

    private void hideVideo() {
        if (video == null) return;
        root.removeView(video);
        video = null;
        root.setSystemUiVisibility(View.SYSTEM_UI_FLAG_VISIBLE);
        videoCallback.onCustomViewHidden();
        videoCallback = null;
        player.requestFocus();
    }

    private void closePlayer() {
        hideVideo();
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

    @Override public boolean onKeyUp(int key, KeyEvent event) {
        if (key == KeyEvent.KEYCODE_MENU && player != null) { playerMenu(); return true; }
        return super.onKeyUp(key, event);
    }

    @Override public void onBackPressed() { handleBack(); }

    private void handleBack() {
        if (video != null) hideVideo();
        else if (player == null) finish();
        else {
            WebView current = player;
            // The shared player can consume Back to dismiss an overlay before traversing history.
            current.evaluateJavascript("(() => {" +
                    "const home = /^\\/player\\/?$/.test(location.pathname);" +
                    "const overlay = document.fullscreenElement || document.querySelector(" +
                    "'dialog[open],[role=dialog],details[open]');" +
                    "const unhandled = (document.activeElement || document).dispatchEvent(" +
                    "new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));" +
                    // Earlier server players cancel Escape at home even when no overlay is open.
                    "return home && !overlay ? 'home' : unhandled ? 'history' : 'handled'; })()",
                    result -> {
                        if (player != current || "\"handled\"".equals(result)) return;
                        if (!"\"home\"".equals(result) && current.canGoBack()) current.goBack();
                        else playerMenu();
                    });
        }
    }

    @Override protected void onPause() {
        if (player != null) player.onPause();
        super.onPause();
    }

    @Override protected void onResume() {
        super.onResume();
        if (player != null) player.onResume();
    }

    @Override protected void onDestroy() {
        closePlayer();
        super.onDestroy();
    }
}
