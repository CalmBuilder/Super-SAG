"""Linux maintenance interlock. Pass an unmodified pre-maintenance CLI for adoption tests."""
import argparse
import pty
import select
import termios
import fcntl
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
import sys
import subprocess
import tempfile
import time
import uuid
from contextlib import contextmanager


ROOT = Path(__file__).resolve().parents[1]


def fingerprint(data):
    return {str(p.relative_to(data)): (p.stat().st_mtime_ns, hashlib.sha256(p.read_bytes()).digest())
            for p in data.rglob('*') if p.is_file()}


@contextmanager
def locked(directory, mode):
    fd = os.open(directory, os.O_DIRECTORY | os.O_RDONLY)
    try:
        fcntl.flock(fd, mode | fcntl.LOCK_NB)
        yield
    finally:
        os.close(fd)


def exercise(root, binary, legacy):
    data = root/'data'
    directory = root/'.data.maintenance'
    state = directory/'state.json'
    app = root/'app.sh'
    shutil.copy2(ROOT/'app.sh', app)
    (root/'scripts').mkdir()
    shutil.copy2(ROOT/'scripts/enterprise-launcher.py', root/'scripts')
    (root/'src-tauri/bin/development').mkdir(parents=True)
    (root/'src-tauri/bin/development/sag').symlink_to(binary)
    password = secrets.token_urlsafe(24)
    env = dict(os.environ, SAG_ENTERPRISE_DATA_DIR=str(data), XDG_CONFIG_HOME=str(root/'config'),
               APPDATA=str(root/'config'), SAG_ENTERPRISE_LAN_IP='127.0.0.1')
    for name in ('SAG_ENTERPRISE_DOCLING_BUNDLE', 'SAG_ENTERPRISE_REQUIRE_DOCLING'):
        env.pop(name, None)

    def run(*args, ok=True, extra=None):
        result = subprocess.run(args, text=True, capture_output=True, input=password+'\n',
                                timeout=15, env={**env, **(extra or {})})
        assert password not in result.stdout+result.stderr
        assert (result.returncode == 0 if ok else result.returncode > 0), (args, result.stderr)
        return result.stdout if ok else result.stderr

    def cli(*args, program=binary, **kwargs):
        return run(program, 'enterprise', '--data-dir', data, *args, **kwargs)

    init = ['init', '--login', 'owner', '--tenant', '合成租户', '--password-stdin']
    add = ['add-user', '--login', 'guest', '--password-stdin']
    # A failed component activation must not release a partially initialized instance.
    cli(*init, ok=False, extra={'SAG_ENTERPRISE_DOCLING_BUNDLE': str(root/'absent')})
    assert not state.exists() and (directory/'initializing.json').is_file()
    cli(*add, ok=False)
    tenant = cli(*init).split()[-1]
    ready = json.loads(state.read_text())
    assert ready['instance_id'] == (data/'.maintenance-id').read_text()
    assert state.stat().st_mode & 0o777 == 0o600 and directory.stat().st_mode & 0o777 == 0o700
    assert json.loads(run(app, 'diagnose', '--phase-only')) == dict(phase='ready', operation_id=ready['operation_id'])
    assert cli(*init).split()[-1] == tenant and ready == json.loads(state.read_text())
    before = fingerprint(data)
    with locked(directory, fcntl.LOCK_EX):
        for command in [add, init, ['serve'], ['maintenance-adopt', '--tenant-id', tenant]]:
            assert '维护' in cli(*command, ok=False)
        for action in ('start', 'restart', 'status', 'certificate'):
            assert '维护' in run(app, action, ok=False)
        assert json.loads(run(app, 'diagnose', '--phase-only'))['phase'] == 'ready'
    assert fingerprint(data) == before and not (data/'.launcher').exists()
    print('PASS initialization, resume, identity and exclusive conflict before writes')

    for changes in [dict(phase=p) for p in ('backing_up','isolated','staging','reviewed','unknown')] + [
            dict(data_dir='/other'), dict(instance_id=str(uuid.uuid4())), dict(version=2)]:
        if changes.get('phase') in ('staging', 'isolated', 'reviewed'):
            changes['source_sha256'] = 'b' * 64
        if changes.get('phase') == 'staging':
            changes['staging_dir'] = str(root / ('.data.staging-' + ready['operation_id']))
        state.write_text(json.dumps({**ready, **changes}))
        if 'phase' in changes and changes['phase'] != 'unknown':
            result = subprocess.run([app, 'diagnose'], env=env, capture_output=True, timeout=5)
            assert result.returncode == 1 and json.loads(result.stdout)['phase'] == changes['phase']
        cli(*add, ok=False)
        cli('serve', ok=False)
        cli(*init, ok=False)
        run(app, 'restart', ok=False)
        assert fingerprint(data) == before and not (data/'.launcher').exists()
    state.write_text('{')
    cli(*add, ok=False)
    state.unlink()
    cli(*add, ok=False)
    cli(*init, ok=False)
    run(app, 'maintenance-adopt', '--tenant-id', tenant, ok=False)
    assert not state.exists() and fingerprint(data) == before
    state.write_text(json.dumps(ready))
    state.chmod(0o600)
    link = root/'alias'
    link.symlink_to(data)
    run(binary, 'enterprise', '--data-dir', link, *add, ok=False)
    assert fingerprint(data) == before
    print('PASS blocked stages, damaged or missing records, path and identity mismatch')

    with socket.socket() as sock:
        sock.bind(('127.0.0.1',0))
        port = sock.getsockname()[1]
    process = subprocess.Popen([binary, 'enterprise', '--data-dir', data, 'serve', '--port', str(port)],
                               env=env, stdout=subprocess.DEVNULL)
    try:
        for _ in range(100):
            assert process.poll() is None
            try:
                socket.create_connection(('127.0.0.1',port), timeout=1).close()
                break
            except OSError:
                time.sleep(.05)
        else:
            raise AssertionError('service unavailable')
        with locked(directory, fcntl.LOCK_SH):
            cli(*add)
        try:
            with locked(directory, fcntl.LOCK_EX):
                raise AssertionError('exclusive maintenance entered while service was live')
        except BlockingIOError:
            pass
        assert '维护' in cli(*init, ok=False)
    finally:
        process.kill()
        process.wait(timeout=10)
    with locked(directory, fcntl.LOCK_EX):
        pass
    print('PASS live service, concurrent CLI, forced exit and lock release')

    if legacy:
        data = root/'legacy'
        env['SAG_ENTERPRISE_DATA_DIR'] = str(data)
        tenant = cli(*init, '--system-admin', program=legacy).split()[-1]
        original = (data/'control.sqlite').read_bytes()
        cli(*add, ok=False)
        cli(*init, ok=False)
        adopt = [app, 'maintenance-adopt', '--tenant-id']
        run(*adopt, str(uuid.uuid4()), ok=False)
        with (data/'cli-instance.lock').open('w') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            run(*adopt, tenant, ok=False)
        assert not (data/'.maintenance-id').exists()
        run(*adopt, tenant)
        # Simulate an interruption after the identity was synced but before publication.
        maintenance = root/'.legacy.maintenance'
        registered = (maintenance/'state.json').read_bytes()
        (maintenance/'state.json').rename(maintenance/'adopting.json')
        cli(*add, ok=False)
        cli(*init, ok=False)
        run(*adopt, str(uuid.uuid4()), ok=False)
        run(*adopt, tenant)
        assert (maintenance/'state.json').read_bytes() == registered
        assert original == (data/'control.sqlite').read_bytes()
        run(*adopt, tenant, ok=False)
        assert json.loads(run(app,'diagnose', '--phase-only'))['phase']=='ready'
        offline = [sys.executable, '-I', '-B', ROOT/'scripts/enterprise-launcher.py']
        options = ['--data-dir', data, '--cli', binary]
        archive = root/'legacy.tar'
        digest = json.loads(run(*offline, 'backup', '--output', archive, *options))['sha256']
        run(*offline, 'verify-backup', archive, '--sha256', digest, *options)
        assert original == (data/'control.sqlite').read_bytes()
        print('PASS adopted legacy backup before first business open')
        assert 'migrate' in cli(*add,ok=False)
        run(app,'migrate')
        cli(*add)
        data.rename(root/'legacy-after-add')
        restore_args = [*offline, 'restore', '--archive', archive, '--sha256', digest, *options]
        with locked(maintenance, fcntl.LOCK_SH):
            assert '正在使用' in run(*restore_args, ok=False)
            assert not data.exists()
            assert json.loads(run(app,'diagnose', '--phase-only'))['phase']=='ready'
        restored = json.loads(run(*restore_args))
        assert restored['phase'] == 'isolated'
        assert original == (data/'control.sqlite').read_bytes()
        assert '维护' in cli(*add, ok=False)
        assert original == (data/'control.sqlite').read_bytes()
        print('PASS adopted legacy restore, unchanged control DB, CLI blocked in isolation')
        # Real controlling terminal, no stdin/password arguments, no echo.
        review = [*offline, 'restore-review','--operation',restored['operation_id']]
        items = json.loads(run(*review,'--list',*options))['items']
        choices = [dict(type=row['type'],id=row['id'],evidence='case-19',owner='operator',at=int(time.time()),
                        decision='replace' if row['type']=='password' else 'retain') for row in items]
        decisions = root/'legacy-review.json'
        decisions.write_text(json.dumps(choices))
        command = [*review,'--decisions', decisions,*options]
        def terminal(first, second, success):
            pid, fd = pty.fork()
            if not pid:
                os.execve(sys.executable, command, env)
            output = b''
            replies = [first,second]
            try:
                for prompt in ('本人输入新口令：','再次输入：'):
                    while prompt.encode() not in output:
                        assert select.select([fd],[],[],20)[0]
                        output += os.read(fd,4096)
                    assert not termios.tcgetattr(fd)[3] & termios.ECHO
                    os.write(fd,replies.pop(0).encode()+b'\n')
                while select.select([fd],[],[],20)[0]:
                    try:
                        chunk = os.read(fd,4096)
                    except OSError:
                        break
                    if not chunk:
                        break
                    output += chunk
            finally:
                os.close(fd)
                status = os.waitpid(pid,0)[1]
            assert (status==0)==success
            assert all(value.encode() not in output for value in (first,second))
        new = secrets.token_urlsafe(24)
        terminal(password,password,False)
        terminal(new,password,False)
        assert original == (data/'control.sqlite').read_bytes()
        terminal(new,new,True)
        checked=json.loads(run(*command))
        assert checked['phase']=='reviewed'
        assert 'TLS' in run(*offline,'restore-release','--operation',restored['operation_id'],
                            '--review-sha256',checked['review_sha256'],*options,ok=False)
        assert json.loads((maintenance/'state.json').read_text())['phase']=='isolated'
        print('PASS missing TLS remains isolated')
        assert '维护' in cli(*add, ok=False)
        print('PASS C2 legacy sole administrator, no echo, old and mismatched passwords rejected, replay without resetting')
        print('PASS legacy offline adoption, tenant verification, unchanged control DB and no re-adoption')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--legacy', type=Path)
    opts = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='sag-maintenance-') as tmp:
        exercise(Path(tmp), opts.binary.resolve(strict=True), opts.legacy and opts.legacy.resolve(strict=True))
