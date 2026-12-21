"""Opt-in stack recording for a disposable, local benchmark service on Linux."""
import json
import os
from pathlib import Path
import signal
import subprocess
import time


def trace_child():
    import gdb

    root = Path(os.environ["SAG_TEST_DEBUG_OUTPUT"])
    gdb.execute("starti")
    child = gdb.selected_inferior()
    ready = root / "debug-child.tmp"
    with ready.open("x") as stream:
        json.dump({"pid": child.pid, "diagnostic_only": True}, stream)

    ready.rename(root / "debug-child.json")

    gdb.execute("continue")
    if child.pid:
        # GDB can report a real SIGTRAP as a generic StopEvent. Read the
        # kernel signal number after stopping, independent of the event class.
        signo = int(gdb.parse_and_eval("$_siginfo.si_signo"))
        # Omit arguments, locals, environment, request data and raw process memory.
        result = {"signal": signal.Signals(signo).name, "pid": child.pid, "observed_ms": time.time_ns() // 1000000,
                  "fault_tid": gdb.selected_thread().ptid[1], "threads": [], "mappings": []}
        for line in Path(f"/proc/{child.pid}/maps").read_text().splitlines():
            fields = line.split(maxsplit=5)
            if "x" in fields[1] and len(fields) == 6:
                result["mappings"].append([fields[0], fields[2], Path(fields[5]).name])
        for thread in child.threads():
            frames = []
            result["threads"].append({"tid": thread.ptid[1], "frames": frames})
            try:
                thread.switch()
                frame = gdb.newest_frame()
                while frame and len(frames) < 32:
                    frames.append({"pc": hex(frame.pc()), "symbol": frame.name()})
                    frame = frame.older()
            except gdb.error:
                pass
        with (root / "service-stacks.json").open("x") as stream:
            json.dump(result, stream, indent=2)

        gdb.execute("quit 125")


class DebugService:
    """Run only a new service. The sampler must observe the service PID, not GDB."""

    def __init__(self, command, binary, env, log, output, cpus):
        if not hasattr(os, "pidfd_open") or not hasattr(signal, "pidfd_send_signal"):
            raise RuntimeError("debug mode requires Linux Python with pidfd support, such as /usr/bin/python3")
        if command[:2] != [str(binary), "enterprise"] or "serve" not in command or (
                command[command.index("--host") + 1] != "127.0.0.1"):
            raise ValueError("stack recording requires a new loopback test service")
        self.output = output
        options = ["gdb", "-q", "-nx", "--batch", "--return-child-result", "-iex", "set auto-load off"]
        for setting in ("set disable-randomization off", "set startup-with-shell off", "set confirm off",
                        "set print thread-events off", "set print frame-arguments none",
                        "handle SIGPIPE nostop noprint pass", "handle SIGTERM nostop noprint pass"):
            options += ["-ex", setting]
        options += ["-x", str(Path(__file__).resolve()), "--args", *command]
        if cpus:
            options = ["taskset", "--cpu-list", cpus, *options]
        self.debugger = subprocess.Popen(options, env=dict(env, DEBUGINFOD_URLS="", SAG_TEST_DEBUG_OUTPUT=str(output)),
                                         stdout=log, stderr=log, stdin=subprocess.DEVNULL, start_new_session=True)
        try:
            deadline = time.monotonic() + 20
            while self.debugger.poll() is None and time.monotonic() < deadline:
                pid_file = output / "debug-child.json"
                if pid_file.is_file() and pid_file.stat().st_size:
                    pid = json.loads(pid_file.read_text())["pid"]
                    parent = Path(f"/proc/{pid}/status").read_text().split("PPid:", 1)[1].split()[0]
                    if int(parent) != self.debugger.pid or not Path(f"/proc/{pid}/exe").samefile(binary):
                        raise RuntimeError("unexpected debugger child")
                    self.pid = pid
                    self.handle = os.pidfd_open(pid)
                    return
                time.sleep(0.05)
            raise RuntimeError("debugger did not start the expected service")
        except BaseException:
            self.kill()
            self.debugger.wait()
            raise

    def poll(self):
        code = self.debugger.poll()
        if code is not None:
            self.close_handle()
            report = self.output / "service-stacks.json"
            if report.exists():
                return -int(getattr(signal, json.loads(report.read_text())["signal"], 125))
        return code

    def close_handle(self):
        if getattr(self, "handle", None) is not None:
            os.close(self.handle)
            self.handle = None

    def terminate(self):
        if self.poll() is None:
            try:
                signal.pidfd_send_signal(self.handle, signal.SIGTERM)
            except ProcessLookupError:
                pass

    def kill(self):
        if self.debugger.poll() is None:
            try:
                os.killpg(self.debugger.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

    def wait(self, timeout=None):
        self.debugger.wait(timeout=timeout)
        return self.poll()


if __name__ == "__main__":
    trace_child()
