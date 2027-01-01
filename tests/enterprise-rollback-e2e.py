"""P0-4 rollback drills on disposable Linux fixtures. Never accepts a live data path."""

import argparse
from contextlib import closing, contextmanager
import fcntl
import hashlib
import http.cookiejar
import json
import os
from pathlib import Path
import platform
import secrets
import shutil
import socket
import sqlite3
import ssl
import subprocess
import tempfile
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from uuid import uuid4

from enterprise_test_component import synthetic_component

ROOT = Path(__file__).resolve().parents[1]


def sha(data):
    return hashlib.sha256(data).hexdigest()


def tree(directory):
    return {str(p.relative_to(directory)): sha(p.read_bytes()) for p in directory.rglob('*') if p.is_file()}


def deployment(path, binary, version):
    (path / 'scripts').mkdir(parents=True)
    (path / 'src-tauri/bin').mkdir(parents=True)
    for name in (
        'app.sh',
        'scripts/enterprise-launcher.py',
        'scripts/enterprise_backup.py',
        'scripts/enterprise_review.py',
    ):
        shutil.copy2(ROOT / name, path / name)
    shutil.copy2(binary, path / 'src-tauri/bin/sag')
    component = synthetic_component(path)
    with binary.open('rb') as f:
        cli_digest = hashlib.file_digest(f, 'sha256').hexdigest()
    info = dict(
        enterprise_version=version,
        platform='linux-' + platform.machine(),
        cli_sha256=cli_digest,
        docling_manifest_sha256=sha((component / 'manifest.json').read_bytes()),
    )
    (path / 'bundle-info.json').write_text(json.dumps(info))
    return info


