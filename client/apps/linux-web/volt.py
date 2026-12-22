#!/usr/bin/env python3
"""Volt desktop player for GTK 3 and WebKitGTK 4.1."""
import ctypes
import ipaddress
from pathlib import Path
from urllib.parse import urlsplit

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
gi.require_version("WebKit2", "4.1")
from gi.repository import Gdk, GLib, Gtk, WebKit2


# The same colours, buttons and fields as in web-ui/src/controls.css.
STYLE = b"""
.volt-player { background: #0B0C12; }
.volt { background: #16181F; color: #F4F5F0; font-family: Inter, sans-serif; font-size: 15px; }
.volt .title { font-family: "Unbounded ExtraBold", Inter, sans-serif; font-weight: 800; font-size: 22px; }
.volt .field-name { color: #A6AAB8; font-weight: 600; font-size: 13px; }
.volt .problem { color: #FFB547; }
.volt entry { min-height: 44px; padding: 0 14px; border: 1px solid #2A2D38; border-radius: 10px;
  background: #0B0C12; color: #F4F5F0; caret-color: #5FD3D0; box-shadow: none; }
.volt entry:focus { border-color: #5FD3D0; box-shadow: inset 0 0 0 1px #5FD3D0; }
.volt entry selection { background: #5FD3D0; color: #0B0C12; }
.volt button { min-height: 42px; padding: 0 20px; border: 1px solid #2A2D38; border-radius: 99px;
  background: #16181F; color: #F4F5F0; font-weight: 600; font-size: 14px; box-shadow: none; text-shadow: none;
  outline-color: #5FD3D0; outline-style: solid; outline-width: 3px; outline-offset: 3px; -gtk-outline-radius: 99px; }
.volt button:hover { background: #2A2D38; }
.volt button.primary { border-color: #5FD3D0; background: #5FD3D0; color: #0B0C12; font-weight: 700; }
.volt button.primary:hover { border-color: #72C1B6; background: #72C1B6; }
"""
TITLE_FONT = Path(__file__).resolve().parents[3] / "resources/brand/fonts/Unbounded-ExtraBold.ttf"


