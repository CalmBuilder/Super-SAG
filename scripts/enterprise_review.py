"""Offline C2 review. No Control::open, service startup, task scheduling or schema migrations."""

from contextlib import closing
import ctypes
import getpass
import hashlib
import os
import re
import secrets
import shutil
import sqlite3
import ssl
import subprocess
import tempfile
from pathlib import Path
import time
import warnings

import enterprise_backup as b
from enterprise_backup import require

CONTROL = 'control.sqlite'
SIDECARS = [CONTROL + suffix for suffix in ('-wal', '-shm', '-journal')]
KEEP = ('retain',)
CHECK = ('retain', 'revoke', 'isolate')
BLOCK = ('revoke', 'isolate')


def digest(value):
    return hashlib.sha256(b.encode(value)).hexdigest()


def read(path):
    with b.regular(path) as stream:
        raw = stream.read(b.LIMIT + 1)
    require(len(raw) <= b.LIMIT)
    return b.decode(raw)


def decide(path, created):
    entries = read(b.absolute(path))
    require(isinstance(entries, list) and entries, '缺少负责人复核决定')
    result = {}
    for row in entries:
        require(
            isinstance(row, dict) and set(row) == {'type', 'id', 'decision', 'evidence', 'owner', 'at'},
            '决定字段不符合 C2',
        )
        key = row['type'], row['id']
        require(
            all(
                isinstance(x, str) and x.strip() == x and 0 < len(x) <= 512
                for x in (*key, row['owner'], row['evidence'])
            )
        )
        require(type(row['at']) is int and created <= row['at'] <= int(time.time()), '复核时间无效')
        choices = (*CHECK, 'replace')
        if row['type'] == 'organization_tenant_member':
            choices = ('retain', 'revoke', 'editor', 'viewer')
        require(key not in result and row['decision'] in choices, '决定重复或无效')
        result[key] = row
    return result


def tls_items(data):
    if not (data / 'tls').exists():
        return
    for name in ('enterprise-ca', 'server'):
        crt = data / 'tls' / (name + '.crt')
        key = data / 'tls' / (name + '.key')

        def openssl(*args):
            return subprocess.run(
                ['openssl', *args], capture_output=True, check=True, stdin=subprocess.DEVNULL, timeout=10
            ).stdout

        require(
            openssl('x509', '-in', crt, '-pubkey', '-noout')
            == openssl('pkey', '-in', key, '-passin', 'pass:', '-pubout'),
            '证书与密钥不匹配',
        )
        openssl('x509', '-in', crt, '-checkend', '0', '-noout')
        if name == 'server':
            openssl('verify', '-CAfile', data / 'tls/enterprise-ca.crt', crt)
        der = ssl.PEM_cert_to_DER_cert(crt.read_text('ascii'))
        yield name, hashlib.sha256(der).hexdigest()


