"""Linux C3, disposable v1 through v9 databases and an opt-in fault build."""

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
    v1, current = root / 'v1', root / 'v9'
    fixture.deployment(v1, args.stable, 'v1')
    fixture.deployment(current, args.binary, 'v9')
    password = secrets.token_urlsafe(24)
    env = dict(
        os.environ,
        APPDATA=str(root / 'config'),
        XDG_CONFIG_HOME=str(root / 'config'),
        SAG_ENTERPRISE_LAN_IP='127.0.0.1',
    )

    def run(*cmd, package=current, fail=False, fault=False):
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

    def init_old():
        tenant = run(*init, '--system-admin', package=v1).split()[-1]
        # The published 0.1.3 executable predates maintenance records.
        if not (root / ('.' + data.name + '.maintenance')).exists():
            run('maintenance-adopt', '--tenant-id', tenant)
        return tenant

    init = ['init', '--login', 'owner', '--tenant', 'alpha', '--password-stdin']
    data = root / 'fresh'
    run(*init)
    with closing(sqlite3.connect(data / 'control.sqlite')) as db:
        assert db.execute('PRAGMA user_version').fetchone() == (9,)
        reference = schema(db)
        assert db.execute('SELECT restrict_original_downloads FROM tenants').fetchall() == [(0,)]
        for invalid in (None, -1, 2, 'invalid'):
            try:
                db.execute('UPDATE tenants SET restrict_original_downloads=?', (invalid,))
            except sqlite3.IntegrityError:
                db.rollback()
            else:
                raise AssertionError('invalid policy accepted')
        db.execute('ALTER TABLE tenants DROP COLUMN restrict_original_downloads')
        db.execute('ALTER TABLE tenants ADD COLUMN restrict_original_downloads INTEGER NOT NULL DEFAULT 0')
        db.commit()
    run('migrate', fail=True)
    run('enterprise', '--data-dir', data, 'add-user', '--login', 'invalid', '--password-stdin', fail=True)
    run('backup', '--output', root / 'bad-policy.tar', fail=True)
    print('PASS default off, invalid policy values and v9 missing constraint rejected')

    # Pre-compaction v9 used the same table, but included id a second time in each index.
    data = root / 'early-v9'
    run(*init)
    control = data / 'control.sqlite'
    with closing(sqlite3.connect(control)) as db:
        db.executescript("""
            DROP TABLE tenant_concurrency;
            DROP INDEX audit_tenant_page;
            DROP INDEX audit_cleanup;
            DROP INDEX audit_actor_page;
            DROP INDEX audit_action_page;
            CREATE INDEX audit_tenant_page ON audit_logs(tenant_id,id DESC);
            CREATE INDEX audit_cleanup ON audit_logs(created_at,id);
            CREATE INDEX audit_actor_page ON audit_logs(actor_type,actor_id,id DESC);
            CREATE INDEX audit_action_page ON audit_logs(action,id DESC);
            INSERT INTO audit_logs(actor_type,actor_id,request_id,action,resource_id,created_at)
                VALUES('deployment','fixture','audit-id','test','fixture',0);
            UPDATE sqlite_sequence SET seq=seq+500 WHERE name='audit_logs';
        """)
        logs = list(db.execute('SELECT * FROM audit_logs ORDER BY id'))
        high = db.execute("SELECT seq FROM sqlite_sequence WHERE name='audit_logs'").fetchone()
        # Force post-rebuild validation failure to check transactional rollback.
        index = db.execute("SELECT sql FROM sqlite_schema WHERE name='folder_share_current'").fetchone()[0]
        db.execute('DROP INDEX folder_share_current')
        old = schema(db)
    run('migrate', fail=True)
    with closing(sqlite3.connect(control)) as db:
        assert schema(db) == old
        db.execute(index)
        db.execute('CREATE INDEX unexpected ON audit_logs(result)')
    run('migrate', fail=True)
    with closing(sqlite3.connect(control)) as db:
        db.execute('DROP INDEX unexpected')
    assert '迁移至版本 9' in run('migrate')
    assert '无需迁移' in run('migrate')
    with closing(sqlite3.connect(control)) as db:
        assert schema(db) == reference
        assert list(db.execute('SELECT * FROM audit_logs ORDER BY id')) == logs
        assert db.execute("SELECT seq FROM sqlite_sequence WHERE name='audit_logs'").fetchone() == high
    print('PASS v9 audit index rollback, unknown index refusal, idempotence, events and sequence')

    for version, binary in ((7, args.v7), (8, args.v8)):
        if not binary:
            continue
        label = f'v{version}'
        prior = root / label
        fixture.deployment(prior, binary, label)
        data = root / ('before-' + label)
        tenant = run(*init, '--system-admin', package=prior).split()[-1]
        control = data / 'control.sqlite'
        # Use the previous binary for the complete schema. Seed synthetic access
        # rows offline to verify that the migration preserves legacy clients.
        with closing(sqlite3.connect(control)) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (version,)
            member, user = db.execute('SELECT id,user_id FROM tenant_members WHERE tenant_id=?', (tenant,)).fetchone()
            app, enable, flow = (str(uuid4()) for _ in range(3))
            db.execute('INSERT INTO access_bindings VALUES(?,?,?,?)', ('https://login.invalid','fixture',user,str(uuid4())))
            db.execute('INSERT INTO access_apps(id,name,purpose,callback,digest) VALUES(?,?,?,?,?)',
                       (app,'existing','test','https://app.invalid/return',secrets.token_hex(32)))
            db.execute('INSERT INTO access_enables VALUES(?,?,?)', (enable,app,tenant))
            db.execute("""INSERT INTO access_flows(id,enabled,member,audience,callback_state,challenge,snapshot,expires)
                          VALUES(?,?,?,'rest',?,?,?,?)""",
                       (flow,enable,member,secrets.token_hex(16),secrets.token_urlsafe(32),secrets.token_hex(32),int(time.time())+300))
            db.commit()
            saved = {table: list(db.execute('SELECT * FROM ' + table)) for table in
                     ('access_bindings','access_apps','access_enables','access_flows')}
            db.execute('CREATE TABLE access_unexpected(enabled TEXT)')
        run('migrate',fail=True)
        run('backup','--output',root / 'invalid-mapping.tar',fail=True)
        with closing(sqlite3.connect(control)) as db:
            db.execute('DROP TABLE access_unexpected')
            before = list(db.iterdump())
        run('backup','--output',root / (label + '.tar'),package=prior)
        run('migrate',fault=True)
        with closing(sqlite3.connect(control)) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (version,) and list(db.iterdump()) == before
        assert '迁移至版本 9' in run('migrate')
        assert '无需迁移' in run('migrate')
        run('enterprise','--data-dir',data,'add-user','--login','invalid','--password-stdin',package=prior,fail=True)
        with closing(sqlite3.connect(control)) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (9,) and schema(db) == reference
            for table, rows in saved.items():
                assert list(db.execute('SELECT * FROM ' + table)) == rows
            for table in ('access_policies','access_mappings','access_mapping_mode','identity_settings'):
                assert not db.execute('SELECT 1 FROM ' + table).fetchone()
            assert not db.execute('PRAGMA foreign_key_check').fetchone()
        run('backup','--output',root / (label + '-to-v9.tar'))
        print(f'PASS {label} to v9 preserves bindings, clients and pending approvals, rejects unknown mappings and old binary, crash retry')
    if args.identity_only:
        return

    def build_prior(db, version):
        # Recreate the pre-release DDL inside a brand-new, stopped fixture only.
        assert db.execute('PRAGMA user_version').fetchone() == (6,)
        assert not db.execute('SELECT 1 FROM folder_shares').fetchone()
        ddl = [row[0] for row in db.execute(
            "SELECT sql FROM sqlite_schema WHERE name='folder_shares' OR name GLOB 'folder_share_*' ORDER BY rowid")]
        for table in ('folder_share_operations', 'folder_share_scope', 'folder_shares'):
            db.execute('DROP TABLE ' + table)
        if version == 5:
            for sql in ddl:
                db.execute(sql.replace("model_policy TEXT NOT NULL DEFAULT '[]'",
                    "model_allowed INTEGER NOT NULL DEFAULT 0 CHECK(model_allowed=0)"))
        db.execute('PRAGMA user_version=' + str(version))
        db.commit()
        print('Reconstructed v' + str(version) + ' fixture from empty v6 control tables')

    if args.schema6_fixture:
        prior = root / 'schema6'
        fixture.deployment(prior,args.schema6_fixture,'schema6')
        data = root / 'pre-shares'
        run(*init,'--system-admin',package=prior)
        with closing(sqlite3.connect(data/'control.sqlite')) as db:
            build_prior(db,4)
        run('migrate')
        with closing(sqlite3.connect(data/'control.sqlite')) as db:
            assert schema(db)==reference and db.execute('PRAGMA user_version').fetchone()==(9,)
            assert not db.execute('SELECT 1 FROM access_permits').fetchone()
        print('PASS v4 to v9 without new grants')
    if args.v5 or args.schema6_fixture:
        v5 = root / 'v5'
        fixture.deployment(v5,args.v5 or args.schema6_fixture,'v5')
        data = root / 'pre-consent'
        tenant = run(*init,'--system-admin',package=v5).split()[-1]
        control = data/'control.sqlite'
        ids = [str(uuid4()) for _ in range(7)]
        org, relation, folder, sub, active, waiting, op = ids
        with closing(sqlite3.connect(control)) as db:
            if not args.v5: build_prior(db,5)
            assert db.execute('PRAGMA user_version').fetchone()==(5,)
            member,owner=db.execute('SELECT id,user_id FROM tenant_members WHERE tenant_id=?',(tenant,)).fetchone()
            db.execute("INSERT INTO organizations VALUES(?,?,?, ?,1,?,9999999999,7,1,1)",
                       (org,'team',tenant,owner,'fixture-digest'))
            db.execute("INSERT INTO organization_tenant_members VALUES(?,?,?,?,?,1)",
                       (relation,org,tenant,'admin',owner))
            db.executemany("INSERT INTO folders VALUES(?,?,?,?,?,'active',?,?)",
                          [(folder,tenant,None,'base','base',owner,'custom'),(sub,tenant,folder,'sub','sub',owner,'inherit')])
            db.execute("INSERT INTO folder_permissions VALUES(?,?,'user',?,3)",(tenant,folder,member))
            db.executemany("""INSERT INTO folder_shares(id,organization_id,source_tenant_id,
                source_membership_id,folder_id,requested_by,confirmed_by,state,version,created_at,updated_at)
                VALUES(?,?,?,?,?,?,?,?,?,1,1)""",[(active,org,tenant,relation,folder,member,member,'active',2),
                                                  (waiting,org,tenant,relation,sub,member,None,'pending',1)])
            db.execute("INSERT INTO folder_share_scope VALUES(?,?,?)",(active,tenant,folder))
            db.execute("INSERT INTO folder_share_operations VALUES(?,?,?,?,?,?)",(op,tenant,member,'receipt',active,2))
            db.commit()
            before=list(db.iterdump())
        run('migrate',fault=True)
        with closing(sqlite3.connect(control)) as db:
            assert list(db.iterdump())==before and db.execute('PRAGMA user_version').fetchone()==(5,)
        run('migrate')
        with closing(sqlite3.connect(control)) as db:
            assert schema(db)==reference
            assert sorted(db.execute('SELECT id,state,model_policy FROM folder_shares'))==sorted(
                [(active,'active','[]'),(waiting,'pending','[]')])
            assert db.execute('SELECT * FROM folder_share_scope').fetchall()==[(active,tenant,folder)]
            assert db.execute('SELECT * FROM folder_share_operations').fetchall()==[(op,tenant,member,'receipt',active,2)]
            assert not db.execute('PRAGMA foreign_key_check').fetchall()
        print('PASS v5 approval, pending share, scoped directory and receipt retained, model policy empty, interrupted retry')
        if args.shares_only:
            return

    if args.v3 or args.v4 or args.schema6_fixture:
        v3 = root / 'v3'
        fixture.deployment(v3, args.v3 or args.v4 or args.schema6_fixture, 'v3' if args.v3 else 'v4')
        data = root / 'pre-policy'
        tenant = run(*init, '--system-admin', package=v3).split()[-1]
        second, third, company = (str(uuid4()) for _ in range(3))
        for tid, name in ((second, 'second'), (third, 'third')):
            run('enterprise', '--data-dir', data, 'add-tenant', '--tenant-id', tid,
                '--tenant', name, '--owner', 'owner', package=v3)
        control = data / 'control.sqlite'

        def organizations(db):
            return {table: db.execute('SELECT * FROM ' + table + ' ORDER BY id').fetchall()
                    for table in ('organizations', 'organization_tenant_members', 'organization_join_requests')}

        with closing(sqlite3.connect(control)) as db:
            if not args.v3 and not args.v4: build_prior(db,4)
            if not args.v3:
                # v4 adds just the tenant policy to v3. Reconstruct a stopped v3
                # fixture when only the more recent development CLI is available.
                assert db.execute('PRAGMA user_version').fetchone() == (4,)
                db.execute('ALTER TABLE tenants DROP COLUMN restrict_original_downloads')
                db.execute('PRAGMA user_version=3')
                print('Using v3 schema reconstructed from v4. Old CLI refusal uses the original fixture executable.')
            assert db.execute('PRAGMA user_version').fetchone() == (3,)
            owner, = db.execute("SELECT id FROM users WHERE login='owner'").fetchone()
            db.execute("INSERT INTO organizations VALUES(?,?,?, ?,1,?,9999999999,7,1,1)",
                       (company, 'company', tenant, owner, 'fixture-digest'))
            for tid, role in ((tenant, 'admin'), (second, 'editor')):
                db.execute("INSERT INTO organization_tenant_members VALUES(?,?,?,?,?,1)",
                           (str(uuid4()), company, tid, role, owner))
            db.execute("INSERT INTO organization_join_requests VALUES(?,?,?,?, 'viewer','pending',NULL,NULL,1)",
                       (str(uuid4()), company, third, owner))
            db.execute('UPDATE tenants SET acl_version=7 WHERE id=?', (second,))
            db.execute("INSERT INTO enterprise_folder_rename_intents VALUES(?,?,?,?,?,?,?,?)",
                       (tenant, 'm', 'op', 'f', 'old', 'new', 'identity', 'request'))
            db.commit()
        assert '未完成' in run('migrate', fail=True)
        with closing(sqlite3.connect(control)) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (3,)
            db.execute('DELETE FROM enterprise_folder_rename_intents')
            db.commit()
            original = organizations(db)
            existing = list(db.iterdump())
        add = ('enterprise', '--data-dir', data, 'add-user', '--login', 'blocked', '--password-stdin')
        assert 'migrate' in run(*add, fail=True)
        run('migrate', fault=True)
        with closing(sqlite3.connect(control)) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (3,)
            assert list(db.iterdump()) == existing
        assert '迁移至版本 9' in run('migrate')
        assert '版本不兼容' in run(*add, package=v3, fail=True)
        with closing(sqlite3.connect(control)) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (9,)
            assert schema(db) == reference and organizations(db) == original
            assert dict(db.execute('SELECT id,restrict_original_downloads FROM tenants')) == {
                tenant: 0, second: 0, third: 0}
            assert db.execute('SELECT acl_version FROM tenants WHERE id=?', (second,)).fetchone() == (7,)
            db.execute('UPDATE tenants SET restrict_original_downloads=1 WHERE id=?', (second,))
            db.commit()
            after = list(db.iterdump())
        assert '无需迁移' in run('migrate')
        with closing(sqlite3.connect(control)) as db:
            assert list(db.iterdump()) == after
        print('PASS v3 organizations, pending request, ACL, interrupted migration, old CLI refusal, retry preserves policy')
    if args.previous:
        # Simulate the earlier v2 audit schema on a disposable v2 installation.
        v2 = root / 'v2'
        fixture.deployment(v2, args.previous, 'v2')
        data = root / 'old-audit'
        tenant = run(*init, '--system-admin', package=v2).split()[-1]
        control = data / 'control.sqlite'
        with closing(sqlite3.connect(control)) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (2,)
            db.execute("CREATE TABLE organizations(id TEXT)")
            db.commit()
            unknown = list(db.iterdump())
        run('migrate', fail=True)
        with closing(sqlite3.connect(control)) as db:
            assert list(db.iterdump()) == unknown
            db.execute("DROP TABLE organizations")
            db.execute("CREATE TABLE folder_shares(id TEXT)")
            db.commit()
            unknown = list(db.iterdump())
        assert '未知共享记录' in run('migrate', fail=True)
        run('backup', '--output', root / 'unknown-share.tar', fail=True)
        with closing(sqlite3.connect(control)) as db:
            assert list(db.iterdump()) == unknown
            db.execute("DROP TABLE folder_shares")
            db.execute("INSERT INTO enterprise_folder_rename_intents VALUES(?,?,?,?,?,?,?,?)",
                       (tenant, 'm', 'op', 'f', 'old', 'new', 'identity', 'request'))
            db.commit()
        assert '未完成' in run('migrate', fail=True)
        with closing(sqlite3.connect(control)) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (2,)
            db.execute('DROP TABLE enterprise_folder_rename_intents')
            table = db.execute("SELECT sql FROM sqlite_schema WHERE name='audit_logs'").fetchone()[0]
            indexes = db.execute("SELECT name,sql FROM sqlite_schema WHERE tbl_name='audit_logs' AND type='index'").fetchall()
            logs = db.execute('SELECT * FROM audit_logs ORDER BY id').fetchall()
            assert logs and ",'aborted'" in table
            for name, _ in indexes:
                db.execute('DROP INDEX ' + name)
            db.execute('ALTER TABLE audit_logs RENAME TO newer_audit')
            db.execute(table.replace(",'aborted'", ''))
            db.execute('INSERT INTO audit_logs SELECT * FROM newer_audit')
            db.execute('DROP TABLE newer_audit')
            for _, index in indexes:
                db.execute(index)
            db.execute("UPDATE sqlite_sequence SET seq=seq+300 WHERE name='audit_logs'")
            high = db.execute("SELECT seq FROM sqlite_sequence WHERE name='audit_logs'").fetchone()
            db.commit()
            before = list(db.iterdump())
        run('migrate', fault=True)
        with closing(sqlite3.connect(control)) as db:
            assert db.execute('PRAGMA user_version').fetchone() == (2,) and list(db.iterdump()) == before
        run('migrate')
        with closing(sqlite3.connect(control)) as db:
            assert schema(db) == reference
            assert db.execute('SELECT * FROM audit_logs ORDER BY id').fetchall() == logs
            assert db.execute("SELECT seq FROM sqlite_sequence WHERE name='audit_logs'").fetchone() == high
            index = db.execute("SELECT sql FROM sqlite_schema WHERE name='folder_share_current'").fetchone()[0]
            db.execute('DROP INDEX folder_share_current')
            db.commit()
        run('migrate', fail=True)
        run('backup', '--output', root / 'bad-share-index.tar', fail=True)
        with closing(sqlite3.connect(control)) as db:
            db.execute(index)
            db.execute('DROP INDEX organization_pending')
            db.commit()
        run('migrate', fail=True)
        print('PASS unknown organization and share tables, missing share index and unfinished rename blocked, earlier audit repair, sequence, crash retry and broken v9 blocked')

    for missing in (False, True):
        data = root / ('old-minimal' if missing else 'old')
        maintenance = root / ('.' + data.name + '.maintenance')
        tenant = init_old()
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
            assert db.execute('PRAGMA user_version').fetchone() == (9,)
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
    init_old()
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
    tenant = init_old()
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
    parser.add_argument('--v8', type=lambda s: Path(s).resolve(strict=True), help='Previous v8 enterprise CLI')
    parser.add_argument('--v7', type=lambda s: Path(s).resolve(strict=True), help='Previous v7 enterprise CLI')
    parser.add_argument('--identity-only', action='store_true', help='Only run fresh v9 and v7/v8 migration checks')
    parser.add_argument('--schema6-fixture', type=lambda s:Path(s).resolve(strict=True),
                        help='Reconstruct missing development v3-v5 schemas from an empty v6 installation')
    parser.add_argument('--v5',type=lambda s:Path(s).resolve(strict=True))
    parser.add_argument('--shares-only',action='store_true')
    parser.add_argument('--v3', type=lambda s: Path(s).resolve(strict=True),
                        help='Pre-policy v3 development CLI for organization preservation')
    parser.add_argument('--v4', type=lambda s: Path(s).resolve(strict=True),
                        help='Alternative fixture for v3 migration using a v4 development CLI')
    parser.add_argument('--previous', type=lambda s: Path(s).resolve(strict=True),
                        help='0.1.5 CLI for older v2 variants')
    parser.add_argument('--stable', type=lambda s: Path(s).resolve(strict=True))
    for name in ('binary', 'fault'):
        parser.add_argument('--' + name, type=lambda s: Path(s).resolve(strict=True), required=True)
    with tempfile.TemporaryDirectory(prefix='sag-c3-') as tmp:
        args=parser.parse_args()
        if args.identity_only and not (args.v7 or args.v8):
            parser.error('--identity-only requires --v7 or --v8')
        if not args.stable:
            if not args.identity_only:
                parser.error('--stable is required for the historical suites')
            args.stable = args.v7 or args.v8
        if args.shares_only and not args.v5:
            parser.error('--shares-only requires --v5')
        exercise(Path(tmp),args)
