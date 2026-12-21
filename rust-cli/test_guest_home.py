"""Entry-point contract tests for the opt-in Home helper. Android SDK is a fixture."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent
BIN = Path(os.environ.get("ANDROID_AGENT_HOME_BIN", ROOT / "target/debug/android-agent-home")).resolve()
PKG = "io.github.maftuuh1922.agenthome"
AVD = "Android17_API37.2"
FIXTURE = r'''#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
args=sys.argv[1:]
which=Path(sys.argv[0]).name
with open(os.environ["TRACE"],"a") as f:
    print(json.dumps([which,*args]),file=f)
if which=="apkanalyzer":
    assert args[:2]==["manifest","application-id"]
    assert Path(args[2]).read_bytes()==b"trusted staging fixture"
    if os.environ.get("SWAP_SOURCE"):
        Path(os.environ["SOURCE"]).write_text("replaced after analyzer")
    print(os.environ["PACKAGE"])
    sys.exit(0)
assert args[:4]==["-H","127.0.0.1","-P","5037"], args
for name in ["ANDROID_SERIAL","ANDROID_ADB_SERVER_PORT","ANDROID_ADB_SERVER_ADDRESS","ADB_SERVER_SOCKET"]:
    assert name not in os.environ
args=args[4:]
if args==["devices","-l"]:
    print(os.environ["DEVICES"])
    sys.exit(0)
if args[:1]==["-s"]:
    assert args[2:]==["emu","avd","name"]
    names=json.loads(os.environ["AVDS"])
    if args[1] not in names:
        sys.exit(1)
    print(names[args[1]])
    print("OK")
    sys.exit(0)
assert args[0]=="-t" and args[1]=="3",args
args=args[2:]
match args:
    case ["get-serialno"]: print(os.environ.get("REPORTED_SERIAL","emulator-5554"))
    case ["shell","getprop","ro.kernel.qemu"]: print(os.environ.get("QEMU","1"))
    case ["shell","getprop","ro.boot.qemu"]: print(os.environ.get("BOOT_QEMU","0"))
    case ["shell","getprop","sys.boot_completed"]: print(os.environ.get("BOOT","1"))
    case ["shell","am","get-current-user"]: print(os.environ.get("CURRENT_USER","0"))
    case ["shell","pm","path","--user","0",pkg]:
        assert pkg==os.environ["HOME_PACKAGE"]
        if os.environ.get("ABSENT"):
            sys.exit(1)
        print("package:/data/app/home/base.apk")
    case ["install","-r","--user","0",apk]:
        assert Path(apk).is_absolute() and Path(apk).read_bytes()==b"trusted staging fixture"
        assert Path(apk)!=Path(os.environ["SOURCE"])
        print("Success")
    case ["shell","am","start","-W","--user","0","-a","android.settings.HOME_SETTINGS"]:
        print("Status: ok")
    case _: raise AssertionError(args)
'''

class HomeContract(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        t=Path(self.tmp.name)
        sdk=t/"sdk with spaces"
        self.trace=t/"trace"
        self.trace.touch()
        self.apk=t/"trusted home.apk"
        self.apk.write_bytes(b"trusted staging fixture")
        self.env=os.environ.copy()
        self.env.update(ANDROID_HOME=str(sdk), HOME=str(t), TMPDIR=str(t),
                        TRACE=str(self.trace), PACKAGE=PKG, HOME_PACKAGE=PKG, SOURCE=str(self.apk),
                        AVDS=json.dumps({"emulator-5554":AVD}),
                        DEVICES="List of devices attached\nemulator-5554 device product:sdk transport_id:3\n",
                        ANDROID_SERIAL="other-device", ANDROID_ADB_SERVER_PORT="9876",
                        ANDROID_ADB_SERVER_ADDRESS="192.0.2.1", ADB_SERVER_SOCKET="tcp:192.0.2.1:9876")
        for path in [sdk/"platform-tools/adb", sdk/"cmdline-tools/latest/bin/apkanalyzer"]:
            path.parent.mkdir(parents=True,exist_ok=True)
            path.write_text(FIXTURE)
            path.chmod(0o700)

    def run_cli(self, *args, ok=True):
        p=subprocess.run([str(BIN),*args],env=self.env,capture_output=True,text=True,timeout=10)
        self.assertEqual(p.returncode==0,ok,p.stderr or p.stdout)
        return p

    def install(self,*args,ok=True):
        return self.run_cli("install","--avd",AVD,"--apk",str(self.apk),"--confirm",*args,ok=ok)

    def trace_rows(self):
        return [json.loads(l) for l in self.trace.read_text().splitlines()]

    def did(self, name):
        return any(name in r for r in self.trace_rows())

    def test_unique_exact_avd_with_no_guest_write(self):
        result=self.run_cli("check","--avd",AVD)
        self.assertEqual(result.stdout,f"READY\temulator-5554\t{AVD}\n")
        self.assertFalse(self.did("install") or self.did("start"))

    def test_default_install_does_not_open_or_set_home(self):
        self.assertEqual(self.install().stdout,f"INSTALLED\t{PKG}\n")
        self.assertTrue(self.did("install"))
        self.assertFalse(self.did("start"))

    def test_open_settings_requires_opt_in(self):
        got=self.install("--open-settings").stdout
        self.assertEqual(got,f"INSTALLED\t{PKG}\nSETTINGS\t{PKG}\n")
        self.assertTrue(self.did("android.settings.HOME_SETTINGS"))
        self.assertFalse(self.did("set-home-activity") or self.did("add-role-holder"))

    def test_missing_approval_never_calls_sdk(self):
        self.run_cli("install","--avd",AVD,"--apk",str(self.apk),ok=False)
        self.assertEqual(self.trace_rows(),[])

    def test_rejects_unrelated_package_before_install(self):
        self.env["PACKAGE"]="unrelated.package"
        self.install(ok=False)
        self.assertFalse(self.did("install") or self.did("devices"))

    def test_ignores_non_emulator_and_refuses_duplicate_avd(self):
        self.env["DEVICES"]+="usb-device device transport_id:4\nemulator-5556 device transport_id:5\n"
        self.env["AVDS"]=json.dumps({"emulator-5554":AVD,"emulator-5556":AVD})
        self.install(ok=False)
        self.assertFalse(self.did("usb-device"))
        self.assertFalse(self.did("install") or self.did("start"))

    def test_rejects_mismatched_console_name_with_explicit_serial(self):
        self.env["AVDS"]=json.dumps({"emulator-5554":"AnotherAvd"})
        self.run_cli("settings","emulator-5554","--avd",AVD,"--confirm",ok=False)
        self.assertFalse(self.did("start"))

    def test_never_changes_unbooted_or_secondary_user(self):
        self.env["BOOT"]="0"
        self.install(ok=False)
        self.env.update(BOOT="1",CURRENT_USER="10")
        self.install(ok=False)
        self.assertFalse(self.did("install"))

    def test_refuses_physical_property_even_for_serial_shaped_like_emulator(self):
        self.env["QEMU"]="0"
        self.install(ok=False)
        self.assertFalse(self.did("install"))

    def test_settings_fails_closed_if_home_app_absent(self):
        self.env["ABSENT"]="1"
        self.run_cli("settings","--avd",AVD,"--confirm",ok=False)
        self.assertFalse(self.did("start"))

    def test_install_uses_same_staged_copy_that_was_inspected(self):
        self.env["SWAP_SOURCE"]="1"
        self.install()
        self.assertEqual(self.apk.read_text(),"replaced after analyzer")

if __name__=="__main__":
    unittest.main()
