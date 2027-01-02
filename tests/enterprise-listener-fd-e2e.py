"""Linux, disposable service. Only the child process gets a low open-file limit."""
import argparse
import http.client
import os
from contextlib import ExitStack
from pathlib import Path
import resource
import secrets
import socket
import ssl
import subprocess
import tempfile
import time


def restrict_files():
    resource.setrlimit(resource.RLIMIT_NOFILE, (1024, 1024))


def exercise(binary, direct):
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        root = Path(tmp)
        env = dict(os.environ, APPDATA=tmp, XDG_CONFIG_HOME=tmp)
        for name in ('SAG_ENTERPRISE_HTTP_CONNECTION_LIMIT', 'SAG_ENTERPRISE_TLS_CONNECTION_LIMIT'):
            env.pop(name, None)
        cli = [binary, 'enterprise', '--data-dir', root/'data']
        subprocess.run([*cli, 'init', '--login', 'owner', '--tenant', 'fixture', '--password-stdin'],
                       env=env, input=secrets.token_urlsafe(24), text=True, capture_output=True, check=True)
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        serve = [*cli, 'serve', '--host', '127.0.0.1', '--port', str(port)]
        if direct:
            cert, key = root/'cert', root/'key'
            subprocess.run(['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1',
                            '-subj', '/CN=localhost', '-addext', 'subjectAltName=IP:127.0.0.1',
                            '-keyout', key, '-out', cert], check=True, capture_output=True)
            context = ssl.create_default_context(cafile=str(cert))
            serve += ['--origin', f'https://127.0.0.1:{port}', '--tls-cert', cert, '--tls-key', key]
        log = root/'listener.log'
        output = stack.enter_context(log.open('w'))
        proc = stack.enter_context(subprocess.Popen(serve, env=env, preexec_fn=restrict_files,
                                                    stdout=output, stderr=output))
        stack.callback(proc.terminate)
        for _ in range(100):
            try:
                with socket.create_connection(('127.0.0.1', port), timeout=1):
                    break
            except OSError:
                assert proc.poll() is None, log.read_text()
                time.sleep(.05)

        def request(hold=False):
            client = (http.client.HTTPSConnection('127.0.0.1', port, timeout=2, context=context) if direct
                      else http.client.HTTPConnection('127.0.0.1', port, timeout=2))
            stack.callback(client.close)
            if hold and direct:
                # Complete TLS handshakes without an extra round-trip per slot.
                # Otherwise early connections hit the 10 s idle timeout before saturation.
                client.connect()
                return client
            client.request('GET', '/enterprise/session')
            response = client.getresponse()
            response.read()
            assert response.status == 401 and not response.will_close
            return client

        held = []
        for _ in range(1024):
            try:
                held.append(request(hold=True))
            except TimeoutError:
                break
        assert held and len(held) < 1024 and proc.poll() is None, log.read_text()
        assert '打开文件数上限' in log.read_text()
        for client in held:
            client.close()
        request().close()
        assert proc.poll() is None
        print('PASS', 'HTTPS' if direct else 'HTTP', len(held), 'open, descriptor pressure, same process recovered')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', type=Path, required=True)
    args = parser.parse_args()
    for direct in [False, True]:
        exercise(args.binary.resolve(strict=True), direct)