def catalog(db, data, operation):
    items = {}

    def add(kind, ident, choices, **context):
        key = kind, ident
        require(key not in items)
        items[key] = dict(type=kind, id=ident, choices=choices, **context)

    add('restore', operation, KEEP)
    version = db.execute("PRAGMA user_version").fetchone()[0]
    b.check_control_schema(db, version)
    if version >= 5:
        for sid, org, tenant, relation, folder, state, revision in db.execute("""
                SELECT id,organization_id,source_tenant_id,source_membership_id,folder_id,state,version
                FROM folder_shares WHERE state!='revoked'"""):
            scope = [r[0] for r in db.execute(
                'SELECT folder_id FROM folder_share_scope WHERE share_id=? ORDER BY folder_id', (sid,))]
            allowed = version >= 6 and db.execute(
                "SELECT model_policy!='[]' FROM folder_shares WHERE id=?", (sid,)).fetchone()[0]
            add('folder_share', sid, ('revoke',), organization_id=org, tenant=tenant,
                source_membership_id=relation, folder_id=folder, folder_ids=scope,
                permission='viewer', model_allowed=bool(allowed), state=state, version=revision)
    if version >= 3:
        for oid, lead, revision in db.execute("SELECT id,owner_tenant_id,version FROM organizations"):
            add('organization', oid, KEEP, owner_tenant_id=lead, version=revision)
        for mid, oid, tid, role, lead in db.execute("""SELECT m.id,m.organization_id,m.tenant_id,
                m.role,o.owner_tenant_id FROM organization_tenant_members m
                JOIN organizations o ON o.id=m.organization_id"""):
            downgrades = {'admin': ('editor', 'viewer'), 'editor': ('viewer',), 'viewer': ()}
            choices = KEEP if tid == lead else ('retain', 'revoke', *downgrades[role])
            add('organization_tenant_member', mid, choices, organization_id=oid, tenant=tid, role=role)
        for rid, oid, tid in db.execute("""SELECT id,organization_id,tenant_id
                FROM organization_join_requests WHERE status='pending'"""):
            add('organization_join_request', rid, ('revoke',), organization_id=oid, tenant=tid)

    tables = {r[0] for r in db.execute("SELECT name FROM sqlite_master WHERE type='table'")}
    require(
        'is_system_admin' in {r[1] for r in db.execute('PRAGMA table_info(users)')},
        '旧库缺少系统管理员标识，禁止推断管理员',
    )
    admins = db.execute('SELECT count(*) FROM users WHERE enabled=1 AND is_system_admin=1').fetchone()[0]
    for uid, enabled, admin in db.execute('SELECT id,enabled,is_system_admin FROM users'):
        choices = CHECK + (('replace',) if enabled and admin and admins == 1 else ())
        add('password', uid, choices if enabled else BLOCK, enabled=bool(enabled))
        if admin:
            add('system_admin', uid, CHECK)
    credentials = {}
    policy = 'restrict_original_downloads' if version >= 4 else 'NULL'
    for tid, state, restricted in db.execute(f'SELECT id,state,{policy} FROM tenants'):
        details = {} if restricted is None else dict(restrict_original_downloads=bool(restricted))
        add('tenant', tid, ('retain', 'isolate') if state == 'active' else ('isolate',), state=state, **details)
        name = f'tenants/{b.uuid(tid)}/credentials.json'
        if (data / name).exists():
            values = read(data / name)
            require(isinstance(values, dict) and all(isinstance(v, str) for v in values.values()))
            credentials[name] = values
            for slot in values:
                add('credential', tid + '/' + slot, CHECK, tenant=tid)
    for mid, tid, uid, role, state in db.execute(
        "SELECT id,tenant_id,user_id,role,state FROM tenant_members WHERE state!='ended'"
    ):
        add('invite' if state == 'invited' else 'membership', mid, CHECK, tenant=tid, user=uid, role=role)
    for fid, tid, parent, mode in db.execute(
        "SELECT id,tenant_id,parent_id,permission_mode FROM folders WHERE state='active'"
    ):
        add('folder', fid, ('retain', 'isolate'), tenant=tid, parent=parent, mode=mode)
    for tid, fid, member, level in db.execute(
        "SELECT tenant_id,folder_id,coalesce(member_id,'tenant_all'),level FROM folder_permissions"
    ):
        add('grant', fid + '/' + member, CHECK, tenant=tid, level=level)
    if 'enterprise_api_keys' in tables:
        for kid, tid in db.execute('SELECT id,tenant_id FROM enterprise_api_keys WHERE revoked_at IS NULL'):
            add('key', kid, ('revoke',), tenant=tid)
    if 'enterprise_online_jobs' in tables:
        for jid, tid in db.execute("SELECT id,tenant_id FROM enterprise_online_jobs WHERE state='active'"):
            add('job', jid, ('isolate',), tenant=tid)
    for name, fingerprint in tls_items(data):
        add(name, fingerprint, KEEP)
    return items, credentials, tables


def replace_admin(old, ticket):
    # Only the sole enabled administrator is eligible. No stdin or echoed fallback.
    require(re.fullmatch('[A-Za-z0-9._/-]{1,128}', ticket), '管理员换密须提供审批单号')
    with open('/dev/tty', 'rb') as tty:
        require(tty.isatty())
    with warnings.catch_warnings():
        warnings.simplefilter('error', getpass.GetPassWarning)
        try:
            new = getpass.getpass('本人输入新口令：').encode()
            require(
                8 <= len(new) <= 1024 and new == getpass.getpass('再次输入：').encode(), '口令长度或确认不符'
            )
        except (getpass.GetPassWarning, EOFError):
            raise b.BackupError('换密须本人在终端无回显输入') from None
    try:
        lib = ctypes.CDLL('libargon2.so.1')
    except OSError:
        raise b.BackupError('唯一管理员换密需要系统 libargon2.so.1，保持隔离') from None
    verify = lib.argon2id_verify
    verify.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_size_t]
    # ARGON2_VERIFY_MISMATCH. Treat malformed or unsupported hashes as errors.
    require(verify(old.encode(), new, len(new)) == -35, '不可复用旧口令或旧哈希无效')
    encode = lib.argon2id_hash_encoded
    encode.argtypes = (
        [ctypes.c_uint32] * 3
        + [ctypes.c_char_p, ctypes.c_size_t] * 2
        + [ctypes.c_size_t, ctypes.c_char_p, ctypes.c_size_t]
    )
    buf = ctypes.create_string_buffer(256)
    require(encode(2, 19456, 1, new, len(new), secrets.token_bytes(16), 16, 32, buf, len(buf)) == 0)
    require(verify(buf.value, new, len(new)) == 0)
    return buf.value.decode('ascii')


