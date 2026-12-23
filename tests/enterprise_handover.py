"""P2-7 handover checks. Reuse the organization fixture and its real HTTP sessions."""
import json
import subprocess
from pathlib import Path
from uuid import uuid4


def check_handover(db, snapshot, administration, finance, technology, employee, delegate,
                   origin, password, env, browser, new_client, compete):
    employee.select(finance.state['tenant_id'])
    pending = administration.call('invite', {'login': 'employee'})['member_id']
    user = next(row for row in administration.call('platform/users') if row['login'] == 'employee')
    platform = 'platform/user/handover?user_id=' + user['id']
    review = 'member/handover?member_id='
    mid = employee.state['member_id']
    other = next(row for row in employee.state['memberships']
                 if row['tenant_id'] == technology.state['tenant_id'])['member_id']

    def folder(name, manager, parent=None):
        return finance.call('folder/create', dict(name=name, manager_id=manager, parent_id=parent,
                                                  operation_id=str(uuid4())))['folder_id']

    private = folder('薪资复核', mid)
    shared = folder('差旅报销', finance.state['member_id'])
    child = folder('继承子目录', None, shared)
    grants = [{'member_id': member, 'level': 3} for member in (finance.state['member_id'], mid)]
    finance.call('folder/permissions', dict(folder_id=shared, custom=True, grants=grants,
                                             acl_version=finance.call('folder/permissions?folder_id='+shared)['acl_version']))
    technology.call('folder/create', dict(name='薪资复核', parent_id=None, manager_id=other,
                                           operation_id=str(uuid4())))
    business = ('users', 'tenants', 'tenant_members', 'folders', 'folder_permissions', 'sessions',
                'enterprise_api_keys', 'enterprise_online_jobs', 'enterprise_artifact_jobs',
                'organization_tenant_members', 'organization_join_requests')
    counts = {'managed_count', 'sole_count', 'pending_sole_count', 'active_jobs', 'live_keys'}
    before = snapshot(*business, 'audit_logs')
    system_view = administration.call(platform)
    assert set(system_view) == {'user_id', 'enabled', 'is_system_admin', 'session_version', 'departments'}
    assert system_view['session_version'] == user['session_version'] and system_view['enabled']
    assert not system_view['is_system_admin'] and system_view['user_id'] == user['id']
    details = {row['member_id']: row for row in system_view['departments']}
    assert len(details) == 3 and set(details) == {mid, other, pending}
    for row in details.values():
        assert set(row) == {'tenant_id', 'name', 'state', 'member_id', 'member_state', 'role'} | counts
    assert details[mid]['managed_count'] == 2 and details[mid]['sole_count'] == 1
    assert details[other]['managed_count'] == details[other]['sole_count'] == 1
    assert details[pending]['member_state'] == 'invited' and all(details[pending][k] == 0 for k in counts)
    owner_view = finance.call(review + mid)
    assert set(owner_view) == {'member_id', 'role', 'state', 'enabled', 'acl_version', 'folders'} | counts
    assert owner_view['folders'] == [dict(folder_id=shared, name='差旅报销', sole_manager=False)]
    assert private not in str(owner_view) and owner_view['sole_count'] == 1
    assert administration.call(review + pending)['folders'] == []
    admin_view = delegate.call(review + mid)
    assert admin_view['folders'] == [] and admin_view['managed_count'] == 2
    assert delegate.call(review + delegate.state['member_id'])['role'] == 'admin'
    own = employee.call(review + mid)
    assert {x['folder_id']: x['sole_manager'] for x in own['folders']} == {shared: False, private: True}
    assert technology.call(review + other)['folders'] == []
    permissions = finance.call('folder/permissions?folder_id=' + shared)
    assert set(permissions) == {'grants', 'subjects', 'acl_version'}
    assert permissions['acl_version'] == own['acl_version'] == owner_view['acl_version']
    assert {(g['member_id'],g['level']) for g in permissions['grants']} == {(g['member_id'],3) for g in grants}
    assert {m[1] for m in permissions['subjects']} == {'applicant','employee','owner'}
    assert snapshot(*business, 'audit_logs') == before
    print('PASS real GETs, exact fields, multi-department identity, hidden folder, invitation, unchanged DB')

    for client in (delegate, employee):
        client.call(platform, status=403)
        client.call(review + finance.state['member_id'], status=404)
        client.call(review + other, status=404)
    employee.call(review + delegate.state['member_id'], status=404)
    employee.call('members', status=403)
    finance.call('folder/permissions?folder_id=' + private, status=404)
    finance.call(review + mid + '&member_id=' + other, status=400)
    finance.call(review + mid + '&tenant_id=' + technology.state['tenant_id'], status=400)
    administration.call(platform + '&actor=other', status=400)
    assert snapshot(*business) == before[:-1]
    print('PASS cross-department and peer denials, strict identity parameters, no business writes')

    if browser:
        subprocess.run(['node', Path(__file__).with_name('enterprise-handover-browser.cjs')],
                       input=json.dumps(dict(origin=origin,password=password,finance=finance.state['tenant_id'],
                                             tech=technology.state['tenant_id'])),text=True,env=env,
                       timeout=120,check=True)
        assert snapshot(*business[:5]) == before[:5]

    permissions = 'folder/permissions'
    grant_path = permissions + '?folder_id='
    finance_id = finance.state['tenant_id']
    fid = finance.state['member_id']
    admin_id = delegate.state['member_id']
    tracked = (*business, 'enterprise_job_suspensions', 'enterprise_job_stop_reasons')

    def one(sql, *args):
        return db.execute(sql, args).fetchone()[0]

    def version():
        return one('SELECT acl_version FROM tenants WHERE id=?', finance_id)

    def events(action, resource):
        return one("SELECT count(*) FROM audit_logs WHERE action=? AND resource_id=? AND result='ok'",
                   action, resource)

    def remove(who, member):
        return dict(member_id=member, action='remove', acl_version=who.call(review+member)['acl_version'])

    def change(who, target, permissions):
        return dict(folder_id=target, custom=True, grants=permissions,
                    acl_version=who.call(grant_path+target)['acl_version'])

    def rollback(who, path, body, action):
        initial = snapshot(*tracked, 'audit_logs')
        db.execute(f"""CREATE TRIGGER reject_success BEFORE INSERT ON audit_logs
                     WHEN NEW.action='{action}' AND NEW.result='ok' BEGIN SELECT RAISE(ABORT,'test'); END""")
        try:
            assert who.call(path, body, status=503)['error']['code'] == 'audit_unavailable'
        finally:
            db.execute('DROP TRIGGER reject_success')
        assert snapshot(*tracked, 'audit_logs') == initial

    def seed(member, folder_id):
        key, job = str(uuid4()), str(uuid4())
        db.execute("""INSERT INTO enterprise_api_keys(id,tenant_id,member_id,user_id,name,digest,prefix,created_at)
                   SELECT ?,tenant_id,id,user_id,'fixture',?,'fixture',1 FROM tenant_members WHERE id=?""",
                   (key, str(uuid4()), member))
        db.execute("""INSERT INTO enterprise_online_jobs(id,tenant_id,member_id,user_id,folder_id,state)
                   SELECT ?,tenant_id,id,user_id,?,'active' FROM tenant_members WHERE id=?""",
                   (job, folder_id, member))
        return key, job

    def resources(ids):
        return db.execute("""SELECT k.revoked_at IS NOT NULL,j.state,j.scope_version
                          FROM enterprise_api_keys k JOIN enterprise_online_jobs j ON k.member_id=j.member_id
                          WHERE k.id=? AND j.id=?""", ids).fetchone()

    # Reject stale, malformed and unscoped requests without changing business rows.
    original = snapshot(*tracked)
    rows = finance.call('members')
    assert {row['acl_version'] for row in rows} == {version()}
    assert {row['id'] for row in rows} == {fid, mid, admin_id}
    delegate.call('member', finance.role_change(mid, 'admin'), status=403)
    employee.call('members', status=403)
    rollback(finance, 'member', finance.role_change(admin_id, 'member'), 'member')
    for path, body in [('member',dict(member_id=mid,action='admin')),
                       ('member',dict(member_id=admin_id,action='member')),
                       ('member',dict(member_id=mid,action='remove')),
                       ('member',dict(member_id=admin_id,action='owner')),
                       (permissions,dict(folder_id=private,custom=True,grants=[grants[0]]))]:
        who = employee if path == permissions else finance
        for extras in [{}, {'acl_version':0}, {'acl_version':None}, {'acl_version':1.5},
                       {'acl_version':True}, {'acl_version':'1'}, {'acl_version':version(),'actor':fid}]:
            assert who.call(path, dict(body,**extras), status=400)['error']['code'] == 'invalid_request'
        assert who.call(path, dict(body,acl_version=version()-1),status=409)['error']['code']=='conflict'
    assert finance.call('member',remove(finance,mid),status=409)['error']['code']=='manager_required'
    finance.call(permissions,dict(folder_id=child,custom=True,grants=grants),status=400)
    finance.call(permissions,dict(folder_id=shared,custom=True,grants=[*grants,grants[0]],
                                  acl_version=version()),status=400)
    assert snapshot(*tracked)==original
    print('PASS invalid and stale versions, sole manager guard, unchanged business rows')

    # P2-8. Ordinary grants must not come back through another manager's old form.
    permissions_before = employee.call(grant_path + shared)['grants']
    for principal, level in [(admin_id, 1), (None, 2)]:
        proposal = change(finance, shared, [*grants, dict(member_id=principal, level=level)])
        finance.call(permissions, proposal)
        old = employee.call(grant_path + shared)
        stale = dict(folder_id=shared, custom=True, grants=old['grants'])
        for folder_id in (shared, child):
            delegate.call('files?folder_id=' + folder_id)
        delegate.call(grant_path + shared, status=404)
        if browser and principal == admin_id:
            subprocess.run(['node', Path(__file__).with_name('enterprise-handover-browser.cjs')],
                           input=json.dumps(dict(origin=origin, password=password, finance=finance_id,
                                                 ordinary=True)), text=True, env=env, timeout=100, check=True)
        else:
            finance.call(permissions, change(finance, shared, grants))
        assert version() == old['acl_version'] + 1
        revoked = snapshot(*tracked)
        successes = events('folder_acl_changed', shared)
        for extra, status in [({}, 400), ({'acl_version': old['acl_version']}, 409)]:
            employee.call(permissions, dict(stale, **extra), status=status)
        assert snapshot(*tracked) == revoked
        assert events('folder_acl_changed', shared) == successes
        assert employee.call(grant_path + shared)['grants'] == permissions_before
        for folder_id in (shared, child):
            delegate.call('files?folder_id=' + folder_id, status=404)
    print('PASS two managers, ordinary and department-wide grants, inherited denial, no stale write or success audit')

    # End only Finance. Include a job and a key created after the checklist was read.
    replace = change(employee,private,[grants[0]])
    rollback(employee,permissions,replace,'folder_acl_changed')
    employee.call(permissions,replace)
    assert finance.call(grant_path+private)['grants']==[grants[0]]
    retire=remove(finance,mid)
    old_version=version()
    late=seed(mid,shared)
    tech=new_client('employee',technology.state['tenant_id'])
    tech_folder=one("SELECT folder_id FROM folder_permissions WHERE member_id=?",other)
    retained=seed(other,tech_folder)
    old_scope=employee.call('session')['scope_version']
    rollback(finance,'member',retire,'remove')
    finance.call('member',retire)
    assert version()==old_version+1 and events('remove',mid)==1
    assert resources(late)==(1,'disabled',2) and resources(retained)==(0,'active',1)
    assert not one('SELECT count(*) FROM folder_permissions WHERE member_id=?',mid)
    assert tech.call('session')['member_id']==other
    current=employee.call('session')
    assert current['member_id'] is None and current['scope_version']==old_scope+1
    finance.call(review + mid,status=404)
    left = administration.call(platform)['departments']
    assert {row['member_id'] for row in left} == {other,pending}
    assert next(row for row in left if row['member_id']==other) == dict(details[other],active_jobs=1,live_keys=1)
    replacement=finance.call('invite',dict(login='employee'))['member_id']
    assert replacement!=mid
    finance.call('member',retire,status=404)
    assert finance.call(review+replacement)['state']=='invited' and events('remove',mid)==1
    print('PASS audit failure rollback, late job/key, selected session cleared, second department and new invitation intact')

    # An old withdrawal must not retire someone who has since accepted.
    withdrawal=remove(finance,replacement)
    employee.call('accept',dict(member_id=replacement))
    assert finance.call('member',withdrawal,status=409)['error']['code']=='conflict'
    assert finance.call(review+replacement)['state']=='active'
    assert not events('remove',replacement)
    cancel=remove(administration,pending)
    accepted,withdrawn=compete(lambda:employee.call('accept',dict(member_id=pending),status=None),
                               lambda:administration.call('member',cancel,status=None))
    assert (accepted,withdrawn) in ((404,200),(200,409)),(accepted,withdrawn)
    assert events('remove',pending)+events('membership_accepted',pending)==1
    assert one('SELECT state FROM tenant_members WHERE id=?',pending)==('ended' if withdrawn==200 else 'active')
    print('PASS invitation acceptance versus withdrawal, no stale removal')

    # Hand over a folder while the proposed successor is frozen or removed.
    user=next(u for u in administration.call('platform/users') if u['login']=='reviewer')
    rid=finance.call('invite',dict(login='reviewer'))['member_id']
    reviewer=new_client('reviewer')
    reviewer.call('accept',dict(member_id=rid))
    reviewer.select(finance_id)
    personal=seed(rid,shared)
    solo=[dict(member_id=rid,level=3)]
    finance.call(permissions,change(finance,shared,[grants[0],dict(member_id=rid,level=1)]))
    freeze=dict(login='reviewer',enabled=False,session_version=user['session_version'])
    state='platform/user/state'
    rollback(administration,state,freeze,'user_frozen')
    administration.call(state,dict(login='reviewer',enabled=False),status=400)
    administration.call(state,freeze)
    assert resources(personal)[:2]==(1,'disabled')
    administration.call(state,dict(freeze,enabled=True),status=409)
    # Retain the exact frozen grant. Attempts to create or upgrade one fail.
    frozen=finance.call(grant_path+shared)
    preserved=frozen['grants']
    finance.call(permissions,dict(folder_id=shared,custom=True,grants=preserved,acl_version=frozen['acl_version']))
    finance.call(permissions,change(finance,shared,[grants[0],*solo]),status=404)
    finance.call(permissions,change(finance,private,[grants[0],*solo]),status=404)
    assert finance.call(grant_path+shared)['grants']==preserved
    administration.call(state,dict(freeze,enabled=True,session_version=freeze['session_version']+1))
    assert resources(personal)[:2]==(1,'disabled')
    reviewer=new_client('reviewer',finance_id)
    freeze['session_version']+=2
    for kind in ['freeze','remove']:
        proposal=change(finance,shared,solo)
        target=remove(finance,rid)
        count=events('folder_acl_changed',shared)
        frozen_count=events('user_frozen',user['id'])
        base=version()
        changed,blocked=compete(lambda:finance.call(permissions,proposal,status=None),
            lambda:administration.call(state,freeze,status=None) if kind=='freeze'
            else delegate.call('member',target,status=None))
        assert sorted([changed,blocked])==[200,409],(changed,blocked)
        assert version()==base+1
        assert events('folder_acl_changed',shared)==count+(changed==200)
        assert events('remove',rid)==int(kind=='remove' and blocked==200)
        assert events('user_frozen',user['id'])==frozen_count+int(kind=='freeze' and blocked==200)
        assert resources(personal)[:2]==(1,'disabled') and resources(retained)==(0,'active',1)
        assert one("SELECT count(*) FROM tenant_members WHERE tenant_id=? AND role='owner' AND state='active'",finance_id)==1
        if changed==200:
            assert reviewer.call(grant_path+shared)['grants']==solo
            reviewer.call(permissions,change(reviewer,shared,[grants[0]]))
        elif kind=='freeze':
            assert one("SELECT count(*) FROM sessions WHERE user_id=?",user['id'])==0
            administration.call(state,dict(freeze,enabled=True,session_version=freeze['session_version']+1))
            reviewer=new_client('reviewer',finance_id)
        else:
            assert reviewer.call('session')['member_id'] is None
        remaining = finance.call(grant_path+shared)['grants']
        assert [g for g in remaining if g['level']==3]==[grants[0]]
        if kind=='remove':
            assert remaining==[grants[0]]
    print('PASS frozen grants, stale reactivation, concurrent handover versus freeze/removal, single commit')

    # Replay a committed request, including after the original owner gets the role back.
    owner_resources=seed(fid,private)
    next_resources=seed(admin_id,shared)
    transfer=dict(action='owner',member_id=admin_id,acl_version=finance.call(review+fid)['acl_version'])
    rollback(finance,'member',transfer,'owner')
    original=snapshot('folder_permissions','sessions')
    finance.call('member',transfer)
    finance.call('member',transfer,status=403)
    assert finance.call(review+fid)['role']=='admin'
    assert delegate.call(review+admin_id)['role']=='owner'
    assert events('owner',admin_id)==1 and version()==transfer['acl_version']+1
    assert snapshot('folder_permissions','sessions')==original
    assert resources(owner_resources)==resources(next_resources)==(0,'active',2)
    delegate.call('member',dict(action='owner',member_id=fid,acl_version=version()))
    finance.call('member',transfer,status=409)
    assert events('owner',admin_id)==1 and resources(owner_resources)==resources(next_resources)==(0,'active',3)
    print('PASS owner role, task versions, grants, keys and sessions, replay rejected before and after transfer back')

    if browser:
        # Either winner in the removal race leads to the same UI precondition.
        if one('SELECT state FROM tenant_members WHERE id=?',rid)=='ended':
            rid=finance.call('invite',dict(login='reviewer'))['member_id']
            reviewer.call('accept',dict(member_id=rid))
        baseline=events('owner',admin_id)
        promotions, demotions = events('admin', rid), events('member', rid)
        subprocess.run(['node',Path(__file__).with_name('enterprise-handover-browser.cjs')],
                       input=json.dumps(dict(origin=origin,password=password,finance=finance_id,
                                             tech=technology.state['tenant_id'],write=True)),
                       text=True,env=env,timeout=120,check=True)
        assert events('owner',admin_id)==baseline+1
        assert (events('admin', rid), events('member', rid)) == (promotions + 2, demotions + 2)
        assert events('remove',rid)==events('remove',replacement)==1
        assert delegate.call(review+admin_id)['role']=='owner'
        assert any(g['member_id']==admin_id and g['level']==3 for g in delegate.call(grant_path+shared)['grants'])
        assert resources(retained)==(0,'active',1)
        print('PASS browser writes match final roles, folder grants, membership, jobs, keys and audit counts')


