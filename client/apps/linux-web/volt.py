#!/usr/bin/env python3
"""Volt desktop player for GTK 3 and WebKitGTK 4.1."""
import ipaddress
from pathlib import Path
from urllib.parse import urlsplit

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("WebKit2", "4.1")
from gi.repository import GLib, Gtk, WebKit2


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
    parts = urlsplit(address.strip())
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


class Player(Gtk.Window):
    def __init__(self):
        super().__init__(title="Volt")
        self.set_default_size(1200, 800)
        self.connect("destroy", Gtk.main_quit)
        self.connect("key-press-event", self.on_key)
        self.browser = WebKit2.WebView()
        self.browser.get_settings().set_enable_fullscreen(True)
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
        from gi.repository import Gdk
        if event.state & Gdk.ModifierType.CONTROL_MASK and event.keyval == Gdk.KEY_l:
            self.choose_server()
            return True
        return False

    def choose_server(self):
        dialog = Gtk.Dialog(title="Connect to Volt", transient_for=self, modal=True)
        dialog.add_buttons("Cancel", Gtk.ResponseType.CANCEL, "Connect", Gtk.ResponseType.OK)
        dialog.set_default_response(Gtk.ResponseType.OK)
        entry = Gtk.Entry(text=self.address or "http://localhost:7070", activates_default=True)
        entry.set_width_chars(44)
        box = dialog.get_content_area()
        box.set_border_width(12)
        box.add(entry)
        message = Gtk.Label()
        box.add(message)
        dialog.show_all()
        while dialog.run() == Gtk.ResponseType.OK:
            try:
                address = player_url(entry.get_text())
                self.settings_file.parent.mkdir(parents=True, exist_ok=True)
                self.settings_file.write_text(address)
            except (ValueError, OSError) as error:
                message.set_text(str(error))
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
