"""Offline checks for the synthetic D4 warranty question. Also review all prose manually."""
import argparse
import hashlib
import json
from pathlib import Path
import re

from openpyxl import load_workbook


def verify(directory):
    def load(name):
        return json.loads((directory / name).read_text())

    def sample(items):
        [entry] = [x for x in items if x["id"] == "insufficient"]
        return entry

    fixture = load("fixture.json")
    report = load("results.json")
    case = sample(fixture["cases"])
    result = sample(report["results"])
    assert fixture["candidate_sha256"] == report["candidate_sha256"]
    assert case["question"] == result["question"] == sample(load("fixture-preflight.json")["cases"])["question"]
    assert result["history_reopened"] and result["conversation_id"] and not result["errors"]
    assert result["model"] == fixture["model"] and result["model_requests"]
    events = load("model-requests.json")
    for call in result["model_requests"]:
        assert call in events and call["status"] == 200 and call["provider_request_id"]
        assert call["stream_ended"] and not call["restricted_marker"]
    answer = result["answer"]
    assert "资料不足" in answer
    sources = {c["source"]["file_id"]: c["source"] for c in fixture["cases"] if "source" in c}
    workbook = directory / "synthetic-inspection.xlsx"
    receipts = directory / "synthetic-receipts.md"
    rows = list(load_workbook(workbook)["巡检记录"].values)
    assert rows[0][0] == "巡检编号"
    records = [row for row in rows[1:] if row[0]]
    assert len(records) == len({row[0] for row in records}) == 26
    files = {hashlib.sha256(p.read_bytes()).hexdigest(): p for p in (workbook, receipts)}
    cited = set()
    for number in re.findall(r"\[(\d+)\]", answer):
        assert 1 <= int(number) <= len(result["citations"])
        ref = result["citations"][int(number) - 1]
        source = sources[ref["file_id"]]
        cited.add(ref["file_id"])
        assert all(ref[key] == source[key] for key in ("revision", "sha256"))
        if files[ref["sha256"]] == workbook:
            # The indexed Markdown has a separator between the header and the first data row.
            lines = ref["content"].strip().splitlines()
            header = "| " + " | ".join(rows[0]) + " |"
            assert lines[:2] == [header, "| --- | --- | --- |"]
            if ref["table_row"]:
                index = ref["start_line"] - 2
                assert 1 <= index < len(rows)
                assert lines[2:] == ["| " + " | ".join(map(str, rows[index])) + " |"]
            else:
                assert ref["start_line"] == 1 and len(lines) == 2
        else:
            assert ref["content"].strip() in receipts.read_text()
    # D4 requires evidence for claims, not a citation for every accessible file.
    assert cited <= set(case["known_visible_sources"])
    for digest, path in files.items():
        if any(term in answer for term in (
            ("巡检编号", "巡检登记.xlsx", "索引标记") if path == workbook else ("维修编号", "维修回执", "WX-")
        )):
            assert any(sources[file_id]["sha256"] == digest for file_id in cited)
    for count in re.findall(r"(?:共|合计|总计)\s*\**(\d+)\**\s*条(?:巡检)?记录", answer):
        assert int(count) == len(records), f"claimed {count}, workbook has {len(records)} records"
    print("PASS warranty abstention, history, model, source identities and explicit record totals")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    verify(parser.parse_args().directory)
