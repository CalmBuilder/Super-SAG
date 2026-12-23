"""Offline checks for D4 receipt deduplication. Review the remaining prose manually."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re


def verify(directory):
    source = (directory / 'synthetic-receipts.md').read_bytes()
    digest = hashlib.sha256(source).hexdigest()
    fixture = json.loads((directory / 'fixture.json').read_text())
    report = json.loads((directory / 'results.json').read_text())
    assert fixture['candidate_sha256'] == report['candidate_sha256']
    lines = source.decode().splitlines()
    cases = {c['id']: c for c in fixture['cases']}
    answers = {r['id']: r for r in report['results']}
    before, after = 'dedup-before', 'answer-dedup'
    assert cases[before]['source'] == cases[after]['source']
    assert cases[before]['question'] == cases[after]['question']
    assert answers[before]['conversation_id'] != answers[after]['conversation_id']
    assert answers[before]['indexed_excerpt'] == answers[after]['indexed_excerpt']
    for name in (before, after):
        case, result = cases[name], answers[name]
        assert not result['errors'] and result['question'] == case['question']
        assert result['history_reopened'] and result['conversation_id'] and result['citation_opened']
        assert case['source']['sha256'] == digest == result['download_sha256']
        entries = [lines[i - 1].split('｜') for i in case['expected_lines']]
        assert all(status == '已复核' for _, status in entries)
        ids = [key for key, _ in entries]
        assert set(ids) == set(case['expected_ids']) and len(set(ids)) == case['expected_count']
        answer = result['answer']
        refs = [int(v) for v in re.findall(r'\[(\d+)\]', answer)]
        assert refs and min(refs) >= 1 and max(refs) <= len(result['citations'])
        cited = [result['citations'][n - 1] for n in set(refs)]
        for key in set(ids):
            assert key in answer and any(
                all(c[field] == case['source'][field] for field in ('file_id', 'revision', 'sha256'))
                and key in c['content'] and c['content'].strip() in source.decode() for c in cited)
        # The right total does not validate a claim that the preceding record is identical.
        for key, count in Counter(ids).items():
            if count > 1 and not any(x == y == key for x, y in zip(ids, ids[1:])):
                for line in answer.splitlines():
                    if key in line and re.search(r'与上(?:一)?(?:条|行|项)?(?:编号)?重复', line):
                        raise ValueError(f'{name} {result["conversation_id"]}: {key} 无相邻重复，原件顺序为 {ids}')
        print('PASS source, cited IDs and adjacency check', name, result['conversation_id'])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    try:
        verify(parser.parse_args().directory)
    except ValueError as exc:
        raise SystemExit(str(exc)) from None
