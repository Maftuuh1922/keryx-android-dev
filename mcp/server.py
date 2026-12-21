#!/usr/bin/env python3
"""Opt-in stdio control for UI tests on a single local Android AVD."""
import argparse
import os
from pathlib import Path
import re
import selectors
import struct
import subprocess
import threading
import time

SERIAL_RE = re.compile(r"emulator-([0-9]{4})")
AVD_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,127}")
PACKAGE_RE = re.compile(r"[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z][A-Za-z0-9_]*)+")
TEXT_RE = re.compile(r"[A-Za-z0-9 .,_-]{1,120}")
ACTIVITY_RE = re.compile(
    rb"(?:topResumedActivity|mResumedActivity)\s*[:=]\s*ActivityRecord\{[^\r\n]*?\bu[0-9]+ "
    rb"([A-Za-z0-9_.]+)/"
)
KEYS = {
    "back": "KEYCODE_BACK",
    "home": "KEYCODE_HOME",
    "enter": "KEYCODE_ENTER",
    "up": "KEYCODE_DPAD_UP",
    "down": "KEYCODE_DPAD_DOWN",
    "left": "KEYCODE_DPAD_LEFT",
    "right": "KEYCODE_DPAD_RIGHT",
}
DEFAULT_MAX = 1024 * 1024
MAX_PNG = 8 * 1024 * 1024


class ToolError(ValueError):
    """Only sanitized messages are propagated to the MCP host."""


def bounded(n: int, low: int, high: int) -> str:
    if type(n) is not int or not low <= n <= high:
        raise ToolError(f"Expected a whole number from {low} to {high}.")
    return str(n)


def android_text(s: str) -> str:
    # adb shell joins argv remotely. Require safe ASCII first, then use the
    # Android input command's native %s encoding for ASCII spaces.
    if not isinstance(s, str) or not TEXT_RE.fullmatch(s) or not s.strip():
        raise ToolError("Use 1–120 nonblank ASCII letters, digits, spaces, periods, commas, underscores or hyphens.")
    return s.replace(" ", "%s")


def run_bounded(argv: list[str], *, max_bytes: int, timeout: float) -> bytes:
    # Don't inherit ADB selectors, sockets, remoting variables or LD_*.
    env = {"PATH": "/usr/bin:/bin", "HOME": str(Path.home()), "LC_ALL": "C"}
    deadline = time.monotonic() + timeout
    try:
        p = subprocess.Popen(
            argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, env=env, shell=False,
        )
    except OSError:
        raise ToolError("Cannot run Android SDK platform-tools adb.") from None

    out = bytearray()
    try:
        with selectors.DefaultSelector() as events:
            assert p.stdout is not None
            events.register(p.stdout, selectors.EVENT_READ)
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0 or not events.select(remaining):
                    raise ToolError("ADB timed out.")
                chunk = os.read(p.stdout.fileno(), min(65536, max_bytes + 1 - len(out)))
                if not chunk:
                    break
                out.extend(chunk)
                if len(out) > max_bytes:
                    raise ToolError("ADB output exceeded the size limit.")
        if p.wait(timeout=max(0, deadline - time.monotonic())) != 0:
            raise ToolError("ADB rejected the request. Check that the local AVD is running and unlocked.")
        return bytes(out)
    except subprocess.TimeoutExpired:
        raise ToolError("ADB timed out.") from None
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()
        if p.stdout is not None:
            p.stdout.close()


