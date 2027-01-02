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
import stat
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from uuid import UUID


class LaunchError(Exception):
    pass


def check_session_ttl():
    name = 'SAG_ENTERPRISE_SESSION_TTL_SECONDS'
    value = os.environ.get(name)
    if value is None:
        return
    digits = value.lstrip('0')
    if (not value.isascii() or not value.isdigit() or not digits or
            len(digits) > 5 or not 900 <= int(digits) <= 43200):
        raise LaunchError(f'{name} 必须是 900 到 43200 之间的整数')


def check_tls_connection_limit():
    name = 'SAG_ENTERPRISE_TLS_CONNECTION_LIMIT'
    value = os.environ.get(name)
    if value is None:
        return
    digits = value.lstrip('0')
    if (not value.isascii() or not value.isdigit() or not digits or
            len(digits) > 5 or int(digits) > 65535):
        raise LaunchError(f'{name} 必须是 1 到 65535 之间的整数')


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


def confirm_stopped(parent, data):
    # A missing or unreadable PID record does not establish that all writers exited.
    # Only use this terminal check when no further shared-lock work will follow.
    try:
        fcntl.flock(parent, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        raise LaunchError('无法确认停服，实例仍被占用。请核对服务进程、其他写入和维护任务。') from None
    if maintenance_record(data, parent)['phase'] != 'ready':
        raise LaunchError('维护阶段已变化，请运行 ./app.sh diagnose')


def stop(state_path, data, quiet=False, *, parent=None):
    state = active(state_path, data)
    if not state:
        if parent is not None:
            confirm_stopped(parent, data)
        elif state_path.exists():
            raise LaunchError("无法核实原服务，请先单独执行 ./app.sh stop")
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
    if parent is not None:
        confirm_stopped(parent, data)
    state_path.unlink(missing_ok=True)
    if not quiet:
        print('企业服务已停止。')


def component_hint():
    if (Path(__file__).resolve().parents[1] / 'bundle-info.json').is_file():
        return '请校验 SHA256SUMS，重新解压同一架构的完整企业部署包，保留原数据目录。'
    return ('请设置 SAG_ENTERPRISE_DOCLING_BUNDLE 指向包含 manifest.json 的完整组件目录，'
            '或在目标架构的 Linux 上安装 uv 并运行 '
            'python3 scripts/build-docling-linux.py --output enterprise-components/docling'
            '（输出目录必须尚不存在）。')


def check_component(data, *, initializing=False):
    bundle = os.environ.get('SAG_ENTERPRISE_DOCLING_BUNDLE')
    if bundle:
        if (Path(bundle) / 'manifest.json').is_file():
            return
    elif (data / 'docling' / 'active.json').is_file():
        return
    if initializing:
        action = '准备好后再执行 ./app.sh init。若上次初始化中断，请使用原账号、口令和租户参数续办。'
    else:
        action = ('已有实例不要重新 init。请核对原数据目录，停服、备份并校验后，'
                  '如需更新，执行 ./app.sh enterprise --data-dir "$SAG_ENTERPRISE_DATA_DIR" '
                  'import-docling --component <完整组件目录>，再执行 ./app.sh start。')
    raise LaunchError('缺少 Docling 文档组件。' + component_hint() + action)


def unit_name(data):
    suffix = hashlib.sha256(os.fsencode(data)).hexdigest()[:20]
    return f'super-sag-{suffix}.service'


def unit_installed(data):
    config = Path(os.environ.get('XDG_CONFIG_HOME') or Path.home()/'.config')
    runtime = Path(os.environ.get('XDG_RUNTIME_DIR') or f'/run/user/{os.getuid()}')
    return any(os.path.lexists(base/'systemd/user'/unit_name(data)) for base in (config, runtime))


def systemctl(data, *args):
    try:
        return subprocess.run(['systemctl', '--user', *args, unit_name(data)],
                              text=True, capture_output=True, check=True, timeout=180).stdout.strip()
    except (OSError, subprocess.SubprocessError) as exc:
        raise LaunchError(f'systemd 操作失败，请检查 systemctl --user status {unit_name(data)}') from exc


def unit_busy(data):
    return unit_installed(data) and systemctl(
        data, 'show', '--property=ActiveState', '--value') not in ('inactive', 'failed')


def render_unit(args, data):
    # Keep the unit independent of the caller's interactive shell and secrets.
    def quote(arg):
        text = str(arg)
        if any(ord(ch) < 32 for ch in text):
            raise LaunchError('单元路径不能含控制字符')
        return '"' + text.replace('\\', '\\\\').replace('"', '\\"').replace('%', '%%') + '"'

    check_session_ttl()
    check_tls_connection_limit()
    address = lan_address(args.address)
    def command(action):
        values = [sys.executable, '-I', '-B', Path(__file__).resolve(), action,
                  '--data-dir', data, '--cli', args.cli.resolve(strict=True),
                  '--address', address, '--port', args.port]
        return ' '.join(quote(s).replace('$', '$$') for s in values)
    print('[Unit]\nDescription=Super-SAG enterprise\nStartLimitIntervalSec=60\nStartLimitBurst=3')
    print('[Service]\nType=exec\nUMask=0077\nRestart=on-failure\nRestartSec=5s')
    print('RestartPreventExitStatus=78\nTimeoutStartSec=135s\nTimeoutStopSec=35s')
    for key, default in [('SAG_ENTERPRISE_TLS_CONNECTION_LIMIT', '1024'),
                         ('SAG_ENTERPRISE_SESSION_TTL_SECONDS', '43200'),
                         ('SAG_ENTERPRISE_DOCLING_BUNDLE', None)]:
        value = os.environ.get(key, default)
        if value is not None:
            print('Environment=' + quote(key + '=' + value))
        else:
            print('UnsetEnvironment=' + key)
    print('ExecStart=' + command('foreground'))
    print('ExecStartPost=' + command('wait-ready'))
    print('[Install]\nWantedBy=default.target')


def await_unit(data):
    state_path = data/'.launcher/service.json'
    deadline = time.monotonic() + 120
    while time.monotonic() < deadline:
        state = active(state_path, data)
        if state and state.get('systemd'):
            if ready(data, state):
                return
        time.sleep(.2)
    raise LaunchError('systemd 服务未通过 HTTPS 与日志就绪检查')


def ready(data, state):
    ca = data/'tls/enterprise-ca.crt'
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}),
        urllib.request.HTTPSHandler(context=ssl.create_default_context(cafile=str(ca))))
    try:
        with opener.open(state['origin'] + '/', timeout=2) as response:
            if response.status != 200:
                return False
        for name in ('enterprise.log', 'enterprise.log.1'):
            log = data/'.launcher'/name
            if log.is_file() and log.stat().st_ino == state['log_inode']:
                with log.open('rb') as output:
                    output.seek(state['log_offset'])
                    return '企业知识库：' in output.read(65536).decode('utf-8', errors='replace')
    except OSError:
        return False
    return False