def apply_style():
    if TITLE_FONT.is_file():
        try:
            ctypes.CDLL("libfontconfig.so.1").FcConfigAppFontAddFile(None, str(TITLE_FONT).encode())
        except OSError:
            pass  # Titles fall back to Inter or the system's font.
    provider = Gtk.CssProvider()
    provider.load_from_data(STYLE)
    Gtk.StyleContext.add_provider_for_screen(
        Gdk.Screen.get_default(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)


HOME_NETWORK_SUFFIXES = (".local", ".lan", ".home.arpa", ".internal", ".localhost")


def is_home_network_host(host):
    """This computer, a private or link-local IP address, or a home-network name."""
    host = host.strip("[]").rstrip(".").lower()
    try:
        ip = ipaddress.ip_address(host)
    except ValueError:
        return (host == "localhost" or "." not in host
                or host.endswith(HOME_NETWORK_SUFFIXES))
    # 100.64.0.0/10 covers VPN overlays such as Tailscale that reach a home server.
    return (ip.is_loopback or ip.is_private or ip.is_link_local
            or ip in ipaddress.ip_network("100.64.0.0/10"))


def player_url(address):
    address = address.strip()
    if address and "://" not in address:
        # People type "192.168.1.50:7070". Plain HTTP is only for the home network.
        host = urlsplit(f"http://{address}").hostname
        address = f"{'http' if host and is_home_network_host(host) else 'https'}://{address}"
    parts = urlsplit(address)
    if (parts.scheme not in {"https", "http"} or not parts.hostname
            or parts.username is not None or parts.query or parts.fragment
            or parts.path.rstrip("/") not in {"", "/player"}):
        raise ValueError("Enter the server address, for example http://192.168.1.50:7070")
    # Passwords and session tokens must never cross the internet unencrypted.
    if parts.scheme == "http" and not is_home_network_host(parts.hostname):
        raise ValueError("Servers outside your home network need an https:// address")
    # Validate the port before passing the address to WebKit.
    _ = parts.port
    return f"{parts.scheme}://{parts.netloc}/player/"


def same_origin(first, second):
    def origin(address):
        parts = urlsplit(address)
        return parts.scheme, parts.hostname, parts.port or {"http": 80, "https": 443}.get(parts.scheme)
    try:
        return origin(first) == origin(second)
    except ValueError:
        return False


def create_browser():
    # WebKitGTK forgets cookies when the app closes unless they are given a file,
    # which would sign the viewer out on every launch.
    data = Path(GLib.get_user_data_dir()) / "volt"
    data.mkdir(parents=True, exist_ok=True, mode=0o700)
    manager = WebKit2.WebsiteDataManager(
        base_data_directory=str(data),
        base_cache_directory=str(Path(GLib.get_user_cache_dir()) / "volt"))
    context = WebKit2.WebContext.new_with_website_data_manager(manager)
    context.get_cookie_manager().set_persistent_storage(
        str(data / "cookies.sqlite"), WebKit2.CookiePersistentStorage.SQLITE)
    # Playback starts after the player prepares its stream, too late to count as a click.
    policies = WebKit2.WebsitePolicies(autoplay=WebKit2.AutoplayPolicy.ALLOW)
    browser = WebKit2.WebView(web_context=context, website_policies=policies)
    browser.get_settings().set_enable_fullscreen(True)
    background = Gdk.RGBA()
    background.parse("#0B0C12")
    browser.set_background_color(background)
    return browser


class Player(Gtk.Window):
    def __init__(self):
        super().__init__(title="Volt")
        apply_style()
        self.get_style_context().add_class("volt-player")
        self.set_default_size(1200, 800)
        self.connect("destroy", lambda _: Gtk.main_level() and Gtk.main_quit())
        self.connect("key-press-event", self.on_key)
        self.browser = create_browser()
        self.choosing = False
        self.browser.connect("decide-policy", self.on_policy)
        self.browser.connect("load-failed", self.on_load_failed)
        self.browser.connect("web-process-terminated", self.on_terminated)
        self.browser.connect("enter-fullscreen", self.on_fullscreen, True)
        self.browser.connect("leave-fullscreen", self.on_fullscreen, False)
        self.add(self.browser)
        self.settings_file = Path(GLib.get_user_config_dir()) / "volt" / "player-url"
        try:
            self.address = player_url(self.settings_file.read_text())
        except (OSError, ValueError):
            self.address = ""
        self.show_all()
        if self.address:
            self.browser.load_uri(self.address)
        else:
            self.choose_server()

    def on_fullscreen(self, browser, enabled):
        if enabled:
            self.fullscreen()
        else:
            self.unfullscreen()
        return False

    def on_key(self, widget, event):
        if event.state & Gdk.ModifierType.CONTROL_MASK and event.keyval == Gdk.KEY_l:
            self.choose_server()
            return True
        return False

    def open_outside(self, address):
        if urlsplit(address).scheme in {"http", "https"}:
            try:
                Gtk.show_uri_on_window(self, address, Gdk.CURRENT_TIME)
            except GLib.Error as error:
                print(f"Volt could not open {address}: {error.message}")

    def on_policy(self, browser, decision, kind):
        """Keep the server in this window and send other sites to the system browser."""
        if kind not in {WebKit2.PolicyDecisionType.NAVIGATION_ACTION,
                        WebKit2.PolicyDecisionType.NEW_WINDOW_ACTION}:
            return False
        action = decision.get_navigation_action()
        address = action.get_request().get_uri()
        new_window = kind == WebKit2.PolicyDecisionType.NEW_WINDOW_ACTION
        if same_origin(address, self.address):
            if not new_window:
                return False
            browser.load_uri(address)
        elif new_window or action.get_navigation_type() == WebKit2.NavigationType.LINK_CLICKED:
            if action.is_user_gesture():
                self.open_outside(address)
        else:
            return False
        decision.ignore()
        return True

    def on_load_failed(self, browser, event, address, error):
        if error.matches(WebKit2.NetworkError.quark(), WebKit2.NetworkError.CANCELLED) \
                or error.matches(WebKit2.PolicyError.quark(),
                                 WebKit2.PolicyError.FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE):
            return True
        GLib.idle_add(self.choose_server, f"Volt could not be opened: {error.message}")
        return True

    def on_terminated(self, browser, reason):
        GLib.idle_add(self.choose_server, "The player closed unexpectedly. Choose Connect to reopen it.")

    def choose_server(self, problem=""):
        if self.choosing:
            return
        self.choosing = True
        try:
            self.ask_for_server(problem)
        finally:
            self.choosing = False

    def ask_for_server(self, problem):
        dialog = Gtk.Dialog(title="Connect to Volt", transient_for=self, modal=True)
        dialog.get_style_context().add_class("volt")

        def add(widget, style="", gap=0):
            if style:
                widget.get_style_context().add_class(style)
            widget.set_halign(Gtk.Align.FILL if isinstance(widget, Gtk.Entry) else Gtk.Align.START)
            widget.set_margin_top(gap)
            box.add(widget)

        # The buttons sit under the field, so the row GTK keeps for them stays away.
        dialog.get_action_area().set_no_show_all(True)
        dialog.get_action_area().hide()
        box = dialog.get_content_area()
        box.set_border_width(28)
        add(Gtk.Label(label="Connect to Volt"), "title")
        entry = Gtk.Entry(text=self.address or "http://localhost:7070", activates_default=True)
        entry.set_width_chars(44)
        name = Gtk.Label(label="Volt server address", mnemonic_widget=entry)
        add(name, "field-name", 20)
        add(entry, gap=8)
        message = Gtk.Label(label=problem, wrap=True, max_width_chars=44, xalign=0)
        add(message, "problem", 12)
        message.set_no_show_all(True)
        message.set_visible(bool(problem))
        buttons = Gtk.Box(spacing=12)
        for text, answer in (("Connect", Gtk.ResponseType.OK), ("Cancel", Gtk.ResponseType.CANCEL)):
            button = Gtk.Button(label=text)
            button.connect("clicked", lambda _, answer=answer: dialog.response(answer))
            buttons.add(button)
            if answer == Gtk.ResponseType.OK:
                button.get_style_context().add_class("primary")
                button.set_can_default(True)
                connect = button
        add(buttons, gap=20)
        dialog.set_default(connect)
        dialog.show_all()
        while dialog.run() == Gtk.ResponseType.OK:
            try:
                address = player_url(entry.get_text())
                self.settings_file.parent.mkdir(parents=True, exist_ok=True)
                self.settings_file.write_text(address)
            except (ValueError, OSError) as error:
                message.set_text(str(error))
                message.show()
                continue
            self.address = address
            self.browser.load_uri(address)
            break
        dialog.destroy()
        if not self.address:
            self.destroy()


if __name__ == "__main__":
    window = Player()
    if window.get_visible():
        Gtk.main()
