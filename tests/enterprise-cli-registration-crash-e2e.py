#!/usr/bin/env python3
"""Exercise CLI registration recovery using disposable synthetic files only."""
import argparse
import concurrent.futures
import hashlib
import http.client
import importlib.util
import json
import os
import sqlite3
import subprocess
import tempfile
import urllib.error
import urllib.request
import uuid
from pathlib import Path

spec = importlib.util.spec_from_file_location('helpers', Path(__file__).with_name('enterprise-online-e2e.py'))
helpers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helpers)


def run_case(binary, root, kind, point):
    data = root / 'data'
    password = str(uuid.uuid4())
    env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'), APPDATA=str(root / 'config'))
    cmd = [binary, 'enterprise', '--data-dir', str(data)]
    def cli(*args, stdin=None):
        return subprocess.run(cmd + list(args), input=stdin, text=True, capture_output=True,
                              check=True, timeout=30, env=env).stdout.strip()
    tenant = cli('init', '--login', 'owner', '--tenant', '甲', '--password-stdin', stdin=password + '\n').split()[-1]
    other = str(uuid.uuid4())
    cli('add-tenant', '--tenant-id', other, '--tenant', '乙', '--owner', 'owner')
    base = f'http://127.0.0.1:{helpers.free_port()}'
    log = (root / 'server.log').open('wb')
    def start(crash=None):
        variables = dict(env)
        if crash: variables['SAG_TEST_FILE_PUBLISH_CRASH'] = crash
        server = subprocess.Popen(cmd + ['serve', '--port', base.rsplit(':', 1)[1]], stdout=log, stderr=log, env=variables)
        helpers.wait_for(lambda: urllib.request.urlopen(base, timeout=1).status == 200)
        return server
    def stop(server):
        server.terminate()
        server.wait(timeout=30)
    def request(route, payload=None, headers=None):
        headers = dict(headers or {})
        if payload is None: body = None
        elif isinstance(payload, bytes): body = payload
        else:
            headers['Content-Type'] = 'application/json'
            body = json.dumps(payload).encode()
        try: response = urllib.request.urlopen(urllib.request.Request(base + '/enterprise/' + route, data=body, headers=headers), timeout=60)
        except urllib.error.HTTPError as error: response = error
        with response:
            raw = response.read()
            try: value = json.loads(raw)
            except ValueError: value = None
            return response.status, value, response.headers
    class Session:
        def __init__(self, selected):
            status, state, headers = request('login', {'login': 'owner', 'password': password}, {'Origin': base})
            assert status == 200
            self.headers = {'Origin': base, 'Cookie': headers['Set-Cookie'].split(';', 1)[0]}
            status, state, _ = request('switch', {'tenant_id': selected, 'scope_version': state['scope_version']}, self.headers)
            assert status == 200
            self.headers.update({'X-Sag-Tenant': selected, 'X-Sag-Scope': str(state['scope_version'])})
        def call(self, route, payload=None, expected=200):
            status, value, _ = request(route, payload, self.headers)
            assert status == expected, (route, status, value, expected)
            return value
    control = data / 'control.sqlite'
    tenant_db = data / 'tenants' / tenant / 'sag.sqlite'
    audit = 'cli_folder_added' if kind.startswith('folder') else ('cli_file_reindexed' if kind == 'file_existing' else 'cli_file_added')
    def stats():
        with sqlite3.connect(control) as db:
            return (db.execute('SELECT acl_version FROM tenants WHERE id=?', (tenant,)).fetchone()[0],
                    db.execute('SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND action=?', (tenant, audit)).fetchone()[0],
                    db.execute('SELECT COUNT(*) FROM enterprise_cli_registration_intents WHERE tenant_id=?', (tenant,)).fetchone()[0])
    server = start()
    try:
        owner, foreign = Session(tenant), Session(other)
        base_path = data / 'tenants' / tenant / 'web-library'
        if not kind.startswith('folder_root'):
            owner.call('folder/create', {'name': 'project', 'parent_id': None, 'operation_id': str(uuid.uuid4())})
        def idle():
            workspace = owner.call('workspace')
            return all(item['status'] not in ('pending', 'indexing') for item in workspace['roots']) and not workspace['status']['tasks']
        helpers.wait_for(idle, timeout=90)
        old_rules = b'# handwritten rule retained\n'
        content = b'# synthetic evidence\nregistration marker 789\n'
        if kind.startswith('folder'):
            path = (base_path if kind.startswith('folder_root') else base_path / 'project') / 'new-folder'
            path.mkdir()
            (path / 'nested').mkdir()
            originals = [path / 'one.md', path / 'nested' / 'two.md']
            for original in originals: original.write_bytes(content)
            rules = path / '.sagignore'
            rules.write_bytes(old_rules)
            command = {'command': 'add'} if kind.endswith('_plain') else {'command': 'add_with_types', 'extensions': ['md']}
            payload = {'path': str(path), 'command': command}
        else:
            path = base_path / 'project' / 'new.md'
            path.write_bytes(content)
            originals = [path]
            rules = None
            payload = {'path': str(path), 'command': {'command': 'add'}}
            if kind == 'file_existing':
                owner.call('cli/execute', payload)
                helpers.wait_for(idle, timeout=90)
        foreign.call('draft', {'question': '另一个租户的草稿', 'images': []})
        before = stats()
        assert before[2] == 0
        with sqlite3.connect(tenant_db) as db:
            previous_records = [db.execute('SELECT id,sha256,state FROM managed_files WHERE path=? AND state<>\'deleted\'', (str(original),)).fetchall() for original in originals]
        if point.startswith('cli_registration_after_'):
            stop(server)
            server = start(point)
            helpers.wait_for(idle, timeout=90)
            try:
                owner.call('cli/execute', payload)
                raise AssertionError('test build did not stop at ' + point)
            except (urllib.error.URLError, http.client.RemoteDisconnected, ConnectionResetError):
                pass
            assert server.wait(timeout=20) == -9
        elif point == 'deferred_control_commit_failure':
            with sqlite3.connect(control) as db:
                db.executescript(f'''
                    CREATE TABLE inject_parent(id INTEGER PRIMARY KEY);
                    CREATE TABLE inject_child(parent_id INTEGER, FOREIGN KEY(parent_id) REFERENCES inject_parent(id) DEFERRABLE INITIALLY DEFERRED);
                    CREATE TRIGGER inject_commit_failure AFTER INSERT ON audit_logs WHEN NEW.action='{audit}'
                        BEGIN INSERT INTO inject_child VALUES(1); END;
                ''')
            owner.call('cli/execute', payload, expected=500)
            assert stats() == before
            with sqlite3.connect(control) as db: db.execute('DROP TRIGGER inject_commit_failure')
            stop(server)
        elif point == 'external_rules':
            stop(server)
            server = start('cli_registration_after_rules')
            helpers.wait_for(idle, timeout=90)
            try: owner.call('cli/execute', payload)
            except (urllib.error.URLError, http.client.RemoteDisconnected, ConnectionResetError): pass
            assert server.wait(timeout=20) == -9
            expected_new = rules.read_bytes()
            rules.write_bytes(b'# external modification must survive\n')
            server = start()
            owner.call('workspace', expected=503)
            assert foreign.call('draft')['question'] == '另一个租户的草稿'
            assert rules.read_bytes() == b'# external modification must survive\n'
            stop(server)
            rules.write_bytes(expected_new)
        elif point == 'external_file':
            stop(server)
            server = start('cli_registration_after_tenant_commit')
            helpers.wait_for(idle, timeout=90)
            try: owner.call('cli/execute', payload)
            except (urllib.error.URLError, http.client.RemoteDisconnected, ConnectionResetError): pass
            assert server.wait(timeout=20) == -9
            path.write_bytes(b'external change must survive\n')
            server = start()
            owner.call('workspace')
            assert path.read_bytes() == b'external change must survive\n'
            assert foreign.call('draft')['question'] == '另一个租户的草稿'
            stop(server)
            path.write_bytes(content)
        else: raise AssertionError(point)
        server = start()
        committed = point == 'cli_registration_after_control_commit'
        assert stats() == (before[0] + int(committed), before[1] + int(committed), 0), (kind, point, before, stats())
        assert foreign.call('draft')['question'] == '另一个租户的草稿'
        assert all(original.read_bytes() == content for original in originals)
        if not committed:
            with sqlite3.connect(tenant_db) as db:
                current_records = [db.execute('SELECT id,sha256,state FROM managed_files WHERE path=? AND state<>\'deleted\'', (str(original),)).fetchall() for original in originals]
            assert current_records == previous_records, (kind, point, previous_records, current_records)
            if rules is not None: assert rules.read_bytes() == old_rules
            helpers.wait_for(idle, timeout=90)
            owner.call('cli/execute', payload)
        assert stats() == (before[0] + 1, before[1] + 1, 0)
        if rules is not None:
            assert rules.read_bytes().startswith(old_rules)
            if kind.endswith('_plain'): assert rules.read_bytes() == old_rules
            else: assert b'Super-SAG index options' in rules.read_bytes()
        assert all(original.read_bytes() == content for original in originals)
        return {'kind': kind, 'point': point, 'single_audit': True, 'original_preserved': True,
                'prior_registration_preserved': True, 'other_tenant_usable': True, 'recovered': True}
    except Exception:
        log.flush()
        print('CASE:', kind, point, 'SERVICE LOG:', (root / 'server.log').read_text(errors='replace')[-10000:], flush=True)
        raise
    finally:
        if server.poll() is None: stop(server)
        log.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    parser.add_argument('--workers', type=int, default=2)
    binary = str(Path(parser.parse_args().binary).resolve())
    args = parser.parse_args()
    common = ['cli_registration_after_intent', 'cli_registration_after_tenant_commit',
              'cli_registration_after_control_commit', 'deferred_control_commit_failure']
    folders = common + ['cli_registration_after_rules', 'external_rules']
    cases = [(kind, point) for kind in ('folder_root', 'folder_child') for point in folders]
    cases += [(kind, point) for kind in ('folder_root_plain', 'folder_child_plain') for point in common]
    cases += [(kind, point) for kind in ('file_new', 'file_existing') for point in common]
    cases += [(kind, 'external_file') for kind in ('file_new', 'file_existing')]
    with tempfile.TemporaryDirectory(prefix='sag-cli-registration-crash-') as directory:
        roots = []
        for index in range(len(cases)):
            root = Path(directory) / str(index)
            root.mkdir()
            roots.append(root)
        with concurrent.futures.ThreadPoolExecutor(max_workers=args.workers) as pool:
            outcomes = list(pool.map(lambda case: run_case(binary, roots[case[0]], *case[1]), enumerate(cases)))
    if os.environ.get('SAG_TEST_REPORT'):
        with open(binary, 'rb') as executable: fingerprint = hashlib.file_digest(executable, 'sha256').hexdigest()
        Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({'instrumented_candidate_sha256': fingerprint,
            'test_feature': 'test-fault-injection', 'source': 'synthetic fixtures', 'outcomes': outcomes,
            'limit': '进程 SIGKILL、控制库提交失败和外部规则改动，不代表整机断电或硬盘故障测试。'},
            ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    print('PASS: CLI 新目录与新文件登记在中断、提交失败和外部规则修改后可恢复。')


if __name__ == '__main__': main()