def start(state_path, data, cli, address, port, *, foreground=False):
    current = active(state_path, data)
    if current:
        if foreground:
            raise LaunchError('已有实例正在运行，请先停止原服务')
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
    env = dict(os.environ, SAG_ENTERPRISE_REQUIRE_DOCLING='1', SAG_ENTERPRISE_MANAGED='1')
    try:
        with log.open('ab') as output:
            os.chmod(log, 0o600)
            start_offset = output.tell()
            log_inode = os.fstat(output.fileno()).st_ino
            if foreground:
                # exec preserves the PID. Record the executable we are about to run.
                pid = os.getpid()
                binary = cli.stat()
                state = dict(pid=pid, address=address, port=port, origin=origin, systemd=True,
                             started=process_identity(pid)['started'], device=binary.st_dev,
                             inode=binary.st_ino, log_inode=log_inode, log_offset=start_offset)
                atomic_json(state_path, state)
                os.dup2(output.fileno(), 1)
                os.dup2(output.fileno(), 2)
                os.execve(cli, command, env)
            process = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=output,
                                       stderr=subprocess.STDOUT, start_new_session=True, env=env)
    except OSError as error:
        raise LaunchError('无法启动企业服务') from error
    identity = process_identity(process.pid)
    if not identity:
        raise LaunchError('企业服务启动后立即退出，请查看 ' + str(log))
    state = {'log_inode': log_inode, 'log_offset': start_offset, 'pid': process.pid, 'address': address, 'port': port, 'origin': origin,
             **{key: identity[key] for key in ('started', 'device', 'inode')}}
    atomic_json(state_path, state)
    deadline = time.monotonic() + 120
    while time.monotonic() < deadline:
        if process.poll() is not None:
            state_path.unlink(missing_ok=True)
            with log.open('rb') as output:
                output.seek(start_offset)
                details = output.read(65536).decode('utf-8', errors='replace')
            if '随包文档组件与已安装组件不同' in details:
                raise LaunchError('文档组件版本不同。请核对原数据目录，停服备份并校验后，使用 '
                                  './app.sh enterprise --data-dir "$SAG_ENTERPRISE_DATA_DIR" '
                                  'import-docling --component <当前部署使用的完整组件目录>，再 ./app.sh start。')
            raise LaunchError('企业服务启动失败，请查看 ' + str(log))
        if ready(data, state):
            print('企业知识库：' + origin)
            print('首次访问请在设备上信任内网 CA：' + str(ca))
            return
        time.sleep(.2)
    stop(state_path, data, quiet=True)
    raise LaunchError('企业服务启动超时，请查看 ' + str(log))