@contextmanager
def stop_writes(maintenance):
    fd = os.open(maintenance, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield
    finally:
        os.close(fd)


@contextmanager
def offline(path):
    with tempfile.TemporaryDirectory(prefix='rollback-read-') as tmp:
        copy = Path(tmp) / path.name
        for suffix in ('', '-wal', '-journal'):
            src = Path(str(path) + suffix)
            if src.exists():
                shutil.copyfile(src, Path(str(copy) + suffix))
        with closing(sqlite3.connect(copy.as_uri() + '?mode=ro', uri=True)) as db:
            db.execute('PRAGMA query_only=ON')
            assert db.execute('PRAGMA integrity_check').fetchone() == ('ok',)
            yield db


def records(data, tenant):
    # Read the stopped tenant index without creating WAL sidecars.
    index = data / 'tenants' / tenant / 'sag.sqlite'
    with offline(index) as db:
        result = {}
        for fid, name, rev, path, digest in db.execute(
            "SELECT id,name,revision,path,sha256 FROM managed_files WHERE state='active'"
        ):
            relative = Path(path).relative_to(data)
            assert sha((data / relative).read_bytes()) == digest
            result[fid] = dict(name=name, revision=rev, path=str(relative), sha256=digest)
        return result


def exercise(root, stable, candidate, legacy, writes, fault=None):
    root.mkdir(mode=0o700)
    data = root / 'instance'
    maintenance = root / '.instance.maintenance'
    archive = root / 'pre-upgrade.tar'
    control = data / 'control.sqlite'
    password = secrets.token_urlsafe(24)
    with socket.socket() as probe:
        probe.bind(('127.0.0.1', 0))
        port = probe.getsockname()[1]
    origin = f'https://127.0.0.1:{port}'
    env = dict(
        os.environ,
        SAG_ENTERPRISE_DATA_DIR=str(data),
        SAG_ENTERPRISE_LAN_IP='127.0.0.1',
        SAG_ENTERPRISE_PORT=str(port),
        APPDATA=str(root / 'config'),
        XDG_CONFIG_HOME=str(root / 'config'),
    )
    env.pop('SAG_ENTERPRISE_DOCLING_BUNDLE', None)

    def invoke(*args, ok=True, extra=None):
        p = subprocess.run(
            args,
            env={**env, **(extra or {})},
            cwd=root,
            text=True,
            input=password + '\n',
            capture_output=True,
            timeout=140,
        )
        assert password not in p.stdout + p.stderr and 'Traceback' not in p.stderr
        assert p.returncode == 0 if ok else p.returncode > 0, (str(args[1]), p.stderr[-240:])
        return p.stdout

    def app(*args, ok=True, package=stable):
        return invoke(package / 'app.sh', *args, ok=ok)

    @contextmanager
    def serving(package):
        app('start', package=package)
        try:
            yield
        except Exception:
            print('Service state file present:', (data / '.launcher/service.json').exists(), file=sys.stderr)
            for line in (data / '.launcher/enterprise.log').read_text().splitlines()[-25:]:
                if password not in line and ('panic' in line or 'src/' in line or 'error' in line.lower()):
                    print(line, file=sys.stderr)
            raise
        finally:
            app('stop', package=package)

    def client(login='owner'):
        opener = urllib.request.build_opener(
            urllib.request.ProxyHandler({}),
            urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()),
            urllib.request.HTTPSHandler(
                context=ssl.create_default_context(cafile=str(data / 'tls/enterprise-ca.crt'))
            ),
        )
        headers = {'Origin': origin}

        def request(route, body=None):
            h = headers.copy()
            if body is not None and not isinstance(body, bytes):
                body = json.dumps(body).encode()
                h['Content-Type'] = 'application/json'
            with opener.open(
                urllib.request.Request(origin + '/enterprise/' + route, data=body, headers=h), timeout=30
            ) as response:
                return response.read() if route.startswith('file/download?') else json.load(response)

        state = request('login', dict(login=login, password=password))
        if login == 'owner':
            state = request('switch', dict(tenant_id=tenant, scope_version=state['scope_version']))
            headers.update({'X-Sag-Tenant': tenant, 'X-Sag-Scope': str(state['scope_version'])})
        return request

    def upload(request, name, content, previous=None):
        target = dict(folder_id=folder, name=name, operation_id=str(uuid4()))
        if previous:
            target['replace'] = dict(file_id=previous['id'], revision=previous['revision'])
        item = request('upload?' + urllib.parse.urlencode(dict(target=json.dumps(target))), content)
        deadline = time.monotonic() + 60
        while not any(r['id'] == item['id'] and r['indexed'] for r in request('workspace')['files']):
            assert time.monotonic() < deadline
            time.sleep(0.2)
        assert request('file/download?file_id=' + item['id']) == content
        return item

    if legacy:
        # The pre-maintenance CLI is used only on a new private directory, before adoption.
        tenant = invoke(
            legacy,
            'enterprise',
            '--data-dir',
            data,
            'init',
            '--login',
            'owner',
            '--tenant',
            'alpha',
            '--system-admin',
            '--password-stdin',
            extra={'SAG_ENTERPRISE_DOCLING_BUNDLE': str(stable / 'enterprise-components/docling')},
        ).split()[-1]
        assert not maintenance.exists()
        old = sha(control.read_bytes())
        app('maintenance-adopt', '--tenant-id', tenant)
        assert sha(control.read_bytes()) == old
    else:
        tenant = app('init', '--login', 'owner', '--tenant', 'alpha', '--system-admin', '--password-stdin').split()[-1]
    guest = app('enterprise', '--data-dir', data, 'add-user', '--login', 'guest', '--password-stdin').split()[
        -1
    ]
    with offline(control) as db:
        source_version, = db.execute('PRAGMA user_version').fetchone()
        assert source_version == 1 if legacy else source_version in (2, 3, 4, 5, 6, 7, 8)
    first = b'RollbackOriginal718\n'
    revised = b'RollbackRevised719\n'
    added = b'RollbackAddition720\n'
    with serving(stable):
        owner = client()
        client('guest')
        folder = owner('folder/create', dict(name='archive', parent_id=None, operation_id=str(uuid4())))[
            'folder_id'
        ]
        prior = upload(owner, 'original.md', first)
        if source_version >= 4:
            owner('download-policy', dict(owner('download-policy'), restrict_original_downloads=True))
        if source_version >= 2:
            invitation = owner('invite', dict(login='guest'))['member_id']
    baseline = records(data, tenant)
    ca = sha((data / 'tls/enterprise-ca.crt').read_bytes())
    snapshot = json.loads(app('backup', '--output', archive))
    args = ('--archive', archive, '--sha256', snapshot['sha256'])
    assert json.loads(app('verify-backup', *args[1:])) == snapshot
    def preserved():
        with offline(control) as db:
            # Compare every pre-existing column. The v4 column is checked separately.
            return {name: sorted(db.execute('SELECT id,name,state,acl_version FROM tenants'
                                            if name == 'tenants' and source_version<4 else 'SELECT * FROM ' + name))
                    for name in ('tenants', 'tenant_members', 'folders', 'folder_permissions',
                                 'enterprise_online_jobs', 'audit_logs')}

    # Ordinary commands must not upgrade data. Even a process exit immediately
    # before COMMIT must leave the stopped installation reusable.
    if source_version >= 2:
        with offline(control) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (source_version,)
            assert db.execute("SELECT state FROM tenant_members WHERE id=?", (invitation,)).fetchone() == ('invited',)
            before = list(db.iterdump())
        original = preserved()
        index = tree(data / 'tenants' / tenant)
        app('enterprise', '--data-dir', data, 'add-user', '--login', 'not-created',
            '--password-stdin', package=candidate, ok=False)
        if fault:
            crash = subprocess.run(
                [fault, 'enterprise', '--data-dir', data, 'migrate'],
                env=dict(env, SAG_TEST_C3_EXIT_BEFORE_COMMIT='1'), timeout=45, capture_output=True
            )
            assert crash.returncode == 86
        with offline(control) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (source_version,)
            assert list(db.iterdump()) == before
    assert '迁移至版本 9' in app('migrate', package=candidate)
    assert '无需迁移' in app('migrate', package=candidate)
    if source_version >= 2:
        assert preserved() == original and records(data, tenant) == baseline
        assert tree(data / 'tenants' / tenant) == index
        with offline(control) as db:
            assert db.execute('SELECT DISTINCT restrict_original_downloads FROM tenants').fetchall() == [(int(source_version >= 4),)]
            for table in ('organizations', 'organization_tenant_members', 'organization_join_requests'):
                assert not db.execute('SELECT 1 FROM ' + table).fetchone()
        with serving(candidate):
            upgraded = client()
            assert upgraded('file/download?file_id=' + prior['id']) == first
            assert prior['id'] in json.dumps(upgraded('search', dict(mode='quick', query='RollbackOriginal718'))['hits'])
        print(f'PASS v{source_version} to v9: invite, membership, ACL, audit, index, files, new tables, retry, search, download; exit hook:', bool(fault))
    with offline(control) as db:
        assert db.execute('PRAGMA user_version').fetchone() == (9,)
        for table in ('folder_shares','folder_share_scope','folder_share_operations'):
            assert db.execute('SELECT count(*) FROM '+table).fetchone()==(0,)
    if writes:
        with serving(candidate):
            upgraded = client()
            changed = upload(upgraded, 'original.md', revised, prior)
            assert changed['id'] == prior['id'] and changed['revision'] == prior['revision'] + 1
            extra = upload(upgraded, 'addition.md', added)
            review = upgraded('platform/user/handover?user_id=' + guest)
            upgraded('platform/user/state', dict(login='guest', enabled=False, session_version=review['session_version']))

    # An older binary must refuse to serve a v9 database.
    app('start', package=stable, ok=False)
    assert '企业控制库版本不兼容' in (data / '.launcher/enterprise.log').read_text()
    app('status', package=candidate, ok=False)
    with socket.socket() as probe:
        probe.bind(('127.0.0.1', port))
    app('restore', *args, ok=False)
    failed = root / 'failed'
    with stop_writes(maintenance):
        with offline(control) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (9,)
        observed = records(data, tenant)
        frozen = tree(data)
        audit = tree(maintenance)
        shutil.copytree(maintenance, root / 'failed-maintenance')
        assert tree(root / 'failed-maintenance') == audit
        data.rename(failed)
    assert tree(failed) == frozen
    app('restore', *args, package=candidate, ok=False)
    assert not data.exists()
    changes = []
    for fid in sorted(baseline.keys() | observed.keys()):
        if baseline.get(fid) == observed.get(fid):
            continue
        changes.append(dict(file_id=fid, before=baseline.get(fid), after=observed.get(fid)))
    if writes:
        assert len(changes) == 2 and {r['file_id'] for r in changes} == {extra['id'], prior['id']}
        with offline(failed / 'control.sqlite') as db:
            assert db.execute('SELECT enabled FROM users WHERE id=?', (guest,)).fetchone() == (0,)
    else:
        assert not changes
    # Synthetic reconciliation: independently known writes must all be accounted for.
    expected = (
        {prior['id']: ('original.md', 2, sha(revised)), extra['id']: ('addition.md', 1, sha(added))}
        if writes
        else {}
    )

    def reconciled(approved):
        return {
            r['file_id']: (r['after']['name'], r['after']['revision'], r['after']['sha256']) for r in changes
        } == approved

    assert reconciled({}) == (not writes)
    if writes:
        assert not reconciled({prior['id']: expected[prior['id']]})
        assert not reconciled(dict(expected, **{extra['id']: ('addition.md', 1, sha(first))}))
    assert reconciled(expected)
    for change in changes:
        source = failed / change['after']['path']
        assert sha(source.read_bytes()) == expected[change['file_id']][2]
    (root / 'reconcile.json').write_text(json.dumps(changes))
    isolated = json.loads(app('restore', *args))
    assert isolated['phase'] == 'isolated' and records(data, tenant) == baseline
    app('start', ok=False)
    operation = isolated['operation_id']
    review = ('restore-review', '--operation', operation)
    items = json.loads(app(*review, '--list'))['items']
    decisions = root / 'decisions.json'
    choices = [
        dict(
            type=i['type'],
            id=i['id'],
            decision='isolate' if writes and i['id'] == guest else 'retain',
            owner='fixture-owner',
            evidence='rollback-drill',
            at=int(time.time()),
        )
        for i in items
    ]
    decisions.write_text(json.dumps(choices))
    reviewed = json.loads(app(*review, '--decisions', decisions))
    assert reviewed['phase'] == 'reviewed'
    app('start', ok=False)
    released = json.loads(
        app('restore-release', '--operation', operation, '--review-sha256', reviewed['review_sha256'])
    )
    assert released['phase'] == 'ready'
    app('status', ok=False)
    with serving(stable):
        owner = client()
        assert owner('file/download?file_id=' + prior['id']) == first
        if writes:
            try:
                client('guest')
                raise AssertionError('post-backup freeze lost')
            except urllib.error.HTTPError as err:
                assert err.code == 401
        else:
            client('guest')
        for row in changes:
            entry = row['after']
            replay = upload(
                owner, entry['name'], (failed / entry['path']).read_bytes(), prior if row['before'] else None
            )
            row['replayed_id'] = replay['id']
            row['replayed_revision'] = replay['revision']
        markers = {'original.md': 'RollbackRevised719', 'addition.md': 'RollbackAddition720'}
        searches = (
            [(r['replayed_id'], markers[r['after']['name']]) for r in changes]
            if writes
            else [(prior['id'], 'RollbackOriginal718')]
        )
        for file_id, token in searches:
            assert file_id in json.dumps(owner('search', dict(mode='quick', query=token))['hits'])
    final = records(data, tenant)
    if writes:
        assert set(final) == {r['replayed_id'] for r in changes}
        for row in changes:
            restored = final[row['replayed_id']]
            if row['before']:
                assert row['replayed_id'] == row['file_id']
            assert (restored['name'], restored['revision'], restored['sha256']) == expected[row['file_id']]
    else:
        assert final == baseline
    assert tree(failed) == frozen and tree(root / 'failed-maintenance') == audit
    assert sha((data / 'tls/enterprise-ca.crt').read_bytes()) == ca
    assert sha(archive.read_bytes()) == snapshot['sha256']
    with offline(control) as db:
        assert db.execute('PRAGMA user_version').fetchone() == (source_version,)
        assert db.execute('PRAGMA integrity_check').fetchone() == ('ok',)
        assert db.execute('PRAGMA foreign_key_check').fetchone() is None
    return dict(
        writes=writes,
        operation=operation,
        archive_sha256=snapshot['sha256'],
        failed_tree_sha256=sha(json.dumps(frozen, sort_keys=True).encode()),
        failed_files=len(frozen),
        maintenance_sha256=sha(json.dumps(audit, sort_keys=True).encode()),
        changes=changes,
        guest_enabled=not writes,
        restored_version=source_version,
        final_files=len(final),
        control_version_at_failure=9,
        failed_tree_unchanged=True,
        verified_files=final,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--stable', type=Path, required=True)
    parser.add_argument('--legacy', type=Path, help='Pre-maintenance v1 CLI. Omit when --stable is v2 through v8.')
    parser.add_argument('--fault', type=Path, help='Optional precommit exit build for v2 through v8.')
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='sag-rollback-') as tmp:
        root = Path(tmp)
        stable, candidate = root / 'stable', root / 'candidate'
        versions = [
            deployment(stable, args.stable, 'rollback-v1' if args.legacy else 'rollback-stable'),
            deployment(candidate, args.binary, 'rollback-next'),
        ]
        legacy = None
        if args.legacy:
            with args.legacy.open('rb') as f:
                legacy = hashlib.file_digest(f, 'sha256').hexdigest()
        print(json.dumps(dict(legacy=legacy, packages=versions)))
        for writes in (False, True):
            result = exercise(root / str(writes), stable, candidate, args.legacy.resolve(strict=True) if args.legacy else None, writes, args.fault)
            print(json.dumps(result, sort_keys=True))


if __name__ == '__main__':
    main()
