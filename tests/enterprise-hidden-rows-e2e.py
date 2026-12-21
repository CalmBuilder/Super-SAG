#!/usr/bin/env python3
"""Verify hidden Excel rows are searchable by default without crossing tenants."""
import argparse
import hashlib
import io
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import urllib.error
import urllib.parse
import urllib.request
import uuid
import zipfile
from datetime import datetime, timezone

from openpyxl import Workbook

spec = importlib.util.spec_from_file_location('online_helpers', Path(__file__).with_name('enterprise-online-e2e.py'))
helpers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helpers)


def workbook_fixture(hidden_marker):
    """Freeze 12 visible and 14 hidden records so the same bytes can be reused."""
    book = Workbook()
    clock = datetime(2026, 12, 17, tzinfo=timezone.utc)
    book.properties.created = book.properties.modified = clock
    sheet = book.active
    sheet.title = '巡检记录'
    sheet.append(['巡检编号', '处理结果', '索引标记'])
    rows = []
    for index in range(1, 27):
        hidden = index > 12
        record = hashlib.sha256(f'{hidden_marker}:{index}'.encode()).hexdigest()[:20]
        record = record.translate(str.maketrans('0123456789', 'ghijklmnop'))
        sheet.append([record, '已办结', hidden_marker if hidden else 'VisibleRowMarker'])
        sheet.row_dimensions[index + 1].hidden = hidden
        rows.append({'term': record, 'sheet': sheet.title, 'row': index + 1, 'hidden': hidden})
    original = io.BytesIO()
    book.save(original)
    # openpyxl saves current modification time and ZIP member timestamps.
    deterministic = io.BytesIO()
    with zipfile.ZipFile(original) as source, zipfile.ZipFile(
        deterministic, 'w', compression=zipfile.ZIP_DEFLATED
    ) as target:
        for name in sorted(source.namelist()):
            value = source.read(name)
            if name == 'docProps/core.xml':
                value, replacements = re.subn(rb'(<dcterms:modified[^>]*>)[^<]*(</dcterms:modified>)',
                                               rb'\g<1>2026-12-17T00:00:00Z\2', value)
                assert replacements == 1
            member = zipfile.ZipInfo(name, (2026, 12, 17, 0, 0, 0))
            target.writestr(member, value, compress_type=zipfile.ZIP_DEFLATED)
    return deterministic.getvalue(), rows


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    binary = str(Path(parser.parse_args().binary).resolve())
    with tempfile.TemporaryDirectory(prefix='sag-hidden-rows-') as directory:
        root = Path(directory)
        data, password = root / 'data', str(uuid.uuid4())
        env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'), APPDATA=str(root / 'config'))

        def cli(*args, stdin=None):
            result = subprocess.run([binary, 'enterprise', '--data-dir', str(data), *args], input=stdin,
                                    text=True, capture_output=True, env=env, timeout=60)
            assert result.returncode == 0, result.stderr
            return result.stdout.strip()

        first = cli('init', '--login', 'owner', '--tenant', '甲', '--password-stdin',
                    stdin=password + '\n').split()[-1]
        second = str(uuid.uuid4())
        cli('add-tenant', '--tenant-id', second, '--tenant', '乙', '--owner', 'owner')
        base = f'http://127.0.0.1:{helpers.free_port()}'
        with (root / 'service.log').open('wb') as log:
            process = subprocess.Popen([binary, 'enterprise', '--data-dir', str(data), 'serve',
                                        '--port', base.rsplit(':', 1)[1]], stdout=log, stderr=log, env=env)
            try:
                helpers.wait_for(lambda: urllib.request.urlopen(base, timeout=1).status == 200)

                def request(route, payload=None, headers=None):
                    headers = dict(headers or {})
                    if payload is None:
                        body = None
                    elif isinstance(payload, bytes):
                        body = payload
                    else:
                        headers['Content-Type'] = 'application/json'
                        body = json.dumps(payload).encode()
                    try:
                        response = urllib.request.urlopen(urllib.request.Request(base + '/enterprise/' + route,
                            data=body, headers=headers), timeout=30)
                    except urllib.error.HTTPError as error:
                        response = error
                    with response:
                        raw = response.read()
                        try: value = json.loads(raw)
                        except ValueError: value = raw
                        return response.status, value, response.headers

                class Session:
                    def __init__(self, tenant):
                        status, self.state, headers = request('login', {'login': 'owner', 'password': password},
                                                              {'Origin': base})
                        assert status == 200
                        self.cookie = headers['Set-Cookie'].split(';', 1)[0]
                        status, self.state = self.call('switch', {'tenant_id': tenant,
                            'scope_version': self.state['scope_version']}, False)
                        assert status == 200

                    def headers(self, scoped=True):
                        result = {'Cookie': self.cookie, 'Origin': base}
                        if scoped:
                            result.update({'X-Sag-Tenant': self.state['tenant_id'],
                                           'X-Sag-Scope': str(self.state['scope_version'])})
                        return result

                    def call(self, route, payload=None, scoped=True):
                        status, value, _ = request(route, payload, self.headers(scoped))
                        return status, value

                sessions = [Session(first), Session(second)]
                markers = [('HiddenAlphaMarker471', 'HiddenAlphaRenamedXlsx672'),
                           ('HiddenBetaMarker832', 'HiddenBetaRenamedXlsx943')]
                files = []
                originals = []
                gold = []
                for session, tenant, tenant_markers in zip(sessions, (first, second), markers):
                    status, workspace = session.call('workspace')
                    assert status == 200 and workspace['settings']['index_hidden_excel_rows'] is True
                    status, folder = session.call('folder/create', {'name': '资料', 'parent_id': None,
                        'operation_id': str(uuid.uuid4())})
                    assert status == 200
                    tenant_files = []
                    for name, marker in zip(('测试表.xlsx', '改后缀表.XLS'), tenant_markers):
                        original, rows = workbook_fixture(marker)
                        target = {'folder_id': folder['folder_id'], 'name': name,
                                  'operation_id': str(uuid.uuid4()), 'replace': None}
                        route = 'upload?' + urllib.parse.urlencode({'target': json.dumps(target)})
                        status, file, _ = request(route, original, session.headers())
                        assert status == 200, file
                        physical = data / 'tenants' / tenant / 'web-library' / '资料' / name
                        assert hashlib.sha256(physical.read_bytes()).digest() == hashlib.sha256(original).digest()
                        originals.append((physical, hashlib.sha256(original).digest()))
                        tenant_files.append(file)
                        gold.append({'tenant_id': tenant, 'file_id': file['id'], 'name': name,
                                     'revision': file['revision'], 'sha256': hashlib.sha256(original).hexdigest(),
                                     'expected_with_hidden': 26, 'expected_visible_only': 12, 'rows': rows})
                    files.append(tenant_files)

                def hits(session, marker):
                    status, result = session.call('search', {'query': marker, 'mode': 'quick'})
                    assert status == 200, result
                    return result['hits']

                def row_count(session, entry):
                    return sum(any(result.get('file_id', result.get('resource_id')) == entry['file_id']
                                   and row['term'] in (result.get('candidate') or {}).get('content', '')
                                   for result in hits(session, row['term'])) for row in entry['rows'])

                for session, tenant_markers, tenant_files in zip(sessions, markers, files):
                    for marker, file in zip(tenant_markers, tenant_files):
                        helpers.wait_for(lambda: any(hit.get('file_id', hit.get('resource_id')) == file['id']
                                                     for hit in hits(session, marker)), timeout=90)
                def count_all():
                    return [row_count(sessions[i // 2], entry) for i, entry in enumerate(gold)]

                observed = [count_all()]
                assert observed[-1] == [26] * 4, observed
                for session, foreign_markers, foreign_files in (
                    (sessions[0], markers[1], files[1]), (sessions[1], markers[0], files[0])
                ):
                    for foreign_marker, foreign_file in zip(foreign_markers, foreign_files):
                        foreign_hits = hits(session, foreign_marker)
                        assert all(hit.get('file_id', hit.get('resource_id')) != foreign_file['id']
                                   for hit in foreign_hits)
                        assert foreign_marker not in json.dumps(foreign_hits)

                def browser_setting(session, expected, target):
                    payload = json.dumps({'url': base, 'cookie': session.cookie,
                                          'expected': expected, 'target': target})
                    subprocess.run(['node', str(Path(__file__).with_name('enterprise-hidden-rows-browser.cjs'))],
                                   input=payload, text=True, check=True, timeout=120, env=env)

                # Test the real workbench, including saving and reopening the existing switch.
                # The other tenant retains its own setting and searchable hidden rows throughout.
                browser_setting(sessions[0], True, False)
                helpers.wait_for(lambda: sessions[0].call('workspace')[1]['settings']['index_hidden_excel_rows'] is False)
                for marker, file in zip(markers[0], files[0]):
                    helpers.wait_for(lambda: not any(hit.get('file_id', hit.get('resource_id')) == file['id']
                                                    for hit in hits(sessions[0], marker)), timeout=90)
                for file in files[0]:
                    helpers.wait_for(lambda: any(hit.get('file_id', hit.get('resource_id')) == file['id']
                                                 for hit in hits(sessions[0], 'VisibleRowMarker')), timeout=90)
                observed.append(count_all())
                assert observed[-1] == [12, 12, 26, 26], observed
                browser_setting(sessions[1], True, None)
                for marker, file in zip(markers[1], files[1]):
                    assert any(hit.get('file_id', hit.get('resource_id')) == file['id']
                               for hit in hits(sessions[1], marker))
                browser_setting(sessions[0], False, True)
                helpers.wait_for(lambda: sessions[0].call('workspace')[1]['settings']['index_hidden_excel_rows'] is True)
                for marker, file in zip(markers[0], files[0]):
                    helpers.wait_for(lambda: any(hit.get('file_id', hit.get('resource_id')) == file['id']
                                                 for hit in hits(sessions[0], marker)), timeout=90)
                browser_setting(sessions[0], True, None)
                observed.append(count_all())
                assert observed[-1] == [26] * 4, observed
                for physical, digest in originals:
                    assert hashlib.sha256(physical.read_bytes()).digest() == digest
                if os.environ.get('SAG_TEST_REPORT'):
                    with open(binary, 'rb') as built:
                        fingerprint = hashlib.file_digest(built, 'sha256').hexdigest()
                    Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({
                        'candidate_sha256': fingerprint, 'source': 'synthetic',
                        'checks': ['xlsx hidden rows indexed', 'real xlsx renamed .XLS indexed with hidden rows',
                                   'source bytes preserved', 'cross-tenant searches isolated',
                                   'real browser default on, toggle off/on and persist',
                                   'visible and hidden rows reindexed on settings change',
                                   'other tenant unaffected by settings change'],
                        'expected_row_counts': [[26, 26, 26, 26], [12, 12, 26, 26], [26, 26, 26, 26]],
                        'observed_row_counts': observed,
                        'fixtures': gold,
                        'real_model_calls': 0, 'cleanup': 'temporary instance removed'}, indent=2) + '\n')
                print('PASS: 页面开关默认开启、关闭及再开启均生效，索引和租户隔离正确。')
            finally:
                process.terminate()
                process.wait(timeout=30)


if __name__ == '__main__':
    main()
