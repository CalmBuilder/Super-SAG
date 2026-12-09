#!/usr/bin/env python3
"""Verify the private HTTP listener and a real local TLS reverse proxy."""
import argparse
import hashlib
import http.client
import http.server
import json
import os
from pathlib import Path
import socket
import ssl
import subprocess
import tempfile
import threading
import time
import uuid


def free_port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    binary = str(Path(parser.parse_args().binary).resolve())
    with tempfile.TemporaryDirectory(prefix='sag-bind-acceptance-') as directory:
        root = Path(directory)
        data = root / 'data'
        password = str(uuid.uuid4())
        env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'), APPDATA=str(root / 'config'))
        base = [binary, 'enterprise', '--data-dir', str(data)]
        subprocess.run(base + ['init', '--login', 'owner', '--tenant', '测试租户', '--password-stdin'],
                       input=password + '\n', text=True, capture_output=True, check=True, env=env)
        for extra in [[], ['--origin', 'https://example.invalid']]:
            denied = subprocess.run(base + ['serve', '--host', '0.0.0.0', '--port', str(free_port())] + extra,
                                    text=True, capture_output=True, timeout=15, env=env)
            assert denied.returncode != 0 and '回环地址' in denied.stderr, denied.stderr

        key, cert = root / 'key.pem', root / 'cert.pem'
        subprocess.run(['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes',
                        '-keyout', str(key), '-out', str(cert), '-days', '1',
                        '-subj', '/CN=127.0.0.1'], capture_output=True, check=True, timeout=30)
        internal_port = free_port()

        class Proxy(http.server.BaseHTTPRequestHandler):
            def forward(self):
                connection = http.client.HTTPConnection('127.0.0.1', internal_port, timeout=15)
                body = self.rfile.read(int(self.headers.get('Content-Length', '0')))
                connection.request(self.command, self.path, body=body, headers=dict(self.headers))
                response = connection.getresponse()
                payload = response.read()
                self.send_response(response.status)
                for name, value in response.getheaders():
                    if name.lower() not in ('connection', 'transfer-encoding'):
                        self.send_header(name, value)
                self.end_headers()
                self.wfile.write(payload)
                connection.close()

            do_GET = forward
            do_POST = forward

            def log_message(self, *_args):
                pass

        proxy = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Proxy)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        proxy.socket = context.wrap_socket(proxy.socket, server_side=True)
        origin = f'https://127.0.0.1:{proxy.server_port}'
        thread = threading.Thread(target=proxy.serve_forever, daemon=True)
        thread.start()
        with (root / 'service.log').open('wb') as log:
            service = subprocess.Popen(base + ['serve', '--host', '127.0.0.1', '--port', str(internal_port),
                                               '--origin', origin], stdout=log, stderr=log, env=env)
            try:
                deadline = time.monotonic() + 30
                while True:
                    try:
                        with socket.create_connection(('127.0.0.1', internal_port), timeout=1):
                            pass
                        client = http.client.HTTPSConnection('127.0.0.1', proxy.server_port,
                            context=ssl._create_unverified_context(), timeout=2)
                        client.request('GET', '/')
                        response = client.getresponse()
                        response.read()
                        assert response.status == 200
                        client.close()
                        break
                    except (ConnectionError, OSError, http.client.HTTPException):
                        assert service.poll() is None and time.monotonic() < deadline
                        time.sleep(0.1)
                client = http.client.HTTPSConnection('127.0.0.1', proxy.server_port,
                    context=ssl._create_unverified_context(), timeout=15)
                client.request('POST', '/enterprise/login',
                    body=json.dumps({'login': 'owner', 'password': password}),
                    headers={'Content-Type': 'application/json', 'Origin': origin})
                response = client.getresponse()
                response.read()
                assert response.status == 200, response.status
                assert 'Secure' in response.getheader('Set-Cookie', '')
                client.close()
            finally:
                service.terminate()
                service.wait(timeout=30)
                proxy.shutdown()
                proxy.server_close()
                thread.join(timeout=5)
        if os.environ.get('SAG_TEST_REPORT'):
            with open(binary, 'rb') as executable:
                fingerprint = hashlib.file_digest(executable, 'sha256').hexdigest()
            Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({
                'candidate_sha256': fingerprint,
                'checks': ['拒绝非回环监听', 'HTTPS 配置不允许绕过监听限制',
                           '本机 TLS 代理访问网页和登录', 'HTTPS 会话 cookie 标记 Secure'],
                'note': '本机自签名证书仅用于隔离测试；实际部署需要可被客户端信任的证书。'
            }, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
        print('PASS: 拒绝非回环监听；经本机 HTTPS 反向代理访问并登录。')


if __name__ == '__main__':
    main()
