"""Check D4 inspection totals and inline citations against the original synthetic workbook."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re

from openpyxl import load_workbook


def verify(directory):
    def load(name):
        return json.loads((directory / name).read_text())

    fixture = load("fixture.json")
    report = load("results.json")
    events = load("model-requests.json")
    assert fixture["candidate_sha256"] == report["candidate_sha256"]
    book = directory / "synthetic-inspection.xlsx"
    digest = hashlib.sha256(book.read_bytes()).hexdigest()
    sheet = load_workbook(book)["巡检记录"]
    rows = {}
    for index in range(2, sheet.max_row + 1):
        key, status, marker = (sheet.cell(index, col).value for col in (1, 2, 3))
        assert key not in rows and status == "已办结"
        rows[key] = (index, bool(sheet.row_dimensions[index].hidden), status, marker)
    assert len(rows) == 26 and sum(row[1] for row in rows.values()) == 14

    by_tenant = {}
    for case in fixture["cases"]:
        if "source" in case:
            source = case["source"]
            by_tenant.setdefault(case["tenant"], set()).add(
                (source["file_id"], source["revision"], source["sha256"])
            )

    for name in ("answer-all", "answer-visible"):
        [case] = [c for c in fixture["cases"] if c["id"] == name]
        [result] = [r for r in report["results"] if r["id"] == name]
        source = case["source"]
        expected = {k for k, row in rows.items() if name == "answer-all" or not row[1]}
        assert len(expected) == case["expected_count"]
        assert sorted(rows[k][0] for k in expected) == case["visible_rows"]
        assert digest == source["sha256"] == result["download_sha256"]
        assert result["question"] == case["question"] and result["model"] == fixture["model"]
        assert result["conversation_id"] and result["history_reopened"] and result["citation_opened"]
        assert not result["scope"] and not result["references"]
        calls = result["model_requests"]
        assert calls and all(c in events and c["status"] == 200 and c["provider_request_id"]
                             and c["stream_ended"] and not c["restricted_marker"] for c in calls)
        text = result["answer"]
        refs = result["citations"]
        assert re.search(rf"(?<!\d){len(expected)}(?!\d)\**\s*条", text), name
        markers = [int(n) for n in re.findall(r"\[(\d+)\]", text)]
        assert markers and all(1 <= n <= len(refs) for n in markers)
        cited = {}
        for n in set(markers):
            ref = refs[n - 1]
            identity = (ref["file_id"], ref["revision"], ref["sha256"])
            assert identity in by_tenant[case["tenant"]], (name, "unrecognized source", n)
            if ref["file_id"] != source["file_id"] or not ref["table_row"]:
                continue
            assert all(ref[k] == source[k] for k in ("revision", "sha256"))
            # Use the original cell values. Rendered text line numbers include table separators.
            cells = [v.strip() for v in ref["content"].strip().splitlines()[-1].strip("|").split("|")]
            key = cells[0]
            assert key in expected and tuple(cells[1:]) == rows[key][2:], (name, n)
            cited[n] = key
        assert set(cited.values()) == expected, f"{name}: {len(set(cited.values()))}/{len(expected)} rows"
        # IDs in this fixture are 20 lowercase letters. Repeating a correct citation
        # does not correct a mistyped identifier elsewhere in the answer.
        mentioned = set(re.findall(r"(?<![a-z])[a-z]{16,}(?![a-z])", text))
        assert mentioned <= expected, (name, "unexpected inspection ID", mentioned - expected)
        assert set(cited) <= set(calls[-1]["generated_markers"]), "missing provider citations"
        assert Counter(result["rendered_ids"]) == Counter(markers), "missing history buttons"
        assert not result["errors"], result["errors"]
        print("PASS", name, len(expected), "distinct rows in the answer", result["conversation_id"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    verify(parser.parse_args().directory)
