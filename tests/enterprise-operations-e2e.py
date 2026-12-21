"""P1-3. Disposable Linux instance, optionally a unique runtime user unit."""
import argparse
import contextlib
import fcntl
import http.client
import importlib.util
import json
import os
from pathlib import Path
import secrets
import socket
import ssl
import subprocess
import tempfile
import time

spec = importlib.util.spec_from_file_location('rollback', Path(__file__).with_name('enterprise-rollback-e2e.py'))
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


def until(test, timeout=15):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if test():
            return
        time.sleep(.15)
    raise AssertionError('condition timed out')


def exercise(root, binary, supervised, low_root=None):
    data = (low_root or root)/'data'
    app = root/'test bundle'
    fixture.deployment(app, binary, 'p13')
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    env = dict(os.environ, SAG_ENTERPRISE_DATA_DIR=str(data), SAG_ENTERPRISE_LAN_IP='127.0.0.1',
               SAG_ENTERPRISE_PORT=str(port), SAG_ENTERPRISE_TLS_CONNECTION_LIMIT='3')
    password = secrets.token_urlsafe(24)

    def run(*args, ok=True):
        r = subprocess.run([app/'app.sh', *args], env=env, capture_output=True, text=True,
                           input=password+'\n' if args[0]=='init' else '', timeout=160)
        assert (r.returncode == 0) == ok, (args,r.returncode,r.stdout[:512],r.stderr[:400])
        return r.stdout if ok or args[0]=='diagnose' else r.stderr

    tid = run('init','--login','owner','--tenant','test','--password-stdin').split()[-1]
    name = run('systemd-name').strip()
    unit = Path(os.environ.get('XDG_RUNTIME_DIR','/run/user/'+str(os.getuid())))/'systemd/user'/name
    state = data/'.launcher/service.json'
    log = data/'.launcher/enterprise.log'
    def system(*args):
        return subprocess.run(['systemctl','--user',*args],check=True,capture_output=True,
                              timeout=60,text=True).stdout.strip()
    def pid():
        return json.loads(state.read_text())['pid']
    def diag(reason=None):
        text = run('diagnose',ok=reason is None)
        assert password not in text and str(data) not in text
        value = json.loads(text)
        if reason:
            assert reason in value['reasons'],value
        return value

    diag('running')
    if supervised:
        unit.parent.mkdir(parents=True,exist_ok=True)
        with unit.open('x') as f:
            f.write(run('systemd-unit'))
    try:
        if supervised:
            system('daemon-reload')
        run('start')
        if low_root:
            value = diag('disk')
            print('PASS low disk', value['free_bytes'], value['total_bytes'])
            run('status')
            assert '停服' in run('build',ok=False)
            run('backup','--output',root/'busy.tar',ok=False)
            return
        cert = ssl.create_default_context(cafile=str(data/'tls/enterprise-ca.crt'))
        def probe(host):
            with contextlib.closing(http.client.HTTPSConnection('127.0.0.1',port,context=cert,timeout=3)) as c:
                c.request('GET','/enterprise/health',headers={'Host':host})
                resp=c.getresponse()
                return resp.status,json.loads(resp.read())
        host = f'127.0.0.1:{port}'
        assert probe(host) == (200,{'status':'ok'})
        assert probe('other.invalid')[0] == 403
        assert tid in diag()['tenants']
        print('PASS',supervised,'health, Host, lock, tenant and diagnostics')
        for n in range(6):
            with log.open('ab') as output:
                output.truncate(50*1024*1024)
            until(lambda: log.exists() and log.stat().st_size < 1024 and '重开日志' in log.read_text())
        assert len(list(log.parent.glob('enterprise.log.*'))) == 5
        assert all(os.stat(f'/proc/{pid()}/fd/{fd}').st_ino == log.stat().st_ino for fd in (1,2))
        print('PASS rotation x6, five archives, reopened stdout and stderr')
        with contextlib.ExitStack() as stack:
            for _ in range(3):
                stack.enter_context(socket.create_connection(('127.0.0.1',port),timeout=2))
            time.sleep(.2)
            assert diag('capacity')['checks']['running']
            run('status')
            assert '停服' in run('build',ok=False)
            run('backup','--output',root/'busy.tar',ok=False)
        time.sleep(.4)
        diag()
        data.chmod(0o500)
        try:
            diag('writable')
        finally:
            data.chmod(0o700)
        tenant_dir = data/'tenants'/tid
        previous = tenant_dir.stat().st_mode & 0o777
        tenant_dir.chmod(0o500)
        try:
            assert not diag('writable')['tenants'][tid]['writable']
            run('status')
        finally:
            tenant_dir.chmod(previous)
        assert diag()['tenants'][tid]['writable']
        print('PASS tenant directory write loss and recovery')
        component=data/'docling/active.json'
        component.rename(root/'active')
        try:
            diag('docling')
        finally:
            (root/'active').rename(component)
        diag()
        print('PASS saturation distinguished from exit, build/backup refused, permission and component recovery')
        if supervised:
            def main_pid():
                return int(system('show','-p','MainPID','--value',name))
            assert main_pid() == pid()
            for i in range(3):
                old=pid()
                t=time.monotonic()
                system('kill','--kill-whom=main','-s','SIGKILL',name)
                until(lambda: main_pid()!=old)
                assert 'systemd' in run('backup','--output',root/'pending.tar',ok=False)
                if i<2:
                    until(lambda: main_pid()>0 and pid()!=old and main_pid()==pid())
                    assert time.monotonic()-t>=4.8
                    until(lambda: system('show','-p','ActiveState','--value',name)=='active')
                    diag()
            time.sleep(6)
            assert main_pid()==0 and system('show','-p','ActiveState','--value',name)=='failed'
            assert system('show','-p','NRestarts','--value',name)=='3'
            assert pid()==old
            system('reset-failed',name)
            run('start')
            print('PASS systemd foreground PID, 5s retry, pending backup refused, 3 starts/60s')
        run('stop')
        if supervised:
            time.sleep(6)
            assert main_pid()==0
            with fixture.stop_writes(root/'.data.maintenance'):
                diag('maintenance_lock')
                with contextlib.suppress(subprocess.CalledProcessError):
                    system('start',name)
                time.sleep(6)
                assert main_pid()==0 and system('show','-p','NRestarts','--value',name)=='0'
            print('PASS intentional stop and exclusive maintenance did not restart')
        run('status',ok=False)
        diag('running')
    finally:
        if supervised:
            with contextlib.suppress(subprocess.CalledProcessError):
                system('stop',name)
            with contextlib.suppress(subprocess.CalledProcessError):
                system('reset-failed',name)
            unit.unlink()
            system('daemon-reload')
        else:
            subprocess.run([app/'app.sh','stop'],env=env,capture_output=True,timeout=45)


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary',type=Path,required=True)
    parser.add_argument('--systemd',action='store_true')
    parser.add_argument('--low-disk-root',type=Path,help='existing low-space filesystem for test data only')
    args=parser.parse_args()
    with contextlib.ExitStack() as stack:
        tmp = stack.enter_context(tempfile.TemporaryDirectory())
        low = args.low_disk_root and Path(stack.enter_context(tempfile.TemporaryDirectory(dir=args.low_disk_root)))
        exercise(Path(tmp),args.binary.resolve(strict=True),args.systemd,low)
