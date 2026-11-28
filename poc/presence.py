# SPDX-License-Identifier: AGPL-3.0-only
"""Read local input timing without titles, keys, process data, or screenshots."""

from ctypes import (CFUNCTYPE, CDLL, POINTER, Structure, addressof, byref, c_char_p, c_double, c_int,
                    c_uint, c_uint32, c_ulong, c_ulonglong, c_void_p)
import os
from pathlib import Path
import subprocess
import sys
import time


def windows_idle_ms():
    class LastInput(Structure):
        _fields_ = [("size", c_uint), ("stamp", c_uint32)]

    info = LastInput()
    info.size = 8
    if not CDLL("user32", use_errno=True).GetLastInputInfo(byref(info)):
        raise OSError("Windows input time is unavailable")
    kernel = CDLL("kernel32")
    kernel.GetTickCount64.restype = c_ulonglong
    # LASTINPUTINFO wraps with the 32-bit tick counter.
    return (kernel.GetTickCount64() - info.stamp) & 0xffffffff


def mac_idle_ms():
    library = CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
    library.CGEventSourceSecondsSinceLastEventType.restype = c_double
    seconds = library.CGEventSourceSecondsSinceLastEventType(0, c_uint(0xffffffff))
    if seconds < 0 or seconds != seconds or seconds == float("inf"):
        raise OSError("macOS input time is unavailable")
    return int(seconds * 1000)


class WaylandInput:
    """Receive compositor idle transitions, never window or input contents."""

    def __init__(self):
        if not os.environ.get("XDG_RUNTIME_DIR"):
            raise OSError("Wayland input time is unavailable")
        root = Path(getattr(sys, "_MEIPASS", Path(__file__).resolve().parent))
        self.protocol = CDLL(str(root / "tandem-idle.so"))
        self.protocol.tandem_wayland_connect.restype = c_void_p
        self.protocol.tandem_wayland_registry.argtypes = [c_void_p]
        self.protocol.tandem_wayland_registry.restype = c_void_p
        self.protocol.tandem_wayland_bind.argtypes = [c_void_p, c_uint, c_void_p, c_uint]
        self.protocol.tandem_wayland_bind.restype = c_void_p
        self.protocol.tandem_idle_notification.argtypes = [c_void_p, c_void_p, c_uint]
        self.protocol.tandem_idle_interface.restype = c_void_p
        self.protocol.tandem_idle_notification.restype = c_void_p
        self.protocol.tandem_idle_listen.argtypes = [c_void_p, c_void_p, c_void_p]
        self.protocol.tandem_registry_listen.argtypes = [c_void_p, c_void_p, c_void_p]
        self.protocol.tandem_idle_destroy.argtypes = [c_void_p]
        self.display = self.protocol.tandem_wayland_connect()
        if not self.display:
            raise OSError("Wayland input time is unavailable")
        self.library = CDLL("libwayland-client.so.0")
        library = self.library
        library.wl_display_roundtrip.argtypes = [c_void_p]
        library.wl_display_dispatch_pending.argtypes = [c_void_p]
        library.wl_proxy_destroy.argtypes = [c_void_p]
        library.wl_display_disconnect.argtypes = [c_void_p]
        self.registry = self.protocol.tandem_wayland_registry(self.display)
        self.seat = None
        self.notifier = None
        self.notifier_version = None
        self.notification = None
        self.last_input = time.monotonic()
        self.idle_since = None
        callback = CFUNCTYPE(None, c_void_p, c_void_p, c_uint, c_char_p, c_uint)
        self.global_callback = callback(self._registry_event)
        self.listeners = (c_void_p * 2)()
        self.protocol.tandem_registry_listen(self.registry, self.listeners, self.global_callback)
        library.wl_display_roundtrip(self.display)
        if self.notifier and self.seat:
            self.notification = self.protocol.tandem_idle_notification(self.notifier, self.seat, self.notifier_version)
        if not self.notification:
            self.close()
            raise OSError("This compositor has no input idle monitor")
        self.idle_callback = CFUNCTYPE(None, c_void_p, c_int)(self._notification_event)
        self.protocol.tandem_idle_listen(self.notification, self.idle_callback, None)
        library.wl_display_roundtrip(self.display)

    def _registry_event(self, _data, registry, name, interface, version):
        if interface == b"wl_seat" and self.seat is None:
            symbol = addressof(c_void_p.in_dll(self.library, "wl_seat_interface"))
            self.seat = self.protocol.tandem_wayland_bind(registry, name, symbol, min(version, 1))
        elif interface == b"ext_idle_notifier_v1" and self.notifier is None:
            symbol = self.protocol.tandem_idle_interface()
            self.notifier_version = min(version, 2)
            self.notifier = self.protocol.tandem_wayland_bind(registry, name, symbol, self.notifier_version)

    def _notification_event(self, _data, idle):
        now = time.monotonic()
        self.last_input = now
        self.idle_since = now if idle else None

    def idle_ms(self):
        # A roundtrip reads the socket. Dispatching alone never sees new events, so the user always looked active.
        if self.library.wl_display_roundtrip(self.display) < 0:
            raise OSError("Wayland input time is unavailable")
        if self.idle_since is None:
            self.last_input = time.monotonic()
        return int(max(0, time.monotonic() - self.last_input) * 1000)

    def close(self):
        if self.notification:
            self.protocol.tandem_idle_destroy(self.notification)
        for proxy in (self.notifier, self.seat, self.registry):
            if proxy:
                self.library.wl_proxy_destroy(proxy)
        self.library.wl_display_disconnect(self.display)


