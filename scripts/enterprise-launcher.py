#!/usr/bin/env python3
"""Manage one Linux enterprise service and its private LAN HTTPS identity."""
import argparse
import ctypes
import fcntl
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import select
import shutil
import signal
import socket
import ssl
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request


class LaunchError(Exception):
    pass


def run(*args):
    try:
        result = subprocess.run(args, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                text=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise LaunchError('证书工具无法运行，请确认已安装 OpenSSL') from error
    if result.returncode:
        raise LaunchError('内网证书操作失败：' + result.stderr[-500:].strip())


def lan_address(value):
    if not value:
        try:
            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
                # UDP connect selects a route without sending application data.
                probe.connect(('192.0.2.1', 9))
                value = probe.getsockname()[0]
        except OSError as error:
            raise LaunchError('无法确定局域网 IP，请设置 SAG_ENTERPRISE_LAN_IP') from error
    try:
        address = ipaddress.IPv4Address(value)
        if address.is_unspecified or address.is_multicast or address.is_link_local:
            raise ValueError('invalid listener address')
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
            probe.bind((str(address), 0))
    except (OSError, ValueError) as error:
        raise LaunchError('企业局域网 IP 必须是本机 IPv4 地址，请检查 SAG_ENTERPRISE_LAN_IP') from error
    return str(address)


def private_directory(path):
    if path.is_symlink():
        raise LaunchError('企业运行目录不能是符号链接')
    path.mkdir(mode=0o700, exist_ok=True)
    if not path.is_dir():
        raise LaunchError('企业运行目录不可用')
    os.chmod(path, 0o700)


def atomic_json(path, value):
    with tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', dir=path.parent,
                                     prefix='.state-', delete=False) as file:
        temporary = Path(file.name)
        try:
            json.dump(value, file, ensure_ascii=False)
            file.flush()
            os.fsync(file.fileno())
        except BaseException:
            temporary.unlink(missing_ok=True)
            raise
    os.replace(temporary, path)


