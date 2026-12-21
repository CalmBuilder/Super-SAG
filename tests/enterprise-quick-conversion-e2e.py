"""Repeatedly read an existing TXT while new TXT/PDF pairs publish in its folder."""
import argparse
import concurrent.futures
import json
import runpy
import subprocess
import tempfile
import threading
import time
import urllib.parse
import uuid
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

idle = runpy.run_path(str(Path(__file__).with_name("enterprise-p0-matrix.py")))["idle"]
prepare = idle.prepare_tenant


def exercise(origin, ca, password, tenant, label, count, **options):
    owner, folders, files = prepare(origin, ca, password, tenant, label, count, **options)
    if label == "B":
        return owner, folders, files

    def upload(kind, index):
        marker = f"IngestProofA{kind.upper()}{index}ZX"
        script = "process.stdout.write(require('./enterprise-p0-interference.cjs').fixtureBytes(process.argv[1],process.argv[2],true))"
        data = subprocess.check_output(["node", "-e", script, kind, marker], cwd=Path(__file__).parent)
        target = dict(folder_id=folders[-1]["id"], name=f"Interference-A-{index}.{kind}",
                      operation_id=str(uuid.uuid4()))
        return owner.call("upload?" + urllib.parse.urlencode({"target": json.dumps(target)}), data)

    def wait_for_index(n):
        deadline = time.monotonic() + 80
        while time.monotonic() < deadline:
            listing = owner.call("workspace")["files"]
            if sum(bool(row["indexed"]) and (not row["name"].endswith(".pdf") or bool(row.get("converted")))
                   for row in listing) >= len(files) + n:
                return
            time.sleep(.08)
        raise TimeoutError("indexing or conversion did not finish")

    original = upload("txt", 0)
    wait_for_index(1)
    stop = threading.Event()

    def search():
        queries = 0
        while not stop.is_set():
            result = owner.call("search", dict(mode="quick", query="IngestProofATXT0ZX"))
            assert any(hit.get("file_id") == original["id"] and "IngestProofATXT0ZX" in hit["candidate"]["content"]
                       for hit in result["hits"])
            queries += 1
        return queries

    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        readers = [pool.submit(search) for _ in range(3)]
        try:
            for index in range(1, 9):
                pdf = pool.submit(upload, "pdf", index)
                upload("txt", index)
                pdf.result()
                wait_for_index(1 + index * 2)
        finally:
            stop.set()
        counts = [reader.result() for reader in readers]
        assert min(counts) > 0
        print("PASS 8 pairs, exact quick search results per reader", counts)
    return owner, folders, files


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    binary = parser.parse_args().binary
    with tempfile.TemporaryDirectory() as temp, patch.object(idle, "prepare_tenant", exercise):
        root = Path(temp)
        idle.run(SimpleNamespace(binary=binary, bundle=None, proxy=False, listen_ip="127.0.0.1",
                                 service_cpus=None, browser_cpus=None, browser_worker=None, audit_export=False,
                                 mixed=False, rounds=0, offline=0, ingest_tenant=None, output=root,
                                 accounts_per_tenant=0, documents_per_folder=1), root)
