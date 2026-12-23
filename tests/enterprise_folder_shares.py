"""P2-10 control-plane checks on isolated HTTP sessions with a real control database."""
import json
import subprocess
import time
import urllib.parse
from pathlib import Path
from uuid import uuid4


def uid():
    return str(uuid4())


def verify(lead, owner, tech, employee, local_admin, client, db, compete, origin, password, env, browser):
    finance = owner.state['tenant_id']
    company = uid()
    invite = lead.org('', dict(operation_id=company, name='共享确认测试'))
    org = '/' + company
    endpoint = 'folder/shares'
    listing = endpoint + '?organization_id=' + company
    employee.select(finance)
    other = client(tenant=finance)

    def join(user):
        return user.org('/join', dict(organization_id=company, invite_code=invite['invite_code'],
                                       version=lead.org(org)['version']))['member']['id']

    def role(name):
        lead.org(org+'/members/'+finance, dict(version=lead.org(org)['version'], role=name), 'PUT')

    def folder(name, parent):
        return owner.call('folder/create', dict(name=name, parent_id=parent, operation_id=uid()))['folder_id']

    def grant(fid, level=None, custom=True):
        acl = owner.call('folder/permissions?folder_id='+fid)['acl_version']
        grants = [dict(member_id=owner.state['member_id'], level=3)] if custom else []
        if level:
            grants.append(dict(member_id=employee.state['member_id'], level=level))
        owner.call('folder/permissions', dict(folder_id=fid, custom=custom, grants=grants, acl_version=acl))

    def preview(fid):
        return 'folder/share-preview?folder_id='+fid+'&organization_id='+company

    def prepare(user, action, fid=None, share=None):
        if action == 'revoke':
            now = user.call(listing)
        else:
            now = user.call(preview(fid))
        body = dict(action=action, operation_id=uid(), acl_version=now['acl_version'],
                    organization_version=now['organization_version'])
        if action == 'apply':
            return dict(body, folder_id=fid, organization_id=company)
        body.update(share_id=share['share_id'], version=share['version'])
        if action == 'confirm':
            body.update(folder_ids=now['folder_ids'], recipient_ids=[r['tenant_id'] for r in now['recipients']])
        return body

    def find(share, user=owner):
        return next(row for row in user.call(listing)['shares'] if row['share_id']==share['share_id'])

    def state(share, value, ids=()):
        row = db.execute('SELECT state,permission,model_policy FROM folder_shares WHERE id=?',
                         (share['share_id'],)).fetchone()
        assert row == (value, 'viewer', '[]'), row
        assert sorted(ids) == [r[0] for r in db.execute(
            'SELECT folder_id FROM folder_share_scope WHERE share_id=? ORDER BY folder_id', (share['share_id'],))]

    def publish(fid):
        pending = owner.call(endpoint, prepare(owner, 'apply', fid))
        return owner.call(endpoint, prepare(owner, 'confirm', fid, pending))

    mid = join(owner)
    join(tech)
    role('editor')
    parent = owner.call('folders')[0]['id']
    root = folder('报销', parent)
    leaf = folder('指南', root)
    nested = folder('标准', leaf)
    private = folder('单据', root)
    grant(private)
    grant(parent, 3)
    target = dict(name='指南.md', folder_id=leaf, operation_id=uid())
    file = owner.call('upload?'+urllib.parse.urlencode({'target':json.dumps(target)}), b'ShareControlSeven49\n')
    search = dict(mode='quick',query='ShareControlSeven49')
    end = time.monotonic()+45
    while not owner.call('search',search)['hits']:
        assert time.monotonic()<end
        time.sleep(.15)
    body = prepare(employee, 'apply', root)
    employee.call(endpoint, dict(body, model_allowed=True), status=400)
    pending = employee.call(endpoint, body)
    assert employee.call(endpoint, body) == pending
    employee.call(endpoint, dict(body, folder_id=leaf), status=409)
    owner.call(endpoint, body, status=409)
    employee.call(endpoint, prepare(employee, 'apply', root), status=409)
    state(pending,'pending')
    assert find(pending)['requested_by']==employee.state['member_id']
    assert 'folder_id' not in find(pending,local_admin) and 'folder_id' not in find(pending,lead)
    assert not tech.call(listing)['shares']
    confirm = prepare(owner,'confirm',root,pending)
    employee.call(endpoint, confirm, status=403)
    local_admin.call(endpoint, confirm, status=404)
    for patch in [dict(folder_ids=[root]),dict(recipient_ids=[]),dict(version=18)]:
        owner.call(endpoint, dict(confirm, **patch), status=409)
    grant(parent, 2)
    owner.call(endpoint, confirm, status=409)
    owner.call(endpoint, prepare(owner,'confirm',root,pending), status=404)
    grant(parent, 3)
    confirm = prepare(owner,'confirm',root,pending)
    lead.call('platform/tenant/state', dict(tenant_id=tech.state['tenant_id'],enabled=False))
    owner.call(endpoint,confirm,status=409)
    lead.call('platform/tenant/state', dict(tenant_id=tech.state['tenant_id'],enabled=True))
    role('admin')
    owner.call(endpoint,confirm,status=409)
    state(pending,'pending')
    confirm = prepare(owner,'confirm',root,pending)
    # Simulate losing the audit write after all the permission changes in the transaction.
    initial = owner.call(listing)
    db.execute("""CREATE TRIGGER stop_confirmation AFTER INSERT ON audit_logs
        WHEN NEW.action='folder_share_confirmed' BEGIN SELECT RAISE(ABORT,'fixture'); END""")
    try:
        code = owner.call(endpoint,confirm,status=None)
        assert code in (500,503), code
    finally:
        db.execute('DROP TRIGGER stop_confirmation')
    assert owner.call(listing)==initial
    assert not db.execute('SELECT 1 FROM folder_share_operations WHERE operation_id=?',
                          (confirm['operation_id'],)).fetchone()
    state(pending,'pending')
    print('PASS failed audit leaves no approval, scope, ACL change or receipt')
    active, replay = compete(lambda:owner.call(endpoint,confirm),lambda:other.call(endpoint,confirm))
    assert active==replay==dict(share_id=pending['share_id'],version=2)
    assert db.execute("SELECT count(*) FROM audit_logs WHERE action='folder_share_confirmed' AND resource_id=?",
                      (active['share_id'],)).fetchone()==(1,)
    state(active,'active',[root,leaf,nested])
    tech.call(listing,status=409)
    tech = client(tenant=tech.state["tenant_id"])
    assert not tech.call('search',search)['hits']
    tech.call('file/preview?file_id='+file['id'],status=404)
    tech.call('file/download?file_id='+file['id'],status=404)
    print('PASS applicant and confirmer, stale ACL and organization, recipient changes, exact scope, concurrent retry, no recipient reads')
    fresh = folder('新增',leaf)
    state(active,'active',[root,leaf,nested,fresh])
    inner = publish(nested)
    grant(leaf)
    state(active,'active',[root])
    state(inner,'active',[nested])
    grant(leaf,custom=False)
    folder('不恢复',leaf)
    state(active,'active',[root])
    owner.call(endpoint,prepare(owner,'revoke',share=active),status=409)
    now = find(active)
    assert now['folder_ids']==[root] and now['version']==4
    tech.call(endpoint,prepare(tech,'revoke',share=now),status=404)
    withdraw = prepare(lead,'revoke',share=now)
    result = lead.call(endpoint,withdraw)
    assert result==lead.call(endpoint,withdraw)
    assert owner.call(endpoint,confirm)==active
    state(active,'revoked')
    replacement = publish(root)
    assert replacement['share_id']!=active['share_id'] and leaf in find(replacement)['folder_ids']
    local_admin.call(endpoint,prepare(local_admin,'revoke',share=replacement))
    state(replacement,'revoked')
    print('PASS inheritance, explicit nested share, no re-expansion, withdrawal without folder access, historical receipt, new ID')
    another = publish(root)
    waiting = employee.call(endpoint,prepare(employee,'apply',leaf))
    role('viewer')
    for row in (inner,another,waiting):
        state(row,'revoked')
    role('editor')
    another = publish(root)
    lead.org(org+'/members/'+tech.state['tenant_id'],dict(version=lead.org(org)['version'],role='editor'),'PUT')
    tech_folder = tech.call('folders')[0]['id']
    tech_request = tech.call(endpoint,prepare(tech,'apply',tech_folder))
    separate = tech.call(endpoint,prepare(tech,'confirm',tech_folder,tech_request))
    initial = owner.call(listing)
    leave = dict(version=initial['organization_version'])
    db.execute("""CREATE TRIGGER stop_withdrawal AFTER INSERT ON audit_logs
        WHEN NEW.action='folder_share_revoked' BEGIN SELECT RAISE(ABORT,'fixture'); END""")
    try:
        code = owner.org(org+'/leave',leave,status=None)
        assert code in (500,503), code
    finally:
        db.execute('DROP TRIGGER stop_withdrawal')
    assert owner.call(listing)==initial
    owner.org(org+'/leave',leave)
    owner.call(listing,status=404)
    state(separate,'active',[tech_folder])
    print('PASS failed withdrawal retains membership, successful leave preserves another source')
    assert join(owner)!=mid
    role('editor')
    state(another,'revoked')
    another = publish(root)
    lead.org(org+'/members/'+finance+'?version='+str(lead.org(org)['version']),None,'DELETE')
    state(another,'revoked')
    join(owner)
    role('editor')
    state(separate,'active',[tech_folder])
    tech.call(endpoint,prepare(tech,'revoke',share=separate))
    state(separate,'revoked')
    print('PASS role downgrade revokes active and pending, leave, rejoin and removal')
    outer = publish(root)
    branch = folder('删除测试',root)
    sub = folder('待确认',branch)
    inner = publish(branch)
    pending = owner.call(endpoint,prepare(owner,'apply',sub))
    owner.call('folder/delete',dict(folder_id=branch))
    for row in (inner,pending):
        state(row,'revoked')
    assert not {branch,sub}.intersection(find(outer)['folder_ids'])
    employee.call(endpoint,prepare(employee,'revoke',share=find(outer)))
    state(outer,'revoked')
    raced = prepare(owner,'apply',root)
    codes = compete(lambda:owner.call(endpoint,raced,status=None),
                    lambda:other.call(endpoint,dict(raced,operation_id=uid()),status=None))
    assert sorted(codes)==[200,409]
    only, = owner.call(listing)['shares']
    owner.call(endpoint,prepare(owner,'revoke',share=only))
    state(only,'revoked')
    assert not list(db.execute('PRAGMA foreign_key_check'))
    print('PASS nested deletion, manager withdrawal, competing applications, foreign keys')
    if browser:
        subprocess.run(['node',Path(__file__).with_name('enterprise-share-preview-browser.cjs')],
                       input=json.dumps(dict(origin=origin,password=password,finance=finance,
                                             route=preview(root),folder_id=root,organization_id=company)),
                       text=True,env=env,check=True,timeout=90)
        assert not owner.call(listing)['shares'] and not list(db.execute('SELECT * FROM folder_share_scope'))
