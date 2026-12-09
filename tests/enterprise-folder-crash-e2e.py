#!/usr/bin/env python3
"""Kill an instrumented service while saving folder index rules."""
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
    with tempfile.TemporaryDirectory(prefix='sag-folder-crash-') as directory:
        root, password = Path(directory), str(uuid.uuid4())
        data = root / 'data'
        env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'), APPDATA=str(root / 'config'))
        cmd = [binary, 'enterprise', '--data-dir', str(data)]
        def cli(*args, stdin=None):
            return subprocess.run(cmd + list(args), input=stdin, text=True, capture_output=True,
                check=True, timeout=30, env=env).stdout.strip()
        tenant = cli('init', '--login', 'owner', '--tenant', '甲', '--password-stdin', stdin=password+'\n').split()[-1]
        other = str(uuid.uuid4())
        cli('add-tenant', '--tenant-id', other, '--tenant', '乙', '--owner', 'owner')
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
        class Session:
            def __init__(self, selected):
                status, state, response_headers = request('login', {'login':'owner','password':password}, {'Origin':base})
                assert status == 200
                self.headers = {'Origin':base,'Cookie':response_headers['Set-Cookie'].split(';',1)[0]}
                status, state, _ = request('switch', {'tenant_id':selected,'scope_version':state['scope_version']}, self.headers)
                assert status == 200
                self.headers.update({'X-Sag-Tenant':selected,'X-Sag-Scope':str(state['scope_version'])})
            def call(self, route, payload=None, expected=200):
                status, value, _ = request(route, payload, self.headers)
                assert status == expected, (route, status, value, expected)
                return value
        control = data / 'control.sqlite'
        def stats():
            with sqlite3.connect(control) as db:
                return (db.execute('SELECT acl_version FROM tenants WHERE id=?', (tenant,)).fetchone()[0],
                        db.execute("SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND action='folder_index_options_updated'",
                                   (tenant,)).fetchone()[0],
                        db.execute('SELECT COUNT(*) FROM enterprise_folder_intents WHERE tenant_id=?',
                                   (tenant,)).fetchone()[0])
        service = start()
        try:
            owner, foreign = Session(tenant), Session(other)
            def setup(name, handwritten):
                folder = owner.call('folder/create', {'name':name,'parent_id':None,'operation_id':str(uuid.uuid4())})['folder_id']
                path = data / 'tenants' / tenant / 'web-library' / name
                rules = path / '.sagignore'
                old = b'# Keep handwritten\nmanual.txt\n' if handwritten else None
                if old is not None:
                    rules.write_bytes(old)
                target = {'folder_id':folder,'name':'original.md','operation_id':str(uuid.uuid4())}
                status, file, _ = request('upload?' + urllib.parse.urlencode({'target':json.dumps(target)}),
                                          b'# Original\n\nFolderMarker\n', owner.headers)
                assert status == 200
                def ready():
                    workspace = owner.call('workspace')
                    return any(item['id']==file['id'] and item['indexed'] for item in workspace['files']) and all(
                        item['status'] not in ('pending','indexing') for item in workspace['roots'])
                helpers.wait_for(ready, timeout=90)
                options = owner.call('folder/index?' + urllib.parse.urlencode({'folder_id':folder}))
                options['file_types']['markdown'] = False
                return folder, path, rules, old, file, options
            def crash(point, payload):
                nonlocal service
                stop(service)
                service = start(point)
                helpers.wait_for(lambda: all(item['status'] not in ('pending','indexing')
                    for item in owner.call('workspace')['roots']), timeout=90)
                try:
                    owner.call('folder/index', payload)
                    raise AssertionError('test build did not exit at ' + point)
                except (urllib.error.URLError, http.client.RemoteDisconnected, ConnectionResetError):
                    pass
                assert service.wait(timeout=20) == -9
            outcomes = []
            points = ('folder_after_intent','folder_after_file','folder_after_tenant_commit','folder_after_control_commit')
            for point in points:
                for handwritten in (False, True):
                    folder,path,rules,old,file,options = setup(point + str(int(handwritten)), handwritten)
                    payload = {'folder_id':folder,'options':options,'rebuild':True}
                    before = stats()
                    crash(point, payload)
                    service = start()
                    committed = point in ('folder_after_tenant_commit','folder_after_control_commit')
                    recovered = stats()
                    assert recovered == (before[0]+int(committed),before[1]+int(committed),0), (point,before,recovered)
                    assert (path/'original.md').read_bytes() == b'# Original\n\nFolderMarker\n'
                    if committed:
                        assert rules.is_file() and b'Super-SAG index options' in rules.read_bytes()
                        if old is not None: assert b'# Keep handwritten' in rules.read_bytes()
                    else:
                        assert rules.read_bytes() == old if old is not None else not rules.exists()
                        helpers.wait_for(lambda: all(item['status'] not in ('pending','indexing')
                            for item in owner.call('workspace')['roots']), timeout=90)
                        owner.call('folder/index', payload)
                    assert stats() == (before[0]+1,before[1]+1,0)
                    helpers.wait_for(lambda: not any(item['id']==file['id'] and item['indexed']
                        for item in owner.call('workspace')['files']), timeout=90)
                    assert (path/'original.md').read_bytes() == b'# Original\n\nFolderMarker\n'
                    if handwritten: assert b'# Keep handwritten' in rules.read_bytes()
                    outcomes.append({'point':point,'handwritten':handwritten,'signal':'SIGKILL',
                                     'committed_before_recovery':committed,'original_preserved':True})
            folder,path,rules,old,_file,options = setup('external-change', True)
            crash('folder_after_intent', {'folder_id':folder,'options':options,'rebuild':True})
            external = b'# Changed by an external process\n'
            rules.write_bytes(external)
            service = start()
            owner.call('workspace', expected=503)
            foreign.call('workspace')
            assert rules.read_bytes() == external
            stop(service)
            rules.write_bytes(old)
            service = start()
            owner.call('workspace')
            assert rules.read_bytes() == old
            folder,path,rules,old,_file,options = setup('control-commit-failure', True)
            before = stats()
            with sqlite3.connect(control) as db:
                db.executescript('''
                    CREATE TABLE inject_parent(id INTEGER PRIMARY KEY);
                    CREATE TABLE inject_child(parent_id INTEGER,
                      FOREIGN KEY(parent_id) REFERENCES inject_parent(id) DEFERRABLE INITIALLY DEFERRED);
                    CREATE TRIGGER inject_commit_failure AFTER INSERT ON audit_logs
                      WHEN NEW.action='folder_index_options_updated'
                      BEGIN INSERT INTO inject_child(parent_id) VALUES(1); END;
                ''')
            owner.call('folder/index', {'folder_id':folder,'options':options,'rebuild':True}, expected=500)
            assert stats() == (before[0],before[1],1)
            owner.call('workspace',expected=503)
            foreign.call('workspace')
            with sqlite3.connect(control) as db:
                db.execute('DROP TRIGGER inject_commit_failure')
            stop(service)
            service = start()
            assert stats() == (before[0]+1,before[1]+1,0)
            assert b'# Keep handwritten' in rules.read_bytes()
            owner.call('workspace')
            if os.environ.get('SAG_TEST_REPORT'):
                with open(binary, 'rb') as executable:
                    fingerprint = hashlib.file_digest(executable, 'sha256').hexdigest()
                Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({
                    'instrumented_candidate_sha256':fingerprint,'test_feature':'test-fault-injection',
                    'source':'synthetic fixtures','outcomes':outcomes,'external_changes_preserved':True,
                    'other_tenant_available_during_recovery':True,'deferred_control_commit_failure_recovered':True,
                    'limit':'进程 SIGKILL 与重启，不代表整机断电或硬盘故障测试。'
                },ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
            print('PASS: 目录规则 8 次 SIGKILL 恢复，手写规则、原件和外部修改保留。')
        finally:
            if service.poll() is None:
                stop(service)
            log.close()


if __name__ == '__main__':
    main()