class LinuxInput:
    def __init__(self):
        self.backend = None
        if os.environ.get("XDG_SESSION_TYPE") != "wayland" and os.environ.get("DISPLAY"):
            self._start_x11()
        if self.backend is None and os.environ.get("WAYLAND_DISPLAY"):
            self.wayland = WaylandInput()
            self.backend = "wayland"
        if self.backend is None:
            self._start_gnome()

    def _start_x11(self):
        class XScreenSaverInfo(Structure):
            _fields_ = [("window", c_ulong), ("state", c_int), ("kind", c_int),
                        ("since", c_ulong), ("idle", c_ulong), ("event_mask", c_ulong)]

        x11 = CDLL("libX11.so.6")
        x11.XOpenDisplay.argtypes = [c_char_p]
        x11.XOpenDisplay.restype = c_void_p
        x11.XDefaultRootWindow.argtypes = [c_void_p]
        x11.XDefaultRootWindow.restype = c_ulong
        display = x11.XOpenDisplay(None)
        if not display:
            return
        self.display = display
        self.x11 = x11
        self.info = XScreenSaverInfo()
        self.xss = CDLL("libXss.so.1")
        self.xss.XScreenSaverQueryInfo.argtypes = [c_void_p, c_ulong, POINTER(XScreenSaverInfo)]
        self.xss.XScreenSaverQueryInfo.restype = c_int
        self.backend = "x11"

    def _start_gnome(self):
        self.backend = "gnome"

    def idle_ms(self):
        if self.backend == "wayland":
            return self.wayland.idle_ms()
        if self.backend == "x11":
            root = self.x11.XDefaultRootWindow(self.display)
            if self.xss.XScreenSaverQueryInfo(self.display, root, byref(self.info)):
                return self.info.idle
            raise OSError("X11 input time is unavailable")
        try:
            output = subprocess.run(
                ["gdbus", "call", "--session", "--dest", "org.gnome.Mutter.IdleMonitor",
                 "--object-path", "/org/gnome/Mutter/IdleMonitor/Core", "--method",
                 "org.gnome.Mutter.IdleMonitor.GetIdletime"], capture_output=True, text=True, timeout=0.5,
            )
        except (OSError, subprocess.SubprocessError) as error:
            raise OSError("Wayland input time is unavailable") from error
        if output.returncode:
            raise OSError("Wayland input time is unavailable")
        return int(output.stdout.strip().removeprefix("(uint64 ").removesuffix(",)"))

    def close(self):
        if self.backend == "wayland":
            self.wayland.close()
        if self.backend == "x11":
            self.x11.XCloseDisplay.argtypes = [c_void_p]
            self.x11.XCloseDisplay(self.display)


def idle_ms(monitor=None):
    if sys.platform == "win32":
        return windows_idle_ms()
    if sys.platform == "darwin":
        return mac_idle_ms()
    return monitor.idle_ms()


class PresenceMonitor:
    def __init__(self):
        self.linux = LinuxInput() if sys.platform not in ("win32", "darwin") else None

    def read(self):
        return idle_ms(self.linux)

    def close(self):
        if self.linux is not None:
            self.linux.close()
