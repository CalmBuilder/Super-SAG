"""Check the optional Linux test debugger with a throwaway executable and no service data."""
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time

from enterprise_p0_debug import DebugService


def main():
    with tempfile.TemporaryDirectory(prefix="sag-debug-check-") as directory:
        root = Path(directory)
        binary = root / "child"
        subprocess.run(["cc", "-g", "-x", "c", "-", "-o", binary], check=True, text=True, input="""
            #include <signal.h>
            #include <stdio.h>
            #include <unistd.h>
            static void stop(int s) { _exit(0); }
            int main(void) {
                signal(SIGTERM, stop);
                puts("fixture ready");
                fflush(stdout);
                sleep(30);
                return 1;
            }
        """)
        for case in ("normal", "trap"):
            output = root / case
            output.mkdir(mode=0o700)
            path = output / "log"
            report = output / "service-stacks.json"
            with path.open("xb") as log:
                command = [str(binary), "enterprise", "serve", "--host", "127.0.0.1", "unused-test-argument"]
                service = DebugService(command, binary, dict(os.environ), log, output, None)
                try:
                    deadline = time.monotonic() + 5
                    while b"fixture ready" not in path.read_bytes():
                        if service.poll() is not None or time.monotonic() > deadline:
                            raise RuntimeError("fixture failed to start")
                        time.sleep(.02)
                    if case == "normal":
                        service.terminate()
                        code = service.wait(timeout=10)
                        assert code == 0 and not report.exists()
                    else:
                        signal.pidfd_send_signal(service.handle, signal.SIGTRAP)
                        code = service.wait(timeout=10)
                        assert code == -signal.SIGTRAP
                        raw = report.read_text()
                        result = json.loads(raw)
                        assert result["signal"] == "SIGTRAP" and result["mappings"]
                        assert result["fault_tid"] == result["pid"] == service.pid
                        assert "unused-test-argument" not in raw
                        assert any(frame["symbol"] == "main" for frame in result["threads"][0]["frames"])
                    print(case, "PASS", code)
                finally:
                    service.kill()
                    service.wait(timeout=10)


if __name__ == "__main__":
    os.umask(0o077)
    main()