def certificate(data, address):
    if not shutil.which('openssl'):
        raise LaunchError('缺少 OpenSSL，无法生成局域网 HTTPS 证书')
    directory = data / 'tls'
    private_directory(directory)
    ca, ca_key = directory / 'enterprise-ca.crt', directory / 'enterprise-ca.key'
    cert, key, identity = directory / 'server.crt', directory / 'server.key', directory / 'server.json'
    if ca.exists() != ca_key.exists():
        raise LaunchError('内网 CA 文件不完整，请恢复原有 CA 证书和私钥')
    if not ca.exists():
        with tempfile.TemporaryDirectory(prefix='.ca-', dir=directory) as temp:
            temp = Path(temp)
            run('openssl', 'req', '-x509', '-newkey', 'rsa:3072', '-nodes', '-sha256',
                '-days', '3650', '-subj', '/CN=Super-SAG Enterprise Local CA',
                '-addext', 'basicConstraints=critical,CA:TRUE,pathlen:0',
                '-addext', 'keyUsage=critical,keyCertSign,cRLSign',
                '-keyout', str(temp/'ca.key'), '-out', str(temp/'ca.crt'))
            os.chmod(temp/'ca.key', 0o600)
            os.replace(temp/'ca.key', ca_key)
            os.replace(temp/'ca.crt', ca)
    run('openssl', 'x509', '-in', str(ca), '-checkend', '2592000', '-noout')
    current = None
    try:
        current = json.loads(identity.read_text(encoding='utf-8')).get('ip')
    except (OSError, ValueError, AttributeError):
        pass
    valid = False
    if current == address and cert.is_file() and key.is_file():
        valid = subprocess.run(['openssl', 'x509', '-in', str(cert), '-checkend', '2592000', '-noout'],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode == 0
    if not valid:
        with tempfile.TemporaryDirectory(prefix='.server-', dir=directory) as temp:
            temp = Path(temp)
            run('openssl', 'req', '-new', '-newkey', 'rsa:2048', '-nodes', '-sha256',
                '-subj', '/CN=Super-SAG Enterprise', '-keyout', str(temp/'server.key'),
                '-out', str(temp/'server.csr'))
            addresses = sorted({address, '127.0.0.1'})
            (temp/'extensions.cnf').write_text(
                '[server]\nbasicConstraints=critical,CA:FALSE\n'
                'keyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\n'
                'subjectAltName=' + ','.join('IP:' + ip for ip in addresses) + ',DNS:localhost\n',
                encoding='ascii')
            run('openssl', 'x509', '-req', '-sha256', '-days', '365', '-in', str(temp/'server.csr'),
                '-CA', str(ca), '-CAkey', str(ca_key), '-CAcreateserial', '-CAserial', str(temp/'ca.srl'),
                '-extfile', str(temp/'extensions.cnf'), '-extensions', 'server', '-out', str(temp/'server.crt'))
            os.chmod(temp/'server.key', 0o600)
            os.replace(temp/'server.key', key)
            os.replace(temp/'server.crt', cert)
            atomic_json(identity, {'ip': address})
    return ca, cert, key


def process_identity(pid):
    try:
        stat = Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()
        if stat[0] == 'Z':
            return None
        command = Path(f'/proc/{pid}/cmdline').read_bytes().split(b'\0')[:-1]
        executable = os.stat(f'/proc/{pid}/exe')
        return {'started': stat[19], 'command': [os.fsdecode(x) for x in command],
                'device': executable.st_dev, 'inode': executable.st_ino}
    except (OSError, IndexError):
        return None


def active(state_path, data):
    try:
        state = json.loads(state_path.read_text(encoding='utf-8'))
        pid = int(state['pid'])
        if pid <= 1:
            return None
        identity = process_identity(pid)
        command = identity['command'] if identity else []
        if not identity or any(identity[key] != state[key] for key in ('started', 'device', 'inode')):
            return None
        if len(command) < 5 or command[1:5] != ['enterprise', '--data-dir', str(data), 'serve']:
            return None
        return state
    except (OSError, ValueError, TypeError, KeyError):
        return None


def stop(state_path, data, quiet=False):
    state = active(state_path, data)
    if not state:
        state_path.unlink(missing_ok=True)
        if not quiet:
            print('企业服务未运行。')
        return
    pid = state['pid']
    # Pin the kernel process identity before checking it again and sending a
    # signal, so a recycled PID cannot stop an unrelated application. Some
    # Python builds omit pidfd wrappers even when Linux and glibc support them.
    try:
        libc = ctypes.CDLL(None, use_errno=True)
        open_pidfd = libc.pidfd_open
        send_pidfd = libc.pidfd_send_signal
        open_pidfd.argtypes = (ctypes.c_int, ctypes.c_uint)
        open_pidfd.restype = ctypes.c_int
        send_pidfd.argtypes = (ctypes.c_int, ctypes.c_int, ctypes.c_void_p, ctypes.c_uint)
        send_pidfd.restype = ctypes.c_int
        pidfd = open_pidfd(pid, 0)
        if pidfd < 0:
            raise OSError(ctypes.get_errno(), 'pidfd_open')
    except (AttributeError, OSError) as error:
        raise LaunchError('无法安全定位企业服务进程，未发送停止信号') from error
    try:
        if active(state_path, data) != state:
            raise LaunchError('企业服务进程已变化，未发送停止信号')
        if send_pidfd(pidfd, signal.SIGTERM, None, 0) != 0:
            raise OSError(ctypes.get_errno(), 'pidfd_send_signal')
        poller = select.poll()
        poller.register(pidfd, select.POLLIN)
        if not poller.poll(30000):
            raise LaunchError('企业服务正在停止，请稍后重试')
    finally:
        os.close(pidfd)
    state_path.unlink(missing_ok=True)
    if not quiet:
        print('企业服务已停止。')


def check_component(data):
    bundle = os.environ.get('SAG_ENTERPRISE_DOCLING_BUNDLE')
    if bundle and not (Path(bundle)/'manifest.json').is_file():
        raise LaunchError('企业部署包缺少 Docling 文档组件')
    if not bundle and not (data/'docling'/'active.json').is_file():
        raise LaunchError('未安装 Docling：请使用包含文档组件的企业部署包')


def start(state_path, data, cli, address, port):
    current = active(state_path, data)
    if current:
        if (current['address'], current['port']) != (address, port):
            raise LaunchError('企业服务已按其他地址或端口运行，请使用 restart 应用新配置')
        print('企业服务已运行：' + current['origin'])
        return
    state_path.unlink(missing_ok=True)
    check_component(data)
    ca, cert, key = certificate(data, address)
    origin = f'https://{address}:{port}'
    log = state_path.parent / 'enterprise.log'
    command = [str(cli), 'enterprise', '--data-dir', str(data), 'serve', '--host', address,
               '--port', str(port), '--origin', origin, '--tls-cert', str(cert), '--tls-key', str(key)]
    env = dict(os.environ, SAG_ENTERPRISE_REQUIRE_DOCLING='1')
    try:
        with log.open('ab') as output:
            os.chmod(log, 0o600)
            start_offset = output.tell()
            process = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=output,
                                       stderr=subprocess.STDOUT, start_new_session=True, env=env)
    except OSError as error:
        raise LaunchError('无法启动企业服务') from error
    identity = process_identity(process.pid)
    if not identity:
        raise LaunchError('企业服务启动后立即退出，请查看 ' + str(log))
    state = {'pid': process.pid, 'address': address, 'port': port, 'origin': origin,
             **{key: identity[key] for key in ('started', 'device', 'inode')}}
    atomic_json(state_path, state)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}),
        urllib.request.HTTPSHandler(context=ssl.create_default_context(cafile=str(ca))))
    deadline = time.monotonic() + 120
    while time.monotonic() < deadline:
        if process.poll() is not None:
            state_path.unlink(missing_ok=True)
            raise LaunchError('企业服务启动失败，请查看 ' + str(log))
        try:
            with opener.open(origin + '/', timeout=2) as response:
                with log.open('rb') as output:
                    output.seek(start_offset)
                    ready = '企业知识库：' in output.read().decode('utf-8', errors='replace')
                if response.status == 200 and ready:
                    print('企业知识库：' + origin)
                    print('首次访问请在设备上信任内网 CA：' + str(ca))
                    return
        except (OSError, urllib.error.URLError):
            pass
        time.sleep(.2)
    stop(state_path, data, quiet=True)
    raise LaunchError('企业服务启动超时，请查看 ' + str(log))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=('start', 'stop', 'restart', 'status', 'certificate'))
    parser.add_argument('--data-dir', type=Path, required=True)
    parser.add_argument('--cli', type=Path, required=True)
    parser.add_argument('--address', default='')
    parser.add_argument('--port', type=int, default=8367)
    args = parser.parse_args()
    if sys.platform != 'linux':
        raise LaunchError('此入口用于 Linux 企业服务')
    if not 1 <= args.port <= 65535:
        raise LaunchError('企业端口必须在 1 到 65535 之间')
    try:
        data = args.data_dir.resolve(strict=True)
    except OSError as error:
        raise LaunchError('尚未初始化企业实例，请先运行 ./app.sh init') from error
    if not (data/'enterprise-instance.json').is_file() or not (data/'control.sqlite').is_file():
        raise LaunchError('企业实例未初始化，请先运行 ./app.sh init')
    directory = data/'.launcher'
    private_directory(directory)
    with (directory/'launcher.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        state_path = directory/'service.json'
        if args.action in ('start', 'restart'):
            address = lan_address(args.address)
            cli = args.cli.resolve(strict=True)
            if args.action == 'restart':
                check_component(data)
                certificate(data, address)
                current = active(state_path, data)
                if current and (current['address'], current['port']) != (address, args.port):
                    try:
                        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
                            probe.bind((address, args.port))
                    except OSError as error:
                        raise LaunchError('新的企业服务地址或端口不可用，原服务继续运行') from error
                stop(state_path, data, quiet=True)
            start(state_path, data, cli, address, args.port)
        elif args.action == 'stop':
            stop(state_path, data)
        elif args.action == 'status':
            state = active(state_path, data)
            if not state:
                print('企业服务未运行。')
                return 1
            print('企业知识库：' + state['origin'])
            print('企业数据目录：' + str(data))
        else:
            ca = data/'tls'/'enterprise-ca.crt'
            if not ca.is_file():
                raise LaunchError('内网 CA 尚未生成，请先启动企业服务')
            der = ssl.PEM_cert_to_DER_cert(ca.read_text(encoding='ascii'))
            print('内网 CA 证书：' + str(ca))
            print('SHA-256：' + hashlib.sha256(der).hexdigest())
    return 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (LaunchError, OSError, ValueError) as error:
        print(str(error), file=sys.stderr)
        sys.exit(1)
