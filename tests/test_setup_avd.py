"""Test setup modes through the production entry point, with a temporary SDK."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

# Set this to the path of the Rust binary to verify the same CLI contract.
SETUP = Path(os.environ.get("ANDROID_AGENT_PROVISION_TEST_BIN",
                             Path(__file__).resolve().parents[1] / "setup-avd.sh")).resolve()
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
  system-images;android-32;default;x86_64 | 1 | AOSP
  system-images;android-35;default;x86_64 | 1 | AOSP
  system-images;android-900;default;arm64-v8a | 1 | ARM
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
    if os.environ.get('STDIN_CLOSED') == '1':
        assert sys.stdin.read() == '', 'Background SDK unexpectedly received user input'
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

    def cli(self, typed, *args, ok=True):
        p = subprocess.run([str(SETUP), *args], cwd=self.root, capture_output=True,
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
        p = self.cli('1\n\n\nya\n')
        self.assertIn('system-images;android-30;google_apis_playstore;x86_64', p.stdout)
        self.assertIn('run Keryx_Lite_API30 --lite', p.stdout)
        self.assertEqual(self.existing.read_text(), 'Keryx_Lite_API30\n')
        self.assertIn('--channel=0', self.calls()[0])
        self.assertEqual(len(self.writes()), 2)

    def test_latest_uses_highest_numeric_google_play_package(self):
        p = self.cli('2\n\nMyLatest\ny\n')
        self.assertIn('system-images;android-36;google_apis_playstore;x86_64', p.stdout)
        self.assertNotIn('--lite', p.stdout)
        self.assertEqual(self.existing.read_text(), 'MyLatest\n')

    def test_lite_falls_back_to_lowest_eligible_package(self):
        self.env['PACKAGES'] = PACKAGES.replace('android-30;', 'android-27;')
        p = self.cli('1\n\n\nY\n')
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
        p = self.cli('2\n\n\nno\n')
        self.assertIn('system-images;android-36;google_apis_playstore;x86_64', p.stdout)
        self.assertEqual(self.writes(), [])

    def test_cancel_before_network_or_confirm(self):
        self.assertIn('Dibatalkan', self.cli('0\n').stdout)
        self.assertEqual(self.calls(), [])
        self.assertIn('Dibatalkan', self.cli('2\n\n\ntidak\n').stdout)
        self.assertEqual(self.writes(), [])

    def test_no_confirmation_on_eof(self):
        self.cli('1\n\n\n')
        self.assertEqual(self.writes(), [])

    def test_missing_or_failed_catalogue(self):
        self.env['PACKAGES'] = 'system-images;android-preview;google_apis_playstore;x86_64 | 1 | Android'
        self.assertIn('Tidak ada image', self.cli('2\n\n', ok=False).stderr)
        self.env['LIST_STATUS'] = '2'
        self.assertIn('Gagal membaca katalog SDK', self.cli('2\n\n', ok=False).stderr)
        self.assertEqual(self.writes(), [])

    def test_unsafe_name_rejected(self):
        for name in ('--force', '../override', 'a b', 'a' * 65):
            with self.subTest(name=name):
                self.assertIn('Nama tidak valid', self.cli(f'1\n\n{name}\nya\n', ok=False).stderr)
        self.assertEqual(self.writes(), [])

    def test_existing_avd_and_broken_avd_are_never_replaced(self):
        self.existing.write_text('Taken\n')
        self.assertIn('sudah ada', self.cli('1\n\nTaken\ny\n', ok=False).stderr)
        dir_ = self.root / '.android/avd'
        dir_.mkdir(parents=True)
        (dir_ / 'Broken.ini').symlink_to('nonexistent')
        self.assertIn('sudah ada', self.cli('1\n\nBroken\ny\n', ok=False).stderr)
        self.assertEqual(self.writes(), [])

    def test_unavailable_license_or_partial_download_does_not_create(self):
        self.env['DECLINE'] = '1'
        p = self.cli('2\n\n\ny\n', ok=False)
        self.assertIn('Paket belum lengkap', p.stderr)
        self.assertEqual(len(self.writes()), 1)
        self.assertEqual(self.existing.read_text(), '')

    def test_installed_sdk_and_image_are_not_reinstalled(self):
        self.cli('2\n\nFirst_AVD\ny\n')
        self.trace.write_text('')
        self.cli('2\n\nSecond_AVD\ny\n')
        self.assertEqual(len(self.writes()), 1)
        self.assertIn('create', self.writes()[0])


    def test_preflight_returns_tsv_and_no_download(self):
        p = self.cli('', '--check')
        got = dict(line.split('\t', 1) for line in p.stdout.splitlines())
        self.assertEqual(got['SDK'], str(self.sdk))
        self.assertEqual(got['TOOLS'], str(self.sdk / 'cmdline-tools/latest/bin'))
        self.assertIn(got['KVM'], ('missing', 'ready', 'denied'))
        self.assertEqual(self.calls(), [])

    def test_preflight_missing_sdk_is_actionable(self):
        self.env['ANDROID_HOME'] = str(self.root / 'no-sdk')
        p = self.cli('', '--check', ok=False)
        self.assertIn('developer.android.com/tools/sdkmanager', p.stderr)
        self.assertEqual(self.calls(), [])

    def test_aosp_latest_plan_is_read_only(self):
        p = self.cli('', '--plan', '--profile', 'latest', '--image', 'aosp')
        self.assertEqual(p.stdout.splitlines(), [
            'API\t35', 'PACKAGE\tsystem-images;android-35;default;x86_64',
            'NAME\tKeryx_Latest_API35_AOSP', 'DOWNLOAD\temulator',
            'DOWNLOAD\tplatform-tools', 'DOWNLOAD\tsystem-images;android-35;default;x86_64',
        ])
        self.assertEqual(self.writes(), [])

    def test_minor_api_is_ranked_and_used_in_exact_avd_package(self):
        self.env['PACKAGES'] += '''
  system-images;android-37.0;default;x86_64 | 1 | AOSP
  system-images/android-37.2/default/x86_64  1  Android QPR2
  system-images/android-38.0-ext2/default/x86_64  1  Not a stable API ID
  system-images/android-39.1-preview/default/x86_64  1  Preview
'''
        p = self.cli('', '--plan', '--profile', 'latest', '--image', 'aosp')
        pkg = 'system-images;android-37.2;default;x86_64'
        name = 'Keryx_Latest_API37.2_AOSP'
        self.assertIn('API\t37.2', p.stdout.splitlines())
        self.assertIn(f'PACKAGE\t{pkg}', p.stdout.splitlines())
        self.assertIn(f'NAME\t{name}', p.stdout.splitlines())
        self.accept_in_fixture()
        p = self.cli('', *self.create_args(package=pkg, name=name), '--confirm')
        self.assertEqual(p.stdout, f'AVD\t{name}\n')
        self.assertTrue((self.sdk / 'system-images/android-37.2/default/x86_64/system.img').is_file())
        self.assertEqual(self.existing.read_text(), f'{name}\n')

    def test_interactive_can_create_aosp_lite(self):
        p = self.cli('1\n2\n\nya\n')
        self.assertIn('system-images;android-32;default;x86_64', p.stdout)
        self.assertIn('Keryx_Lite_API32_AOSP --lite', p.stdout)

    def create_args(self, image='aosp', package='system-images;android-35;default;x86_64', name='UiAVD'):
        return ['--create', '--profile', 'latest', '--image', image, '--package', package, '--name', name]

    def accept_in_fixture(self):
        lic = self.sdk / 'licenses/android-sdk-license'
        lic.parent.mkdir(parents=True, exist_ok=True)
        lic.write_text('test-fixture-only\n')

    def test_gui_create_requires_confirmation_before_network(self):
        p = self.cli('', *self.create_args(), ok=False)
        self.assertIn('konfirmasi eksplisit', p.stderr)
        self.assertEqual(self.calls(), [])

    def test_gui_rejects_mismatched_confirmed_package(self):
        p = self.cli('', *self.create_args(package='system-images;android-36;google_apis_playstore;x86_64'),
                     '--confirm', ok=False)
        self.assertIn('Katalog SDK berubah', p.stderr)
        self.assertEqual(self.writes(), [])

    def test_gui_validates_name_before_network(self):
        p = self.cli('', *self.create_args(name='--force'), '--confirm', ok=False)
        self.assertIn('Nama tidak valid', p.stderr)
        self.assertEqual(self.calls(), [])

    def test_gui_license_missing_does_not_start_download(self):
        p = self.cli('y\n', *self.create_args(), '--confirm', ok=False)
        self.assertIn('Persetujuan lisensi Android SDK belum ditemukan', p.stderr)
        self.assertEqual(self.writes(), [])

    def test_gui_download_stdin_empty_even_if_gui_feeds_input(self):
        self.accept_in_fixture()
        self.env['STDIN_CLOSED'] = '1'
        p = self.cli('y\n', *self.create_args(), '--confirm')
        self.assertEqual('AVD\tUiAVD\n', p.stdout)
        self.assertEqual('UiAVD\n', self.existing.read_text())
        p = self.cli('', '--plan', '--profile', 'latest', '--image', 'aosp')
        self.assertNotIn('DOWNLOAD\t', p.stdout)

    def test_gui_create_from_installed_image_needs_no_new_license_prompt(self):
        self.cli('2\n2\nTerminalAVD\ny\n')
        self.trace.write_text('')
        self.cli('', *self.create_args(), '--confirm')
        self.assertEqual(len(self.writes()), 1)
        self.assertIn('create', self.writes()[0])


if __name__ == '__main__':
    unittest.main()
