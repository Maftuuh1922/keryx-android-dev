"""Test the interactive setup through production entry point, with a temporary SDK."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

SETUP = Path(__file__).resolve().parents[1] / "setup-avd.sh"
PACKAGES = """
Installed packages:
  Path | Version | Description | Location
  system-images;android-999;google_apis_playstore;x86_64 | 1 | Installed preview
Available Packages:
  system-images;android-28;google_apis_playstore;x86_64 | 1 | Android
  system-images;android-35;google_apis_playstore;x86_64 | 1 | Android
  system-images;android-30;google_apis_playstore;x86_64 | 1 | Android
  system-images;android-36;google_apis_playstore;x86_64 | 1 | Android
  system-images;android-29;google_apis_playstore;x86_64 | 1 | Android
  system-images;android-900;google_apis_playstore;arm64-v8a | 1 | ARM
  system-images;android-901;google_apis;x86_64 | 1 | Google APIs
  system-images;android-902-ext5;google_apis_playstore;x86_64 | 1 | Extension
  system-images;android-Codename;google_apis_playstore;x86_64 | 1 | Preview
  other-package | 1 | system-images;android-999;google_apis_playstore;x86_64
"""
STUB = r"""#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
tool = Path(sys.argv[0]).name
args = sys.argv[1:]
root = Path(os.environ['ANDROID_HOME'])
with open(os.environ['TRACE'], 'a') as f:
    print(json.dumps([tool, *args]), file=f)
if tool == 'sdkmanager' and '--list' in args:
    print(os.environ['PACKAGES'])
    sys.exit(int(os.environ.get('LIST_STATUS', 0)))
if tool == 'sdkmanager' and '--install' in args:
    if os.environ.get('DECLINE') == '1':
        sys.exit(0)
    for p in args[args.index('--install') + 1:]:
        if p in ('emulator', 'platform-tools'):
            path = root / p / ('emulator' if p == 'emulator' else 'adb')
            path.parent.mkdir(parents=True)
            path.touch()
            path.chmod(0o755)
        elif p.startswith('system-images;'):
            path = root.joinpath(*p.split(';'))
            path.mkdir(parents=True)
            for file in ('source.properties', 'system.img'):
                (path / file).touch()
    sys.exit(0)
existing = Path(os.environ['EXISTING'])
if tool == 'avdmanager' and args == ['list', 'avd', '-c']:
    print(existing.read_text(), end='')
    sys.exit(0)
if tool == 'avdmanager' and args[:2] == ['create', 'avd']:
    assert '--force' not in args and '-f' not in args
    assert sys.stdin.read() == 'no\n'
    with existing.open('a') as f:
        print(args[args.index('--name') + 1], file=f)
    sys.exit(0)
sys.exit(9)
"""


class Setup(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.sdk = self.root / 'sdk with spaces'
        tools = self.sdk / 'cmdline-tools/latest/bin'
        tools.mkdir(parents=True)
        for name in ('sdkmanager', 'avdmanager'):
            tool = tools / name
            tool.write_text(STUB)
            tool.chmod(0o755)
        self.existing = self.root / 'existing'
        self.trace = self.root / 'trace'
        self.existing.touch()
        self.trace.touch()
        self.env = {
            'PATH': os.environ['PATH'],
            'HOME': str(self.root), 'ANDROID_HOME': str(self.sdk),
            'EXISTING': str(self.existing), 'TRACE': str(self.trace), 'PACKAGES': PACKAGES,
        }

    def cli(self, typed, ok=True):
        p = subprocess.run([str(SETUP)], cwd=self.root, capture_output=True,
                           text=True, env=self.env, input=typed, timeout=5)
        if ok:
            self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        else:
            self.assertNotEqual(p.returncode, 0, p.stdout)
        return p

    def calls(self):
        return [json.loads(line) for line in self.trace.read_text().splitlines()]

    def writes(self):
        return [row for row in self.calls() if '--install' in row or 'create' in row]

    def test_lite_prefers_30_and_confirms(self):
        p = self.cli('1\n\nya\n')
        self.assertIn('system-images;android-30;google_apis_playstore;x86_64', p.stdout)
        self.assertIn('./keryx-android run Keryx_Lite_API30 --lite', p.stdout)
        self.assertEqual(self.existing.read_text(), 'Keryx_Lite_API30\n')
        self.assertIn('--channel=0', self.calls()[0])
        self.assertEqual(len(self.writes()), 2)

    def test_latest_uses_highest_numeric_google_play_package(self):
        p = self.cli('2\nMyLatest\ny\n')
        self.assertIn('system-images;android-36;google_apis_playstore;x86_64', p.stdout)
        self.assertNotIn('--lite', p.stdout)
        self.assertEqual(self.existing.read_text(), 'MyLatest\n')

    def test_lite_falls_back_to_lowest_eligible_package(self):
        self.env['PACKAGES'] = PACKAGES.replace('android-30;', 'android-27;')
        p = self.cli('1\n\nY\n')
        self.assertIn('Keryx_Lite_API28', p.stdout)

    def test_current_android_cli_wrapper_slash_paths(self):
        self.env['PACKAGES'] = """
