#!/usr/bin/env python3
"""Exercise app.sh with real backends, isolated data, and temporary ports.

Run after ./app.sh build: python3 tests/app-sh-e2e.py
"""
import json
import os
import socket
import subprocess
import tempfile
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "app.sh"
CLI = ROOT / "src-tauri/bin/development/sag"


def run(env, *args, expect_success=True):
    result = subprocess.run(
        [str(APP), 'personal', *args], cwd=ROOT, env=env, text=True,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=45,
    )
    if (result.returncode == 0) != expect_success:
        raise AssertionError((args, result.returncode, result.stderr))
    return result.stdout.strip()


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def connected(port):
    with socket.socket() as sock:
        return sock.connect_ex(("127.0.0.1", port)) == 0


def main():
    if not CLI.is_file():
        raise SystemExit("Build the development CLI first with ./app.sh build")
    with tempfile.TemporaryDirectory(prefix="super-sag-app-test-") as temp:
        directory = Path(temp)
        port = free_port()
        env = dict(os.environ, SAG_DATA_DIR=str(directory / "data"),
                   SAG_WEB_HOST="127.0.0.1", SAG_WEB_PORT=str(port))
        try:
            # Asking for a code while stopped must not launch a backend.
            run(env, "code", expect_success=False)
            assert not Path(env["SAG_DATA_DIR"]).exists()
            run(env, "start")
            status = json.loads(subprocess.check_output(
                [str(CLI), "api", "status", "--json"], env=env, text=True,
            ))
            assert status["web_running"] and status["web_access_code_required"]
            assert (status["host"], status["port"]) == ("127.0.0.1", port)
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            try:
                opener.open(f"http://127.0.0.1:{port}/web/session", timeout=3)
            except urllib.error.HTTPError as error:
                assert error.code == 401
            else:
                raise AssertionError("The web session did not require an access code")

            code = run(env, "code")
            run(env, "start")
            assert run(env, "code") == code
            run(env, "build", expect_success=False)
            run(dict(env, SAG_WEB_PORT="0"), "restart", expect_success=False)
            assert connected(port)
            run(env, "restart")
            assert run(env, "code") == code
            run(env, "stop")
            assert not connected(port)
            run(env, "code", expect_success=False)
            run(env, "start")
            assert run(env, "code") != code
        finally:
            run(env, "stop")

        invalid = dict(env, SAG_DATA_DIR=str(directory / "invalid"), SAG_WEB_PORT="0")
        run(invalid, "start", expect_success=False)
        assert not Path(invalid["SAG_DATA_DIR"]).exists()
        with socket.socket() as occupied:
            occupied.bind(("127.0.0.1", 0))
            occupied.listen()
            conflict_port = occupied.getsockname()[1]
            conflict = dict(env, SAG_DATA_DIR=str(directory / "conflict"),
                            SAG_WEB_PORT=str(conflict_port))
            try:
                run(conflict, "start", expect_success=False)
                assert connected(conflict_port)
            finally:
                run(conflict, "stop")
    print("app.sh lifecycle, access control, invalid port and port conflict: passed")


if __name__ == "__main__":
    main()
