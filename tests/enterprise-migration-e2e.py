"""Linux C3, disposable v1 and v2 databases and an opt-in fault build."""

import argparse
from contextlib import closing
import fcntl
import importlib.util
import json
import os
from pathlib import Path
import secrets
import sqlite3
import subprocess
import tempfile
import time
from uuid import uuid4

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('rollback', ROOT / 'tests/enterprise-rollback-e2e.py')
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


def schema(db):
    tables = [
        r[0]
        for r in db.execute("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'")
    ]
    return {
        name: (
            sorted(db.execute('SELECT name,type,[notnull],dflt_value,pk FROM pragma_table_info(?)', (name,))),
            sorted(
                (
                    index,
                    unique,
                    list(
                        db.execute(
                            'SELECT name,[desc] FROM pragma_index_xinfo(?) WHERE key=1 ORDER BY seqno',
                            (index,),
                        )
                    ),
                )
                for index, unique in db.execute('SELECT name,[unique] FROM pragma_index_list(?)', (name,))
            ),
            sorted(db.execute('SELECT * FROM pragma_foreign_key_list(?)', (name,))),
        )
        for name in tables
    }


def exercise(root, args):
    v1, v2 = root / 'v1', root / 'v2'
    fixture.deployment(v1, args.stable, 'v1')
    fixture.deployment(v2, args.binary, 'v2')
    password = secrets.token_urlsafe(24)
    env = dict(
        os.environ,
        APPDATA=str(root / 'config'),
        XDG_CONFIG_HOME=str(root / 'config'),
        SAG_ENTERPRISE_LAN_IP='127.0.0.1',
    )

    def run(*cmd, package=v2, fail=False, fault=False):
        command = [package / 'app.sh', *cmd]
        if fault:
            command = [args.fault, 'enterprise', '--data-dir', data, 'migrate']
        result = subprocess.run(
            command,
            env=dict(
                env, SAG_ENTERPRISE_DATA_DIR=str(data), SAG_TEST_C3_EXIT_BEFORE_COMMIT='1' if fault else ''
            ),
            input=password + '\n',
            text=True,
            capture_output=True,
            timeout=60,
        )
        assert password not in result.stderr + result.stdout and 'Traceback' not in result.stderr
        assert (
            result.returncode == 86 if fault else result.returncode > 0 if fail else result.returncode == 0
        ), (cmd[0], result.returncode, result.stderr)
        return result.stderr if fail else result.stdout

    init = ['init', '--login', 'owner', '--tenant', 'alpha', '--password-stdin']
    data = root / 'fresh'
    run(*init)
    with closing(sqlite3.connect(data / 'control.sqlite')) as db:
        assert db.execute('PRAGMA user_version').fetchone() == (2,)
        reference = schema(db)
    for missing in (False, True):
        data = root / ('old-minimal' if missing else 'old')
        maintenance = root / ('.' + data.name + '.maintenance')
        tenant = run(*init, package=v1).split()[-1]
        control = data / 'control.sqlite'
        add = ['enterprise', '--data-dir', data, 'add-user', '--login', 'guest', '--password-stdin']
        run(*add, package=v1)
        job = str(uuid4())
        with closing(sqlite3.connect(control)) as db:
            db.execute("UPDATE users SET enabled=0,session_version=7 WHERE login='guest'")
            owner, member = db.execute("SELECT user_id,id FROM tenant_members WHERE role='owner'").fetchone()
            folder = str(uuid4())
            db.execute(
                "INSERT INTO folders VALUES(?,?,NULL,'demo','demo','active',?,'custom')",
                (folder, tenant, owner),
            )
            db.execute("INSERT INTO folder_permissions VALUES(?,?,'user',?,3)", (tenant, folder, member))
            db.execute(
                "INSERT INTO enterprise_online_jobs(id,tenant_id,member_id,user_id,folder_id,state) VALUES(?,?,?,?,?,'disabled')",
                (job, tenant, member, owner, folder),
            )
            (data / 'tenants' / tenant / 'web-library/demo').mkdir()
            if missing:
                db.execute('ALTER TABLE users DROP COLUMN is_system_admin')
                db.execute('ALTER TABLE enterprise_online_jobs DROP COLUMN requires_lan')
                db.execute('ALTER TABLE enterprise_conversion_intents DROP COLUMN new_sha256')
                db.execute('DROP TABLE member_preferences')
            db.commit()
            before = list(db.iterdump())
            users = db.execute(
                'SELECT id,password_hash,enabled,session_version FROM users ORDER BY id'
            ).fetchall()
            logs = db.execute('SELECT * FROM audit_logs ORDER BY id').fetchall()
            assert logs
        assert 'migrate' in run(*add, fail=True)
        with closing(sqlite3.connect(control)) as db:
            assert list(db.iterdump()) == before
        fd = os.open(maintenance, os.O_DIRECTORY)
        try:
            fcntl.flock(fd, fcntl.LOCK_SH)
            assert '维护' in run('migrate', fail=True)
        finally:
            os.close(fd)
        run('migrate', fault=True)
        with closing(sqlite3.connect(control)) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (1,) and list(db.iterdump()) == before
        assert '迁移至' in run('migrate')
        with closing(sqlite3.connect(control)) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (2,)
            actual = schema(db)
            assert actual == reference, [k for k in reference if actual.get(k) != reference[k]]
            assert (
                db.execute(
                    'SELECT id,password_hash,enabled,session_version FROM users ORDER BY id'
                ).fetchall()
                == users
            )
            assert db.execute('SELECT * FROM audit_logs ORDER BY id').fetchall() == [
                (*r, 'legacy', '') for r in logs
            ]
            assert db.execute(
                'SELECT was_active,reason FROM enterprise_job_suspensions JOIN enterprise_job_stop_reasons USING(job_id)'
            ).fetchall() == [(0, 'manual')]
            assert db.execute('SELECT generation FROM audit_retention').fetchone() == (0,)
            assert db.execute('PRAGMA foreign_key_check').fetchone() is None
            after = list(db.iterdump())
        assert '无需迁移' in run('migrate')
        assert '版本不兼容' in run(*add, package=v1, fail=True)
        with closing(sqlite3.connect(control)) as db:
            assert list(db.iterdump()) == after
            last = logs[-1][0]
            db.execute('DELETE FROM audit_logs')
            db.execute(
                "INSERT INTO audit_logs(actor_type,actor_id,request_id,action,resource_id,created_at) VALUES('deployment','local','test','test','test',1)"
            )
            assert db.execute('SELECT id,stage,source FROM audit_logs').fetchone() == (
                last + 1,
                'completed',
                '',
            )
            db.rollback()
        print(
            'PASS fresh, v1 missing columns='
            + str(missing)
            + ', lock, precommit exit, retry, schema, users, audit, disabled jobs, old binary refusal'
        )
    data = root / 'corrupt'
    run(*init, package=v1)
    control = data / 'control.sqlite'
    with closing(sqlite3.connect(control)) as db:
        db.execute('PRAGMA user_version=2')
    run('migrate', fail=True)
    run(*add, fail=True)
    with closing(sqlite3.connect(control)) as db:
        db.execute('PRAGMA user_version=99')
    run('migrate', fail=True)
    run(*add, fail=True)
    with closing(sqlite3.connect(control)) as db:
        assert db.execute('PRAGMA user_version').fetchone() == (99,)
        db.execute('PRAGMA user_version=1')
        tenant, member = db.execute('SELECT tenant_id,id FROM tenant_members').fetchone()
        db.execute(
            "INSERT INTO enterprise_conversion_intents VALUES(?,?,?, ?,1,'src','out','digest','new','request')",
            (tenant, member, str(uuid4()), str(uuid4())),
        )
        db.commit()
        pending = list(db.iterdump())
    assert '未完成' in run('migrate', fail=True)
    with closing(sqlite3.connect(control)) as db:
        assert db.execute('PRAGMA user_version').fetchone() == (1,) and list(db.iterdump()) == pending
    print('PASS fake v2, unknown version and pending conversion rejected without partial upgrade')
    data = root / 'restored'
    tenant = run(*init, package=v1).split()[-1]
    fixture_api = importlib.util.spec_from_file_location('launcher', ROOT / 'scripts/enterprise-launcher.py')
    api = importlib.util.module_from_spec(fixture_api)
    fixture_api.loader.exec_module(api)
    api.certificate(data, '127.0.0.1')
    control = data / 'control.sqlite'
    (data / 'tenants' / tenant / 'web-library/target').mkdir()
    with closing(sqlite3.connect(control)) as db:
        owner, mid = db.execute('SELECT user_id,id FROM tenant_members').fetchone()
        fid, jid = str(uuid4()), str(uuid4())
        db.execute(
            "INSERT INTO folders VALUES(?,?,NULL,'target','target','active',?,'custom')", (fid, tenant, owner)
        )
        db.execute("INSERT INTO folder_permissions VALUES(?,?,'user',?,3)", (tenant, fid, mid))
        db.execute(
            "INSERT INTO enterprise_online_jobs(id,tenant_id,member_id,user_id,folder_id,state) VALUES(?,?,?,?,?,'active')",
            (jid, tenant, mid, owner, fid),
        )
        db.execute(
            "INSERT INTO enterprise_artifact_jobs(job_id,tenant_id,member_id,agent,source_folder_id,formats,auto_sync) VALUES(?,?,?,'demo',?,'[]',1)",
            (jid, tenant, mid, fid),
        )
        db.commit()
    archive = root / 'before.tar'
    sha = json.loads(run('backup', '--output', archive, package=v1))['sha256']
    data.rename(root / 'protected')
    op = json.loads(run('restore', '--archive', archive, '--sha256', sha, package=v1))['operation_id']
    run('migrate', fail=True)
    review = ['restore-review', '--operation', op]
    items = json.loads(run(*review, '--list', package=v1))['items']
    decisions = root / 'decisions.json'
    decisions.write_text(
        json.dumps(
            [
                dict(
                    type=i['type'],
                    id=i['id'],
                    decision='isolate' if i['type'] == 'job' else 'retain',
                    owner='owner',
                    at=int(time.time()),
                    evidence='synthetic',
                )
                for i in items
            ]
        )
    )
    approval = json.loads(run(*review, '--decisions', decisions, package=v1))['review_sha256']
    run('migrate', fail=True)
    run('restore-release', '--operation', op, '--review-sha256', approval, package=v1)
    evidence = root / '.restored.maintenance' / f'review-{op}.json'
    raw = evidence.read_bytes()
    evidence.write_text('{}')
    run('migrate', fail=True)
    evidence.write_bytes(raw)
    run('migrate')
    with closing(sqlite3.connect(control)) as db:
        assert db.execute(
            'SELECT state,was_active,previous_auto_sync,reason FROM enterprise_job_suspensions JOIN enterprise_job_stop_reasons USING(job_id) JOIN enterprise_online_jobs ON job_id=id'
        ).fetchall() == [('disabled', 1, 1, 'restore')]
    print(
        'PASS real v1 restore, isolation and review block migration, mismatched evidence rejected, restore reason and prior auto_sync imported'
    )


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('binary', 'stable', 'fault'):
        parser.add_argument('--' + name, type=lambda s: Path(s).resolve(strict=True), required=True)
    with tempfile.TemporaryDirectory(prefix='sag-c3-') as tmp:
        exercise(Path(tmp), parser.parse_args())
