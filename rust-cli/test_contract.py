"""Run the common CLI contract suite against a previously built native binary."""
import importlib.util
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SUITE = ROOT.parent / "tests" / "test_cli.py"
if __name__ == "__main__":
    native = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "target/release/android-agent"
    if not native.is_file():
        sys.exit("Build first: cargo build --release --locked")
    spec = importlib.util.spec_from_file_location("cli_contract", SUITE)
    suite = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(suite)
    suite.ENTRY = native
    result = unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromModule(suite))
    sys.exit(0 if result.wasSuccessful() else 1)
