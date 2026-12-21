"""Uji kontrak CLI; Android SDK/ADB/Zenity diganti dengan binari fixture."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ENTRY = Path(__file__).resolve().parents[1] / "keryx-android"
STUB = r"""#!/usr/bin/env python3
import json, os, sys
name = os.path.basename(sys.argv[0])
args = sys.argv[1:]
with open(os.environ['TRACE'], 'a') as f:
    print(json.dumps([name, *args]), file=f)
if name == 'emulator' and args == ['-list-avds']:
    print(os.environ.get('AVDS', 'Dev_Play\nLegacy_AOSP'))
elif name == 'emulator' and args == ['-accel-check']:
    print('test: acceleration check')
    sys.exit(int(os.environ.get('ACCEL', 0)))
elif name == 'zenity':
    if os.environ.get('CANCEL') == '1':
        sys.exit(1)
    print('Lite' if '--column=Profil' in args else 'Dev_Play')
elif name == 'adb':
    sys.exit(int(os.environ.get('ADB_RESULT', 0)))
"""


class Commands(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.sdk = self.root / 'sdk with space'
        self.bin = self.root / 'bin'
        self.trace = self.root / 'trace'
        self.trace.touch()
        self.bin.mkdir()
        for file in ('bash', 'python3', 'grep', 'uname', 'cat'):
            import shutil
            (self.bin / file).symlink_to(shutil.which(file))
        for path in [self.sdk / 'emulator/emulator', self.sdk / 'platform-tools/adb', self.bin / 'zenity']:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(STUB)
            path.chmod(0o755)
        self.env = {'ANDROID_HOME': str(self.sdk), 'HOME': str(self.root),
                    'PATH': str(self.bin), 'TRACE': str(self.trace)}

    def cli(self, *args, ok=True):
        p = subprocess.run([str(ENTRY), *args], cwd=self.root, capture_output=True,
                           text=True, env=self.env, timeout=5)
        if ok:
            self.assertEqual(p.returncode, 0, p.stderr)
        else:
            self.assertNotEqual(p.returncode, 0, p.stdout)
        return p

    def trace_calls(self):
        return [json.loads(line) for line in self.trace.read_text().splitlines()]

    def test_help_without_sdk(self):
        self.env['ANDROID_HOME'] = str(self.root / 'missing')
        self.assertIn('doctor', self.cli('help').stdout)

    def test_doctor_success(self):
        self.assertIn('Dev_Play', self.cli('doctor').stdout)
        self.assertIn(['emulator', '-accel-check'], self.trace_calls())

    def test_doctor_missing_sdk(self):
        self.env['ANDROID_HOME'] = str(self.root / 'missing')
        self.assertIn('Android Emulator belum ditemukan', self.cli('doctor', ok=False).stdout)

    def test_doctor_unaccelerated(self):
        self.env['ACCEL'] = '1'
        self.cli('doctor', ok=False)

    def test_empty_avds(self):
        self.env['AVDS'] = ''
        self.cli('doctor', ok=False)
        self.cli('run', 'Dev_Play', ok=False)

    def test_list(self):
        self.assertEqual(self.cli('list').stdout.splitlines(), ['Dev_Play', 'Legacy_AOSP'])

    def test_standard(self):
        self.cli('run', 'Dev_Play')
        self.assertEqual(self.trace_calls()[-1], ['emulator', '-avd', 'Dev_Play', '-gpu', 'auto'])

    def test_combined_options(self):
        self.cli('run', 'Dev_Play', '--lite', '--headless', '--software', '--cold')
        a = self.trace_calls()[-1]
        self.assertEqual(a[a.index('-cores') + 1], '2')
        self.assertEqual(a[a.index('-memory') + 1], '2048')
        self.assertEqual(a[a.index('-gpu') + 1], 'software')
        self.assertIn('-no-window', a)
        self.assertIn('-no-snapshot-load', a)
        self.assertNotIn('-wipe-data', a)

    def test_reject_unknown_avd(self):
        self.cli('run', 'Dev', ok=False)
        self.assertFalse(any('-avd' in row for row in self.trace_calls()))

    def test_reject_unrecognized_option(self):
        self.cli('run', 'Dev_Play', '--bogus', ok=False)
        self.assertEqual(self.trace_calls(), [])

    def test_list_devices(self):
        self.cli('devices')
        self.assertEqual(self.trace_calls(), [['adb', 'devices', '-l']])

    def test_install_apk_in_path_with_space(self):
        apk = self.root / 'my debug.apk'
        apk.touch()
        self.cli('install', 'emulator-5554', apk.name)
        self.assertEqual(self.trace_calls(), [['adb', '-s', 'emulator-5554', 'install', '-r', str(apk)]])

    def test_install_no_such_file(self):
        self.cli('install', 'emulator-5554', 'missing.apk', ok=False)
        self.assertEqual(self.trace_calls(), [])

    def test_reject_physical_device(self):
        self.cli('logs', 'physical-device-1', ok=False)
        self.assertEqual(self.trace_calls(), [])

    def test_logcat_filters(self):
        self.cli('logs', 'emulator-5554', 'ActivityManager:I', '*:S')
        self.assertEqual(self.trace_calls(), [['adb', '-s', 'emulator-5554', 'logcat', 'ActivityManager:I', '*:S']])

    def test_adb_failure_propagates(self):
        self.env['ADB_RESULT'] = '7'
        self.assertEqual(self.cli('devices', ok=False).returncode, 7)

    def test_gui_lite_routing(self):
        self.cli('choose')
        self.assertEqual(self.trace_calls()[-1], ['emulator','-avd','Dev_Play','-gpu','auto','-cores','2','-memory','2048'])

    def test_gui_cancel(self):
        self.env['CANCEL'] = '1'
        self.cli('choose')
        self.assertFalse(any('-avd' in row for row in self.trace_calls()))


if __name__ == '__main__':
    unittest.main()
