#!/usr/bin/env python3
"""Exercise a stopped enterprise backup and same-path restore with synthetic data."""
import argparse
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
        def app(*args, secret=None, timeout=600):
            result = subprocess.run([str(bundle/'app.sh'), *args], input=None if secret is None else secret+'\n',
                text=True, capture_output=True, env=env, timeout=timeout)
            assert result.returncode == 0, (args[0], result.stderr[-1000:])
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
                    return json.load(response)
            return request
        try:
            first = app('init', '--login', 'owner', '--tenant', '甲', '--password-stdin', secret=password).strip().split()[-1]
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
            app('stop'); running = False
            previous_umask = os.umask(0o077)
            try:
                subprocess.run(['tar', '-C', str(root), '-cpf', str(archive), 'data'], check=True)
                with (root/'backup.tar.sha256').open('w') as checksum:
                    subprocess.run(['sha256sum', archive.name], cwd=root, stdout=checksum, check=True)
            finally:
                os.umask(previous_umask)
            assert archive.stat().st_mode & 0o077 == 0
            data.rename(root/'before-restore')
            subprocess.run(['sha256sum', '-c', 'backup.tar.sha256'], cwd=root, check=True,
                           stdout=subprocess.DEVNULL)
            subprocess.run(['tar', '-C', str(root), '-xpf', str(archive)], check=True)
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
            env['SAG_ENTERPRISE_DATA_DIR'] = str(root/'second-instance')
            app('init', '--login', 'second', '--tenant', '复验', '--password-stdin', secret=password)
            assert (root/'second-instance/docling/active.json').is_file()
            app('start'); running = True
            app('stop'); running = False
            verify_component()
            print('PASS: stopped backup, same-path restore, admin, tenants, file index, credentials and CA; '
                  + ('bundled Python; ' if args.no_system_python else '')
                  + 'bundle integrity and second instance; no model calls.')
        finally:
            if running:
                app('stop', timeout=60)


if __name__ == '__main__':
    main()