def restore_action(db, action):
    if db.execute('PRAGMA user_version').fetchone() in ((2,), (3,), (4,), (5,), (6,), (7,), (8,), (9,)):
        return {'restore_release': 'restore_released', 'restore_review': 'restore_reviewed'}.get(
            action, action
        )
    return action


def apply(db, decisions, tables, operation, decision_hash):
    now = int(time.time())
    actor = 'uid-' + str(os.geteuid())

    def audit(action, target):
        db.execute(
            """INSERT INTO audit_logs(actor_type,actor_id,request_id,action,resource_id,created_at)
                      VALUES('deployment',?,?,?,?,?)""",
            (actor, operation, restore_action(db, action), target, now),
        )

    if 'identity_settings' in tables:
        db.execute('DELETE FROM identity_settings')
        db.execute('DELETE FROM access_mappings')
        db.execute('DELETE FROM access_mapping_mode')
        audit('restore_identity_reset', 'all')
    if 'access_apps' in tables:
        for table in ('access_evidence','access_flows','access_permits','access_enables','access_bindings'):
            db.execute('DELETE FROM ' + table)
        db.execute('UPDATE access_apps SET digest=NULL,version=version+1')
        audit('restore_delegations_revoked', 'all')
    if 'folder_shares' in tables:
        # A backup cannot establish whether a share was withdrawn later.
        for (kind, ident), row in decisions.items():
            if kind != 'folder_share':
                continue
            require(row['decision'] == 'revoke', '恢复时必须撤回共享')
            require(db.execute("""UPDATE folder_shares SET state='revoked',version=version+1,updated_at=?
                    WHERE id=? AND state!='revoked'""", (now, ident)).rowcount == 1)
            audit('restore_folder_share_revoked', ident)
        db.execute('DELETE FROM folder_share_scope')
    if 'organizations' in tables:
        db.execute("""UPDATE organizations SET invite_code_digest=NULL,invite_code_expires_at=NULL,
                      version=version+1,updated_at=?""", (now,))
        db.execute("""UPDATE organization_join_requests SET status='rejected',reviewed_at=?
                      WHERE status='pending'""", (now,))
        for (kind, ident), row in decisions.items():
            if kind in ('organization', 'organization_join_request'):
                audit('restore_' + kind, ident)
            if kind != 'organization_tenant_member':
                continue
            choice = row['decision']
            if choice == 'revoke':
                db.execute('DELETE FROM organization_tenant_members WHERE id=?', (ident,))
            elif choice in ('viewer', 'editor'):
                db.execute('UPDATE organization_tenant_members SET role=? WHERE id=?', (choice, ident))
            audit('restore_organization_member_' + choice, ident)
        b.check_control_schema(db, db.execute('PRAGMA user_version').fetchone()[0])

    db.execute('DELETE FROM sessions')
    db.execute('UPDATE users SET session_version=session_version+1')
    db.execute('UPDATE tenants SET acl_version=acl_version+1')
    if 'enterprise_api_keys' in tables:
        db.execute('UPDATE enterprise_api_keys SET revoked_at=? WHERE revoked_at IS NULL', (now,))
    if 'enterprise_job_suspensions' in tables:
        db.execute("""INSERT OR IGNORE INTO enterprise_job_suspensions(job_id,was_active,previous_auto_sync)
            SELECT j.id,1,a.auto_sync FROM enterprise_online_jobs j LEFT JOIN enterprise_artifact_jobs a
            ON a.job_id=j.id WHERE j.state='active'""")
        db.execute("""INSERT OR IGNORE INTO enterprise_job_stop_reasons(job_id,reason)
            SELECT id,'restore' FROM enterprise_online_jobs WHERE state='active'""")
    if 'enterprise_online_jobs' in tables:
        db.execute(
            "UPDATE enterprise_online_jobs SET state='disabled',scope_version=scope_version+1 WHERE state='active'"
        )
    if 'enterprise_artifact_jobs' in tables:
        db.execute('UPDATE enterprise_artifact_jobs SET auto_sync=0')
    if 'enterprise_network_policy' in tables:
        db.execute('UPDATE enterprise_network_policy SET allow_lan_api=0')

    def pause(tid):
        db.execute("UPDATE tenants SET state='paused' WHERE id=?", (tid,))

    def end(mid):
        db.execute(
            "UPDATE tenant_members SET state='ended',left_at=? WHERE id=? AND state!='ended'", (now, mid)
        )
        db.execute('DELETE FROM folder_permissions WHERE member_id=?', (mid,))

    for (kind, ident), row in sorted(decisions.items()):
        choice = row['decision']
        if choice == 'retain':
            continue
        if kind == 'password':
            if choice == 'replace':
                old = db.execute('SELECT password_hash FROM users WHERE id=?', (ident,)).fetchone()[0]
                hashed = replace_admin(old, row['evidence'])
                db.execute('UPDATE users SET password_hash=? WHERE id=?', (hashed, ident))
                audit('restore_admin_replaced', ident + '/' + row['evidence'])
            else:
                db.execute("UPDATE users SET enabled=0,password_hash='!restore-blocked' WHERE id=?", (ident,))
        elif kind == 'system_admin':
            db.execute('UPDATE users SET is_system_admin=0 WHERE id=?', (ident,))
        elif kind == 'tenant':
            pause(ident)
        elif kind in ('invite', 'membership'):
            end(ident)
        elif kind == 'folder':
            pause(db.execute('SELECT tenant_id FROM folders WHERE id=?', (ident,)).fetchone()[0])
        elif kind == 'grant':
            fid, member = ident.split('/')
            if member == 'tenant_all':
                db.execute(
                    "DELETE FROM folder_permissions WHERE folder_id=? AND principal='tenant_all'", (fid,)
                )
            else:
                db.execute('DELETE FROM folder_permissions WHERE folder_id=? AND member_id=?', (fid, member))
    for tid in governance(db):
        pause(tid)
    if 'organizations' in tables:
        require(not db.execute("""SELECT 1 FROM organizations o JOIN tenants t
            ON t.id=o.owner_tenant_id WHERE t.state!='active' LIMIT 1""").fetchone(),
            '牵头部门尚未恢复，禁止放行')
    audit('restore_review', decision_hash)
    return sorted(r[0] for r in db.execute("SELECT id FROM tenants WHERE state='paused'"))


