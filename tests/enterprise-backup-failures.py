"""Run the Linux format-1 backup roundtrip and failure matrix without production data."""

import argparse
import fcntl
import time
from contextlib import closing
import importlib.util
import json
import os
from pathlib import Path
import platform
import secrets
import shutil
import sqlite3
import socket
import subprocess
import sys
import tarfile
import tempfile
from unittest.mock import patch
from uuid import uuid4

from enterprise_test_component import synthetic_component

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))
import enterprise_backup as backup  # noqa: E402


def fingerprint(data):
    return {
        p.relative_to(data): (p.stat().st_mtime_ns, backup.sha(p)) for p in data.rglob('*') if p.is_file()
    }


def exercise(root, cli):
    bundle = root / 'bundle'
    (bundle / 'src-tauri/bin').mkdir(parents=True)
    (bundle / 'scripts').mkdir()
    for name in (
        'app.sh',
        'scripts/enterprise-launcher.py',
        'scripts/enterprise_backup.py',
        'scripts/enterprise_review.py',
    ):
        shutil.copy2(ROOT / name, bundle / name)
    binary = bundle / 'src-tauri/bin/sag'
    shutil.copy2(cli, binary)
    component = synthetic_component(bundle)
    info = dict(
        enterprise_version='fixture-1',
        cli_sha256=backup.sha(binary),
        platform='linux-' + platform.machine(),
        docling_manifest_sha256=backup.sha(component / 'manifest.json'),
    )
    metadata = bundle / 'bundle-info.json'
    metadata.write_text(json.dumps(info))
    subprocess.run(
        [sys.executable, '-B', str(ROOT / 'tests/enterprise-backup-e2e.py'), '--bundle', str(bundle)],
        check=True,
        timeout=150,
    )
    data = root / 'data'
    password = secrets.token_urlsafe(24)
    env = dict(
        os.environ,
        SAG_ENTERPRISE_DATA_DIR=str(data),
        XDG_CONFIG_HOME=str(root / 'config'),
        APPDATA=str(root / 'config'),
    )

    def run(*args, ok=True, reason=None):
        proc = subprocess.run(
            [bundle / 'app.sh', *args],
            cwd=root,
            env=env,
            capture_output=True,
            text=True,
            input=password + '\n',
            timeout=30,
        )
        assert proc.returncode == 0 if ok else proc.returncode > 0, (args[0], proc.stderr)
        assert 'Traceback' not in proc.stderr and password not in proc.stdout + proc.stderr
        if reason:
            assert reason in proc.stderr, proc.stderr
        return proc.stdout

    tenant = run('init', '--login', 'owner', '--tenant', '甲', '--password-stdin').split()[-1]
    (data / ('长名称' * 20)).write_bytes(b'payload')
    archive = root / 'full.tar'
    active = data / 'docling' / json.loads((data / 'docling/active.json').read_text())['directory']
    extra = active / 'extra'
    extra.write_bytes(b'unlisted')
    run('backup', '--output', 'bad.tar', ok=False)
    extra.unlink()
    models = active / 'models'
    models.rename(root / 'models')
    run('backup', '--output', 'bad.tar', ok=False)
    (root / 'models').rename(models)
    assert not (root / 'bad.tar').exists()
    before = fingerprint(data)
    result = json.loads(run('backup', '--output', archive.name))
    assert before == fingerprint(data)
    assert result['sha256'] == backup.sha(archive)
    run('verify-backup', archive, '--sha256', result['sha256'])
    run('verify-backup', archive, ok=False)
    run('backup', '--output', data / 'bad.tar', ok=False)
    alias = root / 'alias'
    alias.symlink_to(root)
    run('backup', '--output', alias / 'bad.tar', ok=False)
    run('verify-backup', alias / archive.name, '--sha256', result['sha256'], ok=False)
    (data / 'link').symlink_to(data / 'control.sqlite')
    run('backup', '--output', 'bad.tar', ok=False)
    (data / 'link').unlink()
    metadata.write_text(json.dumps(dict(info, enterprise_version='other')))
    run('verify-backup', archive, '--sha256', result['sha256'], ok=False)
    metadata.write_text(json.dumps(info))
    print('PASS immutable original, long paths, parent links, output boundary, version and digest')

    raw = archive.read_bytes()
    with tarfile.open(archive) as tar:
        manifest = json.load(tar.extractfile('manifest.json'))
        first = tar.getmembers()[1]
        payload = tar.getmember('data/' + ('长名称' * 20))
    bad = root / 'bad.tar'

    def reject(content):
        bad.write_bytes(content)
        run('verify-backup', bad, '--sha256', backup.sha(bad), ok=False)
        bad.unlink()

    reject(raw[: payload.offset] + raw[payload.offset_data + 512 :])
    reject(raw[: first.offset] + raw[first.offset : first.offset + 512] + raw[first.offset :])
    reject(raw[: payload.offset_data] + b'X' + raw[payload.offset_data + 1 :])
    reject(raw[:-1024] + tarfile.TarInfo('extra').tobuf() + bytes(1024))
    reject(raw[:-1])
    for kind in (tarfile.SYMTYPE, tarfile.LNKTYPE, tarfile.CHRTYPE, tarfile.FIFOTYPE):
        member = tarfile.TarInfo(first.name)
        member.type = kind
        reject(raw[: first.offset] + member.tobuf() + raw[first.offset + 512 :])

    def invalid_manifest(modified):
        encoded = backup.encode(modified)
        reject(
            backup.header('manifest.json', len(encoded), 0o600)
            + encoded
            + backup.padding(len(encoded))
            + raw[first.offset :]
        )

    for name in ('../outside', '/outside', 'a/../b', 'a//b', 'a\\b', 'C:/outside'):
        invalid_manifest(dict(manifest, members=[dict(manifest['members'][0], path=name)]))
    invalid_manifest(dict(manifest, schemas={}))
    invalid_manifest(dict(manifest, members=manifest['members'] * 2))
    assert not (root / 'outside').exists()
    print('PASS malformed paths, links, devices, duplicate, extra, missing, damaged and schema mismatch')

    # Use the same publication code but stop it before/after the atomic rename.
    spec = importlib.util.spec_from_file_location('launcher', ROOT / 'scripts/enterprise-launcher.py')
    api = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(api)
    backup.ROOT = bundle
    for published in (False, True):
        output = root / f'interrupt-{published}.tar'
        pid = os.fork()
        if pid == 0:
            original = backup.publish

            def cut(*args):
                if published:
                    original(*args)
                os._exit(42)

            backup.publish = cut
            backup.backup(api, binary, data, output)
            os._exit(1)
        assert os.waitpid(pid, 0)[1] == 42 << 8
        state = json.loads(run('diagnose', ok=False))
        assert state['phase'] == 'backing_up'
        run('maintenance-resume', '--operation', str(uuid4()), ok=False)
        run('start', ok=False)
        run('enterprise', '--data-dir', data, 'add-user', '--login', 'blocked', '--password-stdin', ok=False)
        checked = output if published else root / ('.sag-backup-' + state['operation_id'] + '.partial')
        contents = checked.read_bytes()
        checked.write_bytes(b'changed')
        run('maintenance-resume', '--operation', state['operation_id'], ok=False)
        checked.unlink()
        checked.symlink_to(archive)
        run('maintenance-resume', '--operation', state['operation_id'], ok=False)
        assert json.loads(run('diagnose', ok=False))['phase'] == 'backing_up'
        checked.unlink()
        checked.write_bytes(contents)
        checked.chmod(0o600)
        response = json.loads(run('maintenance-resume', '--operation', state['operation_id']))
        assert output.exists() == published
        assert response.get('sha256') == backup.sha(output) if published else response['retry_new_output']
        assert json.loads(run('diagnose', '--phase-only'))['phase'] == 'ready'
    with patch.object(os, 'fstatvfs', return_value=type('Full', (), dict(f_bavail=0, f_frsize=4096))()):
        try:
            backup.backup(api, binary, data, bad)
            raise AssertionError('disk space check bypassed')
        except backup.BackupError as error:
            assert '空间' in str(error)
    assert not bad.exists() and fingerprint(data) == before
    original_publish = backup.publish

    def race(dest, temporary, target):
        bad.write_bytes(b'other writer')
        original_publish(dest, temporary, target)

    with patch.object(backup, 'publish', race):
        try:
            backup.backup(api, binary, data, bad)
            raise AssertionError('published over existing output')
        except backup.BackupError as error:
            assert '未覆盖' in str(error)
    assert bad.read_bytes() == b'other writer'
    bad.unlink()
    assert json.loads(run('diagnose', '--phase-only'))['phase'] == 'ready'
    print('PASS disk full, interruption both sides of publication, wrong ID and changed digest')

    with closing(sqlite3.connect(data / 'control.sqlite')) as db:
        kinds = {
            'file',
            'conversion',
            'folder',
            'action',
            'maintenance',
            'folder_delete',
            'folder_rename',
            'folder_action',
            'cli_registration',
        }
        assert set(backup.INTENTS) == kinds
        db.execute('PRAGMA journal_mode=WAL')
        run('backup', '--output', 'wal-control.tar')
        sql = db.execute("SELECT sql FROM sqlite_schema WHERE name='organization_pending'").fetchone()[0]
        db.execute("DROP INDEX organization_pending")
        db.execute("CREATE INDEX organization_pending ON organization_join_requests(tenant_id)")
        db.commit()
        run('backup', '--output', bad, ok=False, reason='待审约束不匹配')
        assert not bad.exists()
        db.execute("DROP INDEX organization_pending")
        db.execute(sql)
        db.commit()
        for kind in sorted(kinds):
            table = f'enterprise_{kind}_intents'
            cols = [row[1] for row in db.execute('PRAGMA table_info(' + table + ')')]
            values = [tenant if key == 'tenant_id' else 1 for key in cols]
            db.execute(f'INSERT INTO {table} VALUES(' + ','.join('?' * len(cols)) + ')', values)
            db.commit()
            run('backup', '--output', bad, ok=False, reason='存在未完成操作')
            assert not bad.exists()
            db.execute(f'DELETE FROM {table}')
            db.commit()
    assert json.loads(run('diagnose', '--phase-only'))['phase'] == 'ready'
    run('backup', '--output', 'clean.tar')
    print('PASS all nine unfinished operation classes, including committed WAL rows')

    restore_args = ('restore', '--archive', archive, '--sha256', result['sha256'])
    run(*restore_args, ok=False)
    data.rename(root / 'inactive')
    maintenance = root / '.data.maintenance'
    run(*restore_args[:-1], '0' * 64, ok=False)
    data.symlink_to(root / 'inactive')
    run(*restore_args, ok=False)
    data.unlink()
    assert json.loads(run('diagnose', '--phase-only'))['phase'] == 'ready'
    with patch.object(os, 'fstatvfs', return_value=type('Full', (), dict(f_bavail=0, f_frsize=4096))()):
        try:
            backup.restore(api, binary, data, archive, result['sha256'])
            raise AssertionError('restore ignored free space')
        except backup.BackupError as error:
            assert '空间' in str(error)
    assert not data.exists()
    for point in ('file', 'before', 'after'):
        if point == 'before':
            data.mkdir()
        pid = os.fork()
        if pid == 0:

            def interrupt(fd, tmp, name):
                if point == 'file' and name != data.name:
                    original_publish(fd, tmp, name)
                    os._exit(42)
                if name == data.name and point == 'before':
                    os._exit(42)
                original_publish(fd, tmp, name)
                if name == data.name:
                    os._exit(42)

            backup.publish = interrupt
            backup.restore(api, binary, data, archive, result['sha256'])
            os._exit(1)
        assert os.waitpid(pid, 0)[1] == 42 << 8
        state = json.loads(run('diagnose', ok=False))
        assert state['phase'] == 'staging'
        operation = state['operation_id']
        stage = root / ('.data.staging-' + operation)
        resume = ('maintenance-resume', '--operation', operation)
        assert stage.exists() == (point != 'after')
        run('maintenance-resume', '--operation', str(uuid4()), ok=False)
        run(*restore_args, ok=False)
        run('start', ok=False)

        def blocked():
            proc = subprocess.run(
                [
                    binary,
                    'enterprise',
                    '--data-dir',
                    data,
                    'add-user',
                    '--login',
                    'guest',
                    '--password-stdin',
                ],
                env=env,
                input=password + '\n',
                capture_output=True,
                text=True,
                timeout=10,
            )
            assert proc.returncode > 0 and '维护' in proc.stderr, proc.stderr

        blocked()
        archive.write_bytes(b'changed')
        run(*resume, ok=False)
        archive.write_bytes(raw)
        tree = data if point == 'after' else stage
        marker = tree / '.maintenance-id'
        identity = marker.read_bytes()
        marker.write_bytes(b'changed')
        run(*resume, ok=False)
        assert marker.read_bytes() == b'changed'
        marker.write_bytes(identity)
        inode = marker.stat().st_ino
        if point != 'after':
            data.mkdir()
            (data / 'other').write_bytes(b'other writer')
            run(*resume, ok=False)
            assert (data / 'other').read_bytes() == b'other writer'
            data.rename(root / ('other-' + point))
        assert json.loads(run('diagnose', ok=False)) == state
        isolated = dict(phase='isolated', operation_id=operation)
        assert json.loads(run(*resume)) == isolated
        assert not stage.exists() and (data / '.maintenance-id').stat().st_ino == inode
        assert backup.inventory(data) == manifest['members']
        run('start', ok=False)
        blocked()
        run(*resume, ok=False)
        run(*restore_args, ok=False)
        assert json.loads(run('diagnose', ok=False)) == isolated
        assert backup.inventory(data) == manifest['members']
        data.rename(root / ('done-' + point))
        maintenance.rename(root / ('record-' + point))
        print(
            'PASS restore interruption',
            point,
            'changed archive/tree, no replay, direct CLI and launcher blocked',
        )
    assert json.loads(run(*restore_args))['phase'] == 'isolated'
    assert backup.inventory(data) == manifest['members']
    print('PASS fresh restore without previous maintenance record, disk reserve, path and collision checks')

    data.rename(root / 'fresh-complete')
    maintenance.rename(root / 'fresh-record')
    tenant = run('init', '--login', 'owner', '--tenant', '复核', '--password-stdin').split()[-1]
    env['SAG_ENTERPRISE_LAN_IP'] = '127.0.0.1'
    with socket.socket() as probe:
        probe.bind(('127.0.0.1', 0))
        env['SAG_ENTERPRISE_PORT'] = str(probe.getsockname()[1])
    api.certificate(data, '127.0.0.1')
    for login in ('former', 'frozen', 'invitee'):
        run('enterprise', '--data-dir', data, 'add-user', '--login', login, '--password-stdin')
    other = str(uuid4())
    run('enterprise', '--data-dir', data, 'add-tenant', '--tenant-id', other, '--tenant', '财务', '--owner', 'owner')
    third = str(uuid4())
    run('enterprise', '--data-dir', data, 'add-tenant', '--tenant-id', third, '--tenant', '技术', '--owner', 'owner')
    fourth = str(uuid4())
    run('enterprise', '--data-dir', data, 'add-tenant', '--tenant-id', fourth, '--tenant', '采购', '--owner', 'owner')
    org, lead, former, reduced, pending = [str(uuid4()) for _ in range(5)]
    folder, sub, mid, inv, key, job = [str(uuid4()) for _ in range(6)]
    base = data / 'tenants' / tenant
    (base / 'web-library/root/sub').mkdir(parents=True)
    (base / 'credentials.json').write_text(json.dumps({'online:fixture': 'synthetic-secret'}))
    # The restore target has no instance key. The offline review must still be
    # able to discard the opaque envelope and every prior application binding.
    private_key = secrets.token_bytes(32)
    key_path = maintenance / 'identity.key'
    key_path.write_bytes(private_key)
    key_path.chmod(0o600)
    dbpath = data / 'control.sqlite'
    with closing(sqlite3.connect(dbpath)) as db:
        db.execute('PRAGMA foreign_keys=ON')
        users = dict(db.execute('SELECT login,id FROM users'))
        owner = users['owner']
        boss = db.execute('SELECT id FROM tenant_members WHERE user_id=? AND tenant_id=?', (owner, tenant)).fetchone()[0]
        app, activation, mapping = [str(uuid4()) for _ in range(3)]
        db.execute('INSERT INTO identity_settings VALUES(1,1,randomblob(96))')
        db.execute('INSERT INTO access_bindings VALUES(?,?,?,?)', ('https://id.invalid','offline-test-subject',owner,str(uuid4())))
        db.execute('INSERT INTO access_apps(id,name,purpose,callback,digest) VALUES(?,?,?,?,?)',
                   (app,'fixture','identity test','https://app.invalid/return',secrets.token_hex(32)))
        db.execute('INSERT INTO access_policies VALUES(?,240,15)', (app,))
        db.execute('INSERT INTO access_enables VALUES(?,?,?)', (activation,app,tenant))
        db.execute('INSERT INTO access_mapping_mode VALUES(?)', (activation,))
        db.execute('INSERT INTO access_mappings VALUES(?,?,?,?)', (mapping,activation,'offline-external-id',boss))
        db.execute("UPDATE users SET enabled=0 WHERE login='frozen'")
        db.executemany(
            "INSERT INTO tenant_members(id,tenant_id,user_id,role,state) VALUES(?,?,?,'member',?)",
            [(mid, tenant, users['former'], 'active'), (inv, tenant, users['invitee'], 'invited')],
        )
        db.executemany(
            "INSERT INTO folders VALUES(?,?,?,?,?,'active',?,?)",
            [
                (folder, tenant, None, 'root', 'root', owner, 'custom'),
                (sub, tenant, folder, 'sub', 'sub', owner, 'inherit'),
            ],
        )
        db.executemany(
            'INSERT INTO folder_permissions VALUES(?,?,?,?,?)',
            [
                (tenant, folder, 'user', boss, 3),
                (tenant, folder, 'user', mid, 2),
                (tenant, folder, 'tenant_all', None, 1),
            ],
        )
        db.execute(
            "INSERT INTO enterprise_api_keys(id,tenant_id,member_id,user_id,name,digest,prefix,created_at) VALUES(?,?,?,?,'old','digest','old',1)",
            (key, tenant, mid, users['former']),
        )
        db.execute(
            "INSERT INTO enterprise_online_jobs(id,tenant_id,member_id,user_id,folder_id,state) VALUES(?,?,?,?,?,'active')",
            (job, tenant, boss, owner, folder),
        )
        db.execute(
            "INSERT INTO enterprise_artifact_jobs(job_id,tenant_id,member_id,agent,source_folder_id,formats,auto_sync) VALUES(?,?,?,'fixture',?,'[]',1)",
            (job, tenant, boss, folder),
        )
        db.commit()
        versions = dict(db.execute('SELECT id,session_version FROM users'))
        db.execute('UPDATE tenants SET restrict_original_downloads=1 WHERE id=?', (tenant,))
        policies = {tenant: True, other: False, third: False, fourth: False}
        # Distinct IDs for the department relationship and the employee invitation.
        db.execute("""INSERT INTO organizations VALUES(?,?,?, ?,1,?,9999999999,7,1,1)""",
                   (org, '公司', tenant, owner, 'private-invite-digest'))
        db.executemany("INSERT INTO organization_tenant_members VALUES(?,?,?,?,?,1)",
                       [(lead, org, tenant, 'admin', owner), (former, org, other, 'editor', owner),
                        (reduced, org, third, 'admin', owner)])
        db.execute("""INSERT INTO organization_join_requests VALUES(?,?,?,?, 'admin','pending',NULL,NULL,1)""",
                   (pending, org, fourth, owner))
        db.commit()
        shared, waiting = str(uuid4()), str(uuid4())
        db.executemany("""INSERT INTO folder_shares(id,organization_id,source_tenant_id,
            source_membership_id,folder_id,requested_by,confirmed_by,state,version,created_at,updated_at)
            VALUES(?,?,?,?,?,?,?,?,?,1,1)""", [(shared, org, tenant, lead, folder, boss, boss, 'active', 2),
                                               (waiting, org, tenant, lead, sub, boss, None, 'pending', 1)])
        db.execute("INSERT INTO folder_share_scope VALUES(?,?,?)", (shared, tenant, folder))
        db.commit()
        db.execute("INSERT INTO folder_share_scope VALUES(?,?,?)", (waiting, tenant, sub))
        db.commit()
        run('backup', '--output', 'pending-scope.tar', ok=False, reason='共享含未确认或不再继承的目录')
        db.execute("DELETE FROM folder_share_scope WHERE share_id=?", (waiting,))
        db.commit()
        # Capture committed WAL bytes, then revoke independently after the snapshot.
        snapshot = json.loads(run('backup', '--output', 'review.tar'))
        assert private_key not in (root / 'review.tar').read_bytes()
        key_path.rename(root / 'not-restored.key')
        db.execute("UPDATE folder_shares SET state='revoked',version=version+1")
        db.execute('DELETE FROM folder_share_scope')
        db.execute("UPDATE tenant_members SET state='ended' WHERE id=?", (mid,))
        db.execute('DELETE FROM organization_tenant_members WHERE id=?', (former,))
        db.execute("UPDATE organization_tenant_members SET role='viewer' WHERE id=?", (reduced,))
        db.execute('UPDATE enterprise_api_keys SET revoked_at=2')
        db.commit()
    data.rename(root / 'after-revocation')
    op = json.loads(run('restore', '--archive', 'review.tar', '--sha256', snapshot['sha256']))['operation_id']
    review = ('restore-review', '--operation', op)
    listing = run(*review, '--list')
    assert 'offline-external-id' not in listing and 'offline-test-subject' not in listing
    assert 'synthetic-secret' not in listing and '$argon' not in listing
    assert 'private-invite-digest' not in listing
    items = json.loads(listing)['items']
    assert {r['id']: r['restrict_original_downloads'] for r in items if r['type']=='tenant'} == policies
    assert {i['id']: (i['state'], i['choices']) for i in items if i['type']=='folder_share'} == {
        shared: ('active', ['revoke']), waiting: ('pending', ['revoke'])}
    assert {i['id']: i['folder_ids'] for i in items if i['type']=='folder_share'} == {
        shared: [folder], waiting: []}
    assert {org, lead, former, reduced, pending} == {
        i['id'] for i in items if i['type'].startswith('organization')
    }
    assert {'invite', 'job', 'key', 'grant', 'membership', 'credential'} <= {item['type'] for item in items}
    assert any(i.get('mode') == 'inherit' for i in items)
    decisions = []
    for item in items:
        ident = item['id']
        action = 'retain'
        if ident in (mid, inv, key, folder + '/' + mid, users['former']):
            action = 'revoke'
        if ident in (former, pending, shared, waiting):
            action = 'revoke'
        if ident == reduced:
            action = 'viewer'
        if ident in (job, users['frozen']) or item['type'] == 'credential':
            action = 'isolate'
        decisions.append(
            dict(
                id=ident,
                type=item['type'],
                decision=action,
                evidence='ticket-12',
                owner='owner',
                at=int(time.time()),
            )
        )
    decision_path = root / 'review.json'
    command = (*review, '--decisions', decision_path)
    before = backup.inventory(data)
    for ident, choice in [(shared, 'retain'), (waiting, 'retain'), (lead, 'revoke'), (tenant, 'isolate'), (pending, 'retain'), (former, 'admin')]:
        decision_path.write_text(json.dumps([
            dict(row, decision=choice) if row['id'] == ident else row for row in decisions
        ]))
        run(*command, ok=False)
        assert backup.inventory(data) == before
    for change in (mid, job, key, users['frozen']):
        decision_path.write_text(
            json.dumps([dict(row, decision='retain') if row['id'] == change else row for row in decisions])
        )
        run(*command, ok=False)
        assert backup.inventory(data) == before
    decision_path.write_text(json.dumps(decisions))
    with backup.closing_fd(api.maintenance_directory(data)) as fd:
        fcntl.flock(fd, fcntl.LOCK_SH)
        run(*command, ok=False, reason='正在使用')
    pid = os.fork()
    if pid == 0:
        import enterprise_review

        orig = os.replace

        def interrupt_review(src, dst):
            orig(src, dst)
            if dst == base / 'credentials.json':
                os._exit(42)

        os.replace = interrupt_review
        enterprise_review.review(
            api,
            argparse.Namespace(data_dir=data, operation=op, cli=binary, list=False, decisions=decision_path),
        )
        os._exit(1)
    assert os.waitpid(pid, 0)[1] == 42 << 8
    assert json.loads(run('diagnose', ok=False))['phase'] == 'isolated'
    run('start', ok=False)
    result = json.loads(run(*command))
    assert result['phase'] == 'reviewed' and result['disabled_jobs'] == 1 and not result['paused_tenants']
    assert result == json.loads(run(*command))
    assert json.loads((base / 'credentials.json').read_text()) == {}
    with closing(sqlite3.connect(dbpath.as_uri() + '?immutable=1', uri=True)) as db:
        assert dict(db.execute('SELECT id,session_version FROM users')) == {
            k: v + 1 for k, v in versions.items()
        }
        assert db.execute(
            "SELECT count(*) FROM users WHERE enabled=0 AND login IN ('former','frozen')"
        ).fetchone() == (2,)
        assert db.execute(
            "SELECT count(*) FROM tenant_members WHERE id IN (?,?) AND state='ended'", (mid, inv)
        ).fetchone() == (2,)
        assert not db.execute('SELECT 1 FROM folder_permissions WHERE member_id=?', (mid,)).fetchone()
        assert db.execute('SELECT revoked_at FROM enterprise_api_keys').fetchone()[0] > 2
        assert db.execute('SELECT state FROM enterprise_online_jobs').fetchone() == ('disabled',)
        assert db.execute(
            'SELECT was_active,previous_auto_sync,reason FROM enterprise_job_suspensions JOIN enterprise_job_stop_reasons USING(job_id)'
        ).fetchall() == [(1, 1, 'restore')]
        assert db.execute('SELECT auto_sync FROM enterprise_artifact_jobs').fetchone() == (0,)
        assert db.execute(
            "SELECT count(*) FROM audit_logs WHERE action='restore_reviewed' AND stage='completed'"
        ).fetchone() == (1,)
    run('start', ok=False)
    blocked()
    print(
        'PASS C2 WAL, post-backup revocation, inherited permissions, freeze, invite, key, jobs, lock and interrupted review'
    )

    release = ('restore-release', '--operation', op, '--review-sha256', result['review_sha256'])
    env['SAG_ENTERPRISE_LAN_IP'] = '127.0.0.2'
    run(*release, ok=False)
    assert json.loads(run('diagnose', ok=False))['phase'] == 'isolated'
    env['SAG_ENTERPRISE_LAN_IP'] = '127.0.0.1'
    assert json.loads(run(*command)) == result
    assert json.loads(run(*release))['disabled_jobs'] == 1
    run('start')
    try:
        with closing(sqlite3.connect(dbpath.as_uri() + '?mode=ro', uri=True)) as db:
            assert db.execute('SELECT state FROM enterprise_online_jobs').fetchone() == ('disabled',)
            assert db.execute('SELECT auto_sync FROM enterprise_artifact_jobs').fetchone() == (0,)
            assert not db.execute('SELECT 1 FROM enterprise_api_keys WHERE revoked_at IS NULL').fetchone()
            assert dict(db.execute('SELECT id,restrict_original_downloads FROM tenants')) == policies
            assert not key_path.exists()
            for table in ('identity_settings','access_mapping_mode','access_mappings','access_bindings','access_enables'):
                assert not db.execute('SELECT 1 FROM ' + table).fetchone()
            assert db.execute('SELECT * FROM access_policies').fetchall() == [(app, 240, 15)]
            assert not db.execute('SELECT 1 FROM access_apps WHERE digest IS NOT NULL').fetchone()
            assert db.execute("SELECT count(*) FROM audit_logs WHERE action='restore_identity_reset'").fetchone() == (1,)
            print('PASS v9 review preserves department download policies, excludes instance key and clears identity and mapping data')
            assert dict(db.execute("SELECT id,version FROM folder_shares WHERE state='revoked'")) == {shared:3,waiting:2}
            assert not db.execute('SELECT 1 FROM folder_share_scope').fetchone()
            assert {r[0] for r in db.execute("SELECT resource_id FROM audit_logs WHERE action='restore_folder_share_revoked'")} == {shared,waiting}
            print('PASS restore revoked active and pending shares, no surviving scope, versions and audits')
            assert dict(db.execute("SELECT id,role FROM organization_tenant_members")) == {
                lead: 'admin', reduced: 'viewer'
            }
            assert db.execute('SELECT invite_code_digest,invite_code_expires_at,version FROM organizations').fetchall() == [(None, None, 8)]
            assert db.execute("SELECT id,status,reviewed_at IS NOT NULL FROM organization_join_requests").fetchall() == [(pending, 'rejected', 1)]
            assert {r[0] for r in db.execute("SELECT resource_id FROM audit_logs WHERE action LIKE 'restore_organization%'")} == {org, lead, former, reduced, pending}
            print('PASS organization review: lead protected, code invalidated, pending rejected, departed removed, admin downgraded, version and audit')
    finally:
        run('stop')
    print('PASS C2 TLS address mismatch, WAL release and disabled jobs after service restart')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    with tempfile.TemporaryDirectory(prefix='enterprise-backup-failures-') as tmp:
        exercise(Path(tmp), parser.parse_args().binary.resolve(strict=True))
