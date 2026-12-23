#!/usr/bin/env python3
"""Exercise format 1 and a test-only same-path extraction with synthetic data."""
import argparse
import fcntl
import importlib.util
import urllib.error
from contextlib import closing
import sqlite3
import hashlib
import http.cookiejar
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request
import uuid


def digest(path):
    value = hashlib.sha256()
    with path.open('rb') as file:
        for block in iter(lambda: file.read(1024*1024), b''):
            value.update(block)
    return value.hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bundle', type=Path, required=True)
    parser.add_argument('--no-system-python', action='store_true', help='Exercise the bundled Python fallback')
    args = parser.parse_args()
    bundle = args.bundle.resolve(strict=True)
    component = bundle/'enterprise-components/docling'
    verifier = Path(__file__).resolve().parents[1]/'scripts/package-docling-component.py'
    def verify_component():
        subprocess.run([sys.executable, str(verifier), '--verify', str(component)],
                       stdout=subprocess.DEVNULL, check=True, timeout=240)
    verify_component()
    with tempfile.TemporaryDirectory(prefix='sag-enterprise-backup-') as temporary:
        root = Path(temporary)
        data, archive = root/'data', root/'backup.tar'
        password, model_key = secrets.token_urlsafe(24), 'synthetic-'+secrets.token_urlsafe(24)
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        origin = f'https://127.0.0.1:{port}'
        env = dict(os.environ, SAG_ENTERPRISE_DATA_DIR=str(data), SAG_ENTERPRISE_LAN_IP='127.0.0.1',
                   SAG_ENTERPRISE_PORT=str(port), XDG_CONFIG_HOME=str(root/'config'), APPDATA=str(root/'config'))
        env.pop('SAG_ENTERPRISE_DOCLING_BUNDLE', None)
        if args.no_system_python:
            tools = root/'minimal-path'
            tools.mkdir()
            for name in ('bash', 'dirname', 'openssl'):
                executable = shutil.which(name)
                assert executable, f'missing test prerequisite: {name}'
                (tools/name).symlink_to(executable)
            env['PATH'] = str(tools)
        running = False
        def app(*args, secret=None, timeout=600, ok=True):
            result = subprocess.run([str(bundle/'app.sh'), *args], input=None if secret is None else secret+'\n',
                text=True, capture_output=True, env=env, timeout=timeout)
            assert (result.returncode == 0 if ok else result.returncode > 0), (args[0], result.stderr[-1000:])
            assert password not in result.stdout+result.stderr and model_key not in result.stdout+result.stderr
            return result.stdout
        def client():
            context = ssl.create_default_context(cafile=str(data/'tls/enterprise-ca.crt'))
            opener = urllib.request.build_opener(urllib.request.HTTPSHandler(context=context),
                                                 urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
            def request(route, payload=None, headers=None):
                headers = dict(headers or {}, Origin=origin)
                if payload is None:
                    body = None
                elif isinstance(payload, bytes):
                    body = payload
                else:
                    body = json.dumps(payload).encode()
                    headers['Content-Type'] = 'application/json'
                with opener.open(urllib.request.Request(origin+'/enterprise/'+route, data=body, headers=headers),
                                 timeout=60) as response:
                    if route.startswith('file/download?'):
                        return response.read()
                    return json.load(response)
            return request
        try:
            first = app('init', '--login', 'owner', '--tenant', '甲', '--password-stdin', secret=password).strip().split()[-1]
            user_ids={}
            for login in ('reader','lost'):
                user_ids[login]=app('enterprise','--data-dir',str(data),'add-user','--login',login,'--password-stdin',secret=password).split()[-1]
            second = str(uuid.uuid4())
            app('enterprise', '--data-dir', str(data), 'add-tenant', '--tenant-id', second, '--tenant', '乙', '--owner', 'owner')
            app('enterprise', '--data-dir', str(data), 'configure-model', '--tenant-id', first, '--kind', 'answer',
                '--url', 'https://example.invalid/v1', '--model', 'synthetic-model', '--key-stdin', secret=model_key)
            credentials = data/'tenants'/first/'credentials.json'
            credential_hash = digest(credentials)
            app('start'); running = True
            ca_hash = digest(data/'tls/enterprise-ca.crt')
            request = client()
            state = request('login', {'login':'owner', 'password':password})
            assert state['is_system_admin']
            state = request('switch', {'tenant_id':first, 'scope_version':state['scope_version']})
            scoped = {'X-Sag-Tenant':first, 'X-Sag-Scope':str(state['scope_version'])}
            folder = request('folder/create', {'name':'合成资料', 'parent_id':None, 'operation_id':str(uuid.uuid4())}, scoped)
            old=request
            client()('login',{'login':'lost','password':password})
            member=old('invite',{'login':'reader'},scoped)['member_id']
            reader=client()
            reader('login',{'login':'reader','password':password})
            accepted = reader('accept', {'member_id': member})
            selected = reader('switch', {'tenant_id': first, 'scope_version': accepted['scope_version']})
            reader_scope = {'X-Sag-Tenant': first, 'X-Sag-Scope': str(selected['scope_version'])}
            fid = folder['folder_id']
            panel = old('folder/permissions?folder_id=' + fid, headers=scoped)
            # A real direct manager grant must disappear with the ended membership.
            old('folder/permissions', dict(folder_id=fid, custom=True, acl_version=panel['acl_version'],
                grants=[dict(member_id=mid, level=3) for mid in (state['member_id'], member)]), scoped)
            grant_id = fid + '/' + member
            made=old('api/keys/create',{'name':'fixture','folders':[folder['folder_id']]},scoped)
            key_id=old('api/keys',headers=scoped)[0]['id']
            def program():
                req=urllib.request.Request(origin+'/v1/folders',headers={'Authorization':'Bearer '+made['key']})
                with urllib.request.urlopen(req,context=ssl.create_default_context(cafile=str(data/'tls/enterprise-ca.crt'))) as response:
                    return response.status
            assert program()==200
            target = {'folder_id':folder['folder_id'], 'name':'backup-check.md', 'operation_id':str(uuid.uuid4())}
            payload = b'# synthetic backup\nPersistentBackupMarker718\n'
            item = request('upload?'+urllib.parse.urlencode({'target':json.dumps(target)}), payload, scoped)
            deadline = time.monotonic()+90
            while True:
                workspace = request('workspace', headers=scoped)
                found = next((row for row in workspace['files'] if row['id']==item['id']), None)
                if found and found['indexed']:
                    break
                assert time.monotonic()<deadline, 'synthetic file was not indexed'
                time.sleep(.5)
            assert reader('file/download?file_id=' + item['id'], headers=reader_scope) == payload
            assert reader('folder/permissions?folder_id=' + fid, headers=reader_scope)['grants']
            app('backup', '--output', str(archive), ok=False)
            assert not archive.exists()
            app('stop'); running = False
            original = next((data/'tenants'/first/'web-library').rglob('backup-check.md'))
            assert original.read_bytes()==payload
            original.write_bytes(b'changed outside application')
            app('backup', '--output', str(archive), ok=False)
            assert not archive.exists()
            original.write_bytes(payload)
            result = json.loads(app('backup', '--output', str(archive)))
            assert archive.stat().st_mode & 0o777 == 0o600 and digest(archive) == result['sha256']
            app('backup', '--output', str(archive), ok=False)
            assert digest(archive) == result['sha256']
            app('start'); running=True
            lost=old('platform/user/handover?user_id='+user_ids['lost'])
            old('platform/user/state',{'login':'lost','enabled':False,'session_version':lost['session_version']})
            old('api/keys/revoke',{'id':key_id},scoped)
            review=old('member/handover?member_id='+member,headers=scoped)
            old('member',{'member_id':member,'action':'remove','acl_version':review['acl_version']},scoped)
            app('stop'); running=False
            data.rename(root/'before-restore')
            app('verify-backup', str(archive), '--sha256', '0'*64, ok=False)
            verified = json.loads(app('verify-backup', str(archive), '--sha256', result['sha256']))
            assert verified == result and not data.exists()
            # Test-only roundtrip of our own verified archive in an isolated temporary instance.
            # This does not exercise C2 restore/review/release.
            subprocess.run(['tar', '-C', str(root), '-xpf', str(archive), 'data'], check=True)
            assert digest(credentials) == credential_hash
            app('start'); running = True
            assert digest(data/'tls/enterprise-ca.crt') == ca_hash
            request = client()
            state = request('login', {'login':'owner', 'password':password})
            assert state['is_system_admin']
            state = request('switch', {'tenant_id':first, 'scope_version':state['scope_version']})
            scoped = {'X-Sag-Tenant':first, 'X-Sag-Scope':str(state['scope_version'])}
            restored = request('workspace', headers=scoped)
            assert any(row['id']==item['id'] and row['indexed'] for row in restored['files'])
            state = request('switch', {'tenant_id':second, 'scope_version':state['scope_version']})
            scoped = {'X-Sag-Tenant':second, 'X-Sag-Scope':str(state['scope_version'])}
            other = request('workspace', headers=scoped)
            assert not any(row['id']==item['id'] for row in other['files'])
            assert (data/'docling/active.json').is_file()
            app('stop'); running = False
            verify_component()
            data.rename(root/'manual-roundtrip')
            data.mkdir()
            isolated = json.loads(app('restore', '--archive', str(archive), '--sha256', result['sha256']))
            assert isolated['phase'] == 'isolated'
            assert digest(credentials) == credential_hash and digest(data/'tls/enterprise-ca.crt') == ca_hash
            assert original.read_bytes() == payload
            app('start', ok=False)
            app('init', '--login', 'owner', '--tenant', '复验', '--password-stdin', secret=password, ok=False)
            print('PASS product restore into empty target, CA, credentials, original and isolation')
            # Review and release only this disposable synthetic instance.
            args_review = ('restore-review','--operation',isolated['operation_id'])
            listing = json.loads(app(*args_review,'--list'))
            assert {i['type'] for i in listing['items']} >= {'restore','password','system_admin','tenant','membership',
                                                            'folder','grant','credential','enterprise-ca','server'}
            assert any(i['type'] == 'grant' and i['id'] == grant_id and i['level'] == 3
                       for i in listing['items'])
            decisions = root/'decisions.json'
            entries = [dict(type=i['type'],id=i['id'],decision='isolate' if i['type']=='credential' else
                            'revoke' if i['type']=='key' or i['id'] in (member, grant_id, user_ids['lost']) else 'retain',
                            evidence='ticket-71',owner='test-owner',at=int(time.time())) for i in listing['items']]
            command = (*args_review,'--decisions',str(decisions))
            def submit(rows, ok=False):
                decisions.write_text(json.dumps(rows))
                return app(*command,ok=ok)
            control = data/'control.sqlite'
            previous = digest(control)
            submit(entries[:-1])
            submit(entries+entries[:1])
            submit([dict(r,decision='isolate') if r['type']=='password' else r for r in entries])
            submit([dict(r,decision='isolate') if r['type']=='enterprise-ca' else r for r in entries])
            assert digest(control)==previous and digest(credentials)==credential_hash
            reviewed = json.loads(submit(entries,True))
            assert reviewed['phase']=='reviewed' and len(reviewed['review_sha256'])==64
            assert not reviewed['paused_tenants'] and json.loads(credentials.read_text())=={}
            assert json.loads(submit(entries[::-1],True))==reviewed
            with closing(sqlite3.connect(control.as_uri()+'?immutable=1',uri=True)) as db:
                assert not db.execute('SELECT * FROM sessions').fetchall()
                assert db.execute('SELECT state FROM tenant_members WHERE id=?', (member,)).fetchone() == ('ended',)
                assert not db.execute('SELECT 1 FROM folder_permissions WHERE member_id=?', (member,)).fetchone()
                assert db.execute("SELECT count(*) FROM audit_logs WHERE action='restore_reviewed' AND stage='completed'").fetchone()==(1,)
                assert db.execute('PRAGMA user_version').fetchone()==(6,)
            app('start',ok=False)
            submit([dict(r,evidence='changed') for r in entries])
            assert json.loads(app('diagnose',ok=False))['phase']=='isolated'
            assert json.loads(submit(entries,True))==reviewed
            original.write_bytes(b'changed')
            submit(entries)
            assert json.loads(app('diagnose',ok=False))['phase']=='isolated'
            original.write_bytes(payload)
            assert json.loads(submit(entries,True))==reviewed
            app('start',ok=False)
            print('PASS C2 two tenants, TLS, credentials, session cleanup, drift, replay and no release')
            operation=isolated['operation_id']
            release=('restore-release','--operation',operation,'--review-sha256',reviewed['review_sha256'])
            app(*release[:-1],'0'*64,ok=False)
            app('restore-release','--operation',str(uuid.uuid4()),*release[-2:],ok=False)
            assert json.loads(app('diagnose',ok=False))['phase']=='reviewed'
            original.write_bytes(b'changed')
            app(*release,ok=False)
            assert json.loads(app('diagnose',ok=False))['phase']=='isolated'
            original.write_bytes(payload)
            assert json.loads(submit(entries,True))==reviewed
            decisions.write_text(json.dumps(entries[1:]))
            app(*release,ok=False)
            assert json.loads(app('diagnose',ok=False))['phase']=='isolated'
            assert json.loads(submit(entries,True))==reviewed
            maintenance=root/'.data.maintenance'
            fd=os.open(maintenance,os.O_DIRECTORY)
            try:
                fcntl.flock(fd,fcntl.LOCK_SH)
                app(*release,ok=False)
            finally:
                os.close(fd)
            # Crash on either side of the release receipt, before ready.
            for phase in ('receipt','ready'):
                pid=os.fork()
                if not pid:
                    os.environ.update(env)
                    sys.path.insert(0,str(bundle/'scripts'))
                    import enterprise_review as review
                    spec=importlib.util.spec_from_file_location('api',bundle/'scripts/enterprise-launcher.py')
                    api=importlib.util.module_from_spec(spec)
                    spec.loader.exec_module(api)
                    save=review.b.save
                    def cut(api,parent,path,obj):
                        if path.name==('release-'+operation+'.json' if phase=='receipt' else 'state.json'):
                            os._exit(42)
                        save(api,parent,path,obj)
                    review.b.save=cut
                    review.release(api,argparse.Namespace(operation=operation,data_dir=data,
                        cli=bundle/'src-tauri/bin/sag',review_sha256=reviewed['review_sha256']))
                    os._exit(1)
                assert os.waitpid(pid,0)[1]==42<<8
                assert json.loads(app('diagnose',ok=False))['phase']=='reviewed'
                app('start',ok=False)
            assert json.loads(app(*release))['phase']=='ready'
            assert json.loads(app('diagnose', '--phase-only'))['phase']=='ready'
            assert (maintenance/f'release-{operation}.json').stat().st_mode & 0o777==0o600
            app(*release,ok=False)
            with closing(sqlite3.connect(control.as_uri()+'?immutable=1',uri=True)) as db:
                assert db.execute("SELECT resource_id FROM audit_logs WHERE action='restore_released' AND stage='completed'").fetchall()==[(reviewed['review_sha256'],)]
            with socket.socket() as listener:
                listener.bind(('127.0.0.1',port))
            app('start'); running=True
            def denied(call,status):
                try:
                    call()
                    raise AssertionError('access unexpectedly retained')
                except urllib.error.HTTPError as err:
                    assert err.code==status,err.code
            denied(lambda:old('session'),401)
            denied(lambda:client()('login',{'login':'lost','password':password}),401)
            denied(program,401)
            reader=client()
            reader_state=reader('login',{'login':'reader','password':password})
            assert not reader_state['memberships']
            denied(lambda:reader('switch',{'tenant_id':first,'scope_version':reader_state['scope_version']}),403)
            owner=client()
            auth=owner('login',{'login':'owner','password':password})
            auth=owner('switch',{'tenant_id':first,'scope_version':auth['scope_version']})
            headers={'X-Sag-Tenant':first,'X-Sag-Scope':str(auth['scope_version'])}
            downloaded=owner('file/download?file_id='+item['id'],headers=headers)
            assert hashlib.sha256(downloaded).digest()==hashlib.sha256(payload).digest()
            print('PASS C2 departed manager grant removed, archive, review and original SHA-256:',
                  result['sha256'], reviewed['review_sha256'], hashlib.sha256(downloaded).hexdigest())
            assert item['id'] in json.dumps(owner('search',{'mode':'quick','query':'PersistentBackupMarker718'},headers))
            app('stop'); running=False
            print('PASS C2 release, digest/identity/lock/drift, two interruptions, one audit, manual start, old session, password, membership and key denied, download and search')
            env['SAG_ENTERPRISE_DATA_DIR'] = str(root/'second-instance')
            app('init', '--login', 'second', '--tenant', '复验', '--password-stdin', secret=password)
            assert (root/'second-instance/docling/active.json').is_file()
            app('start'); running = True
            app('stop'); running = False
            verify_component()
            print('PASS: stopped backup, offline verification, isolated test extraction, admin, tenants, file index, credentials and CA; '
                  + ('bundled Python; ' if args.no_system_python else '')
                  + 'bundle integrity and second instance; no model calls.')
        finally:
            if running:
                app('stop', timeout=60)


if __name__ == '__main__':
    main()