def governance(db):
    require(
        any(
            re.fullmatch(
                r'\$argon2id\$v=19\$m=[0-9]+,t=[0-9]+,p=[0-9]+\$[A-Za-z0-9+/]{8,}\$[A-Za-z0-9+/]{16,}', hashed
            )
            for (hashed,) in db.execute(
                'SELECT password_hash FROM users WHERE enabled=1 AND is_system_admin=1'
            )
        ),
        '必须保留一名已核验可用的系统管理员',
    )
    # Same owner and custom-folder manager invariants as Control::require_governance.
    return [
        r[0]
        for r in db.execute("""SELECT id FROM tenants WHERE state='active' AND (
        NOT EXISTS (SELECT 1 FROM tenant_members m JOIN users u ON u.id=m.user_id
           WHERE m.tenant_id=tenants.id AND m.role='owner' AND m.state='active' AND u.enabled=1)
        OR EXISTS (SELECT 1 FROM folders f WHERE f.tenant_id=tenants.id AND f.state='active'
           AND f.permission_mode='custom' AND NOT EXISTS (
           SELECT 1 FROM folder_permissions p JOIN tenant_members m ON m.id=p.member_id AND m.tenant_id=p.tenant_id
           JOIN users u ON u.id=m.user_id WHERE p.folder_id=f.id AND p.tenant_id=f.tenant_id
           AND p.level=3 AND m.state='active' AND u.enabled=1)))""")
    ]


