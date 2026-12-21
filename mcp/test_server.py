#!/usr/bin/env python3
"""Controller and actual MCP stdio regression tests with a fake adb binary."""
import asyncio
import base64
import json
import os
from pathlib import Path
import sys
import tempfile
import textwrap
import unittest
from unittest.mock import patch

from server import Emulator, ToolError, run_bounded


class BridgeTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="keryx-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.adb = self.root / "adb"
        self.adb.write_text("#!" + sys.executable + "\n" + textwrap.dedent(r"""
            import base64, json, os, pathlib, sys
            root = pathlib.Path(__file__).parent
            args = sys.argv[1:]
            assert args[:4] == ['-H','127.0.0.1','-P','5037']
            assert not any(n in os.environ for n in (
                'ADB_SERVER_SOCKET','ANDROID_SERIAL','ADB_VENDOR_KEYS',
                'ANDROID_ADB_SERVER_PORT','ANDROID_ADB_SERVER_ADDRESS'
            ))
            with (root/'calls').open('a') as f:
                f.write(json.dumps(args[4:])+'\n')
            responses = json.loads((root/'fixture').read_text())
            cmd = ' '.join(args[4:])
            if cmd == 'devices -l':
                print(responses['devices'])
            elif cmd == '-s emulator-5554 emu avd name':
                print(responses['avd']+'\r\nOK')
            elif cmd == '-t 18 shell dumpsys activity activities':
                print(responses['foreground'])
            elif cmd == '-t 18 exec-out screencap -p':
                sys.stdout.buffer.write(base64.b64decode(responses['png']))
            elif cmd.startswith('-t 18 shell am start -W '):
                print('Status: ok')
            elif cmd.startswith('-t 18 shell input '):
                pass
            else:
                sys.exit(1)
        """))
        self.adb.chmod(0o755)
        self.fixture = {
            "devices": "List of devices attached\nphone123 device usb:1 transport_id:15\n"
                       "127.0.0.1:5555 device product:abc transport_id:12\n"
                       "emulator-5554 device product:sdk transport_id:18",
            "avd": "Dev_Lite",
            "foreground": "topResumedActivity=ActivityRecord{23a u0 com.example.test/.Main t42}",
            "png": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jNWQAAAAASUVORK5CYII=",
        }
        self.save()
        self.e = Emulator(self.adb, "emulator-5554", "Dev_Lite", ["com.example.test"], screenshot=True)

    def save(self):
        (self.root / "fixture").write_text(json.dumps(self.fixture))

    def calls(self):
        p = self.root / "calls"
        return [json.loads(line) for line in p.read_text().splitlines()] if p.exists() else []

    def test_pin_and_actions(self):
        with patch.dict(os.environ, {
            "ADB_SERVER_SOCKET": "tcp:example.invalid:1234",
            "ANDROID_SERIAL": "usb-should-not-be-used",
            "ADB_VENDOR_KEYS": "/somewhere",
        }):
            self.e.tap(8, 12)
        self.e.swipe(10, 20, 30, 40, 300)
        self.e.key("back")
        self.e.text("Testing 123")
        self.e.open_app("com.example.test")
        self.assertEqual(self.e.screenshot(), base64.b64decode(self.fixture["png"]))
        self.assertIn(["-t", "18", "shell", "input", "tap", "8", "12"], self.calls())
        self.assertIn(["-t", "18", "shell", "input", "swipe", "10", "20", "30", "40", "300"], self.calls())
        self.assertIn(["-t", "18", "shell", "input", "keyevent", "KEYCODE_BACK"], self.calls())
        self.assertIn(["-t", "18", "shell", "input", "text", "Testing%s123"], self.calls())
        self.assertTrue(any("com.example.test" in call for call in self.calls()))

    def test_inputs_fail_before_adb(self):
        for value in ["test;false", "http://abc", "a%b", "a\nb", "a'xyz", "$x", "☺", " " * 6, "a" * 121]:
            with self.subTest(value=value), self.assertRaises(ToolError):
                self.e.text(value)
        for value in [-1, 8192, True, "10"]:
            with self.subTest(value=value), self.assertRaises(ToolError):
                self.e.tap(value, 0)
        for value in [0, 49, 1501]:
            with self.subTest(duration=value), self.assertRaises(ToolError):
                self.e.swipe(1, 1, 2, 2, value)
        with self.assertRaises(ToolError):
            self.e.key("KEYCODE_POWER")
        with self.assertRaises(ToolError):
            self.e.open_app("com.android.settings")
        self.assertEqual(self.calls(), [])

    def test_mismatch_offline_physical_and_remote(self):
        for serial in ["device123", "192.168.0.3:5555", "emulator-5555", "emulator-05554"]:
            with self.subTest(serial=serial), self.assertRaises(ToolError):
                Emulator(self.adb, serial, "Dev_Lite", ["com.example.test"])
        self.fixture["avd"] = "Other_AVD"
        self.save()
        with self.assertRaisesRegex(ToolError, "does not match"):
            self.e.tap(1, 1)
        self.fixture["devices"] = self.fixture["devices"].replace("emulator-5554 device", "emulator-5554 offline")
        self.save()
        with self.assertRaisesRegex(ToolError, "not online"):
            self.e.tap(1, 1)
        self.assertTrue(all("input" not in call for call in self.calls()))

    def test_app_focus_and_screenshots(self):
        self.fixture["foreground"] = "mResumedActivity: ActivityRecord{aa u0 com.android.settings/.Settings t9}"
        self.save()
        with self.assertRaisesRegex(ToolError, "foreground"):
            self.e.text("Testing")
        with self.assertRaisesRegex(ToolError, "foreground"):
            self.e.screenshot()
        self.fixture["foreground"] = "mResumedActivity: ActivityRecord{aa u0 com.example.test/.Main t9}"
        self.fixture["png"] = "YWJj"
        self.save()
        with self.assertRaisesRegex(ToolError, "PNG"):
            self.e.screenshot()
        with self.assertRaisesRegex(ToolError, "disabled"):
            Emulator(self.adb, "emulator-5554", "Dev_Lite", ["com.example.test"]).screenshot()

    def test_io_timeout_and_size(self):
        with self.assertRaisesRegex(ToolError, "size"):
            run_bounded([sys.executable, "-c", "print('a' * 1000)"], max_bytes=50, timeout=3.0)
        with self.assertRaisesRegex(ToolError, "timed out"):
            run_bounded([sys.executable, "-c", "import time; time.sleep(5)"], max_bytes=100, timeout=0.3)

    def test_real_mcp_sdk_stdio_fake_emulator(self):
        try:
            from mcp import ClientSession, StdioServerParameters
            from mcp.client.stdio import stdio_client
        except ImportError:
            self.skipTest("MCP client SDK not installed")

        async def check():
            cfg = StdioServerParameters(
                command=sys.executable,
                args=[
                    str(Path(__file__).with_name("server.py").resolve()), "--adb", str(self.adb),
                    "--serial", "emulator-5554", "--avd", "Dev_Lite", "--package", "com.example.test",
                    "--screenshots",
                ],
            )
            async with stdio_client(cfg) as (r, w):
                async with ClientSession(r, w) as client:
                    await client.initialize()
                    resp = await client.list_tools()
                    self.assertEqual(
                        {t.name for t in resp.tools},
                        {"open_app", "tap", "swipe", "navigation_key", "type_test_text", "screenshot"},
                    )
                    tap = await client.call_tool("tap", {"x": 15, "y": 20})
                    self.assertFalse(tap.isError, repr(tap))
                    blocked = await client.call_tool("tap", {"x": "15", "y": 20})
                    self.assertTrue(blocked.isError)
                    image = await client.call_tool("screenshot", {})
                    self.assertFalse(image.isError, repr(image))
                    self.assertEqual(image.content[0].mimeType, "image/png")
        asyncio.run(asyncio.wait_for(check(), timeout=15))


if __name__ == "__main__":
    unittest.main()
