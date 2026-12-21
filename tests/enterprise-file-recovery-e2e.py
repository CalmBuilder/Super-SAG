#!/usr/bin/env python3
"""Exercise committed-file recovery after a control DB commit failure."""
import argparse
import hashlib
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
    with tempfile.TemporaryDirectory(prefix='sag-file-recovery-') as directory:
        root = Path(directory)
        data = root / 'data'
        password = str(uuid.uuid4())
        env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'), APPDATA=str(root / 'config'))
        cmd = [binary, 'enterprise', '--data-dir', str(data)]
        def cli(*args, stdin=None):
            return subprocess.run(cmd + list(args), input=stdin, text=True, capture_output=True,
                                  check=True, timeout=30, env=env).stdout.strip()
        tenant = cli('init', '--login', 'owner', '--tenant', '甲', '--password-stdin',
                     stdin=password + '\n').split()[-1]
        other = str(uuid.uuid4())
        cli('add-tenant', '--tenant-id', other, '--tenant', '乙', '--owner', 'owner')
        base = f'http://127.0.0.1:{helpers.free_port()}'
        log = (root / 'service.log').open('wb')
        def start():
            service = subprocess.Popen(cmd + ['serve', '--port', base.rsplit(':', 1)[1]],
                                       stdout=log, stderr=log, env=env)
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
                status, state, headers = request('login', {'login': 'owner', 'password': password}, {'Origin': base})
                assert status == 200
                self.headers = {'Origin': base, 'Cookie': headers['Set-Cookie'].split(';', 1)[0]}
                status, state, _ = request('switch', {'tenant_id': selected,
                    'scope_version': state['scope_version']}, self.headers)
                assert status == 200
                self.headers.update({'X-Sag-Tenant': selected, 'X-Sag-Scope': str(state['scope_version'])})
            def call(self, route, payload=None, expected=200):
                status, value, _ = request(route, payload, self.headers)
                assert status == expected, (route, status, value, expected)
                return value
            def upload(self, target, content, expected=200):
                route = 'upload?' + urllib.parse.urlencode({'target': json.dumps(target)})
                return self.call(route, content, expected)
        control = data / 'control.sqlite'
        tenant_db = data / 'tenants' / tenant / 'sag.sqlite'
        def stats():
            with sqlite3.connect(control) as db:
                acl = db.execute('SELECT acl_version FROM tenants WHERE id=?', (tenant,)).fetchone()[0]
                audits = db.execute("SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND action='file_published'",
                                    (tenant,)).fetchone()[0]
                intents = db.execute('SELECT COUNT(*) FROM enterprise_file_intents WHERE tenant_id=?',
                                     (tenant,)).fetchone()[0]
            return acl, audits, intents
        def inject():
            with sqlite3.connect(control) as db:
                db.executescript('''
                    CREATE TABLE IF NOT EXISTS inject_parent(id INTEGER PRIMARY KEY);
                    CREATE TABLE IF NOT EXISTS inject_child(parent_id INTEGER,
                      FOREIGN KEY(parent_id) REFERENCES inject_parent(id) DEFERRABLE INITIALLY DEFERRED);
                    CREATE TRIGGER inject_commit_failure AFTER INSERT ON audit_logs
                      WHEN NEW.action='file_published'
                      BEGIN INSERT INTO inject_child(parent_id) VALUES(1); END;
                ''')
        def clear_injection():
            with sqlite3.connect(control) as db:
                db.execute('DROP TRIGGER inject_commit_failure')
        service = start()
        try:
            owner, foreign = Session(tenant), Session(other)
            folder = owner.call('folder/create', {'name': '资料', 'parent_id': None,
                'operation_id': str(uuid.uuid4())})['folder_id']
            original = owner.upload({'folder_id': folder, 'name': 'replace.md',
                'operation_id': str(uuid.uuid4())}, b'# Original\n')
            outcomes = []
            for name, replace in [('new.md', None), ('replace.md', {'file_id': original['id'], 'revision': 1})]:
                target = {'folder_id': folder, 'name': name, 'operation_id': str(uuid.uuid4())}
                if replace:
                    target['replace'] = replace
                marker = 'RecoveredMarker' + uuid.uuid4().hex[:8]
                content = ('# Recovery\n\n' + marker + '\n').encode()
                before = stats()
                inject()
                owner.upload(target, content, expected=503)
                failed = stats()
                assert failed == (before[0], before[1], 1), (before, failed)
                owner.call('workspace', expected=503)
                owner.upload(target, content, expected=503)
                foreign.call('workspace')
                clear_injection()
                stop(service)
                service = start()
                recovered = stats()
                assert recovered == (before[0] + int(bool(replace)), before[1] + 1, 0), (before, recovered)
                file = owner.upload(target, content)
                assert stats() == recovered
                with sqlite3.connect(tenant_db) as db:
                    revision, state, sha, path = db.execute(
                        'SELECT revision,state,sha256,path FROM managed_files WHERE id=?', (file['id'],)).fetchone()
                assert state == 'active' and revision == file['revision']
                assert sha == hashlib.sha256(content).hexdigest() and Path(path).read_bytes() == content
                helpers.wait_for(lambda: any(item['id'] == file['id'] and item['indexed']
                    for item in owner.call('workspace')['files']), timeout=90)
                helpers.wait_for(lambda: any(hit.get('file_id', hit.get('resource_id')) == file['id']
                    for hit in owner.call('search', {'query': marker, 'mode': 'quick'})['hits']), timeout=90)
                outcomes.append({'operation': 'replace' if replace else 'new', 'revision': revision,
                                 'commit_failure': 503, 'blocked_while_unrecovered': 503,
                                 'audit_added_once': True, 'same_operation_retry': 200, 'indexed': True})
            # Fail before a pending row is created, then after bytes have been
            # installed but before the tenant transaction can mark them active.
            for name, replace, stage in [('before-record.md', None, 'insert'),
                                         ('before-commit.md', None, 'update'),
                                         ('replace.md', True, 'update')]:
                with sqlite3.connect(tenant_db) as db:
                    old = db.execute('SELECT id,revision,path,sha256 FROM managed_files WHERE name=?',
                                     (name,)).fetchone()
                    if stage == 'insert':
                        sql = """CREATE TRIGGER inject_tenant_failure BEFORE INSERT ON managed_files
                                 WHEN NEW.name='before-record.md' BEGIN SELECT RAISE(ABORT,'injected'); END"""
                    else:
                        sql = """CREATE TRIGGER inject_tenant_failure BEFORE UPDATE ON managed_files
                                 WHEN NEW.name IN ('before-commit.md','replace.md') AND NEW.state='active'
                                 BEGIN SELECT RAISE(ABORT,'injected'); END"""
                    db.execute(sql)
                before = stats()
                target = {'folder_id': folder, 'name': name, 'operation_id': str(uuid.uuid4())}
                if replace:
                    target['replace'] = {'file_id': old[0], 'revision': old[1]}
                    old_bytes = Path(old[2]).read_bytes()
                content = ('# BeforeCommit' + uuid.uuid4().hex + '\n').encode()
                owner.upload(target, content, expected=500)
                assert stats() == before
                owner.call('workspace')
                foreign.call('workspace')
                with sqlite3.connect(tenant_db) as db:
                    current = db.execute('SELECT id,revision,path,sha256 FROM managed_files WHERE name=?',
                                         (name,)).fetchone()
                    db.execute('DROP TRIGGER inject_tenant_failure')
                if replace:
                    assert current == old and Path(old[2]).read_bytes() == old_bytes
                else:
                    assert current is None
                    assert not (data / 'tenants' / tenant / 'web-library' / '资料' / name).exists()
                if stage == 'update':
                    # Locate the retained copy without needing the secret session ID.
                    saved = list((data / 'tenants' / tenant / '.staging').glob('*-' + target['operation_id'] + '.unpublished'))
                    assert len(saved) == 1 and saved[0].read_bytes() == content
                file = owner.upload(target, content)
                assert stats() == (before[0] + int(bool(replace)), before[1] + 1, 0)
                outcomes.append({'operation': 'replace' if replace else 'new', 'failure_stage': stage,
                                 'old_content_preserved': bool(replace), 'same_operation_retry': 200,
                                 'revision': file['revision']})
            if os.environ.get('SAG_TEST_REPORT'):
                with open(binary, 'rb') as executable:
                    fingerprint = hashlib.file_digest(executable, 'sha256').hexdigest()
                Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({
                    'candidate_sha256': fingerprint, 'source': 'synthetic fixtures', 'outcomes': outcomes,
                    'other_tenant_accessible_during_failure': True,
                    'limit': '已注入控制库提交和租户库写入失败；未模拟整机断电与文件系统硬件故障。'
                }, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
            print('PASS: 新文件和换版提交失败后阻断、跨租户独立、重启恢复、审计与索引。')
        finally:
            if service.poll() is None:
                stop(service)
            log.close()


if __name__ == '__main__':
    main()