def unique_fields(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError
    return result


def check_private(fd):
    info = os.fstat(fd)
    if info.st_uid != os.geteuid() or info.st_mode & 0o077:
        raise ValueError
    return info


def read_private(name, parent=None):
    fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
    with os.fdopen(fd, 'rb') as stream:
        info = check_private(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
            raise ValueError
        return stream.read(65537)


def maintenance_directory(data):
    directory = data.with_name(f'.{data.name}.maintenance')
    return os.open(directory, os.O_RDONLY | os.O_NOFOLLOW | os.O_DIRECTORY)


def maintenance_record(data, parent):
    check_private(parent)
    raw = read_private('state.json', parent)
    if len(raw) > 65536:
        raise ValueError
    record = json.loads(raw.decode('utf-8'), object_pairs_hook=unique_fields)
    if not isinstance(record, dict) or record.get('data_dir') != str(data):
        raise ValueError
    if type(record.get('version')) is not int or record['version'] != 1:
        raise ValueError
    if set(record) != {'version', 'data_dir', 'instance_id', 'operation_id', 'phase',
                       'source_sha256', 'staging_dir'}:
        raise ValueError
    phase = record['phase']
    if phase not in ('ready', 'backing_up', 'staging', 'isolated', 'reviewed'):
        raise ValueError
    for key in ('instance_id', 'operation_id'):
        value = record[key]
        if not isinstance(value, str) or str(UUID(value)) != value or UUID(value).int == 0:
            raise ValueError
    digest = record['source_sha256']
    staging = record['staging_dir']
    if digest is not None and (not isinstance(digest, str) or len(digest) != 64
                               or any(c not in '0123456789abcdef' for c in digest)):
        raise ValueError
    if staging is not None and (not isinstance(staging, str) or
                                staging != str(data.with_name(f".{data.name}.staging-{record['operation_id']}"))):
        raise ValueError
    if phase in ('staging', 'isolated', 'reviewed') and digest is None:
        raise ValueError
    if phase == 'staging' and staging is None:
        raise ValueError
    if phase == 'ready' and (digest is not None or staging is not None):
        raise ValueError
    return record


def operator_snapshot(pid):
    import struct
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
        client.settimeout(2)
        client.connect(f'\0super-sag-{pid}')
        peer, uid, _ = struct.unpack('3i', client.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
        if peer != pid or uid != os.geteuid():
            raise ValueError
        with client.makefile('rb') as stream:
            return json.loads(stream.read(4 * 1024 * 1024))


def check_liveness(data, state):
    context = ssl.create_default_context(cafile=str(data/'tls/enterprise-ca.crt'))
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                                         urllib.request.HTTPSHandler(context=context))
    origin = f"https://{ipaddress.IPv4Address(state['address'])}:{int(state['port'])}"
    if origin != state['origin']:
        return False
    with opener.open(origin + '/enterprise/health', timeout=2) as response:
        return response.status == 200 and json.loads(response.read(128)) == {'status': 'ok'}


def check_docling(data):
    home = data/'docling'
    installed = json.loads((home/'active.json').read_text())
    base = (home/installed['directory']).resolve(strict=True)
    if not base.is_relative_to((home/'components').resolve(strict=True)):
        return False
    manifest = json.loads((base/'manifest.json').read_text())
    python = (base/manifest['python']).resolve(strict=True)
    return (installed['component_version'] == manifest['component_version'] ==
            (base/'ready').read_text().strip() and manifest['profile'] == 'documents'
            and python.is_relative_to(base) and python.is_file() and os.access(python, os.X_OK)
            and all((base/manifest[key]).is_dir() for key in ('models', 'site_packages')))


def check_database(path, query):
    import sqlite3
    from contextlib import closing
    if path.is_symlink() or not path.is_file():
        raise ValueError
    with closing(sqlite3.connect(path.as_uri() + '?mode=ro', uri=True, timeout=.5)) as db:
        db.execute('PRAGMA trusted_schema=OFF')
        db.execute('PRAGMA query_only=ON')
        return db.execute(query).fetchall()


def runtime_report(data, record):
    import http.client
    import sqlite3
    checks = {}
    report = dict(checks=checks, tenants={})
    errors = (OSError, ValueError, KeyError, TypeError, sqlite3.Error, RuntimeError, http.client.HTTPException, OverflowError, AttributeError)
    def verify(name, test):
        try:
            checks[name] = bool(test())
        except errors:
            checks[name] = False

    state = active(data/'.launcher/service.json', data)
    checks['running'] = bool(state)
    checks['ready'] = False
    checks['instance_lock'] = False
    counters = {}
    if state:
        pid = state['pid']
        def locked():
            lock = (data/'cli-instance.lock').stat()
            for fd in Path(f'/proc/{pid}/fd').iterdir():
                try:
                    current = fd.stat()
                    if (lock.st_dev, lock.st_ino) == (current.st_dev, current.st_ino):
                        return 'FLOCK  ADVISORY  WRITE' in Path(f'/proc/{pid}/fdinfo/{fd.name}').read_text()
                except FileNotFoundError:
                    continue
            return False
        verify('instance_lock', locked)
        try:
            snapshot = operator_snapshot(pid)
            used, limit = snapshot['connections'], snapshot['limit']
            report.update(connections=used, connection_limit=limit)
            checks['capacity'] = used < limit
            checks['log'] = snapshot['log_ok']
            counters = snapshot['tenants']
        except errors:
            checks['metrics'] = False
        verify('ready', lambda: check_liveness(data, state))
    def writable(directory):
        return (directory.is_dir() and not directory.is_symlink()
                and os.access(directory, os.W_OK | os.X_OK) and bool(directory.stat().st_mode & 0o222))
    verify('writable', lambda: all(map(writable, (data, data/'.launcher', data/'tenants'))))
    def disk():
        usage = shutil.disk_usage(data)
        report.update(free_bytes=usage.free, total_bytes=usage.total)
        return usage.free >= 1024**3 and usage.free * 10 >= usage.total
    verify('disk', disk)
    verify('docling', lambda: check_docling(data))

    def databases():
        rows = check_database(data/'control.sqlite', 'SELECT id FROM tenants')
        if not rows:
            return False
        healthy = True
        for (tenant,) in rows:
            if str(UUID(tenant)) != tenant:
                return False
            values = dict(active_requests=0, waiting=0, oldest_wait_ms=0, rejected=0, retries=0)
            values.update(counters.get(tenant, {}))
            report['tenants'][tenant] = values
            try:
                folder = data/'tenants'/tenant
                values['writable'] = writable(folder)
                checks['writable'] &= values['writable']
                values['database'] = (not folder.is_symlink() and check_database(
                    folder/'sag.sqlite', 'SELECT tenant_id FROM enterprise_identity WHERE id=1') == [(tenant,)])
            except errors:
                values['database'] = False
            healthy &= values['database']
        return healthy
    verify('database', databases)
    checks['queue'] = all(row['oldest_wait_ms'] < 1000 for row in report['tenants'].values())
    report['reasons'] = [name for name, passed in checks.items() if not passed]
    return report


def diagnose(path, phase_only=False):
    # The data directory can be absent during restore. Do not call any service
    # or instance helpers here, including the ones that create launcher locks.
    try:
        if path.name in ('', '..') or path.is_symlink():
            raise ValueError
        data = path.parent.resolve(strict=True) / path.name
        parent = maintenance_directory(data)
        try:
            record = maintenance_record(data, parent)
            phase, operation = record['phase'], record['operation_id']
            if phase == 'ready' and not phase_only:
                try:
                    fcntl.flock(parent, fcntl.LOCK_SH | fcntl.LOCK_NB)
                    record = maintenance_record(data, parent)
                    phase, operation = record['phase'], record['operation_id']
                    if phase == 'ready':
                        if read_private(data/'.maintenance-id') != record['instance_id'].encode('ascii'):
                            raise ValueError
                        report = runtime_report(data, record)
                        print(json.dumps(dict(phase=phase, operation_id=operation, **report)))
                        return int(bool(report['reasons']))
                except BlockingIOError:
                    print(json.dumps(dict(phase=phase, operation_id=operation, reasons=['maintenance_lock'])))
                    return 1
        finally:
            os.close(parent)
    except FileNotFoundError:
        phase, operation = 'missing', None
    except (OSError, RuntimeError, ValueError, TypeError, KeyError, OverflowError):
        phase, operation = 'invalid', None
    print(json.dumps({'phase': phase, 'operation_id': operation}))
    return 0 if phase == 'ready' else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    if sys.argv[1:2] and sys.argv[1] in ('backup', 'verify-backup', 'restore', 'restore-review', 'restore-release', 'maintenance-resume'):
        parser.add_argument('action')
        parser.add_argument('--cli', type=Path, required=True)
        parser.add_argument('--data-dir', type=Path, required=True)
        parser.set_defaults(output=None, operation=None)
        if sys.argv[1] == 'verify-backup':
            parser.add_argument('archive', type=Path)
            parser.add_argument('--sha256', required=True)
        elif sys.argv[1] == 'restore-release':
            parser.add_argument('--operation', required=True)
            parser.add_argument('--review-sha256', required=True)
        elif sys.argv[1] == 'restore-review':
            parser.add_argument('--operation', required=True)
            group = parser.add_mutually_exclusive_group(required=True)
            group.add_argument('--decisions', type=Path)
            group.add_argument('--list', action='store_true')
        elif sys.argv[1] == 'restore':
            parser.add_argument('--archive', type=Path, required=True)
            parser.add_argument('--sha256', required=True)
        elif sys.argv[1] == 'backup':
            parser.add_argument('--output', type=Path, required=True)
        else:
            parser.add_argument('--operation', required=True)
        if sys.platform != 'linux':
            raise LaunchError('此入口用于 Linux 企业服务')
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import enterprise_backup
        return enterprise_backup.run(sys.modules[__name__], parser.parse_args())
    parser.add_argument('action', choices=('systemd-name', 'systemd-unit', 'foreground', 'wait-ready', 'check-init', 'start', 'stop', 'restart', 'status', 'certificate', 'diagnose'))
    parser.add_argument('--data-dir', type=Path, required=True)
    parser.add_argument('--phase-only', action='store_true')
    parser.add_argument('--cli', type=Path)
    parser.add_argument('--address', default='')
    parser.add_argument('--port', type=int, default=8367)
    args = parser.parse_args()
    if sys.platform != 'linux':
        raise LaunchError('此入口用于 Linux 企业服务')
    if args.action == 'check-init':
        data = args.data_dir
        pending = data.parent / f'.{data.name}.maintenance' / 'initializing.json'
        fresh = not (data / 'control.sqlite').exists() or pending.is_file()
        check_component(data, initializing=fresh)
        return 0
    if args.action == 'diagnose':
        return diagnose(args.data_dir, args.phase_only)
    if args.cli is None:
        parser.error('--cli is required for service actions')
    if not 1 <= args.port <= 65535:
        raise LaunchError('企业端口必须在 1 到 65535 之间')
    try:
        data = args.data_dir.parent.resolve() / args.data_dir.name
        if data.name in ('', '..') or data.is_symlink():
            raise ValueError
        maintenance = data.parent / f'.{data.name}.maintenance'
        if args.action in ('start', 'restart') and not (maintenance / 'state.json').exists():
            if (maintenance / 'initializing.json').is_file():
                raise LaunchError('初始化中断。请核对原数据目录和 Docling 组件，使用原账号、口令和租户参数重新执行 ./app.sh init 续办。')
            if not maintenance.exists() and (not data.exists() or (data.is_dir() and not any(data.iterdir()))):
                check_component(data, initializing=True)
                raise LaunchError('企业实例未初始化。请先执行 ./app.sh init --login admin --tenant 组织知识库，再执行 ./app.sh start。')
        parent = maintenance_directory(data)
    except (OSError, ValueError, RuntimeError):
        raise LaunchError('维护目录不可用，请运行 ./app.sh diagnose') from None
    try:
        try:
            fcntl.flock(parent, fcntl.LOCK_SH | fcntl.LOCK_NB)
            record = maintenance_record(data, parent)
            if record['phase'] != 'ready':
                raise LaunchError('企业实例尚未放行，请运行 ./app.sh diagnose')
            if read_private(data/'.maintenance-id') != record['instance_id'].encode('ascii'):
                raise ValueError
        except BlockingIOError:
            raise LaunchError('企业实例正在维护中，请稍后重试') from None
        except (OSError, RuntimeError, ValueError, TypeError, KeyError, OverflowError):
            raise LaunchError('维护状态或实例身份无效，请运行 ./app.sh diagnose') from None
        if args.action == 'systemd-name':
            print(unit_name(data))
            return 0
        if args.action == 'systemd-unit':
            render_unit(args, data)
            return 0
        if args.action == 'wait-ready':
            await_unit(data)
            return 0
        if args.action in ('start', 'stop', 'restart') and unit_installed(data):
            if args.action != 'stop':
                check_session_ttl()
                check_tls_connection_limit()
                check_component(data)
            state_path = data/'.launcher/service.json'
            current = active(state_path, data)
            if current and not current.get('systemd'):
                raise LaunchError('普通启动器仍在运行，请先移除单元并停止原服务')
            systemctl(data, args.action)
            if args.action == 'stop':
                confirm_stopped(parent, data)
                print('企业服务已停止。')
            else:
                current = active(state_path, data)
                if not current or not current.get('systemd'):
                    raise LaunchError('无法核实 systemd 主进程')
                print('企业知识库：' + current['origin'])
            return 0
        return manage(args, data, parent)
    finally:
        os.close(parent)


def manage(args, data, parent):
    if not (data/'enterprise-instance.json').is_file() or not (data/'control.sqlite').is_file():
        raise LaunchError('企业实例文件不完整。请核对原数据目录，运行 ./app.sh diagnose，勿重复初始化。')
    directory = data/'.launcher'
    private_directory(directory)
    with (directory/'launcher.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        state_path = directory/'service.json'
        if args.action in ('start', 'restart', 'foreground'):
            check_session_ttl()
            check_tls_connection_limit()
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
            start(state_path, data, cli, address, args.port, foreground=args.action == "foreground")
        elif args.action == 'stop':
            stop(state_path, data, parent=parent)
        elif args.action == 'status':
            state = active(state_path, data)
            if not state:
                if unit_busy(data):
                    raise LaunchError('systemd 正在启动、停止或等待重启，请先执行 ./app.sh stop')
                confirm_stopped(parent, data)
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
        sys.exit({'foreground': 78, 'status': 2}.get(sys.argv[1], 1))