def check_departure_download(finance, technology, employee, peer, origin):
    """End one membership while the same employee downloads a large original."""
    import hashlib
    import http.client
    import urllib.parse
    import urllib.request

    def create(owner, reader, content):
        folder = owner.call('folder/create', dict(name='交接原件', parent_id=None,
                                                  operation_id=str(uuid4())))['folder_id']
        panel = owner.call('folder/permissions?folder_id=' + folder)
        owner.call('folder/permissions', dict(folder_id=folder, acl_version=panel['acl_version'],
                   custom=True, grants=[dict(member_id=owner.state['member_id'], level=3),
                                        dict(member_id=reader.state['member_id'], level=1)]))
        target = dict(folder_id=folder, name='交接清单.txt', operation_id=str(uuid4()))
        item = owner.call('upload?' + urllib.parse.urlencode({'target': json.dumps(target)}), content)
        return 'file/download?file_id=' + item['id']

    def download(reader, path):
        request = urllib.request.Request(origin + '/enterprise/' + path, headers=reader.headers)
        return reader.opener.open(request, timeout=30)

    # Exceed the loopback socket buffers. Already queued bytes may still arrive
    # after revocation, so check truncation and fresh requests independently.
    content = (b'FinanceDemo729 ' * 255 + b'\n') * 4096
    retained = b'TechnologyDemo384\n'
    route = create(finance, employee, content)
    other = create(technology, peer, retained)
    with download(employee, route) as allowed:
        assert allowed.read() == content
    with download(employee, route) as stream:
        assert int(stream.headers['Content-Length']) == len(content)
        request_id = stream.headers['x-request-id']
        prefix = stream.read(65536)
        assert prefix == content[:65536]
        member = employee.state['member_id']
        review = finance.call('member/handover?member_id=' + member)
        finance.call('member', dict(member_id=member, action='remove', acl_version=review['acl_version']))
        try:
            stream.read()
        except http.client.IncompleteRead as exc:
            received = prefix + exc.partial
        else:
            raise AssertionError('Download completed despite departure')
    assert len(received) < len(content) and received == content[:len(received)]
    status = employee.call(route, status=None)
    assert status in (401, 403, 404, 409), status
    with download(peer, other) as valid:
        assert valid.read() == retained
    with download(finance, route) as valid:
        assert valid.read() == content
    print('PASS departure interrupted download, other membership and original intact',
          request_id, len(received), len(content), status, hashlib.sha256(content).hexdigest())