def prepare(db, work, manifest, items, credentials, tables, decisions, record):
    require(items.keys() == decisions.keys(), '复核决定有缺项或多余项')
    for key, item in items.items():
        require(decisions[key]['decision'] in item['choices'], '决定不符合该项目允许的操作')
        if key[0] == 'grant' and decisions[key]['decision'] != 'retain':
            mid = key[1].split('/')[1]
            if mid != 'tenant_all' and ('membership', mid) in decisions:
                require(
                    decisions['membership', mid]['decision'] != 'retain'
                    or decisions['tenant', item['tenant']]['decision'] == 'isolate',
                    '直接授权撤销后仍可能继承权限，请明确撤销成员资格或隔离租户',
                )
    approval = digest([decisions[k] for k in sorted(decisions)])
    operation = record['operation_id']
    for (kind, uid), row in decisions.items():
        if kind == 'password' and row['decision'] == 'replace':
            require(decisions['system_admin', uid]['decision'] == 'retain', '换密须保留唯一管理员资格')
    previous_auto_sync = {}
    if 'enterprise_artifact_jobs' in tables:
        previous_auto_sync = {
            job: bool(enabled)
            for job, enabled in db.execute(
                "SELECT job_id,auto_sync FROM enterprise_artifact_jobs JOIN enterprise_online_jobs ON id=job_id WHERE state='active'"
            )
        }
    with db:
        paused = apply(db, decisions, tables, operation, approval)
    require(
        db.execute('PRAGMA integrity_check').fetchone() == ('ok',)
        and db.execute('PRAGMA foreign_key_check').fetchone() is None
    )
    if db.execute('PRAGMA journal_mode').fetchone() == ('wal',):
        require(db.execute('PRAGMA wal_checkpoint(TRUNCATE)').fetchone() == (0, 0, 0), '控制库写入未完成')
    files = b.members(manifest['members'])
    changes = {}
    for name in SIDECARS:
        if name in files:
            changes[name] = None
    for name, values in credentials.items():
        retained = {
            k: v
            for k, v in values.items()
            if decisions['credential', name.split('/')[1] + '/' + k]['decision'] == 'retain'
        }
        if retained != values:
            (work / digest(name)).write_bytes(b.encode(retained))
            changes[name] = digest(name)
    changes[CONTROL] = CONTROL
    updates = {}
    for name, staged in changes.items():
        if staged is None:
            updates[name] = None
        else:
            path = work / staged
            path.chmod(0o600)
            with b.regular(path) as stream:
                os.fsync(stream.fileno())
            updates[name] = dict(files[name], size=path.stat().st_size, sha256=b.sha(path), mode=0o600)
    with b.closing_fd(os.open(work, os.O_DIRECTORY)) as fd:
        os.fsync(fd)
    jobs = sorted(key[1] for key in items if key[0] == 'job')
    return dict(
        organization_members={
            ident: (item['role'] if decisions[kind, ident]['decision'] == 'retain'
                    else decisions[kind, ident]['decision'])
            for (kind, ident), item in items.items()
            if kind == 'organization_tenant_member' and decisions[kind, ident]['decision'] != 'revoke'
        },
        record=record,
        decisions_sha256=approval,
        updates=updates,
        work=work.name,
        paused=paused,
        disabled_jobs=jobs,
        previous_auto_sync=previous_auto_sync,
        reason='restore',
        operator=os.geteuid(),
        at=int(time.time()),
    )


def publish_updates(data, directory, plan, manifest, reviewed):
    # Only exact before/after images are accepted when resuming an interrupted review.
    work = directory / b.uuid(plan['work'])
    original = b.members(manifest['members'])
    actual = b.members(b.inventory(data))
    final = original.copy()
    for name, row in plan['updates'].items():
        require(
            name in original
            and (
                name in [CONTROL, *SIDECARS] or re.fullmatch(r'tenants/[a-f0-9-]{36}/credentials.json', name)
            )
        )
        if row is None:
            require(name in SIDECARS)
            del final[name]
        else:
            require(row['path'] == name and row['kind'] == 'file')
            final[name] = row
    for name in original.keys() | actual.keys():
        require(
            actual.get(name) == final.get(name) or (not reviewed and actual.get(name) == original.get(name)),
            '复核前后数据不匹配，保持隔离',
        )
    if actual != final:
        require(not reviewed and b.directory_id(work))
        with b.closing_fd(os.open(work, os.O_DIRECTORY | os.O_NOFOLLOW)) as src:
            for name in [*SIDECARS, *sorted(set(plan['updates']) - {CONTROL, *SIDECARS}), CONTROL]:
                if actual.get(name) == final.get(name):
                    continue
                path = data / name
                require(b.sha(path) == original[name]['sha256'])
                if name in SIDECARS:
                    b.publish(src, path, name + '.old')
                else:
                    replacement = work / (CONTROL if name == CONTROL else digest(name))
                    require(b.sha(replacement) == final[name]['sha256'])
                    os.replace(replacement, path)
                with b.closing_fd(os.open(path.parent, os.O_DIRECTORY | os.O_NOFOLLOW)) as target:
                    os.fsync(target)
                os.fsync(src)
        require(b.members(b.inventory(data)) == final, '复核落盘校验失败')
    return digest(final)


def verified_restore(api, args, data, directory, isolated):
    operation = isolated['operation_id']
    restore = b.decode(api.read_private(directory / f'restore-{operation}.json'))
    require(
        dict(restore['record'], phase='isolated', staging_dir=None) == isolated
        and restore['stage'] == b.directory_id(data)
        and restore['prepared']
    )
    with b.regular(b.absolute(restore['archive'])) as source:
        manifest = b.verify(source, isolated['source_sha256'], args.cli)
    require(manifest['instance_id'] == isolated['instance_id'] and manifest['data_dir'] == str(data))
    return manifest


