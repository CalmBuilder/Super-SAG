#!/usr/bin/env python3
"""Real enterprise service, isolated tenants and a local API source fixture."""
import argparse
import http.server
import json
import os
from pathlib import Path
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


def free_port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]


def wait_for(fn, timeout=30):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        try:
            result = fn()
            if result:
                return result
        except (OSError, urllib.error.URLError):
            pass
        time.sleep(.15)
    raise AssertionError('timed out')


class Source(http.server.BaseHTTPRequestHandler):
    number = 1
    hold = False
    entered = threading.Event()
    release = threading.Event()

    def log_message(self, *_):
        pass

    def do_GET(self):
        Source.entered.set()
        if Source.hold:
            Source.release.wait(15)
        body = json.dumps({'items': [{'id': str(Source.number), 'title': f'fixture-{Source.number}'}]}).encode()
        try:
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            pass


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    parser.add_argument('--with-organization', action='store_true',
                        help='Check the same isolation rules after department admission')
    options = parser.parse_args()
    binary = str(Path(options.binary).resolve())
    with tempfile.TemporaryDirectory(prefix='sag-enterprise-online-') as temp:
        root = Path(temp)
        data = root / 'data'
        password = str(uuid.uuid4())
        env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'), APPDATA=str(root / 'config'))
        fixture = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Source)
        threading.Thread(target=fixture.serve_forever, daemon=True).start()

        def cli(*args, stdin=None):
            result = subprocess.run([binary, 'enterprise', '--data-dir', str(data), *args],
                                    input=stdin, text=True, capture_output=True, env=env, timeout=60)
            assert result.returncode == 0, result.stderr
            return result.stdout.strip()

        tenant = cli('init', '--login', 'owner', '--tenant', '甲', '--system-admin',
                     '--password-stdin', stdin=password + '\n').split()[-1]
        other = str(uuid.uuid4())
        cli('add-tenant', '--tenant-id', other, '--tenant', '乙', '--owner', 'owner')
        cli('add-user', '--login', 'manager', '--password-stdin', stdin=password + '\n')
        cli('add-user', '--login', 'writer', '--password-stdin', stdin=password + '\n')
        cli('add-user', '--login', 'peer', '--password-stdin', stdin=password + '\n')
        base = f'http://127.0.0.1:{free_port()}'
        logpath = root / 'service.log'
        with logpath.open('wb') as log:
            process = subprocess.Popen([binary, 'enterprise', '--data-dir', str(data), 'serve',
                                        '--port', base.rsplit(':', 1)[1]], stdout=log, stderr=log, env=env)
            try:
                wait_for(lambda: urllib.request.urlopen(base, timeout=1).status == 200)

                def request(path, payload=None, headers=None):
                    headers = dict(headers or {})
                    if payload is None:
                        body = None
                    elif isinstance(payload, bytes):
                        body = payload
                    else:
                        headers['Content-Type'] = 'application/json'
                        body = json.dumps(payload).encode()
                    try:
                        response = urllib.request.urlopen(urllib.request.Request(base + path, data=body, headers=headers), timeout=20)
                    except urllib.error.HTTPError as error:
                        response = error
                    with response:
                        raw = response.read()
                        try:
                            value = json.loads(raw)
                        except ValueError:
                            value = raw
                        return response.status, value, response.headers

                class Session:
                    def __init__(self, login, secret=password):
                        status, self.state, headers = request('/enterprise/login', {'login': login, 'password': secret}, {'Origin': base})
                        assert status == 200
                        self.cookie = headers['Set-Cookie'].split(';', 1)[0]

                    def headers(self, scoped=True):
                        result = {'Cookie': self.cookie, 'Origin': base}
                        if scoped:
                            result.update({'X-Sag-Tenant': self.state['tenant_id'], 'X-Sag-Scope': str(self.state['scope_version'])})
                        return result

                    def call(self, path, payload=None, scoped=True):
                        status, value, _ = request('/enterprise/' + path, payload, self.headers(scoped))
                        return status, value

                    def select(self, tenant_id):
                        status, self.state = self.call('switch', {'tenant_id': tenant_id,
                            'scope_version': self.state['scope_version']}, False)
                        assert status == 200

                owner, beta, manager = Session('owner'), Session('owner'), Session('manager')
                owner.select(tenant)
                beta.select(other)
                status, invitation = owner.call('invite', {'login': 'manager'})
                assert status == 200
                member = invitation['member_id']
                status, manager.state = manager.call('accept', {'member_id': member}, False)
                assert status == 200
                manager.select(tenant)

                def set_role(role):
                    status, rows = owner.call('members')
                    assert status == 200
                    version = next(row['acl_version'] for row in rows if row['id'] == member)
                    assert owner.call('member', dict(member_id=member, action=role, acl_version=version))[0] == 200

                set_role('admin')
                writer, peer = Session('writer'), Session('peer')
                for login, user in [('writer', writer), ('peer', peer)]:
                    status, invitation = owner.call('invite', {'login': login})
                    assert status == 200
                    status, user.state = user.call('accept', {'member_id': invitation['member_id']}, False)
                    assert status == 200
                    user.select(tenant)

                def folder(session, name):
                    status, value = session.call('folder/create', {'name': name, 'parent_id': None,
                        'operation_id': str(uuid.uuid4())})
                    assert status == 200, value
                    return value['folder_id']

                target, foreign = folder(owner, '受控目录'), folder(beta, '另一个租户')
                if options.with_organization:
                    from enterprise_organization_fixture import connect_departments
                    connect_departments(owner, beta)
                access = owner.call('folder/permissions?folder_id=' + target)[1]
                assert owner.call('folder/permissions', {'folder_id': target, 'acl_version': access['acl_version'], 'custom': True, 'grants': [
                    {'member_id': owner.state['member_id'], 'level': 3}, {'member_id': member, 'level': 2},
                    {'member_id': writer.state['member_id'], 'level': 2}, {'member_id': peer.state['member_id'], 'level': 2}]})[0] == 200

                def source_config(folder_id, name):
                    return {'id': '', 'name': name, 'connection': {'platform': 'api', 'drive': False,
                        'user_access': False, 'app_id': '', 'address': ''}, 'resources': [],
                        'directory': folder_id, 'schedule': 'manual', 'daily_time': '09:00', 'paused': False,
                        'api': {'request': {'method': 'GET', 'url': f'http://127.0.0.1:{fixture.server_port}/records',
                                'query': [], 'headers': [], 'secret_header': '', 'body': None, 'allow_lan': True},
                            'records_path': '/items', 'fields': ['/title'], 'dedup_field': '/id', 'cleanup': None}}

                def save(session, config):
                    return session.call('online', {'action': 'save', 'source': config, 'secret': None, 'auth_session': None})

                # Enterprise users cannot bypass the closed Feishu/Lark UI.
                # Test both tenants against the real HTTP service.
                for session, folder_id in ((owner, target), (beta, foreign)):
                    for platform in ('feishu', 'lark'):
                        connection = {'platform': platform, 'drive': False, 'user_access': True,
                                      'app_id': 'fixture-app', 'address': ''}
                        status, result = session.call('online', {'action': 'account_login', 'platform': platform,
                            'app_id': 'fixture-app', 'app_secret': 'fixture-secret', 'drive': False})
                        assert status == 403 and result['error']['code'] == 'source_unavailable', result
                        status, result = session.call('online', {'action': 'browse', 'id': None,
                            'connection': connection, 'secret': None, 'auth_session': None,
                            'parent': None, 'cursor': None})
                        assert status == 403 and result['error']['code'] == 'source_unavailable', result
                        config = source_config(folder_id, '暂未开放')
                        config['connection'] = connection
                        config.pop('api', None)
                        status, result = save(session, config)
                        assert status == 403 and result['error']['code'] == 'source_unavailable', result

                assert owner.call('platform/network', scoped=False)[1] == {'allow_lan_api': False}
                assert manager.call('platform/network', {'allow_lan_api': True}, False)[0] == 403
                assert save(owner, source_config(target, '未开通'))[0] == 403
                assert owner.call('platform/network', {'allow_lan_api': True}, False)[0] == 200

                # A normal member with folder write access can create a source,
                # but another writer cannot manage that member's connection.
                status, member_source = save(writer, source_config(target, '普通成员数据源'))
                assert status == 200, member_source
                assert peer.call('online', {'action': 'history', 'id': member_source['id']})[0] != 200
                assert all(row['source']['id'] != member_source['id'] for row in
                           peer.call('online', {'action': 'list', 'platform': 'api'})[1]['sources'])
                assert any(row['source']['id'] == member_source['id'] for row in
                           owner.call('online', {'action': 'list', 'platform': 'api'})[1]['sources'])

                # Apify connection administration is tested without starting a
                # billable external Actor or sending a real provider token.
                apify = {'action': 'apify', 'token': 'fixture-only-token', 'connection': None,
                    'request': {'action': 'save_connection', 'name': 'Apify测试', 'actor': 'actor123',
                        'reference': 'apify/website-content-crawler', 'input': {}, 'directory': foreign,
                        'schedule': 'manual', 'daily_time': '09:00', 'paused': False}}
                assert owner.call('online', apify)[0] != 200
                apify['request']['directory'] = target
                status, saved_apify = owner.call('online', apify)
                assert status == 200 and saved_apify['directory'] == target
                assert 'fixture-only-token' not in json.dumps(saved_apify)
                get_apify = {'action': 'apify', 'token': '', 'connection': saved_apify['id'],
                             'request': {'action': 'get_connection'}}
                assert beta.call('online', get_apify)[0] != 200
                status, details = owner.call('online', get_apify)
                assert status == 200 and 'fixture-only-token' not in json.dumps(details)
                remove_apify = {'action': 'apify', 'token': '', 'connection': saved_apify['id'],
                                'request': {'action': 'remove_connection'}}
                assert owner.call('online', remove_apify)[0] == 200

                assert save(owner, source_config(foreign, '越界'))[0] != 200
                status, saved = save(owner, source_config(target, '同步测试'))
                assert status == 200, saved
                source_id = saved['id']
                assert saved['directory'] == target and str(root) not in json.dumps(saved, ensure_ascii=False)
                assert beta.call('online', {'action': 'history', 'id': source_id})[0] != 200
                assert beta.call('online', {'action': 'run', 'id': source_id, 'retry': False})[0] != 200
                assert beta.call('online', {'action': 'list', 'platform': 'api'})[1]['sources'] == []

                # The first saved import is picked up by the real scheduler.
                def completed(session, identity):
                    status, result = session.call('online', {'action': 'history', 'id': identity})
                    if status == 200 and result and result[0]['finished']:
                        return result[0]
                    return None

                member_first = wait_for(lambda: completed(writer, member_source['id']), timeout=35)
                assert member_first['result']['status'] == 'success', member_first
                first = wait_for(lambda: completed(owner, source_id), timeout=35)
                assert first['result']['status'] == 'success', first

                # Multiple sources publish into one tenant at the same time.
                # Creating their folders changes the tenant ACL version; this
                # must not fail an unrelated job or bypass a real revocation.
                parallel = []
                for index in range(6):
                    status, item = save(owner, source_config(target, f'并发数据源{index}'))
                    assert status == 200, item
                    parallel.append(item['id'])
                for identity in parallel:
                    outcome = wait_for(lambda: completed(owner, identity), timeout=45)
                    assert outcome['result']['status'] == 'success', outcome

                status, workspace = owner.call('workspace')
                assert status == 200
                imported_folder = next(item['id'] for item in workspace['folders']
                                       if item['name'] == saved['_enterprise_source_name'])
                indexed = [item for item in workspace['files'] if item['folder_id'] == imported_folder and item['name'].endswith('.md')]
                assert len(indexed) == 1, workspace
                document = indexed[0]
                assert '.online-staging' not in json.dumps(workspace, ensure_ascii=False)
                assert not beta.call('workspace')[1]['files']
                status, original, _ = request('/enterprise/file/download?' + urllib.parse.urlencode({'file_id': document['id']}),
                                              headers=owner.headers())
                assert status == 200 and b'fixture-1' in original

                # A user edit must not be overwritten by a later remote update.
                target_upload = {'folder_id': document['folder_id'], 'name': document['name'],
                    'operation_id': str(uuid.uuid4()), 'replace': {'file_id': document['id'], 'revision': document['revision']}}
                status, _, _ = request('/enterprise/upload?' + urllib.parse.urlencode({'target': json.dumps(target_upload)}),
                                       b'# user edit survives\n', owner.headers())
                assert status == 200
                Source.number = 2
                assert owner.call('online', {'action': 'run', 'id': source_id, 'retry': False})[0] == 200
                changed = wait_for(lambda: (r if (r := completed(owner, source_id)) and r['started'] >= first['started']
                    and r != first else None))
                assert changed['result']['status'] in ('failed', 'partial'), changed
                status, content, _ = request('/enterprise/file/download?' + urllib.parse.urlencode({'file_id': document['id']}),
                                             headers=owner.headers())
                assert status == 200 and b'user edit survives' in content

                # Demoting the actual task owner while the API request is in flight
                # cancels publication. Promotion does not resurrect authorization.
                Source.number = 3
                Source.entered.clear()
                Source.release.clear()
                Source.hold = True
                status, slow = save(manager, source_config(target, '撤权测试'))
                assert status == 200, slow
                assert manager.call('online', {'action': 'run', 'id': slow['id'], 'retry': False})[0] == 200
                assert Source.entered.wait(20)
                revoke_start_ns = time.time_ns()
                set_role('member')
                revoke_ack_ns = time.time_ns()
                if options.with_organization:
                    assert beta.call('folders')[0] == 200
                    assert target not in json.dumps(beta.call('folders')[1])
                Source.release.set()
                Source.hold = False
                wait_for(lambda: (r if (r := completed(owner, slow['id'])) and r['result']['status'] != 'running' else None))
                with sqlite3.connect(data / 'control.sqlite') as db:
                    assert db.execute('SELECT state FROM enterprise_online_jobs WHERE id=?', (slow['id'],)).fetchone() == ('disabled',)
                print('Job owner demotion, acknowledgement, observed disabled job (ns):',
                      revoke_start_ns, revoke_ack_ns, time.time_ns())

                def resume_ticket(s, job):
                    rows=s.call('online', {'action':'list','platform':'api'})[1]['sources']
                    return next(r for r in rows if r['source']['id']==job).get('_resume')
                ticket=resume_ticket(manager,slow['id'])
                assert ticket and not resume_ticket(owner,slow['id'])
                assert manager.call('jobs/resume',ticket)[0]==403
                assert owner.call('jobs/resume',ticket)[0]==404
                set_role('admin')
                assert manager.call('online', {'action': 'run', 'id': slow['id'], 'retry': False})[0] != 200
                rows = owner.call('online', {'action': 'list', 'platform': 'api'})[1]['sources']
                row = next(row for row in rows if row['source']['id'] == slow['id'])
                assert row['_enterprise_disabled']
                assert not any('撤权测试' in f['name'] for f in owner.call('workspace')[1]['folders'])

                # Turning off the global network policy also stops an in-flight
                # internal API source, even when its tenant owner stays active.
                Source.number = 4
                Source.entered.clear()
                Source.release.clear()
                Source.hold = True
                status, restricted = save(owner, source_config(target, '网络撤权'))
                assert status == 200
                assert owner.call('online', {'action': 'run', 'id': restricted['id'], 'retry': False})[0] == 200
                assert Source.entered.wait(20)
                assert owner.call('platform/network', {'allow_lan_api': False}, False)[0] == 200
                Source.release.set()
                Source.hold = False
                wait_for(lambda: (r if (r := completed(owner, restricted['id'])) and r['result']['status'] != 'running' else None))
                assert not any('网络撤权' in f['name'] for f in owner.call('workspace')[1]['folders'])
                assert owner.call('online', {'action': 'run', 'id': restricted['id'], 'retry': False})[0] != 200
                assert owner.call('platform/network', {'allow_lan_api': True}, False)[0] == 200
                assert manager.call('jobs/resume',ticket)[0]==409
                ticket=resume_ticket(manager,slow['id'])
                assert manager.call('jobs/resume',ticket)==(200,dict(scope_version=ticket['scope_version']+1))
                assert manager.call('jobs/resume',ticket)[0]==409
                print('PASS original creator, role, network version and stale replay')
                # A security reset while the remote response is held must prevent publication.
                Source.entered.clear()
                Source.release.clear()
                Source.hold = True
                status, pending = save(manager, source_config(target, '口令重置测试'))
                assert status == 200
                assert manager.call('online', {'action':'run','id':pending['id'],'retry':False})[0] == 200
                assert Source.entered.wait(20)
                account = next(u for u in owner.call('platform/users', scoped=False)[1] if u['login']=='manager')
                replacement = str(uuid.uuid4())
                assert owner.call('platform/user/reset-password', dict(user_id=account['id'],
                    expected_version=account['session_version'], admin_password=password,
                    new_password=replacement, confirm_password=replacement), False)[0] == 200
                Source.release.set()
                Source.hold = False
                wait_for(lambda: (r if (r := completed(owner, pending['id'])) and r['result']['status'] != 'running' else None))
                assert manager.call('workspace')[0] == 401
                assert not any('口令重置测试' in f['name'] for f in owner.call('workspace')[1]['folders'])
                manager = Session('manager', replacement)
                manager.select(tenant)
                assert save(manager, dict(source_config(target,'口令重置测试'),id=pending['id']))[0] == 403
                assert manager.call('online', {'action':'run','id':pending['id'],'retry':False})[0] != 200
                ticket=resume_ticket(manager,pending['id'])
                with sqlite3.connect(data/'control.sqlite') as db:
                    db.execute("CREATE TRIGGER fail_resume BEFORE INSERT ON audit_logs WHEN NEW.action='job_resumed' BEGIN SELECT RAISE(ABORT,'fail'); END")
                assert manager.call('jobs/resume',ticket)[0]==503
                assert resume_ticket(manager,pending['id'])==ticket
                with sqlite3.connect(data/'control.sqlite') as db:
                    db.execute('DROP TRIGGER fail_resume')
                assert manager.call('jobs/resume',ticket)[0]==200
                set_role('member')
                version=owner.call('member/handover?member_id='+member)[1]['acl_version']
                assert owner.call('member',dict(member_id=member,action='remove',acl_version=version))[0]==200
                with sqlite3.connect(data/'control.sqlite') as db:
                    assert set(db.execute('SELECT reason FROM enterprise_job_stop_reasons WHERE job_id=?',[pending['id']]))=={('role',),('ended',)}
                    assert db.execute('SELECT scope_version FROM enterprise_online_jobs WHERE id=?',[pending['id']]).fetchone()==(ticket['scope_version']+3,)
                print('PASS audit rollback and ended membership')
                print('PASS reset during remote fetch blocks publication and re-save')
                print('PASS: API scheduling, Apify connection isolation, overwrite protection, member and network revocation')
            finally:
                Source.release.set()
                process.terminate()
                process.wait(timeout=30)
                fixture.shutdown()


if __name__ == '__main__':
    main()
