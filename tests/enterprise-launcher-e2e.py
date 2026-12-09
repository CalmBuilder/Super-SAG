#!/usr/bin/env python3
"""Isolated HTTPS, Docling bootstrap, CLI session, and lifecycle acceptance."""
import hashlib
import http.server
import json
import os
from pathlib import Path
import platform
import shutil
import socket
import ssl
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

ROOT = Path(__file__).resolve().parents[1]
CLI = ROOT / 'src-tauri/bin/development/sag'


class SyntheticAnswer(http.server.BaseHTTPRequestHandler):
    calls = 0

    def log_message(self, *_args):
        pass

    def do_POST(self):
        type(self).calls += 1
        self.rfile.read(int(self.headers['Content-Length']))
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.end_headers()
        for content in ('synthetic ', 'HTTPS answer'):
            event = {'choices':[{'index':0,'delta':{'content':content},'finish_reason':None}]}
            self.wfile.write(('data: '+json.dumps(event)+'\n\n').encode())
            self.wfile.flush()
            time.sleep(.05)
        self.wfile.write(b'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n')


def free_port(address):
    with socket.socket() as sock:
        sock.bind((address, 0))
        return sock.getsockname()[1]


def main():
    with tempfile.TemporaryDirectory(prefix='sag-enterprise-https-') as temporary:
        root = Path(temporary)
        bundle, data = root/'bundle', root/'data'
        (bundle/'scripts').mkdir(parents=True)
        (bundle/'src-tauri/bin/development').mkdir(parents=True)
        shutil.copy2(ROOT/'app.sh', bundle/'app.sh')
        shutil.copy2(ROOT/'scripts/enterprise-launcher.py', bundle/'scripts/enterprise-launcher.py')
        (bundle/'src-tauri/bin/development/sag').symlink_to(CLI)
        (bundle/'bundle-info.json').write_text('{}')
        component = bundle/'enterprise-components/docling'
        python = component/'python/bin/python3.12'
        python.parent.mkdir(parents=True)
        (component/'site-packages').mkdir()
        (component/'models').mkdir()
        python.write_text('#!/bin/sh\nwhile [ "$#" -gt 0 ]; do\n'
            ' if [ "$1" = "--output-file" ]; then shift; printf "synthetic probe\\n" > "$1"; exit 0; fi\n'
            ' shift\ndone\nexit 1\n')
        python.chmod(0o755)
        raw = python.read_bytes()
        (component/'manifest.json').write_text(json.dumps({
            'schema': 1, 'component_version': '2.140.0-documents.1', 'profile': 'documents',
            'platform': f'linux-{platform.machine()}', 'python': 'python/bin/python3.12',
            'site_packages': 'site-packages', 'models': 'models', 'supported_extensions': ['pdf'],
            'files': [{'path': 'python/bin/python3.12', 'size': len(raw),
                       'sha256': hashlib.sha256(raw).hexdigest()}]}))
        address = os.environ.get('SAG_TEST_LAN_IP', '127.0.0.1')
        port = free_port(address)
        origin = f'https://{address}:{port}'
        password = str(uuid.uuid4())
        env = dict(os.environ, SAG_ENTERPRISE_DATA_DIR=str(data), SAG_ENTERPRISE_LAN_IP=address,
                   SAG_ENTERPRISE_PORT=str(port), XDG_CONFIG_HOME=str(root/'config'), APPDATA=str(root/'config'))
        env.pop('SAG_ENTERPRISE_DOCLING_BUNDLE', None)
        env.pop('SAG_ENTERPRISE_REQUIRE_DOCLING', None)

        def command(*args, input=None, ok=True, extra_env=None):
            result = subprocess.run([str(bundle/'app.sh'), *args], input=input, text=True,
                capture_output=True, env=dict(env, **(extra_env or {})), timeout=150)
            assert (result.returncode == 0) == ok, (args, result.returncode, result.stdout, result.stderr)
            assert password not in result.stdout + result.stderr
            return result.stdout

        init = command('init', '--login', 'owner', '--tenant', '甲', '--password-stdin', input=password+'\n')
        tenant = init.strip().split()[-1]
        assert uuid.UUID(tenant)
        assert (data/'docling/active.json').is_file()
        assert not (data/'tenants'/tenant/'docling').exists()
        ca = data/'tls/enterprise-ca.crt'
        model = http.server.ThreadingHTTPServer(('127.0.0.1', 0), SyntheticAnswer)
        model.daemon_threads = True
        model_thread = threading.Thread(target=model.serve_forever, daemon=True)
        model_thread.start()
        try:
            command('enterprise', '--data-dir', str(data), 'configure-model', '--tenant-id', tenant,
                '--kind', 'answer', '--url', f'http://127.0.0.1:{model.server_port}/v1',
                '--model', 'synthetic', '--key-stdin', input='fixture-only\n')
            output = command()
            assert origin in output and ca.exists()
            assert origin in command('status')
            fingerprint = ca.read_bytes()
            assert hashlib.sha256(ssl.PEM_cert_to_DER_cert(fingerprint.decode())).hexdigest() in command('certificate')
            assert (data/'tls/enterprise-ca.key').stat().st_mode & 0o077 == 0
            assert (data/'tls/server.key').stat().st_mode & 0o077 == 0
            command('start')

            insecure = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            try:
                insecure.open(origin, timeout=5)
            except urllib.error.URLError as error:
                assert isinstance(error.reason, ssl.SSLCertVerificationError)
            else:
                raise AssertionError('Untrusted CA unexpectedly accepted')
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                urllib.request.HTTPSHandler(context=ssl.create_default_context(cafile=str(ca))))

            def request(path, payload=None, headers=None):
                headers = dict(headers or {})
                if payload is None:
                    body = None
                elif isinstance(payload, bytes):
                    body = payload
                else:
                    headers['Content-Type'] = 'application/json'
                    body = json.dumps(payload, ensure_ascii=False).encode()
                try:
                    response = opener.open(urllib.request.Request(origin+path, data=body, headers=headers), timeout=30)
                except urllib.error.HTTPError as error:
                    response = error
                with response:
                    raw = response.read()
                    try:
                        value = json.loads(raw)
                    except ValueError:
                        value = raw
                    return response.status, value, response.headers

            assert request('/')[0] == 200
            status, state, headers = request('/enterprise/login', {'login': 'owner', 'password': password},
                                              {'Origin': origin})
            assert status == 200 and state['is_system_admin'], (status, state)
            cookie = headers['Set-Cookie']
            assert all(flag in cookie for flag in ('Secure', 'HttpOnly', 'SameSite=Strict'))
            auth = {'Cookie': cookie.split(';', 1)[0], 'Origin': origin}
            assert request('/enterprise/platform/network', headers=auth)[0] == 200
            assert request('/enterprise/login', {'login':'owner','password':password},
                           {'Origin':'https://wrong.invalid'})[0] == 403
            assert request('/enterprise/session', headers={'Cookie':auth['Cookie'], 'Host':'wrong.invalid'})[0] == 403
            status, state, _ = request('/enterprise/switch', {'tenant_id':tenant,
                'scope_version':state['scope_version']}, auth)
            assert status == 200
            scoped = dict(auth, **{'X-Sag-Tenant':tenant, 'X-Sag-Scope':str(state['scope_version'])})
            status, folder, _ = request('/enterprise/folder/create', {'name':'示例', 'parent_id':None,
                'operation_id':str(uuid.uuid4())}, scoped)
            assert status == 200, (status, folder)
            target = {'folder_id':folder['folder_id'], 'name':'测试.md', 'operation_id':str(uuid.uuid4())}
            query = urllib.parse.urlencode({'target':json.dumps(target, ensure_ascii=False)})
            status, uploaded, _ = request('/enterprise/upload?'+query, b'# synthetic\n', scoped)
            assert status == 200, (status, uploaded)
            deadline = time.monotonic() + 60
            while True:
                status, workspace, _ = request('/enterprise/workspace', headers=scoped)
                assert status == 200, workspace
                if any(item['id'] == uploaded['id'] and item['indexed'] for item in workspace['files']):
                    break
                assert time.monotonic() < deadline, 'synthetic file was not indexed'
                time.sleep(.2)
            status, stream, _ = request('/enterprise/ask', {'question':'synthetic question'}, scoped)
            assert status == 200, (status, stream)
            events = ([stream] if isinstance(stream, dict) else
                      [json.loads(line) for line in stream.splitlines() if line])
            assert not any(event['type'] == 'error' for event in events), events
            assert any(event['type'] == 'complete' and 'synthetic HTTPS answer' in json.dumps(event)
                       for event in events), events
            assert SyntheticAnswer.calls > 0

            browser = subprocess.run(['node', str(ROOT/'tests/enterprise-https-browser.cjs')],
                input=json.dumps({'origin':origin, 'password':password, 'tenant':tenant,
                    'cert':str(data/'tls/server.crt')}), text=True, capture_output=True, timeout=100)
            assert browser.returncode == 0, browser.stdout + browser.stderr
            print(browser.stdout.strip())

            session = command('enterprise', '--data-dir', str(data), 'session', 'login',
                '--server', origin, '--login', 'owner', '--tenant-id', tenant,
                '--password-stdin', input=password+'\n')
            assert tenant in session
            assert tenant in command('enterprise', '--data-dir', str(data), 'session', 'status')
            listing = subprocess.run([str(CLI), 'list'], capture_output=True, text=True, env=env, timeout=30)
            assert listing.returncode == 0, listing.stderr
            command('enterprise', '--data-dir', str(data), 'session', 'logout')

            command('restart', ok=False, extra_env={'SAG_ENTERPRISE_PORT':'0'})
            assert request('/')[0] == 200
            with socket.socket() as conflict:
                conflict.bind((address, 0))
                conflict.listen()
                command('restart', ok=False, extra_env={'SAG_ENTERPRISE_PORT':str(conflict.getsockname()[1])})
                assert request('/')[0] == 200
            command('restart')
            assert ca.read_bytes() == fingerprint and request('/')[0] == 200
            command('stop')
            command('status', ok=False)

            # A stale or forged state file must never kill an unrelated PID.
            unrelated = subprocess.Popen(['sleep', '120'])
            try:
                stat = Path(f'/proc/{unrelated.pid}/stat').read_text().rsplit(')', 1)[1].split()
                executable = os.stat(f'/proc/{unrelated.pid}/exe')
                (data/'.launcher/service.json').write_text(json.dumps({
                    'pid':unrelated.pid, 'started':stat[19], 'device':executable.st_dev,
                    'inode':executable.st_ino, 'address':address, 'port':port, 'origin':origin}))
                command('stop')
                assert unrelated.poll() is None
            finally:
                unrelated.terminate()
                unrelated.wait(timeout=5)

            with socket.socket() as occupied:
                occupied.bind((address, port))
                occupied.listen()
                command('start', ok=False)
                assert occupied.fileno() >= 0
            command('start')
            shutil.move(component, root/'component-away')
            try:
                command('restart', ok=False)
                assert request('/')[0] == 200
                command('stop')
                command('start', ok=False)
            finally:
                shutil.move(root/'component-away', component)
            manifest = component/'manifest.json'
            original = manifest.read_bytes()
            try:
                manifest.write_text('{}')
                command('start', ok=False)
            finally:
                manifest.write_bytes(original)
        finally:
            try:
                command('stop')
            finally:
                model.shutdown()
                model.server_close()
                model_thread.join(timeout=5)
    print('PASS: default HTTPS, CA, admin login, upload/index, mock-model Q&A, CLI, and safe lifecycle (synthetic Docling).')


if __name__ == '__main__':
    main()
