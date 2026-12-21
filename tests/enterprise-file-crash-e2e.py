#!/usr/bin/env python3
"""Kill an instrumented service at each file publication boundary."""
import argparse
import hashlib
import http.client
import importlib.util
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import urllib.error
import urllib.parse
import urllib.request
import uuid

spec = importlib.util.spec_from_file_location('online_helpers', Path(__file__).with_name('enterprise-online-e2e.py'))
helpers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helpers)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    binary = str(Path(parser.parse_args().binary).resolve())
    with tempfile.TemporaryDirectory(prefix='sag-file-crash-') as directory:
        root, password = Path(directory), str(uuid.uuid4())
        data = root / 'data'
        env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'), APPDATA=str(root / 'config'))
        cmd = [binary, 'enterprise', '--data-dir', str(data)]
        init = subprocess.run(cmd + ['init', '--login', 'owner', '--tenant', '甲', '--password-stdin'],
            input=password + '\n', text=True, capture_output=True, check=True, env=env)
        tenant = init.stdout.strip().split()[-1]
        base = f'http://127.0.0.1:{helpers.free_port()}'
        log = (root / 'service.log').open('wb')
        def start(point=None):
            variables = dict(env)
            if point:
                variables['SAG_TEST_FILE_PUBLISH_CRASH'] = point
            service = subprocess.Popen(cmd + ['serve', '--port', base.rsplit(':', 1)[1]],
                stdout=log, stderr=log, env=variables)
            helpers.wait_for(lambda: urllib.request.urlopen(base, timeout=1).status == 200)
            return service
        def stop(service):
            service.terminate()
            service.wait(timeout=30)
        def request(route, payload=None, headers=None):
            headers = dict(headers or {})
            if payload is None:
                body = None
            elif isinstance(payload, bytes):
                body = payload
            else:
                headers['Content-Type'] = 'application/json'
                body = json.dumps(payload, ensure_ascii=False).encode()
            try:
                response = urllib.request.urlopen(urllib.request.Request(base + '/enterprise/' + route,
                    data=body, headers=headers), timeout=30)
            except urllib.error.HTTPError as error:
                response = error
            with response:
                raw = response.read()
                try:
                    value = json.loads(raw)
                except ValueError:
                    value = None
                return response.status, value, response.headers
        control = data / 'control.sqlite'
        tenant_db = data / 'tenants' / tenant / 'sag.sqlite'
        def stats():
            with sqlite3.connect(control) as db:
                return (db.execute('SELECT acl_version FROM tenants WHERE id=?', (tenant,)).fetchone()[0],
                        db.execute("SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND action='file_published'",
                                   (tenant,)).fetchone()[0],
                        db.execute('SELECT COUNT(*) FROM enterprise_file_intents WHERE tenant_id=?',
                                   (tenant,)).fetchone()[0])
        def upload(target, content):
            return request('upload?' + urllib.parse.urlencode({'target': json.dumps(target)}), content, headers)
        service = start()
        try:
            status, state, response_headers = request('login', {'login': 'owner', 'password': password}, {'Origin': base})
            assert status == 200
            headers = {'Origin': base, 'Cookie': response_headers['Set-Cookie'].split(';', 1)[0]}
            status, state, _ = request('switch', {'tenant_id': tenant, 'scope_version': state['scope_version']}, headers)
            assert status == 200
            headers.update({'X-Sag-Tenant': tenant, 'X-Sag-Scope': str(state['scope_version'])})
            status, value, _ = request('folder/create', {'name': '资料', 'parent_id': None,
                'operation_id': str(uuid.uuid4())}, headers)
            assert status == 200
            folder = value['folder_id']
            points = ('after_intent', 'after_file', 'after_tenant_commit', 'after_control_commit')
            outcomes = []
            for point in points:
                for replacing in (False, True):
                    name = f'{point}-{int(replacing)}.md'
                    old = None
                    if replacing:
                        status, old, _ = upload({'folder_id': folder, 'name': name,
                            'operation_id': str(uuid.uuid4())}, b'# Original\n')
                        assert status == 200
                    target = {'folder_id': folder, 'name': name, 'operation_id': str(uuid.uuid4())}
                    if old:
                        target['replace'] = {'file_id': old['id'], 'revision': old['revision']}
                    content = ('# CrashRecovery' + uuid.uuid4().hex + '\n').encode()
                    before = stats()
                    stop(service)
                    service = start(point)
                    try:
                        upload(target, content)
                        raise AssertionError('test build did not exit at ' + point)
                    except (urllib.error.URLError, http.client.RemoteDisconnected, ConnectionResetError):
                        pass
                    assert service.wait(timeout=20) == -9
                    service = start()
                    recovered = stats()
                    committed = point in ('after_tenant_commit', 'after_control_commit')
                    assert recovered == (before[0] + int(committed and replacing),
                                         before[1] + int(committed), 0), (point, before, recovered)
                    with sqlite3.connect(tenant_db) as db:
                        row = db.execute('SELECT id,revision,state,sha256,path FROM managed_files WHERE name=?',
                                         (name,)).fetchone()
                    if committed:
                        assert row and row[2] == 'active' and row[3] == hashlib.sha256(content).hexdigest()
                        assert Path(row[4]).read_bytes() == content
                    elif replacing:
                        assert row and row[0] == old['id'] and row[1] == old['revision']
                        assert Path(row[4]).read_bytes() == b'# Original\n'
                    else:
                        assert row is None
                    status, result, _ = upload(target, content)
                    assert status == 200, (point, status, result)
                    assert stats() == (before[0] + int(replacing), before[1] + 1, 0)
                    assert result['revision'] == (2 if replacing else 1)
                    outcomes.append({'point': point, 'replace': replacing, 'signal': 'SIGKILL',
                                     'committed_before_recovery': committed, 'retry_status': status})
            if os.environ.get('SAG_TEST_REPORT'):
                with open(binary, 'rb') as executable:
                    fingerprint = hashlib.file_digest(executable, 'sha256').hexdigest()
                Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({
                    'instrumented_candidate_sha256': fingerprint,
                    'test_feature': 'test-fault-injection', 'source': 'synthetic fixtures', 'outcomes': outcomes,
                    'limit': '进程 SIGKILL 与重启，不代表整机断电或硬盘故障测试。'
                }, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
            print('PASS: 8 次上传/换版 SIGKILL，重启后文件、版本、审计和幂等重试一致。')
        finally:
            if service.poll() is None:
                stop(service)
            log.close()


if __name__ == '__main__':
    main()
