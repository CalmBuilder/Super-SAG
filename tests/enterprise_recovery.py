"""P2-7 operator recovery in the disposable three-department HTTP fixture."""
import csv
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import time
from urllib.parse import urlencode
from urllib.request import Request
from uuid import uuid4


def check_recovery(binary, data, env, db, snapshot, client, administration, finance, tech,
                   employee, applicant, origin, password, browser):
    base = [binary, 'enterprise', '--data-dir', data]
    tid = finance.state['tenant_id']
    admin_tid = administration.state['tenant_id']
    tech_tid = tech.state['tenant_id']
    old = finance.state['member_id']
    successor = applicant.state['member_id']
    tech_employee = employee.state['member_id']
    employee.select(tid)
    recipient = employee.state['member_id']
    business = ('users', 'tenants', 'tenant_members', 'folder_permissions', 'folders', 'sessions',
                'enterprise_online_jobs', 'enterprise_api_keys', 'enterprise_job_suspensions',
                'enterprise_job_stop_reasons', 'enterprise_artifact_jobs')

    def command(*args, ok=True):
        proc = subprocess.run([*base, *args], capture_output=True, text=True, timeout=20, env=env)
        assert (proc.returncode == 0) == ok, (args[0], proc.returncode, proc.stderr[:240])
        assert password not in proc.stdout + proc.stderr
        if not ok:
            assert not proc.stdout
        return proc.stdout if ok else proc.stderr

    def preview(tenant=tid):
        before = snapshot(*business, 'audit_logs')
        value = json.loads(command('recover', '--tenant-id', tenant, '--preview'))
        assert snapshot(*business, 'audit_logs') == before
        assert set(value) == {'tenant_id', 'acl_version', 'owner', 'missing_managers', 'candidates'}
        assert value['tenant_id'] == tenant and value['acl_version'] > 0
        assert all(set(item) == {'login', 'member_id'} for item in value['candidates'])
        return value

    def one(sql, *args):
        return db.execute(sql, args).fetchone()[0]

    def grant(who, folder, grants):
        access = who.call('folder/permissions?folder_id=' + folder)
        who.call('folder/permissions', dict(folder_id=folder, custom=True,
                 grants=[dict(member_id=k, level=v) for k, v in grants],
                 acl_version=access['acl_version']))

    def create(name, parent=None):
        return finance.call('folder/create', dict(name=name, parent_id=parent,
                            operation_id=str(uuid4())))['folder_id']

    def state(tenant):
        return db.execute('SELECT state,acl_version FROM tenants WHERE id=?', (tenant,)).fetchone()

    # Leave Technology fully managed and give Finance two distinct vacancies.
    external = tech.call('folders')[0]['id']
    grant(tech, external, [(tech.state['member_id'], 3), (tech_employee, 3)])
    tech.call('member', dict(member_id=tech_employee, action='owner',
              acl_version=tech.call('member/handover?member_id=' + tech.state['member_id'])['acl_version']))
    other = client('employee', tech_tid)
    shared = finance.call('folders')[0]['id']
    grant(finance, shared, [(old, 3), (recipient, 3)])
    first, second = create('PrivateLedger'), create('HiddenRegister')
    inherited = create('InheritedNotes', first)
    grant(finance, first, [(old, 3), (successor, 1), (recipient, 2)])
    grant(finance, second, [(old, 3), (None, 1)])
    pending = finance.call('invite', dict(login='reviewer'))['member_id']
    freeze = ['freeze', '--login', 'owner']
    recover = ['recover', '--tenant-id', tid]
    command(*recover, '--preview', ok=False)
    initial = snapshot(*business)
    command(*freeze, ok=False)
    assert initial == snapshot(*business)
    command('system-admin', 'grant', '--login', 'reviewer')
    operator = client('reviewer')
    before = {tenant: state(tenant)[1] for tenant in (admin_tid, tid, tech_tid)}
    old_scope = applicant.call('session')['scope_version']
    paused = command(*freeze)
    assert tid in paused and admin_tid in paused and tech_tid not in paused
    assert state(tech_tid) == ('active', before[tech_tid]+1)
    assert all(state(t) == ('paused', before[t]+1) for t in (admin_tid, tid))
    assert other.call('folders')[0]['id'] == external
    assert applicant.call('session')['scope_version'] == old_scope+1
    assert applicant.call('session')['member_id'] is None
    finance.call('session', status=401)
    frozen = snapshot(*business, 'audit_logs')
    command(*freeze)
    assert frozen == snapshot(*business, 'audit_logs')
    view = preview()
    assert view['owner'] == dict(login='owner', member_id=old, valid=False)
    assert {c['member_id'] for c in view['candidates']} == {successor, recipient}
    assert pending not in str(view)
    assert view['missing_managers'] == [dict(folder_id=f, state='active') for f in sorted([first, second])]
    assert all(s not in str(view) for s in ('PrivateLedger', 'HiddenRegister', 'InheritedNotes'))
    print('PASS last system admin, repeat freeze, exact department scope and read-only preview')

    def submit(version, owner='applicant', assignments=None):
        if assignments is None:
            assignments = [(first, 'applicant'), (second, 'employee')]
        args = [*recover, '--owner', owner, '--acl-version', str(version)]
        for folder, login in assignments:
            args.extend(['--manager', folder + '=' + login])
        return args

    version = view['acl_version']
    for args in [
        [*recover, '--owner', 'applicant'], [*recover, '--acl-version', str(version)],
        [*recover, '--preview', '--owner', 'applicant'], [*recover, '--preview', '--manager', first+'=employee'],
        [*recover, '--preview', '--acl-version', str(version)], submit(0), submit(version, 'owner'),
        submit(version, 'reviewer'), submit(version, assignments=[]),
        submit(version, assignments=[(first, 'employee'), (first, 'employee')]),
        submit(version, assignments=[(first, 'employee'), (second, 'reviewer')]),
        *[submit(version, assignments=[(first, 'employee'), (bad, 'applicant')])
          for bad in (inherited, external, shared, str(uuid4()))],
        [*submit(version), '--manager', shared+'=applicant'],
    ]:
        command(*args, ok=False)
        assert frozen[:-1] == snapshot(*business)
    # A disabled and re-enabled successor still invalidates the earlier preview.
    command('freeze', '--login', 'applicant')
    assert state(tid) == ('paused', version+1)
    assert [c['member_id'] for c in preview()['candidates']] == [recipient]
    command(*submit(version+1), ok=False)
    command('unfreeze', '--login', 'applicant')
    assert state(tid) == ('paused', version+2)
    command(*submit(version), ok=False)
    # The same rule applies to platform account state changes in a paused department.
    for enabled in (False, True):
        account = next(u for u in operator.call('platform/users') if u['login']=='applicant')
        operator.call('platform/user/state', dict(login='applicant', enabled=enabled,
                      session_version=account['session_version']))
    current = preview()['acl_version']
    assert current == version+4
    command(*submit(version+2), ok=False)
    print('PASS strict flags, missing/extra/duplicate/inherited/foreign folders, disabled and stale candidates')

    ready = snapshot(*business)
    # Kill a writer waiting for the immediate transaction. No partial recovery.
    db.execute('BEGIN IMMEDIATE')
    try:
        with subprocess.Popen([*base, *submit(current)], stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, env=env) as proc:
            time.sleep(.25)
            assert proc.poll() is None
            proc.terminate()
            proc.wait(timeout=5)
    finally:
        db.rollback()
    assert ready == snapshot(*business)
    # Fail the last success event after the role, grants and department have changed.
    db.execute("""CREATE TRIGGER fail_recovery BEFORE INSERT ON audit_logs
                  WHEN NEW.action='tenant_recovered' AND NEW.result='ok'
                  BEGIN SELECT RAISE(ABORT,'fixture'); END""")
    try:
        assert '审计' in command(*submit(current), ok=False)
    finally:
        db.execute('DROP TRIGGER fail_recovery')
    assert ready == snapshot(*business)
    assert not one("SELECT count(*) FROM audit_logs WHERE action IN ('directory_manager_recovered','tenant_recovered') AND result='ok'")
    assert one("SELECT count(*) FROM audit_logs WHERE action='tenant_recovered' AND result='failed'") >= 1
    command(*submit(current))
    assert state(tid) == ('active', current+1)
    assert state(admin_tid)[0] == 'paused'
    committed = snapshot(*business)
    command(*submit(current), ok=False)
    assert committed == snapshot(*business)
    assert one("SELECT count(*) FROM audit_logs WHERE action='tenant_recovered' AND result='ok'") == 1
    print('PASS interrupted waiting writer, late audit rollback, retry and duplicate rejection')

    def grants(folder):
        return set(db.execute('SELECT member_id,level FROM folder_permissions WHERE folder_id=?', (folder,)))

    assert grants(first) == {(successor, 3), (recipient, 2)}
    assert grants(second) == {(recipient, 3), (None, 1)}
    assert grants(shared) == {(old, 3), (recipient, 3)}
    assert grants(inherited) == set()
    request = one("SELECT request_id FROM audit_logs WHERE action='tenant_recovered' AND result='ok'")
    events = db.execute("""SELECT action,resource_id,actor_type,actor_id,tenant_id FROM audit_logs
                           WHERE request_id=? AND result='ok' ORDER BY id""", (request,)).fetchall()
    assert {r[2:] for r in events} == {('deployment','uid:'+str(os.geteuid()),tid)}
    expected = [('member', old), ('owner', successor)]
    for folder, target in sorted([(first, successor), (second, recipient)]):
        expected.extend([('directory_manager_recovered', folder), ('folder_acl_changed', old),
                         ('folder_acl_changed', target)])
    assert [r[:2] for r in events] == [*expected, ('tenant_recovered', tid)]
    query = 'platform/audit?action=directory_manager_recovered&result=ok'
    page = operator.call(query)
    assert {row['resource_id'] for row in page['items']} == {first, second}
    query += '&' + urlencode({k: page[k] for k in ('snapshot_id', 'snapshot_max_id')}) + '&format=csv'
    with operator.opener.open(Request(origin+'/enterprise/'+query, headers=operator.headers), timeout=10) as response:
        body, footer = response.read().rsplit(b'#complete,', 1)
    assert footer == ('2,' + hashlib.sha256(body).hexdigest() + '\n').encode()
    exported = body.decode('utf-8-sig')
    rows = list(csv.DictReader(io.StringIO(exported)))
    assert {r['resource_id'] for r in rows} == {first, second}
    assert {r['request_id'] for r in rows} == {request}
    assert 'PrivateLedger' not in exported and 'applicant' not in exported
    print('PASS linked operator/department/member/folder audit rows, platform query and CSV export')

    command('unfreeze', '--login', 'owner')
    assert state(admin_tid)[0] == 'paused'
    current_owner = client('applicant', tid)
    original = client('owner', tid)
    assert original.call('member/handover?member_id='+old)['role']=='member'
    assert current_owner.call('member/handover?member_id='+successor)['role']=='owner'
    assert {r['id'] for r in original.call('folders')} == {shared, second}
    for folder in (first, second):
        original.call('folder/permissions?folder_id='+folder, status=404)
    assert original.call('folder/permissions?folder_id='+shared)['grants']
    assert client('owner', tech_tid).call('folder/permissions?folder_id='+external)['grants']
    print('PASS former owner cannot manage handed-over folders; unrelated management and all-member read preserved')
    if browser:
        subprocess.run(['node', Path(__file__).with_name('enterprise-recovery-browser.cjs')],
                       input=json.dumps(dict(origin=origin,password=password,tenant=tid)),
                       text=True,env=env,timeout=90,check=True)

    # With only a folder vacancy, changing the valid owner is never allowed.
    command('freeze', '--login', 'employee')
    only_folder = preview()
    assert only_folder['owner'] == dict(member_id=successor, login='applicant', valid=True)
    assert only_folder['missing_managers'] == [dict(folder_id=second, state='active')]
    version = only_folder['acl_version']
    command(*submit(version, 'owner', [(second, 'owner')]), ok=False)
    assert preview() == only_folder
    command(*submit(version, 'applicant', [(second, 'applicant')]))
    command('unfreeze', '--login', 'employee')
    assert grants(second) == {(successor, 3), (None, 1)}
    # In Technology the same person was temporarily suspended without any takeover.
    intact = preview(tech_tid)
    assert intact['owner']['valid'] and not intact['missing_managers']
    command('recover', '--tenant-id', tech_tid, '--owner', 'employee',
            '--acl-version', str(intact['acl_version']), ok=False)
    operator.call('platform/tenant/state', dict(tenant_id=tech_tid, enabled=True))
    restored = client('employee', tech_tid)
    assert restored.call('member/handover?member_id='+tech_employee)['role']=='owner'
    assert restored.call('folder/permissions?folder_id='+external)['grants']
    print('PASS valid owner protected, folder-only takeover, temporary suspension retains rights after ordinary resume')