Installed packages:
  system-images/android-999/google_apis_playstore/x86_64  1  Installed preview
Available packages:
  system-images/android-36/google_apis_playstore/x86_64  1  Android
  system-images/android-37/google_apis_playstore/arm64-v8a  1  ARM
  system-images/android-35/google_apis_playstore/x86_64  1  Android
"""
        p = self.cli('2\n\nno\n')
        self.assertIn('system-images;android-36;google_apis_playstore;x86_64', p.stdout)
        self.assertEqual(self.writes(), [])

    def test_cancel_before_network_or_confirm(self):
        self.assertIn('Dibatalkan', self.cli('0\n').stdout)
        self.assertEqual(self.calls(), [])
        self.assertIn('Dibatalkan', self.cli('2\n\ntidak\n').stdout)
        self.assertEqual(self.writes(), [])

    def test_no_confirmation_on_eof(self):
        self.cli('1\n\n')
        self.assertEqual(self.writes(), [])

    def test_missing_or_failed_catalogue(self):
        self.env['PACKAGES'] = 'system-images;android-preview;google_apis_playstore;x86_64 | 1 | Android'
        self.assertIn('Tidak ada image', self.cli('2\n', ok=False).stderr)
        self.env['LIST_STATUS'] = '2'
        self.assertIn('Gagal membaca katalog SDK', self.cli('2\n', ok=False).stderr)
        self.assertEqual(self.writes(), [])

    def test_unsafe_name_rejected(self):
        for name in ('--force', '../override', 'a b', 'a' * 65):
            with self.subTest(name=name):
                self.assertIn('Nama tidak valid', self.cli(f'1\n{name}\nya\n', ok=False).stderr)
        self.assertEqual(self.writes(), [])

    def test_existing_avd_and_broken_avd_are_never_replaced(self):
        self.existing.write_text('Taken\n')
        self.assertIn('sudah ada', self.cli('1\nTaken\ny\n', ok=False).stderr)
        dir_ = self.root / '.android/avd'
        dir_.mkdir(parents=True)
        (dir_ / 'Broken.ini').symlink_to('nonexistent')
        self.assertIn('sudah ada', self.cli('1\nBroken\ny\n', ok=False).stderr)
        self.assertEqual(self.writes(), [])

    def test_unavailable_license_or_partial_download_does_not_create(self):
        self.env['DECLINE'] = '1'
        p = self.cli('2\n\ny\n', ok=False)
        self.assertIn('Paket belum lengkap', p.stderr)
        self.assertEqual(len(self.writes()), 1)
        self.assertEqual(self.existing.read_text(), '')

    def test_installed_sdk_and_image_are_not_reinstalled(self):
        self.cli('2\nFirst_AVD\ny\n')
        self.trace.write_text('')
        self.cli('2\nSecond_AVD\ny\n')
        self.assertEqual(len(self.writes()), 1)
        self.assertIn('create', self.writes()[0])


if __name__ == '__main__':
    unittest.main()
