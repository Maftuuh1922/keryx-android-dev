"""Verify the guest-home APK on one dedicated Android 17 CI emulator."""

import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ET
from pathlib import Path


SERIAL = "emulator-5554"
PACKAGE = "io.github.maftuuh1922.agenthome"
ACTIVITY = PACKAGE + "/.MainActivity"
SETTINGS = "com.android.settings"
RESUMED = re.compile(r"(?:^|[\s{])([\w.]+)/[.\w$]+(?:\s|[}]|$)")
BOUNDS = re.compile(r"\[(\d+),(\d+)\]\[(\d+),(\d+)\]")


class Guest:
    def __init__(self, adb, evidence):
        self.adb = str(adb)
        self.evidence = evidence

    def cmd(self, *args, timeout=12):
        result = subprocess.run(
            [self.adb, "-s", SERIAL, *args],
            check=True,
            timeout=timeout,
            capture_output=True,
        )
        return result.stdout

    def shell(self, *args, timeout=12):
        return self.cmd("shell", *args, timeout=timeout).decode("utf-8", "replace")

    def current(self):
        log = self.shell("dumpsys", "activity", "activities")
        resumed = [
            line for line in log.splitlines()
            if re.match(r"^\s*(?:mResumedActivity|topResumedActivity)\s*[:=]", line)
        ]
        return {match.group(1) for line in resumed for match in RESUMED.finditer(line)}

    def xml(self):
        # UIAutomator can return command success but output an idle error.
        # Remove the old file first so a failed dump cannot yield a stale assertion.
        path = "/sdcard/agent-home-ci.xml"
        self.shell("rm", "-f", path)
        self.shell("uiautomator", "dump", path, timeout=25)
        data = self.cmd("exec-out", "cat", path)
        return data, ET.fromstring(data)

    def choose_home(self, activity):
        self.shell("cmd", "package", "set-home-activity", "--user", "0", activity)
        self.shell("input", "keyevent", "KEYCODE_HOME")

    def install_home(self, installer, avd, apk):
        result = subprocess.run(
            [str(installer), "install", "--avd", avd, "--apk", str(apk), "--confirm", "--open-settings"],
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            timeout=100,
        )
        (self.evidence / "home-install.log").write_bytes(result.stdout)
        result.check_returncode()

    def home(self):
        response = self.shell(
            "cmd", "package", "resolve-activity", "--brief", "--user", "0",
            "-a", "android.intent.action.MAIN", "-c", "android.intent.category.HOME",
        )
        return next(
            (
                line.strip() for line in reversed(response.splitlines())
                if re.fullmatch(r"[\w.]+/[.\w$]+", line.strip())
            ),
            "",
        )

    def tap(self, node):
        x0, y0, x1, y1 = map(int, BOUNDS.fullmatch(node.get("bounds", "")).groups())
        assert x1 > x0 and y1 > y0, "Requested control has empty bounds"
        self.shell("input", "tap", str((x0 + x1) // 2), str((y0 + y1) // 2))

    def screenshot(self, filename):
        # Get the rendered framebuffer from the emulator console, not a host mockup.
        with tempfile.TemporaryDirectory(prefix="agent-home-frame-") as folder:
            self.cmd("emu", "screenrecord", "screenshot", folder)
            images = list(Path(folder).glob("*.png"))
            assert len(images) == 1, "Emulator console did not produce a single PNG"
            data = images[0].read_bytes()
            assert data.startswith(b"\x89PNG\r\n\x1a\n") and len(data) > 1024
            w, h = struct.unpack(">II", data[16:24])
            assert w >= 360 and h >= 720, f"Unexpected screenshot size {w}x{h}"
            shutil.copyfile(images[0], self.evidence / filename)


def wait_for(check, label, seconds=55):
    end = time.monotonic() + seconds
    last_error = None
    while time.monotonic() < end:
        try:
            value = check()
            if value:
                return value
        except (subprocess.SubprocessError, ET.ParseError) as error:
            last_error = error
        time.sleep(2)
    raise RuntimeError(f"Timed out waiting for {label}: {last_error or 'state not observed'}")


def control(tree, field, value):
    return next(
        (
            node for node in tree.iter("node")
            if node.get("package") == PACKAGE and node.get(field) == value
            and BOUNDS.fullmatch(node.get("bounds", ""))
        ),
        None,
    )


def expected_ui(guest, label, fields):
    def inspect():
        if PACKAGE not in guest.current():
            return None
        data, tree = guest.xml()
        nodes = [control(tree, attr, value) for attr, value in fields]
        return (data, nodes) if all(node is not None for node in nodes) else None

    return wait_for(inspect, label)


def verify(guest, name, installer, apk):
    wait_for(
        lambda: guest.shell("getprop", "sys.boot_completed", timeout=5).strip() == "1",
        "Android boot completion", seconds=300,
    )
    assert name.encode() in guest.cmd("emu", "avd", "name").splitlines(), "Wrong emulator AVD"
    version = guest.shell("getprop", "ro.build.version.release").strip()
    api = guest.shell("getprop", "ro.build.version.sdk").strip()
    minor = guest.shell("getprop", "ro.build.version.sdk_minor").strip()
    (guest.evidence / "android-version.txt").write_text(f"release={version}\napi={api}\nminor={minor}\n")
    assert version.split(".")[0] == "17" and api == "37", f"Expected Android 17, got {version}/{api}"
    guest.shell("input", "keyevent", "KEYCODE_WAKEUP")
    guest.shell("input", "keyevent", "KEYCODE_HOME")
    stock = wait_for(
        lambda: activity if (activity := guest.home()).startswith("com.android.launcher3/") else None,
        "stock AOSP Home component",
    )
    stock_package = stock.split("/", 1)[0]
    wait_for(lambda: stock_package in guest.current(), "stock AOSP foreground")
    (guest.evidence / "stock-home-component.txt").write_text(stock + "\n")
    guest.install_home(installer, name, apk)
    wait_for(lambda: SETTINGS in guest.current(), "native installer opens Android Home settings")
    assert guest.home() == stock, "Installer must not replace the selected Home itself"

    try:
        guest.choose_home(ACTIVITY)
        wait_for(lambda: guest.home().startswith(PACKAGE + "/"), "guest Home as resolved default")
        home, (_, drawer_button) = expected_ui(
            guest, "Android Agent Home and its drawer control",
            [("text", "ANDROID AGENT"), ("content-desc", "All apps")],
        )
        (guest.evidence / "agent-home.xml").write_bytes(home)
        guest.screenshot("android-agent-home.png")

        guest.tap(drawer_button)
        drawer, (_, search_box) = expected_ui(
            guest, "Android Agent app drawer with Settings",
            [("text", "All apps"), ("content-desc", "Search apps")],
        )
        (guest.evidence / "agent-drawer.xml").write_bytes(drawer)
        guest.screenshot("android-agent-app-drawer.png")

        # Settings can be below the scroll viewport on images with more apps.
        # Capture the unfiltered drawer above; only use search to reach the real app.
        settings_button = control(ET.fromstring(drawer), "content-desc", "Open Settings")
        if settings_button is None:
            guest.tap(search_box)
            guest.shell("input", "text", "Settings")
            _, (settings_button,) = expected_ui(
                guest, "Settings in app drawer search results", [("content-desc", "Open Settings")]
            )
        guest.tap(settings_button)
        wait_for(lambda: SETTINGS in guest.current(), "real system Settings foreground")
        guest.screenshot("android-agent-opened-settings.png")
    finally:
        guest.choose_home(stock)

    wait_for(lambda: guest.home() == stock, "stock Home default restored")
    wait_for(lambda: stock_package in guest.current(), "stock Home visible after restoration")
    guest.screenshot("android-agent-stock-restored.png")
    (guest.evidence / "verified.txt").write_text(
        "Android 17 AOSP booted with KVM; native installation and Home settings, "
        "agent Home, drawer, launch of system Settings "
        "and restoration of the stock AOSP launcher all verified.\n"
    )


if __name__ == "__main__":
    if len(sys.argv) != 6:
        raise SystemExit("Usage: check_guest_home.py ADB AVD INSTALLER APK EVIDENCE")
    folder = Path(sys.argv[5])
    folder.mkdir(parents=True, exist_ok=True)
    verify(Guest(Path(sys.argv[1]), folder), sys.argv[2], Path(sys.argv[3]).resolve(), Path(sys.argv[4]).resolve())
