"""Deterministic model service for the disposable A2.2 enterprise benchmark."""
import json
import re
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


ANSWER = "诊断标记已命中 [1]。"


class ModelHandler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        if self.path != "/v1/chat/completions":
            self.send_error(404)
            return
        try:
            data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            messages = data["messages"]
            question = next(message["content"] for message in reversed(messages) if message["role"] == "user")
            term = re.search(r"Baseline[AB]Folder[0-9]{2}Record[0-9]{3}ZX", str(question), re.IGNORECASE).group(0)
            outputs = [str(message["content"]) for message in messages if message["role"] == "tool"]
            has_evidence = any(term in output for output in outputs)
            if not has_evidence and outputs:
                raise ValueError("model did not receive the expected evidence")
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-cache")
            self.end_headers()
            if has_evidence:
                started = time.monotonic()
                time.sleep(0.2)
                self.frame({"role": "assistant", "content": ANSWER[:-1]})
                time.sleep(max(0, 2 - (time.monotonic() - started)))
                self.frame({"content": ANSWER[-1]}, "stop")
            else:
                call = {"index": 0, "id": "load_call_grep", "type": "function",
                        "function": {"name": "sag2_grep", "arguments": json.dumps({"query": term, "length": 15})}}
                self.frame({"role": "assistant", "tool_calls": [call]}, "tool_calls")
            self.wfile.write(b"data: [DONE]\n\n")
            self.wfile.flush()
            self.server.record("answers" if has_evidence else "tool_calls")
        except (BrokenPipeError, ConnectionResetError):
            self.server.record("disconnected")
        except (KeyError, TypeError, ValueError, AttributeError):
            self.server.record("fixture_errors")
            if not self.wfile.closed:
                self.send_error(422)

    def frame(self, delta, finish=None):
        self.wfile.write(b"data: " + json.dumps({"choices": [
            {"index": 0, "delta": delta, "finish_reason": finish},
        ]}).encode() + b"\n\n")
        self.wfile.flush()


class FixtureModel(ThreadingHTTPServer):
    def __init__(self):
        super().__init__(("127.0.0.1", 0), ModelHandler)
        self.counts = dict.fromkeys(("tool_calls", "answers", "disconnected", "fixture_errors"), 0)
        self.lock = threading.Lock()
        threading.Thread(target=self.serve_forever, daemon=True).start()

    def record(self, key):
        with self.lock:
            self.counts[key] += 1

    @property
    def endpoint(self):
        return f"http://127.0.0.1:{self.server_port}/v1"
