#!/usr/bin/env python3
"""Run isolated enterprise smoke tests, with no remote model or live tenant."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def digest(binary):
    with binary.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True, help="new report directory")
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    output = args.output.resolve()
    output.mkdir(mode=0o700, parents=True, exist_ok=False)
    checksum = digest(binary)
    result = {"sha256": checksum, "tests": {}, "passed": False}
    report = output / "result.json"
    with tempfile.TemporaryDirectory(prefix="sag-enterprise-check-") as directory:
        env = {k: v for k, v in os.environ.items() if not k.startswith("SAG_")}
        env.update(TMPDIR=directory, XDG_CONFIG_HOME=directory, APPDATA=directory)
        for name in ["transport", "diagnose", "admission", "program", "fold", "headers", "operations"]:
            cmd = [sys.executable, "-B", f"tests/enterprise-{name}-e2e.py"]
            if name == "transport":
                cmd = ["node", "--test", "tests/enterprise-p0-transport.test.cjs"]
            elif name == "headers":
                cmd = [sys.executable, "-B", "tests/enterprise-p1-headers.py",
                       "--binary", str(binary), "--output", str(output / "headers.json")]
            elif name != "diagnose":
                cmd.extend(["--binary", str(binary)])
            if digest(binary) != checksum:
                raise RuntimeError("验收程序已更换")
            with (output / (name + ".log")).open("xb") as log:
                status = subprocess.run(cmd, cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT).returncode
            result["tests"][name] = status
            report.write_text(json.dumps(result, indent=2) + "\n")
            print(name, "PASS" if not status else "FAIL", flush=True)
    result["passed"] = digest(binary) == checksum and not any(result["tests"].values())
    report.write_text(json.dumps(result, indent=2) + "\n")
    return int(not result["passed"])


if __name__ == "__main__":
    os.umask(0o077)
    sys.exit(main())
