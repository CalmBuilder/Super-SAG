"""Local preflight for the A3 diagnostic. No browser worker or external model."""
import argparse
import os
from pathlib import Path
import runpy
import tempfile
from types import SimpleNamespace


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    args = parser.parse_args()
    idle = runpy.run_path(str(Path(__file__).with_name("enterprise-p0-idle-e2e.py")))
    os.environ["SAG_TEST_A3_TIMING"] = "1"
    for proxy in (False, True):
        with tempfile.TemporaryDirectory(prefix="sag-a3-check-") as folder:
            root = Path(folder)
            options = SimpleNamespace(binary=args.binary, bundle=None, listen_ip="127.0.0.1",
                                      service_cpus=None, browser_cpus=None, browser_worker=None,
                                      proxy=proxy, mixed=False, load_reduction=True, rounds=0,
                                      accounts_per_tenant=0, documents_per_folder=1, output=root,
                                      audit_export=False, offline=0, ingest_tenant=None)
            if idle["run"](options, root):
                raise RuntimeError("A3 preflight failed")
            print("PASS proxy" if proxy else "PASS direct TLS")


if __name__ == "__main__":
    os.umask(0o077)
    main()
