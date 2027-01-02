#!/usr/bin/env python3
"""Exercise enterprise API/MCP permissions against an isolated real service."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import http.server
import io
import json
import os
from pathlib import Path
import shutil
import socket
import sqlite3
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
import zipfile


def free_port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]


def docx(text):
    output = io.BytesIO()
    with zipfile.ZipFile(output, 'w') as archive:
        archive.comment = b'SyntheticContainerOnly'
        archive.writestr('[Content_Types].xml', '''<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>''')
        archive.writestr('_rels/.rels', '''<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>''')
        archive.writestr('word/document.xml', f'''<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:body></w:document>''')
    return output.getvalue()


def wait_for(fn, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            result = fn()
            if result:
                return result
        except (OSError, urllib.error.URLError):
            pass
        time.sleep(.1)
    raise AssertionError('Timed out waiting for the isolated service')


class DecisionFixture(http.server.BaseHTTPRequestHandler):
    started = threading.Event()
    release = threading.Event()
    finished = threading.Event()

    def log_message(self, *_):
        pass

    def do_POST(self):
        value = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        self.started.set()
        self.release.wait(15)
        answers = {key: {'type': 'noul', 'noul': .75} for key in value['questions']}
        body = json.dumps({'answers': answers}).encode()
        try:
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            pass
        finally:
            self.finished.set()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    parser.add_argument('--with-organization', action='store_true',
                        help='Check the same isolation rules after department admission')
    parser.add_argument('--restrict-originals', action='store_true',
                        help='Keep original downloads restricted while testing the same program operations')
    options = parser.parse_args()
    binary = str(Path(options.binary).resolve())
    with tempfile.TemporaryDirectory(prefix='sag-enterprise-program-') as temporary:
        root = Path(temporary)
        data = root / 'data'
        password = str(uuid.uuid4())
        env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'), APPDATA=str(root / 'config'))
        model = http.server.ThreadingHTTPServer(('127.0.0.1', 0), DecisionFixture)
        thread = threading.Thread(target=model.serve_forever, daemon=True)
        thread.start()

        def cli(*args, stdin=None):
            result = subprocess.run([binary, 'enterprise', '--data-dir', str(data), *args],
                                    input=stdin, text=True, capture_output=True, timeout=60, env=env)
            if result.returncode:
                raise AssertionError(f'CLI failed: {args}: {result.stderr}')
            return result.stdout.strip()

        def rejected_cli(*args, stdin=None):
            result = subprocess.run([binary, 'enterprise', '--data-dir', str(data), *args],
                                    input=stdin, text=True, capture_output=True, timeout=60, env=env)
            assert result.returncode != 0 and password not in result.stdout + result.stderr
            return result

        tenant = cli('init', '--login', 'owner', '--tenant', '测试甲', '--system-admin',
                     '--password-stdin', stdin=password + '\n').split()[-1]
        other = str(uuid.uuid4())
        cli('add-tenant', '--tenant-id', other, '--tenant', '测试乙', '--owner', 'owner')
        cli('add-user', '--login', 'reader', '--password-stdin', stdin=password + '\n')
        cli('configure-model', '--tenant-id', tenant, '--kind', 'jev',
            '--url', f'http://127.0.0.1:{model.server_port}/v1', '--model', 'test-jev',
            '--key-stdin', stdin='fixture-only-key\n')

        base = f'http://127.0.0.1:{free_port()}'
        with (root / 'service.log').open('wb') as log:
            service = subprocess.Popen([binary, 'enterprise', '--data-dir', str(data), 'serve',
                                        '--port', base.rsplit(':', 1)[1]], stdout=log, stderr=log, env=env)
            try:
                wait_for(lambda: urllib.request.urlopen(base, timeout=1).status == 200)

                def request(path, payload=None, headers=None, method=None):
                    headers = dict(headers or {})
                    if payload is not None:
                        headers.setdefault('Content-Type', 'application/json')
                        body = payload if isinstance(payload, bytes) else json.dumps(payload).encode()
                    else:
                        body = None
                    req = urllib.request.Request(base + path, data=body, headers=headers, method=method)
                    try:
                        response = urllib.request.urlopen(req, timeout=30)
                    except urllib.error.HTTPError as error:
                        response = error
                    with response:
                        raw = response.read()
                        try:
                            value = json.loads(raw)
                        except ValueError:
                            value = None
                        return response.status, value, response.headers

                session_args = ('session', 'login', '--server', base, '--login', 'owner',
                                '--tenant-id', tenant, '--password-stdin')
                output = cli(*session_args, stdin=password + '\n')
                assert 'owner' in output and tenant in output
                records = list((root / 'config' / 'com.supersag.enterprise-sessions').glob('*.json'))
                assert len(records) == 1
                record = json.loads(records[0].read_text(encoding='utf-8'))
                assert password not in records[0].read_text(encoding='utf-8')
                assert record['cookie'] not in output
                if os.name != 'nt':
                    assert records[0].stat().st_mode & 0o077 == 0
                assert tenant in cli('session', 'status')
                assert other in cli('session', 'select', '--tenant-id', other)
                rejected_cli('session', 'select', '--tenant-id', str(uuid.uuid4()))
                rejected_cli(*session_args, stdin='incorrect-password\n')
                assert other in cli('session', 'status')
                rejected_cli('session', 'login', '--server', 'http://example.org', '--login', 'owner',
                             '--tenant-id', tenant, '--password-stdin', stdin=password + '\n')
                cli('session', 'logout')
                assert not records[0].exists()
                assert request('/enterprise/session', headers={'Cookie': 'sag_enterprise=' + record['cookie']})[0] == 401

                class Session:
                    def __init__(self, login):
                        status, self.state, headers = request('/enterprise/login',
                            {'login': login, 'password': password}, {'Origin': base})
                        assert status == 200
                        self.cookie = headers['Set-Cookie'].split(';', 1)[0]

                    def headers(self, scoped=True):
                        result = {'Cookie': self.cookie, 'Origin': base}
                        if scoped:
                            result.update({'X-Sag-Tenant': self.state['tenant_id'],
                                           'X-Sag-Scope': str(self.state['scope_version'])})
                        return result

                    def call(self, path, payload=None, scoped=True):
                        status, value, _ = request('/enterprise/' + path, payload, self.headers(scoped))
                        return status, value

                    def select(self, tenant_id):
                        status, self.state = self.call('switch', {'tenant_id': tenant_id,
                            'scope_version': self.state['scope_version']}, False)
                        assert status == 200

                owner, reader, beta = Session('owner'), Session('reader'), Session('owner')
                owner.select(tenant)
                beta.select(other)
                status, invited = owner.call('invite', {'login': 'reader'})
                assert status == 200
                status, reader.state = reader.call('accept', {'member_id': invited['member_id']}, False)
                assert status == 200
                reader.select(tenant)

                def folder(session, name, parent=None):
                    status, result = session.call('folder/create', {'name': name, 'parent_id': parent,
                        'operation_id': str(uuid.uuid4())})
                    assert status == 200, result
                    return result['folder_id']

                project = folder(owner, '项目')
                visible = folder(owner, '公开', project)
                private = folder(owner, '受限', project)
                foreign = folder(beta, '其他租户')

                def permission(folder_id, level):
                    grants = [{'member_id': owner.state['member_id'], 'level': 3}]
                    if level:
                        grants.append({'member_id': reader.state['member_id'], 'level': level})
                    status, value = owner.call('folder/permissions', {'folder_id': folder_id, 'acl_version': owner.call('folder/permissions?folder_id='+folder_id)[1]['acl_version'],
                        'custom': True, 'grants': grants})
                    assert status == 200, value

                def upload(session, folder_id, name, marker):
                    target = {'folder_id': folder_id, 'name': name, 'operation_id': str(uuid.uuid4())}
                    query = urllib.parse.urlencode({'target': json.dumps(target)})
                    body = marker if isinstance(marker, bytes) else f'# 桥梁巡检\n\n桥梁巡检安全养护计划 {marker}。\n'.encode()
                    status, _, _ = request('/enterprise/upload?' + query, body, session.headers())
                    assert status == 200

                permission(project, 1)
                permission(private, 0)
                upload(owner, visible, '公开巡检.md', 'PublicMarkerZX23')
                upload(owner, visible, '机具清单.docx', docx('机具盘点检修 DocxUnique819。'))
                upload(owner, private, '私密巡检.md', 'PrivateMarkerZX23')
                upload(beta, foreign, '异租户巡检.md', 'ForeignMarkerZX23')
                wait_for(lambda: sum(bool(f['indexed']) for f in owner.call('workspace')[1]['files']) == 3)
                wait_for(lambda: sum(bool(f['indexed']) for f in beta.call('workspace')[1]['files']) == 1)

                if options.restrict_originals:
                    status, policy = owner.call('download-policy')
                    assert status == 200 and not policy['restrict_original_downloads']
                    status, saved = owner.call('download-policy', {**policy, 'restrict_original_downloads': True})
                    assert status == 200 and saved['restrict_original_downloads']
                    document = next(f for f in reader.call('workspace')[1]['files'] if f['name'] == '机具清单.docx')
                    params = urllib.parse.urlencode({'file_id': document['id'], 'revision': document['revision']})
                    assert reader.call('file/download?' + params)[0] == 403
                    status, preview = reader.call('file/preview?' + params)
                    assert status == 200 and 'DocxUnique819' in preview['body']
                    assert 'SyntheticContainerOnly' not in json.dumps(preview)
                    print('PASS restricted DOCX preview shows indexed text only, original denied')
                assert reader.call('api/keys/create', {'name': 'denied', 'folders': [project]})[0] != 200
                assert owner.call('api/keys/create', {'name': 'empty', 'folders': []})[0] != 200
                permission(project, 3)
                status, made = reader.call('api/keys/create', {'name': 'integration', 'folders': [project]})
                assert status == 200
                secret = made['key']
                assert len(secret) == 68 and secret.startswith('sag_')
                status, keys = reader.call('api/keys')
                assert status == 200 and len(keys) == 1 and not keys[0]['copyable']
                assert secret not in json.dumps(keys)
                key_id = keys[0]['id']
                assert reader.call('api/keys/create', {'name': 'denied', 'folders': [private]})[0] != 200
                assert beta.call('api/keys/update', {'id': key_id, 'folders': [foreign]})[0] != 200

                def program(path, payload=None, key=secret, method=None):
                    headers = {'Authorization': 'Bearer ' + key} if key else {}
                    if path == '/mcp':
                        headers['Accept'] = 'application/json, text/event-stream'
                    return request(path, payload, headers, method)[:2]

                # Verified API key callers share the department's admission count with SSE.
                policy = 'platform/concurrency'
                def department():
                    return next(x for x in owner.call(policy, None, False)[1]['tenants'] if x['tenant_id'] == tenant)

                def cap(value):
                    assert owner.call(policy, dict(tenant_id=tenant, limit=value, version=department()['version']), False)[0] == 200

                cap(1)
                with urllib.request.urlopen(urllib.request.Request(
                        base + '/enterprise/events', headers=owner.headers()), timeout=5) as events:
                    assert events.readline().strip() == b': connected'
                    for route, payload in (('/v1/folders', None), ('/mcp', {'jsonrpc': '2.0', 'id': 1, 'method': 'tools/list'})):
                        code, error = program(route, payload)
                        assert code == 429 and error['error']['code'] == 'busy', (route, code)
                    assert department()['history']['denied'] == 2
                    cap(0)
                    assert program('/v1/folders')[0] == 200
                print('PASS API key REST and MCP share department concurrency with browser streams')

                assert program('/v1/folders', key='')[0] == 401
                for route in ('member/handover?member_id=', 'platform/user/handover?user_id='):
                    status, result = program('/enterprise/' + route + invited['member_id'])
                    assert status in (401, 403) and 'managed_count' not in json.dumps(result)
                if options.with_organization:
                    from enterprise_organization_fixture import connect_departments
                    query = {'query': '桥梁巡检', 'mode': 'fast'}
                    before_status, before = program('/v1/search', query)
                    assert before_status == 200 and 'PublicMarkerZX23' in json.dumps(before)
                    org_id = connect_departments(owner, beta)
                    after_status, after = program('/v1/search', query)
                    for result in (before, after):
                        visible_text = json.dumps(result)
                        assert 'PublicMarkerZX23' in visible_text
                        assert all(marker not in visible_text for marker in ('PrivateMarkerZX23', 'ForeignMarkerZX23'))
                    assert after_status == 200
                    for route, payload in [('organizations', None), ('organizations/' + org_id + '/members', None),
                                           ('organizations', {'operation_id': str(uuid.uuid4()), 'name': '不得创建'})]:
                        status, denied = program('/enterprise/' + route, payload)
                        assert status in (401, 403) and org_id not in json.dumps(denied)
                    assert len(owner.call('organizations')[1]) == 1
                    print('PASS pre-existing key remains scoped and cannot act for organization')

                status, roots = program('/v1/folders')
                assert status == 200 and '受限' not in json.dumps(roots, ensure_ascii=False)
                project_path = Path(roots['folders'][0]['path'])
                public_path = project_path / '公开'
                assert public_path.is_dir()
                cli('session', 'login', '--server', base, '--login', 'reader', '--tenant-id', tenant,
                    '--password-stdin', stdin=password + '\n')
                assert reader.call('settings/operation', {'operation': 'get_access'}) == (200, {'enabled': True})
                assert reader.call('settings/operation', {'operation': 'set_access',
                    'args': {'access': {'enabled': False}}})[0] == 403

                def scoped_cli(*arguments, expected=0):
                    result = subprocess.run([binary, *arguments], cwd=root,
                        env=dict(env, SAG_ENTERPRISE_DATA_DIR=str(data)), text=True, capture_output=True, timeout=120)
                    assert result.returncode == expected, (result.returncode, result.stderr)
                    return result.stdout

                cli_status = scoped_cli('status')
                assert '已连接 Super-SAG 后台服务' in cli_status
                assert 'CLI 接入：true' in cli_status and 'JEV 已配置：true' in cli_status
                assert owner.call('settings/operation', {'operation': 'set_access',
                    'args': {'access': {'enabled': False}}})[0] == 200
                assert 'CLI 接入：false' in scoped_cli('status')
                scoped_cli('--fast', '桥梁巡检', '--path', str(project_path), '--json', expected=1)
                scoped_cli('list', '--json', expected=1)
                scoped_cli('check', str(project_path), '--json', expected=2)
                scoped_cli('remove', str(public_path / '公开巡检.md'), expected=1)
                scoped_cli('config', '--enable', expected=1)
                cli('session', 'login', '--server', base, '--login', 'owner', '--tenant-id', tenant,
                    '--password-stdin', stdin=password + '\n')
                enabled = json.loads(scoped_cli('config', '--enable'))
                assert enabled['has_key'] and 'CLI 接入：true' in scoped_cli('status')
                configured = scoped_cli('config', '--model', 'test-jev-two')
                assert json.loads(configured)['model'] == 'test-jev-two'
                assert 'fixture-only-key' not in configured
                assert 'test-jev-two' not in json.dumps(beta.call('workspace')[1]['settings'])
                cli('session', 'login', '--server', base, '--login', 'reader', '--tenant-id', tenant,
                    '--password-stdin', stdin=password + '\n')
                listed = json.loads(scoped_cli('list', '--json'))
                assert len(listed) == 1 and listed[0]['name'] == '项目'
                assert listed[0]['count'] == 2 and listed[0]['path'] == str(project_path)
                assert '受限' not in json.dumps(listed, ensure_ascii=False)
                assert '其他租户' not in json.dumps(listed, ensure_ascii=False)
                foreign_path = data / 'tenants' / other / 'web-library' / '其他租户'
                scoped_cli('add', str(foreign_path), '--types', 'md', expected=1)
                assert not (foreign_path / '.sagignore').exists()
                checked = json.loads(scoped_cli('check', str(project_path), '--json'))
                assert checked['coverage'] == 'included' and checked['index_ready']
                assert checked['indexed_files'] == 2 and checked['roots'][0]['count'] == 2
                scoped_cli('check', str(project_path / '受限'), '--json', expected=2)
                scoped_cli('check', str(root), '--json', expected=2)
                scoped_cli('config', '--model', 'unauthorized-change', expected=1)

                # An operator may place a new original inside an authorized
                # tenant folder; CLI add registers it without moving its bytes.
                new_file = public_path / '新登记.md'
                new_bytes = '# 新登记\n\n登记验证 NewlyRegisteredZX42。\n'.encode()
                new_file.write_bytes(new_bytes)
                added = json.loads(scoped_cli('add', str(new_file), '--json'))
                assert added['path'] == str(new_file) and new_file.read_bytes() == new_bytes
                assert 'NewlyRegisteredZX42' in json.dumps(program('/v1/search', {'query': '登记验证', 'mode': 'fast'})[1])
                record = next(item for item in owner.call('workspace')[1]['files'] if item['name'] == '新登记.md')
                scoped_cli('add', str(new_file), '--json')
                again = next(item for item in owner.call('workspace')[1]['files'] if item['name'] == '新登记.md')
                assert (again['id'], again['revision']) == (record['id'], record['revision'])
                hidden_file = project_path / '受限' / '越权登记.md'
                hidden_file.write_text('restricted', encoding='utf-8')
                scoped_cli('add', str(hidden_file), expected=1)
                assert not any(item['name'] == '越权登记.md' for item in owner.call('workspace')[1]['files'])
                hidden_file.unlink()
                foreign_new = foreign_path / '跨租户新增.md'
                foreign_new.write_text('foreign', encoding='utf-8')
                scoped_cli('add', str(foreign_new), expected=1)
                assert not any(item['name'] == '跨租户新增.md' for item in beta.call('workspace')[1]['files'])
                foreign_new.unlink()
                alias = public_path / '链接.md'
                alias.symlink_to(project_path / '受限' / '私密巡检.md')
                scoped_cli('add', str(alias), expected=1)
                alias.unlink()
                # While hashing a large input, other tenants stay responsive;
                # revoking write access prevents the pending registration.
                if Path(f'/proc/{service.pid}/fd').is_dir():
                    large = public_path / '并发登记.md'
                    with large.open('wb') as file:
                        file.truncate(513 * 1024 * 1024)
                    process = subprocess.Popen([binary, 'add', str(large), '--json'], cwd=root,
                        env=dict(env, SAG_ENTERPRISE_DATA_DIR=str(data)), text=True,
                        stdout=subprocess.PIPE, stderr=subprocess.PIPE)
                    def source_is_open():
                        try:
                            for entry in Path(f'/proc/{service.pid}/fd').iterdir():
                                try:
                                    if os.readlink(entry) == str(large):
                                        return True
                                except OSError:
                                    continue
                        except (FileNotFoundError, PermissionError):
                            pass
                        return False
                    wait_for(source_is_open, timeout=15)
                    beta_status, _ = beta.call('workspace')
                    assert beta_status == 200
                    assert source_is_open(), 'The other tenant did not respond before hashing finished'
                    permission(project, 1)
                    stdout, stderr = process.communicate(timeout=60)
                    assert process.returncode != 0, (stdout, stderr)
                    assert large.exists() and not any(item['name'] == '并发登记.md' for item in owner.call('workspace')[1]['files'])
                    permission(project, 3)
                    large.unlink()
                assert owner.call('file/action', {'file_id': record['id'], 'revision': record['revision'],
                    'action': 'delete'})[0] == 200
                assert not new_file.exists()
                wait_for(lambda: len(owner.call('workspace')[1]['files']) == 3)
                result = json.loads(scoped_cli('--fast', '桥梁巡检', '--path', str(project_path), '--json'))
                text = json.dumps(result, ensure_ascii=False)
                assert 'PublicMarkerZX23' in text and 'PrivateMarkerZX23' not in text and 'ForeignMarkerZX23' not in text
                converted_cli = json.loads(scoped_cli('--fast', '机具盘点', '--path', str(project_path), '--json'))
                assert any(hit['absolute_path'].endswith('机具清单.docx') for hit in converted_cli['results'])
                matched = json.loads(scoped_cli('-F', '-c', 'MarkerZX23', '--path', str(project_path), '--json'))
                text = json.dumps(matched, ensure_ascii=False)
                assert 'PublicMarkerZX23' in text and 'PrivateMarkerZX23' not in text and 'ForeignMarkerZX23' not in text
                multi = json.loads(scoped_cli('-F', '-e', 'PublicMarker', '-e', 'DocxUnique819',
                                             '--path', str(project_path), '--json'))
                assert len({hit['absolute_path'] for hit in multi['results']}) == 2
                regex = json.loads(scoped_cli('-E', '--count', 'PublicMarker[A-Z]+[0-9]+',
                                              '--path', str(project_path), '--json'))
                assert regex['matched'] and regex['files'][0]['count'] == 1
                with sqlite3.connect(data / 'control.sqlite') as database:
                    audit = database.execute('SELECT actor_type,actor_id,action,resource_id FROM audit_logs WHERE tenant_id=?',
                                             (tenant,)).fetchall()
                assert any(kind == 'member' and actor == reader.state['member_id'] and action == 'cli_search'
                           for kind, actor, action, _ in audit)
                assert any(kind == 'member' and actor == reader.state['member_id'] and action == 'cli_match'
                           for kind, actor, action, _ in audit)
                assert any(kind == 'member' and actor == owner.state['member_id'] and action == 'cli_configuration_updated'
                           for kind, actor, action, _ in audit)
                assert any(kind == 'api_key' and actor == key_id and resource == reader.state['member_id']
                           for kind, actor, _, resource in audit)
                scoped_cli('-F', '-q', 'AbsentMarker', '--path', str(project_path), expected=1)
                scoped_cli('--fast', '桥梁巡检', '--path', str(root), '--json', expected=1)
                scoped_cli('remove', str(project_path), expected=1)
                assert (public_path / '公开巡检.md').is_file()
                scoped_cli('remove', str(project_path / '受限'), expected=1)
                nested = folder(owner, '独立子目录', visible)
                permission(nested, 0)
                scoped_cli('remove', str(public_path), expected=1)
                scoped_cli('add', str(public_path), '--types', 'md', expected=1)
                assert not (public_path / '.sagignore').exists()
                permission(nested, 3)
                public_file = next(item for item in owner.call('workspace')[1]['files'] if item['name'] == '公开巡检.md')
                original_bytes = (public_path / '公开巡检.md').read_bytes()
                removed_folder = json.loads(scoped_cli('remove', str(public_path), '--json'))
                assert removed_folder['path'] == str(public_path)
                assert (public_path / '公开巡检.md').read_bytes() == original_bytes
                assert 'PublicMarkerZX23' not in json.dumps(program('/v1/search', {'query': '桥梁巡检', 'mode': 'fast'})[1])
                assert owner.call('files?' + urllib.parse.urlencode({'folder_id': visible}))[0] != 200
                assert owner.call('files/removed') == (200, [])
                assert owner.call('folder/create', {'parent_id': visible, 'name': '不能创建',
                    'operation_id': str(uuid.uuid4())})[0] != 200
                assert owner.call('folder/rename', {'folder_id': visible, 'name': '不能改名'})[0] != 200
                assert owner.call('folder/delete', {'folder_id': visible})[0] != 200
                assert owner.call('file/action', {'file_id': public_file['id'], 'revision': public_file['revision'],
                    'action': 'delete'})[0] != 200
                target = {'folder_id': visible, 'name': '不能上传.md', 'operation_id': str(uuid.uuid4())}
                assert request('/enterprise/upload?' + urllib.parse.urlencode({'target': json.dumps(target)}),
                    b'fixture', owner.headers())[0] != 200
                assert (public_path / '公开巡检.md').read_bytes() == original_bytes
                scoped_cli('add', str(public_path), '--types', 'zip', expected=1)
                assert not (public_path / '.sagignore').exists()
                unrelated_rules = root / 'unrelated-rules.txt'
                unrelated_rules.write_text('original rules', encoding='utf-8')
                (public_path / '.sagignore').symlink_to(unrelated_rules)
                scoped_cli('add', str(public_path), '--types', 'md', expected=1)
                assert unrelated_rules.read_text(encoding='utf-8') == 'original rules'
                (public_path / '.sagignore').unlink()
                (public_path / '公开巡检.md').write_bytes(original_bytes + b'changed')
                scoped_cli('add', str(public_path), '--types', 'md', '--json', expected=1)
                assert not (public_path / '.sagignore').exists()
                (public_path / '公开巡检.md').write_bytes(original_bytes)
                restored_folder = json.loads(scoped_cli('add', str(public_path), '--types', 'md', '--json'))
                assert restored_folder['path'] == str(public_path)
                assert restored_folder['index_status'] in ('ready', 'partial')
                assert 'PublicMarkerZX23' in json.dumps(program('/v1/search', {'query': '桥梁巡检', 'mode': 'fast'})[1])
                assert 'DocxUnique819' not in json.dumps(program('/v1/search', {'query': '机具盘点', 'mode': 'fast'})[1])
                types = json.loads(scoped_cli('check', str(public_path), '--json'))['extensions']
                assert types == ['md']
                scoped_cli('add', str(public_path), '--types', 'MD,.docx,md', '--json')
                types = json.loads(scoped_cli('check', str(public_path), '--json'))['extensions']
                assert types == ['docx', 'md']
                assert 'DocxUnique819' in json.dumps(program('/v1/search', {'query': '机具盘点', 'mode': 'fast'})[1])
                assert owner.call('settings/operation', {'operation': 'set_index_paused', 'args': {'paused': True}})[0] == 200
                scoped_cli('remove', str(public_path), '--json')
                with ThreadPoolExecutor(max_workers=1) as pool:
                    folder_restore = pool.submit(scoped_cli, 'add', str(public_path), '--json', expected=1)
                    wait_for(lambda: any(item['id'] == visible for item in owner.call('workspace')[1]['folders']))
                    permission(nested, 0)
                    folder_restore.result(timeout=10)
                assert owner.call('settings/operation', {'operation': 'set_index_paused', 'args': {'paused': False}})[0] == 200
                permission(nested, 3)
                wait_for(lambda: 'PublicMarkerZX23' in json.dumps(program('/v1/search', {'query': '桥梁巡检', 'mode': 'fast'})[1]))
                assert owner.call('folder/permissions', {'folder_id': nested, 'acl_version': owner.call('folder/permissions?folder_id='+nested)[1]['acl_version'], 'custom': False, 'grants': []})[0] == 200
                scoped_cli('remove', str(project_path / '受限' / '私密巡检.md'), expected=1)
                permission(project, 1)
                scoped_cli('remove', str(public_path / '公开巡检.md'), expected=1)
                permission(project, 3)
                public_file = next(item for item in owner.call('workspace')[1]['files'] if item['name'] == '公开巡检.md')
                cli('session', 'login', '--server', base, '--login', 'owner', '--tenant-id', tenant,
                    '--password-stdin', stdin=password + '\n')
                removed_root = json.loads(scoped_cli('remove', str(project_path), '--json'))
                assert removed_root['path'] == str(project_path)
                assert (public_path / '公开巡检.md').is_file()
                service.terminate()
                service.wait(timeout=15)
                service = subprocess.Popen([binary, 'enterprise', '--data-dir', str(data), 'serve',
                                            '--port', base.rsplit(':', 1)[1]], stdout=log, stderr=log, env=env)
                wait_for(lambda: urllib.request.urlopen(base, timeout=1).status == 200)
                assert owner.call('workspace')[1]['folders'] == []
                assert owner.call('folders/removed') == (200, [{'id': project, 'path': '/项目'}])
                assert reader.call('folders/removed') == (200, [])
                assert reader.call('folder/restore', {'folder_id': project})[0] != 200
                assert json.loads(scoped_cli('list', '--json')) == []
                assert program('/v1/search', {'query': '桥梁巡检', 'mode': 'fast'})[0] != 200
                assert any(item['name'] == '异租户巡检.md' for item in beta.call('workspace')[1]['files'])
                assert owner.call('files?' + urllib.parse.urlencode({'folder_id': visible}))[0] != 200
                assert owner.call('folder/create', {'parent_id': visible, 'name': '不能创建',
                    'operation_id': str(uuid.uuid4())})[0] != 200
                assert owner.call('file/action', {'file_id': public_file['id'], 'revision': public_file['revision'],
                    'action': 'delete'})[0] != 200
                restored_root = json.loads(scoped_cli('add', str(project_path), '--json'))
                assert restored_root['path'] == str(project_path)
                assert restored_root['index_status'] in ('ready', 'partial')
                assert owner.call('folders/removed') == (200, [])
                assert any(item['id'] == public_file['id'] and item['indexed']
                           for item in owner.call('workspace')[1]['files'])
                removed = json.loads(scoped_cli('remove', str(public_path / '公开巡检.md'), '--json'))
                assert removed['path'] == str(public_path / '公开巡检.md')
                assert (public_path / '公开巡检.md').is_file()
                assert 'PublicMarkerZX23' not in json.dumps(program('/v1/search', {'query': '桥梁巡检', 'mode': 'fast'})[1])
                foreign_file = next(item for item in beta.call('workspace')[1]['files'] if item['name'] == '异租户巡检.md')
                assert beta.call('file/action', {'file_id': foreign_file['id'], 'revision': foreign_file['revision'],
                    'action': 'remove'})[0] == 200
                owner_removed = owner.call('files/removed')
                beta_removed = beta.call('files/removed')
                assert owner_removed[0] == beta_removed[0] == 200
                assert [item['id'] for item in owner_removed[1]] == [public_file['id']]
                assert [item['id'] for item in beta_removed[1]] == [foreign_file['id']]
                permission(project, 1)
                assert reader.call('files/removed') == (200, [])
                cli('session', 'login', '--server', base, '--login', 'reader', '--tenant-id', tenant,
                    '--password-stdin', stdin=password + '\n')
                scoped_cli('add', str(public_path / '公开巡检.md'), '--json', expected=1)
                permission(project, 3)
                assert owner.call('settings/operation', {'operation': 'set_index_paused', 'args': {'paused': True}})[0] == 200
                with ThreadPoolExecutor(max_workers=1) as pool:
                    running_restore = pool.submit(scoped_cli, 'add', str(public_path / '公开巡检.md'), '--json', expected=1)
                    wait_for(lambda: owner.call('files/removed')[1] == [])
                    permission(project, 1)
                    running_restore.result(timeout=10)
                assert owner.call('settings/operation', {'operation': 'set_index_paused', 'args': {'paused': False}})[0] == 200
                wait_for(lambda: any(item['id'] == public_file['id'] and item['indexed']
                                     for item in owner.call('workspace')[1]['files']))
                cli('session', 'login', '--server', base, '--login', 'owner', '--tenant-id', tenant,
                    '--password-stdin', stdin=password + '\n')
                scoped_cli('remove', str(public_path / '公开巡检.md'), '--json')
                scoped_cli('add', str(public_path / '公开巡检.md'), '--types', 'md', expected=1)
                restored = json.loads(scoped_cli('add', str(public_path / '公开巡检.md'), '--json'))
                assert restored['path'] == str(public_path / '公开巡检.md')
                assert restored['index_status'] in ('ready', 'partial') and restored['cli_authorized']
                assert beta.call('file/action', {'file_id': foreign_file['id'], 'revision': foreign_file['revision'],
                    'action': 'restore'})[0] == 200
                assert any(item['id'] == public_file['id'] and item['indexed']
                           for item in owner.call('workspace')[1]['files'])
                assert owner.call('settings/operation', {'operation': 'set_index_paused', 'args': {'paused': True}})[0] == 200
                scoped_cli('remove', str(public_path / '公开巡检.md'), '--json')
                timed_out = subprocess.run([binary, 'add', str(public_path / '公开巡检.md'), '--timeout', '1', '--json'],
                    cwd=root, env=dict(env, SAG_ENTERPRISE_DATA_DIR=str(data)), text=True, capture_output=True, timeout=15)
                assert timed_out.returncode == 1 and '文件已恢复' in timed_out.stderr, (timed_out.returncode, timed_out.stdout, timed_out.stderr)
                assert (public_path / '公开巡检.md').is_file()
                assert owner.call('settings/operation', {'operation': 'set_index_paused', 'args': {'paused': False}})[0] == 200
                wait_for(lambda: any(item['id'] == public_file['id'] and item['indexed']
                                     for item in owner.call('workspace')[1]['files']))
                with sqlite3.connect(data / 'control.sqlite') as database:
                    assert database.execute('SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND actor_id=? AND action=?',
                        (tenant, owner.state['member_id'], 'cli_remove')).fetchone()[0] == 3
                    assert database.execute('SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND actor_id=? AND action=?',
                        (tenant, owner.state['member_id'], 'cli_restore')).fetchone()[0] == 2
                    assert database.execute('SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND actor_id=? AND action=?',
                        (tenant, reader.state['member_id'], 'cli_restore')).fetchone()[0] == 1
                    for action in ('cli_folder_removed', 'cli_folder_restored'):
                        assert database.execute('SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND actor_id=? AND action=?',
                            (tenant, reader.state['member_id'], action)).fetchone()[0] == 2
                        assert database.execute('SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND actor_id=? AND action=?',
                            (tenant, owner.state['member_id'], action)).fetchone()[0] == 1
                    assert database.execute('SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND actor_id=? AND action=?',
                        (tenant, reader.state['member_id'], 'cli_folder_reindexed')).fetchone()[0] == 1
                permission(project, 3)
                cli('session', 'login', '--server', base, '--login', 'reader', '--tenant-id', tenant,
                    '--password-stdin', stdin=password + '\n')

                personal_fixture = root / 'personal-fixture'
                personal_fixture.mkdir()
                shutil.copy2(public_path / '公开巡检.md', personal_fixture / '公开巡检.md')
                personal_env = dict(env, SAG_DATA_DIR=str(root / 'personal-data'))
                try:
                    subprocess.run([binary, 'add', str(personal_fixture)], env=personal_env,
                                   capture_output=True, check=True, timeout=60)
                    original = subprocess.run([binary, '--fast', '桥梁巡检', str(personal_fixture), '--json'],
                                              env=personal_env, capture_output=True, text=True, check=True, timeout=30)
                    baseline = json.loads(original.stdout)
                    fields = ('heading', 'start_line', 'end_line', 'content')
                    assert [[hit[field] for field in fields] for hit in result['results']] == [
                        [hit[field] for field in fields] for hit in baseline['results']]
                    original_match = subprocess.run([binary, '-F', '-c', 'MarkerZX23', str(personal_fixture), '--json'],
                                                    env=personal_env, capture_output=True, text=True, check=True, timeout=30)
                    baseline_match = json.loads(original_match.stdout)
                    assert [[hit.get(field) for field in fields] for hit in matched['results']] == [
                        [hit.get(field) for field in fields] for hit in baseline_match['results']]
                finally:
                    subprocess.run([binary, 'service', 'stop'], env=personal_env, capture_output=True, timeout=30)
                assert program('/v1/status')[0] == 200
                status, result = program('/v1/search', {'query': '桥梁巡检', 'mode': 'fast'})
                text = json.dumps(result, ensure_ascii=False)
                assert status == 200 and '公开巡检' in text
                assert 'PrivateMarkerZX23' not in text and 'ForeignMarkerZX23' not in text
                status, converted = program('/v1/search', {'query': '机具盘点', 'mode': 'fast'})
                assert status == 200 and 'DocxUnique819' in json.dumps(converted)
                assert program('/enterprise/folder/create', {'name': 'bad'})[0] != 200
                assert program('/v1/search', method='GET')[0] == 405
                assert program('/v1/search', {'query': '桥梁', 'mode': 'fast', 'paths': ['/etc']})[0] == 403

                def mcp(method, params):
                    status, result = program('/mcp', {'jsonrpc': '2.0', 'id': 1,
                                                     'method': method, 'params': params})
                    assert status == 200 and 'error' not in result, result
                    return result['result']

                assert mcp('initialize', {'protocolVersion': '2025-03-26', 'capabilities': {},
                                         'clientInfo': {'name': 'test', 'version': '1'}})['protocolVersion']
                assert {t['name'] for t in mcp('tools/list', {})['tools']} == {'folders', 'search', 'match', 'read', 'find-files', 'show-image'}
                def invoke_tool(name, **arguments):
                    return mcp('tools/call', dict(name=name, arguments=arguments))

                def allowed(name, marker, **arguments):
                    reply = invoke_tool(name, **arguments)
                    assert not reply.get('isError') and marker in json.dumps(reply, ensure_ascii=False), (name,reply.get('structuredContent',{}).get('code'))

                allowed('folders', '公开', path=str(project_path))
                allowed('read', 'PublicMarkerZX23', path=str(public_path / '公开巡检.md'))
                allowed('find-files', '公开巡检', query='公开巡检')
                restricted = str(project_path / '受限')
                for tool, inputs in [
                    ('folders', dict(path=restricted)),
                    ('find-files', dict(query='私密巡检', paths=[restricted])),
                    ('read', dict(path=restricted+'/私密巡检.md')),
                    ('show-image', dict(path=restricted+'/私密.png')),
                    ('match', dict(pattern='PrivateMarkerZX23', paths=[restricted])),
                    ('search', dict(query='桥梁巡检', mode='fast', paths=[restricted])),
                ]:
                    result = invoke_tool(tool, **inputs)
                    assert result.get('isError') and 'PrivateMarkerZX23' not in json.dumps(result), tool

                import base64
                pixel = base64.b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=')
                for folder_id, image_name in ((visible, '公开.png'), (private, '私密.png')):
                    upload(owner, folder_id, image_name, pixel)
                allowed('show-image', 'image', path=str(public_path/'公开.png'))
                assert invoke_tool('show-image', path=restricted+'/私密.png').get('isError')
                for record in owner.call('workspace')[1]['files']:
                    if record['name'] in ('公开.png', '私密.png'):
                        assert owner.call('file/action', {'file_id': record['id'], 'revision': record['revision'], 'action': 'delete'})[0] == 200
                print('PASS six legacy tools scoped positive and negative calls')

                for mode, pattern in [('fixed', 'MarkerZX23'), ('regex', 'PublicMarker[A-Z]+[0-9]+')]:
                    match = json.dumps(mcp('tools/call', {'name': 'match',
                        'arguments': {'pattern': pattern, 'mode': mode}}), ensure_ascii=False)
                    assert 'PublicMarkerZX23' in match
                    assert 'PrivateMarkerZX23' not in match and 'ForeignMarkerZX23' not in match
                converted_match = json.dumps(mcp('tools/call', {'name': 'match',
                    'arguments': {'pattern': 'DocxUnique819', 'mode': 'fixed'}}), ensure_ascii=False)
                assert 'DocxUnique819' in converted_match
                search = json.dumps(mcp('tools/call', {'name': 'search',
                    'arguments': {'query': '桥梁巡检', 'mode': 'fast'}}), ensure_ascii=False)
                assert '公开巡检' in search and 'PrivateMarkerZX23' not in search
                assert 'ForeignMarkerZX23' not in search

                wait_for(lambda: all(item['status'] not in ('pending', 'indexing') for item in owner.call('workspace')[1]['roots'])
                         and not owner.call('workspace')[1]['status']['tasks'])
                assert reader.call('roots/remove-all', {})[0] != 200
                with ThreadPoolExecutor(max_workers=1) as pool:
                    running = pool.submit(program, '/v1/search', {'query': '桥梁巡检 安全 清理', 'mode': 'deep'})
                    assert DecisionFixture.started.wait(20), 'Decision request did not start'
                    assert owner.call('roots/remove-all', {})[0] == 200
                    status, result = running.result(timeout=10)
                    assert status != 200 and 'PublicMarkerZX23' not in json.dumps(result)
                DecisionFixture.release.set()
                assert DecisionFixture.finished.wait(5)
                assert owner.call('workspace')[1]['folders'] == []
                assert (public_path / '公开巡检.md').is_file()
                assert any(item['name'] == '异租户巡检.md' for item in beta.call('workspace')[1]['files'])
                assert owner.call('folder/restore', {'folder_id': project})[0] == 200
                wait_for(lambda: sum(bool(item['indexed']) for item in owner.call('workspace')[1]['files']) == 3)
                DecisionFixture.started.clear()
                DecisionFixture.release.clear()
                DecisionFixture.finished.clear()

                with ThreadPoolExecutor(max_workers=1) as pool:
                    running = pool.submit(program, '/v1/search', {'query': '桥梁巡检', 'mode': 'deep'})
                    assert DecisionFixture.started.wait(20), 'Decision request did not start'
                    assert reader.call('api/keys/update', {'id': key_id, 'folders': [visible]})[0] == 200
                    status, result = running.result(timeout=10)
                    assert status != 200 and 'PublicMarkerZX23' not in json.dumps(result)
                DecisionFixture.release.set()
                assert DecisionFixture.finished.wait(5)
                permission(project, 1)
                assert program('/v1/search', {'query': '桥梁巡检', 'mode': 'fast'})[0] == 200
                status, result = program('/v1/search', {'query': '桥梁巡检', 'mode': 'deep'})
                text = json.dumps(result, ensure_ascii=False)
                assert status == 200 and 'PublicMarkerZX23' in text and 'PrivateMarkerZX23' not in text
                deep_cli = json.loads(scoped_cli('--hops', '0', '桥梁巡检', '--path', str(project_path), '--json'))
                assert 'PublicMarkerZX23' in json.dumps(deep_cli, ensure_ascii=False)
                status, converted = program('/v1/search', {'query': '机具盘点', 'mode': 'deep'})
                assert status == 200 and 'DocxUnique819' in json.dumps(converted)
                DecisionFixture.started.clear()
                DecisionFixture.release.clear()
                DecisionFixture.finished.clear()
                with ThreadPoolExecutor(max_workers=1) as pool:
                    running_cli = pool.submit(scoped_cli, '--hops', '0', '机具盘点 检修',
                                              '--path', str(project_path), '--json', expected=1)
                    assert DecisionFixture.started.wait(20), 'CLI decision request did not start'
                    assert owner.call('settings/operation', {'operation': 'set_access',
                        'args': {'access': {'enabled': False}}})[0] == 200
                    assert owner.call('settings/operation', {'operation': 'set_access',
                        'args': {'access': {'enabled': True}}})[0] == 200
                    running_cli.result(timeout=10)
                DecisionFixture.release.set()
                assert DecisionFixture.finished.wait(5)
                assert program('/v1/folders')[0] == 200
                scoped_cli('--fast', '桥梁巡检', '--path', str(project_path), '--json')
                DecisionFixture.started.clear()
                DecisionFixture.release.clear()
                DecisionFixture.finished.clear()
                with ThreadPoolExecutor(max_workers=1) as pool:
                    # Use a different query so the successful request above cannot hit the Jev cache.
                    running = pool.submit(program, '/v1/search', {'query': '桥梁巡检 安全', 'mode': 'deep'})
                    assert DecisionFixture.started.wait(20), 'Decision request did not start'
                    revoke_start_ns = time.time_ns()
                    permission(project, 0)
                    revoke_ack_ns = time.time_ns()
                    status, result = running.result(timeout=10)
                    print('API ACL revoke, acknowledgement, observed stop (ns), status:',
                          revoke_start_ns, revoke_ack_ns, time.time_ns(), status)
                    assert status != 200 and 'PublicMarkerZX23' not in json.dumps(result)
                DecisionFixture.release.set()
                assert DecisionFixture.finished.wait(5)
                assert program('/v1/search', {'query': '桥梁巡检', 'mode': 'fast'})[0] != 200
                assert json.loads(scoped_cli('list', '--json')) == []
                scoped_cli('check', str(project_path), '--json', expected=2)
                scoped_cli('--fast', '桥梁巡检', '--path', str(project_path), '--json', expected=1)
                scoped_cli('-F', '-q', 'PublicMarkerZX23', '--path', str(project_path), expected=2)
                permission(project, 3)
                status, used_keys = reader.call('api/keys')
                assert status == 200 and used_keys[0]['last_used_at'] is not None
                assert reader.call('api/keys/create', {'name': 'expired', 'folders': [project],
                                                       'expires_at': int(time.time()) - 1})[0] != 200
                # Hold a real MCP tools/call at the local decision service. Checking
                # only tools/list after revocation would miss a stale in-flight result.
                DecisionFixture.started.clear()
                DecisionFixture.release.clear()
                DecisionFixture.finished.clear()
                mcp_call = {'jsonrpc': '2.0', 'id': 3, 'method': 'tools/call', 'params': {
                    'name': 'search', 'arguments': {'query': '桥梁巡检 桥面复核', 'mode': 'deep'}}}
                with ThreadPoolExecutor(max_workers=1) as pool:
                    pending = pool.submit(program, '/mcp', mcp_call)
                    try:
                        assert DecisionFixture.started.wait(20), 'MCP decision request did not start'
                        assert not pending.done()
                        revoke_start_ns = time.time_ns()
                        assert reader.call('api/keys/revoke', {'id': key_id})[0] == 200
                        revoke_ack_ns = time.time_ns()
                        status, result = pending.result(timeout=10)
                        stopped_ns = time.time_ns()
                        assert status == 401, (status, result)
                        assert 'MarkerZX23' not in json.dumps(result)
                        assert not DecisionFixture.finished.is_set()
                        peer_status, peer = beta.call('workspace')
                        assert peer_status == 200
                        assert any(f['name'] == '异租户巡检.md' and f['indexed'] for f in peer['files'])
                        print('MCP key revoke, acknowledgement, observed stop (ns), status:',
                              revoke_start_ns, revoke_ack_ns, stopped_ns, status)
                    finally:
                        DecisionFixture.release.set()
                assert DecisionFixture.finished.wait(5)
                assert program('/v1/folders')[0] == 401
                assert program('/mcp', {'jsonrpc': '2.0', 'id': 2, 'method': 'tools/list', 'params': {}})[0] == 401
                print('Key revoke, acknowledgement, observed HTTP and MCP denial (ns):',
                      revoke_start_ns, revoke_ack_ns, time.time_ns())

                status, made = reader.call('api/keys/create', {'name': 'expires', 'folders': [project],
                                                               'expires_at': int(time.time()) + 4})
                assert status == 200
                expiring = made['key']
                assert program('/v1/folders', key=expiring)[0] == 200
                wait_for(lambda: program('/v1/folders', key=expiring)[0] == 401, timeout=8)

                status, made = reader.call('api/keys/create', {'name': 'freeze', 'folders': [project]})
                assert status == 200
                frozen = made['key']
                def reader_version():
                    return next(u['session_version'] for u in owner.call('platform/users', None, False)[1]
                                if u['login'] == 'reader')

                assert owner.call('platform/user/state', {'login': 'reader', 'enabled': False, 'session_version': reader_version()}, False)[0] == 200
                assert program('/v1/folders', key=frozen)[0] == 401
                scoped_cli('status', expected=1)
                scoped_cli('--fast', '桥梁巡检', '--path', str(project_path), '--json', expected=1)
                assert owner.call('platform/user/state', {'login': 'reader', 'enabled': True, 'session_version': reader_version()}, False)[0] == 200
                assert program('/v1/folders', key=frozen)[0] == 401
                reader = Session('reader')
                reader.select(tenant)
                status, made = reader.call('api/keys/create', {'name': 'remove', 'folders': [project]})
                assert status == 200
                removed = made['key']
                review = owner.call('member/handover?member_id=' + reader.state['member_id'])[1]
                assert owner.call('member', {'member_id': reader.state['member_id'], 'action': 'remove',
                                             'acl_version': review['acl_version']})[0] == 200
                assert program('/v1/folders', key=removed)[0] == 401
                status, invited = owner.call('invite', {'login': 'reader'})
                assert status == 200
                reader = Session('reader')
                status, reader.state = reader.call('accept', {'member_id': invited['member_id']}, False)
                assert status == 200
                assert program('/v1/folders', key=removed)[0] == 401

                # The original full reset is tenant-wide, never instance-wide.
                reader.select(tenant)
                assert reader.call('data/clear', {})[0] != 200

                # A prepositioned directory is registered only after its full
                # tree and all originals have passed permission and SHA checks.
                incoming = data / 'tenants' / tenant / 'web-library' / '新项目'
                (incoming / '子目录').mkdir(parents=True)
                (incoming / '原文.md').write_text('# 原文\n\nProjectImportMarker836\n', encoding='utf-8')
                (incoming / '子目录' / '材料.txt').write_text('NestedImportMarker836\n', encoding='utf-8')
                (incoming / '.隐藏内容').write_text('ignore', encoding='utf-8')
                cli('session', 'login', '--server', base, '--login', 'reader', '--tenant-id', tenant,
                    '--password-stdin', stdin=password + '\n')
                scoped_cli('add', str(incoming), '--types', 'md', expected=1)
                assert not any(folder['name'] == '新项目' for folder in owner.call('workspace')[1]['folders'])
                assert not (incoming / '.sagignore').exists()
                cli('session', 'login', '--server', base, '--login', 'owner', '--tenant-id', tenant,
                    '--password-stdin', stdin=password + '\n')
                if Path(f'/proc/{service.pid}/fd').is_dir():
                    large = incoming / '进行中.md'
                    with large.open('wb') as file:
                        file.truncate(513 * 1024 * 1024)
                    process = subprocess.Popen([binary, 'add', str(incoming), '--types', 'md', '--json'], cwd=root,
                        env=dict(env, SAG_ENTERPRISE_DATA_DIR=str(data)), text=True,
                        stdout=subprocess.PIPE, stderr=subprocess.PIPE)
                    wait_for(source_is_open, timeout=15)
                    assert beta.call('workspace')[0] == 200 and source_is_open()
                    assert owner.call('settings/operation', {'operation': 'set_access',
                        'args': {'access': {'enabled': False}}})[0] == 200
                    stdout, stderr = process.communicate(timeout=60)
                    assert process.returncode != 0, (stdout, stderr)
                    assert not any(folder['name'] == '新项目' for folder in owner.call('workspace')[1]['folders'])
                    assert not (incoming / '.sagignore').exists() and large.exists()
                    assert owner.call('settings/operation', {'operation': 'set_access',
                        'args': {'access': {'enabled': True}}})[0] == 200
                    large.unlink()
                (incoming / '外部链接').symlink_to(foreign_path, target_is_directory=True)
                scoped_cli('add', str(incoming), '--types', 'md', expected=1)
                assert not any(folder['name'] == '新项目' for folder in owner.call('workspace')[1]['folders'])
                assert not (incoming / '.sagignore').exists()
                (incoming / '外部链接').unlink()
                added = json.loads(scoped_cli('add', str(incoming), '--types', 'md', '--json'))
                assert added['path'] == str(incoming)
                workspace = owner.call('workspace')[1]
                imported = [item for item in workspace['files'] if item['name'] in ('原文.md', '材料.txt')]
                assert len(imported) == 2
                assert next(item for item in imported if item['name'] == '原文.md')['indexed']
                assert not next(item for item in imported if item['name'] == '材料.txt')['indexed']
                assert not any(item['name'] == '.隐藏内容' for item in workspace['files'])
                assert (incoming / '原文.md').read_text(encoding='utf-8').endswith('ProjectImportMarker836\n')
                assert not any(folder['name'] == '新项目' for folder in reader.call('workspace')[1]['folders'])
                identities = {item['id'] for item in imported}
                removed_item = next(item for item in imported if item['name'] == '材料.txt')
                assert owner.call('file/action', {'file_id': removed_item['id'], 'revision': removed_item['revision'],
                    'action': 'remove'})[0] == 200
                (incoming / '后来添加.md').write_text('LateFileMarker836\n', encoding='utf-8')
                (incoming / '后来目录').mkdir()
                (incoming / '后来目录' / '新材料.md').write_text('LateFolderMarker836\n', encoding='utf-8')
                (incoming / '不跟随链接').symlink_to(foreign_path, target_is_directory=True)
                scoped_cli('add', str(incoming), '--json')
                expanded = owner.call('workspace')[1]
                assert all(any(item['name'] == name and item['indexed'] for item in expanded['files'])
                           for name in ('后来添加.md', '新材料.md'))
                assert any(item['id'] == removed_item['id'] for item in owner.call('files/removed')[1])
                assert not any(folder['name'] == '不跟随链接' for folder in expanded['folders'])
                assert owner.call('file/action', {'file_id': removed_item['id'], 'revision': removed_item['revision'],
                    'action': 'restore'})[0] == 200
                assert identities == {item['id'] for item in owner.call('workspace')[1]['files']
                                      if item['name'] in ('原文.md', '材料.txt')}
                imported_project = next(folder['id'] for folder in workspace['folders'] if folder['name'] == '新项目')
                if Path(f'/proc/{service.pid}/fd').is_dir():
                    large = incoming / '恢复并发.bin'
                    with large.open('wb') as file:
                        file.truncate(513 * 1024 * 1024)
                    scoped_cli('add', str(large), '--json')
                    scoped_cli('remove', str(incoming), '--json')
                    process = subprocess.Popen([binary, 'add', str(incoming), '--json'], cwd=root,
                        env=dict(env, SAG_ENTERPRISE_DATA_DIR=str(data)), text=True,
                        stdout=subprocess.PIPE, stderr=subprocess.PIPE)
                    wait_for(source_is_open, timeout=15)
                    assert beta.call('workspace')[0] == 200 and source_is_open()
                    assert owner.call('settings/operation', {'operation': 'set_access',
                        'args': {'access': {'enabled': False}}})[0] == 200
                    stdout, stderr = process.communicate(timeout=60)
                    assert process.returncode != 0, (stdout, stderr)
                    assert not any(folder['id'] == imported_project for folder in owner.call('workspace')[1]['folders'])
                    assert owner.call('settings/operation', {'operation': 'set_access',
                        'args': {'access': {'enabled': True}}})[0] == 200
                    scoped_cli('add', str(incoming), '--json')
                assert owner.call('folder/delete', {'folder_id': imported_project})[0] == 200
                assert not incoming.exists()

                incoming_child = public_path / '新增目录'
                incoming_child.mkdir()
                (incoming_child / '现场.txt').write_text('ChildImportMarker836\n', encoding='utf-8')
                wait_for(lambda: not owner.call('workspace')[1]['status']['tasks'])
                added = json.loads(scoped_cli('add', str(incoming_child), '--types', 'txt', '--json'))
                assert added['path'] == str(incoming_child)
                workspace = owner.call('workspace')[1]
                assert any(item['name'] == '现场.txt' and item['indexed'] for item in workspace['files'])
                imported_child = next(folder['id'] for folder in workspace['folders'] if folder['name'] == '新增目录')
                assert owner.call('folder/delete', {'folder_id': imported_child})[0] == 200

                settings = owner.call('workspace')[1]['settings']
                storage = settings['conversion_storage']
                settings['conversion_storage'] = {'mode': 'custom', 'directory': str(data / 'tenants' / other)}
                status, _ = owner.call('settings/save', {'revision': settings['tenant_config_revision'],
                                                         'sections': ['files'], 'settings': settings})
                assert status != 200
                assert owner.call('workspace')[1]['settings']['conversion_storage'] == storage
                assert owner.call('draft', {'question': '甲租户草稿', 'images': []})[0] == 200
                assert beta.call('draft', {'question': '乙租户草稿', 'images': []})[0] == 200
                status, made = owner.call('api/keys/create', {'name': 'reset', 'folders': [project]})
                assert status == 200
                reset_key = made['key']
                assert program('/v1/folders', key=reset_key)[0] == 200
                original = (public_path / '公开巡检.md').read_bytes()
                wait_for(lambda: not owner.call('workspace')[1]['status']['tasks'])
                assert owner.call('data/clear', {})[0] == 200
                assert program('/v1/folders', key=reset_key)[0] == 401
                assert owner.call('draft')[1]['question'] == ''
                assert beta.call('draft')[1]['question'] == '乙租户草稿'
                assert any(f['indexed'] for f in beta.call('workspace')[1]['files'])
                assert (public_path / '公开巡检.md').read_bytes() == original
                assert owner.call('workspace')[1]['settings']['index_hidden_excel_rows'] is True
                assert owner.call('folders/removed')[1][0]['id'] == project
                assert owner.call('folder/restore', {'folder_id': project})[0] == 200
                wait_for(lambda: sum(bool(item['indexed']) for item in owner.call('workspace')[1]['files']) == 3)
                for file in (data / 'control.sqlite', data / 'control.sqlite-wal', root / 'service.log'):
                    if file.exists():
                        assert secret.encode() not in file.read_bytes(), file.name
                print('Enterprise API and MCP isolation, revocation and cancellation passed')
            finally:
                DecisionFixture.release.set()
                service.terminate()
                service.wait(timeout=30)
                model.shutdown()
                model.server_close()
                thread.join(timeout=5)


if __name__ == '__main__':
    main()