def review(api, args):
    data = b.absolute(args.data_dir)
    require(b.directory_id(data) and data != Path('/tmp'))
    directory = data.with_name(f'.{data.name}.maintenance')
    with b.closing_fd(api.maintenance_directory(data)) as parent:
        b.exclusive_maintenance(parent)
        record = api.maintenance_record(data, parent)
        operation = b.uuid(args.operation)
        require(
            record['operation_id'] == operation and record['phase'] in ('isolated', 'reviewed'),
            '阶段或操作 ID 不符',
        )
        isolated = dict(record, phase='isolated')
        state = directory / 'state.json'
        reviewed = record['phase'] == 'reviewed'
        receipt = directory / f'review-{operation}.json'
        pending = directory / f'review-{operation}.pending'
        try:
            manifest = verified_restore(api, args, data, directory, isolated)
            complete = os.path.lexists(receipt)
            require(not reviewed or complete)
            if args.list:
                require(not complete and not os.path.lexists(pending), '已有复核记录，请使用原决定文件重验')
                decisions = None
            else:
                decisions = decide(args.decisions, manifest['created_at'])
            if complete or os.path.lexists(pending):
                plan = read(receipt if complete else pending)
                if complete:
                    require(plan == dict(read(pending), state_sha256=plan['state_sha256']), '复核凭据已变化')
                require(
                    plan.get('decisions_path') == str(b.absolute(args.decisions))
                    and plan['record'] == isolated
                    and plan['decisions_sha256'] == digest([decisions[k] for k in sorted(decisions)]),
                    '复核决定已变化，保持隔离',
                )
            else:
                require(b.inventory(data) == manifest['members'], '数据已偏离已验归档')
                work = directory / str(b.uuid4())
                work.mkdir(mode=0o700)
                try:
                    for name in [CONTROL, *SIDECARS]:
                        if name != CONTROL + '-shm' and (data / name).exists():
                            with b.regular(data / name) as f, (work / name).open('xb') as copy:
                                shutil.copyfileobj(f, copy)
                    with closing(sqlite3.connect(work / CONTROL)) as db:
                        db.execute('PRAGMA trusted_schema=OFF')
                        db.execute('PRAGMA foreign_keys=ON')
                        db.execute('PRAGMA synchronous=FULL')
                        items, credentials, tables = catalog(db, data, operation)
                        if args.list:
                            return dict(
                                operation_id=operation,
                                created_at=manifest['created_at'],
                                items=[items[k] for k in sorted(items)],
                            )
                        plan = prepare(db, work, manifest, items, credentials, tables, decisions, isolated)
                    require(decisions == decide(args.decisions, manifest['created_at']), '签认文件已变化')
                    plan['decisions_path'] = str(b.absolute(args.decisions))
                    b.save(api, parent, pending, plan)
                finally:
                    if not os.path.lexists(pending):
                        shutil.rmtree(work)
            fingerprint = publish_updates(data, directory, plan, manifest, complete)
            if complete:
                require(plan['state_sha256'] == fingerprint)
            else:
                plan['state_sha256'] = fingerprint
                b.save(api, parent, receipt, plan)
            require(decisions == decide(args.decisions, manifest['created_at']), '签认文件已变化')
            if not reviewed:
                b.save(api, parent, state, dict(isolated, phase='reviewed'))
            return dict(
                operation_id=operation,
                phase='reviewed',
                review_sha256=digest(plan),
                paused_tenants=plan['paused'],
                disabled_jobs=len(plan['disabled_jobs']),
            )
        except Exception:
            if reviewed and not args.list:
                b.save(api, parent, state, isolated)
            raise


