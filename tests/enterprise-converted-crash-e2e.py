#!/usr/bin/env python3
"""Kill an instrumented service while saving converted text."""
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

def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

helpers = load('online_helpers', 'enterprise-online-e2e.py')
fixtures = load('program_helpers', 'enterprise-program-e2e.py')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    binary = str(Path(parser.parse_args().binary).resolve())
    with tempfile.TemporaryDirectory(prefix='sag-converted-crash-') as directory:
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
        def stats():
            with sqlite3.connect(control) as db:
                return (db.execute('SELECT acl_version FROM tenants WHERE id=?', (tenant,)).fetchone()[0],
                        db.execute("SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND action='converted_document_saved'",
                                   (tenant,)).fetchone()[0],
                        db.execute('SELECT COUNT(*) FROM enterprise_conversion_intents WHERE tenant_id=?',
                                   (tenant,)).fetchone()[0])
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
            outcomes = []
            for point in ('conversion_after_intent','conversion_after_file',
                          'conversion_after_tenant_commit','conversion_after_control_commit'):
                raw = fixtures.docx('OriginalMarker376 原始文档。')
                name = point + '.docx'
                target = {'folder_id': folder, 'name': name, 'operation_id': str(uuid.uuid4())}
                status, file, _ = request('upload?' + urllib.parse.urlencode({'target': json.dumps(target)}), raw, headers)
                assert status == 200
                path = data / 'tenants' / tenant / 'web-library' / '资料' / name
                helpers.wait_for(lambda: any(item['id'] == file['id'] and item['indexed']
                    for item in request('workspace', headers=headers)[1]['files']), timeout=90)
                route = 'file/preview?' + urllib.parse.urlencode({'file_id': file['id'], 'revision': file['revision']})
                status, preview, _ = request(route, headers=headers)
                assert status == 200 and preview['converted']
                marker = 'CrashConverted' + uuid.uuid4().hex[:8]
                payload = {'file_id': file['id'], 'revision': file['revision'], 'expected_hash': preview['hash'],
                           'body': '# Changed\n\n' + marker + '\n'}
                before = stats()
                stop(service)
                service = start(point)
                try:
                    request('file/converted', payload, headers)
                    raise AssertionError('test build did not exit at ' + point)
                except (urllib.error.URLError, http.client.RemoteDisconnected, ConnectionResetError):
                    pass
                assert service.wait(timeout=20) == -9
                service = start()
                recovered = stats()
                committed = point in ('conversion_after_tenant_commit','conversion_after_control_commit')
                assert recovered == (before[0] + int(committed), before[1] + int(committed), 0), (point, before, recovered)
                assert path.read_bytes() == raw
                current_route = 'file/preview?' + urllib.parse.urlencode({'file_id': file['id'],
                    'revision': file['revision'] + int(committed)})
                status, current, _ = request(current_route, headers=headers)
                assert status == 200, (point, status, current)
                if committed:
                    assert marker in current['body']
                    status, _, _ = request('file/converted', payload, headers)
                    assert status == 409
                else:
                    assert current['hash'] == preview['hash'] and marker not in current['body']
                    status, updated, _ = request('file/converted', payload, headers)
                    assert status == 200 and marker in updated['body'], (point, status, updated)
                assert stats() == (before[0] + 1, before[1] + 1, 0)
                assert path.read_bytes() == raw
                outcomes.append({'point':point,'signal':'SIGKILL','committed_before_recovery':committed,
                                 'original_unchanged':True,'audit_added_once':True})
            raw = fixtures.docx('ExternalChangeMarker 原始文档。')
            name = 'external-change.docx'
            target = {'folder_id':folder,'name':name,'operation_id':str(uuid.uuid4())}
            status,file,_ = request('upload?' + urllib.parse.urlencode({'target':json.dumps(target)}),raw,headers)
            assert status == 200
            path = data / 'tenants' / tenant / 'web-library' / '资料' / name
            helpers.wait_for(lambda: any(item['id']==file['id'] and item['indexed']
                for item in request('workspace',headers=headers)[1]['files']),timeout=90)
            route = 'file/preview?' + urllib.parse.urlencode({'file_id':file['id'],'revision':file['revision']})
            status,preview,_ = request(route,headers=headers)
            assert status == 200
            with sqlite3.connect(data/'tenants'/tenant/'sag.sqlite') as db:
                output = Path(db.execute('SELECT output FROM conversions WHERE source=? AND valid=1',
                                         (str(path),)).fetchone()[0])
            previous = output.read_bytes()
            payload = {'file_id':file['id'],'revision':file['revision'],'expected_hash':preview['hash'],
                       'body':'# Intended edit\n'}
            stop(service)
            service = start('conversion_after_file')
            try:
                request('file/converted',payload,headers)
                raise AssertionError('test build did not exit')
            except (urllib.error.URLError,http.client.RemoteDisconnected,ConnectionResetError):
                pass
            assert service.wait(timeout=20) == -9
            external = b'# External change must remain\n'
            output.write_bytes(external)
            service = start()
            assert request('workspace',headers=headers)[0] == 503
            assert output.read_bytes() == external and path.read_bytes() == raw
            stop(service)
            output.write_bytes(previous)
            service = start()
            assert request('workspace',headers=headers)[0] == 200
            if os.environ.get('SAG_TEST_REPORT'):
                with open(binary, 'rb') as executable:
                    fingerprint = hashlib.file_digest(executable, 'sha256').hexdigest()
                Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({
                    'instrumented_candidate_sha256':fingerprint,'test_feature':'test-fault-injection',
                    'source':'synthetic DOCX fixtures','outcomes':outcomes,'external_changes_preserved':True,
                    'limit':'进程 SIGKILL 与重启，不代表整机断电或硬盘故障测试。'
                }, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
            print('PASS: 转换稿四个阶段 SIGKILL 后恢复，原 DOCX 和审计一致。')
        finally:
            if service.poll() is None:
                stop(service)
            log.close()


if __name__ == '__main__':
    main()