class Emulator:
    def __init__(self, adb: Path, serial: str, avd: str, packages: list[str], *, screenshot=False):
        match = SERIAL_RE.fullmatch(serial)
        # ADB serials for emulator consoles use an even loopback port.
        if not match or not 5554 <= int(match[1]) <= 5682 or int(match[1]) % 2:
            raise ToolError("Select an explicit local emulator serial such as emulator-5554.")
        if not AVD_RE.fullmatch(avd):
            raise ToolError("Set an explicit valid AVD name.")
        if not packages or any(len(p) > 160 or not PACKAGE_RE.fullmatch(p) for p in packages):
            raise ToolError("Pass at least one valid test package name.")
        # Physical-device or remote ADB servers cannot be selected by an MCP tool.
        self.prefix = [str(adb), "-H", "127.0.0.1", "-P", "5037"]
        self.serial = serial
        self.avd = avd
        self.packages = frozenset(packages)
        self.screenshot_enabled = screenshot
        self.lock = threading.Lock()

    def run(self, *args: str, limit=DEFAULT_MAX, timeout=8.0) -> bytes:
        return run_bounded(self.prefix + list(args), max_bytes=limit, timeout=timeout)

    def transport(self) -> str:
        rows = self.run("devices", "-l", limit=65536).splitlines()
        found = []
        for row in rows:
            cols = row.split()
            if len(cols) >= 2 and cols[:2] == [self.serial.encode(), b"device"]:
                found.extend(token[13:] for token in cols[2:] if token.startswith(b"transport_id:"))
        if len(found) != 1 or not re.fullmatch(rb"[1-9][0-9]{0,18}", found[0]):
            raise ToolError("The chosen emulator is not online with a unique local transport.")
        # This is a fixed, read-only console query. Check name again for each
        # tool so recycled emulator ports cannot silently select another AVD.
        name = self.run("-s", self.serial, "emu", "avd", "name", limit=1024).splitlines()
        if name != [self.avd.encode(), b"OK"]:
            raise ToolError("The chosen serial does not match the configured AVD.")
        return found[0].decode("ascii")

    def foreground(self, tid: str) -> None:
        out = self.run("-t", tid, "shell", "dumpsys", "activity", "activities")
        names = set(ACTIVITY_RE.findall(out))
        # Fail closed on Android versions/layouts with no clear active app.
        if len(names) != 1 or names.pop().decode("ascii") not in self.packages:
            raise ToolError("The foreground must be an allowed test app; use open_app first.")

    def input(self, *cmd: str) -> str:
        with self.lock:
            tid = self.transport()
            self.foreground(tid)
            self.run("-t", tid, "shell", "input", *cmd, limit=65536)
        return "Input sent to the test emulator."

    def tap(self, x: int, y: int) -> str:
        return self.input("tap", bounded(x, 0, 8191), bounded(y, 0, 8191))

    def swipe(self, x1: int, y1: int, x2: int, y2: int, duration_ms: int) -> str:
        return self.input(
            "swipe", *(bounded(i, 0, 8191) for i in (x1, y1, x2, y2)), bounded(duration_ms, 50, 1500)
        )

    def key(self, name: str) -> str:
        if not isinstance(name, str) or name not in KEYS:
            raise ToolError("Use back, home, enter, up, down, left or right.")
        return self.input("keyevent", KEYS[name])

    def text(self, text: str) -> str:
        return self.input("text", android_text(text))

    def open_app(self, package: str) -> str:
        if not isinstance(package, str) or package not in self.packages:
            raise ToolError("The package must be configured as an allowed test app.")
        with self.lock:
            tid = self.transport()
            out = self.run(
                "-t", tid, "shell", "am", "start", "-W",
                "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER",
                "-p", package, limit=65536,
            )
            if re.search(rb"^Status:\s+ok\s*$", out, re.MULTILINE) is None:
                raise ToolError("App did not report a successful launch. Install a build with a launcher activity.")
        return "Test app opened."

    def screenshot(self) -> bytes:
        if not self.screenshot_enabled:
            raise ToolError("Screenshots are disabled.")
        with self.lock:
            tid = self.transport()
            self.foreground(tid)
            data = self.run("-t", tid, "exec-out", "screencap", "-p", limit=MAX_PNG)
        if len(data) < 33 or data[:16] != b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR":
            raise ToolError("The emulator did not return a PNG screenshot.")
        w, h = struct.unpack(">II", data[16:24])
        if not (0 < w <= 8192 and 0 < h <= 8192 and w * h <= 32_000_000):
            raise ToolError("Screenshot dimensions exceed the limit.")
        return data


def make_server(target: Emulator):
    from mcp.server.fastmcp import FastMCP, Image
    from pydantic import StrictInt, StrictStr

    server = FastMCP("keryx-android-test", log_level="CRITICAL")

    @server.tool()
    def open_app(package: StrictStr) -> str:
        """Open one configured test app by Android package name."""
        return target.open_app(package)

    @server.tool()
    def tap(x: StrictInt, y: StrictInt) -> str:
        """Tap device-pixel coordinates inside the allowed foreground test app."""
        return target.tap(x, y)

    @server.tool()
    def swipe(x1: StrictInt, y1: StrictInt, x2: StrictInt, y2: StrictInt, duration_ms: StrictInt = 300) -> str:
        """Swipe between device-pixel coordinates inside the test app."""
        return target.swipe(x1, y1, x2, y2, duration_ms)

    @server.tool()
    def navigation_key(name: StrictStr) -> str:
        """Press back, home, enter, up, down, left or right."""
        return target.key(name)

    @server.tool()
    def type_test_text(text: StrictStr) -> str:
        """Enter short dummy test text only; never enter credentials or private values."""
        return target.text(text)

    if target.screenshot_enabled:
        @server.tool()
        def screenshot() -> Image:
            """Capture the allowed test app's emulator display as PNG."""
            return Image(data=target.screenshot(), format="png")

    return server


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--adb", required=True, type=Path, help="Absolute Android SDK platform-tools/adb path")
    ap.add_argument("--serial", required=True, help="Fixed local emulator serial, e.g. emulator-5554")
    ap.add_argument("--avd", required=True, help="Exact AVD name as shown by keryx-android list")
    ap.add_argument("--package", action="append", required=True, help="Allowed test app; repeat to include more")
    ap.add_argument("--screenshots", action="store_true", help="Offer screenshot tool (image returned to MCP host)")
    args = ap.parse_args()
    if os.geteuid() == 0:
        ap.error("Run this server without sudo.")
    if not args.adb.is_absolute() or not args.adb.is_file() or not os.access(args.adb, os.X_OK):
        ap.error("Point --adb to an existing absolute path to Android SDK platform-tools/adb.")
    try:
        target = Emulator(args.adb, args.serial, args.avd, args.package, screenshot=args.screenshots)
    except ToolError as exc:
        ap.error(str(exc))
    make_server(target).run(transport="stdio")


if __name__ == "__main__":
    main()