def check_access(db, plan, decisions):
    require(
        db.execute('PRAGMA integrity_check').fetchone() == ('ok',)
        and db.execute('PRAGMA foreign_key_check').fetchone() is None
        and not governance(db),
        '管理员、租户负责人或目录管理权限不完整',
    )
    require(sorted(t for (t,) in db.execute("SELECT id FROM tenants WHERE state='paused'")) == plan['paused'])
    tables = {t for (t,) in db.execute("SELECT name FROM sqlite_master WHERE type='table'")}
    version = db.execute('PRAGMA user_version').fetchone()[0]
    b.check_control_schema(db, version)
    if version >= 5:
        require(not db.execute("SELECT 1 FROM folder_shares WHERE state!='revoked' LIMIT 1").fetchone()
                and not db.execute("SELECT 1 FROM folder_share_scope LIMIT 1").fetchone(),
                '恢复后仍存在未撤回的共享或目录范围')
    if version >= 3:
        require(not db.execute("SELECT 1 FROM organizations WHERE invite_code_digest IS NOT NULL "
                               "OR invite_code_expires_at IS NOT NULL LIMIT 1").fetchone(), '旧组织邀请码仍有效')
        require(not db.execute("SELECT 1 FROM organization_join_requests WHERE status='pending' LIMIT 1")
                .fetchone(), '旧组织申请仍待审批')
        require(dict(db.execute("SELECT id,role FROM organization_tenant_members"))
                == plan['organization_members'], '组织成员或角色与复核决定不符')
        for oid, lead, state in db.execute("""SELECT o.id,o.owner_tenant_id,t.state
                FROM organizations o JOIN tenants t ON t.id=o.owner_tenant_id"""):
            require(decisions['organization', oid]['decision'] == 'retain' and state == 'active'
                    and decisions['tenant', lead]['decision'] == 'retain', '牵头部门尚未恢复')
    for table, condition in [
        ('identity_settings', '1'), ('access_mapping_mode', '1'), ('access_mappings', '1'),
        ('access_bindings', '1'), ('access_enables', '1'), ('access_permits', '1'),
        ('access_flows', '1'), ('access_evidence', '1'), ('access_apps', 'digest IS NOT NULL'),
        ('sessions', '1'),
        ('enterprise_api_keys', 'revoked_at IS NULL'),
        ('enterprise_online_jobs', "state!='disabled'"),
        ('enterprise_artifact_jobs', 'auto_sync!=0'),
        ('enterprise_network_policy', 'allow_lan_api!=0'),
    ]:
        if table in tables:
            require(
                not db.execute(f'SELECT 1 FROM {table} WHERE {condition} LIMIT 1').fetchone(),
                '旧登录、授权或后台任务仍有效',
            )
    for uid, admin in db.execute('SELECT id,is_system_admin FROM users WHERE enabled=1'):
        require(decisions['password', uid]['decision'] in ('retain', 'replace'))
        if admin:
            require(decisions['system_admin', uid]['decision'] == 'retain')
    for mid, state in db.execute("SELECT id,state FROM tenant_members WHERE state!='ended'"):
        require(decisions['invite' if state == 'invited' else 'membership', mid]['decision'] == 'retain')
    for fid, principal in db.execute(
        "SELECT folder_id,coalesce(member_id,'tenant_all') FROM folder_permissions"
    ):
        require(decisions['grant', fid + '/' + principal]['decision'] == 'retain')
    require(
        db.execute(
            """SELECT resource_id FROM audit_logs WHERE actor_type='deployment'
            AND request_id=? AND action=? AND result='ok'""",
            (plan['record']['operation_id'], restore_action(db, 'restore_review')),
        ).fetchall()
        == [(plan['decisions_sha256'],)],
        '部署复核审计不匹配',
    )


def check_release_inputs(api, data, plan, created):
    decisions = decide(plan['decisions_path'], created)
    require(digest([decisions[k] for k in sorted(decisions)]) == plan['decisions_sha256'], '签认决定已变化')
    certs = dict(tls_items(data))
    require(set(certs) == {'enterprise-ca', 'server'}, '缺少已确认的 TLS 证书')
    for kind, fingerprint in certs.items():
        require(decisions[kind, fingerprint]['decision'] == 'retain')
    address = api.lan_address(os.environ.get('SAG_ENTERPRISE_LAN_IP', ''))
    require(read(data / 'tls/server.json')['ip'] == address, '当前监听地址与复核证书不符')
    subprocess.run(
        [
            'openssl',
            'verify',
            '-verify_ip',
            address,
            '-attime',
            str(int(time.time()) + 2592000),
            '-CAfile',
            data / 'tls/enterprise-ca.crt',
            data / 'tls/server.crt',
        ],
        capture_output=True,
        check=True,
        timeout=10,
    )
    for path in (data / 'tenants').glob('*/credentials.json'):
        for slot in read(path):
            require(decisions['credential', path.parent.name + '/' + slot]['decision'] == 'retain')
    return decisions


def audit_image(source, dest, release):
    # Keep the reviewed bytes so a crash after replacement can be checked by replaying
    # exactly one audit insert on a private copy, without reopening the live control DB.
    with b.regular(source) as src, dest.open('xb') as out:
        shutil.copyfileobj(src, out)
    dest.chmod(0o600)
    with closing(sqlite3.connect(dest)) as db:
        db.execute('PRAGMA trusted_schema=OFF')
        db.execute('PRAGMA foreign_keys=ON')
        db.execute(
            """INSERT INTO audit_logs(actor_type,actor_id,request_id,action,resource_id,created_at)
                     VALUES('deployment',?,?,?,?,?)""",
            (
                'uid-' + str(release['operator']),
                release['operation_id'],
                restore_action(db, 'restore_release'),
                release['review_sha256'],
                release['at'],
            ),
        )
        db.commit()
        if db.execute('PRAGMA journal_mode').fetchone() == ('wal',):
            require(db.execute('PRAGMA wal_checkpoint(TRUNCATE)').fetchone() == (0, 0, 0))
    with b.regular(dest) as stream:
        os.fsync(stream.fileno())
    return b.sha(dest)


def release(api, args):
    data = b.absolute(args.data_dir)
    directory = data.with_name(f'.{data.name}.maintenance')
    operation = b.uuid(args.operation)
    expected = args.review_sha256.lower()
    require(b.DIGEST.fullmatch(expected), '需要独立保存的复核摘要')
    require(b.directory_id(data) and data != Path('/tmp'))
    with b.closing_fd(api.maintenance_directory(data)) as parent:
        b.exclusive_maintenance(parent)
        record = api.maintenance_record(data, parent)
        require(record['phase'] == 'reviewed' and record['operation_id'] == operation, '阶段或操作 ID 不符')
        isolated = dict(record, phase='isolated')
        state = directory / 'state.json'
        pending = directory / f'release-{operation}.pending'
        receipt = directory / f'release-{operation}.json'
        control = data / CONTROL
        before = directory / f'reviewed-{operation}.sqlite'
        try:
            plan = read(directory / f'review-{operation}.json')
            require(
                plan['record'] == isolated
                and plan
                == dict(read(directory / f'review-{operation}.pending'), state_sha256=plan['state_sha256']),
                '复核记录不一致',
            )
            require('decisions_path' in plan, '缺少原决定文件路径，须重新隔离恢复和复核')
            manifest = verified_restore(api, args, data, directory, isolated)
            actual = b.members(b.inventory(data))
            reviewed = dict(actual)
            reviewed[CONTROL] = plan['updates'][CONTROL]
            require(digest(reviewed) == plan['state_sha256'], '复核后的实例数据已变化')
            switched = actual != reviewed
            if switched:
                require(
                    os.path.lexists(pending) and b.sha(before) == reviewed[CONTROL]['sha256'], '控制库已变化'
                )
            require(CONTROL in actual and actual[CONTROL]['kind'] == 'file')
            decisions = check_release_inputs(api, data, plan, manifest['created_at'])
            with closing(sqlite3.connect(control.as_uri() + '?immutable=1', uri=True)) as db:
                db.execute('PRAGMA trusted_schema=OFF')
                check_access(db, plan, decisions)
        except Exception:
            b.save(api, parent, state, isolated)
            raise
        require(digest(plan) == expected, '复核摘要不符，禁止放行')
        b.space(parent, [reviewed[CONTROL]] * 2)
        if not os.path.lexists(pending):
            require(not switched and not os.path.lexists(receipt))
            if not os.path.lexists(before):
                with tempfile.TemporaryDirectory(dir=directory) as tmp:
                    copy = Path(tmp) / CONTROL
                    with b.regular(control) as src, copy.open('xb') as out:
                        shutil.copyfileobj(src, out)
                        out.flush()
                        os.fchmod(out.fileno(), 0o600)
                        os.fsync(out.fileno())
                    require(b.sha(copy) == reviewed[CONTROL]['sha256'])
                    b.publish(parent, copy, before.name)
            require(b.sha(before) == reviewed[CONTROL]['sha256'])
            b.save(
                api,
                parent,
                pending,
                dict(
                    operation_id=operation,
                    instance_id=record['instance_id'],
                    review_sha256=expected,
                    operator=os.geteuid(),
                    at=int(time.time()),
                ),
            )
        release_info = b.decode(api.read_private(pending))
        require(
            release_info['operation_id'] == operation
            and release_info['review_sha256'] == expected
            and release_info['instance_id'] == record['instance_id']
            and b.sha(before) == reviewed[CONTROL]['sha256']
        )
        with tempfile.TemporaryDirectory(dir=directory) as tmp:
            staged = Path(tmp) / CONTROL
            post = audit_image(before, staged, release_info)
            final = dict(reviewed)
            final[CONTROL] = dict(reviewed[CONTROL], sha256=post, size=staged.stat().st_size)
            try:
                require(
                    b.members(b.inventory(data)) == (final if switched else reviewed), '放行期间数据发生变化'
                )
                require(decisions == check_release_inputs(api, data, plan, manifest['created_at']))
            except Exception:
                b.save(api, parent, state, isolated)
                raise
            if not switched:
                os.replace(staged, control)
            with b.closing_fd(os.open(data, os.O_DIRECTORY | os.O_NOFOLLOW)) as fd:
                os.fsync(fd)
        require(b.members(b.inventory(data)) == final, '放行审计落盘不一致')
        release_info['state_sha256'] = digest(final)
        if os.path.lexists(receipt):
            require(b.decode(api.read_private(receipt)) == release_info, '放行记录不一致')
        else:
            b.save(api, parent, receipt, release_info)
        b.save(api, parent, state, dict(record, phase='ready', source_sha256=None))
        return dict(
            operation_id=operation,
            phase='ready',
            paused_tenants=plan['paused'],
            disabled_jobs=len(plan['disabled_jobs']),
        )
