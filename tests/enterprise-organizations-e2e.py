"""P2-1. Real HTTP sessions on a disposable instance, no live directory or model."""
import argparse
import concurrent.futures
import hashlib
import http.cookiejar
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request
from uuid import uuid4
from enterprise_test_component import synthetic_component


def uid():
    return str(uuid4())


def exercise(binary, root, browser, handover=False, recovery=False, departure_download=False, access=False, joint=False, share_preview=False, shares=False, model=None, sharing_ui=False, live=None, limits=False):
    data = root / 'data'
    password = secrets.token_urlsafe(24)
    env = dict(os.environ, SAG_ENTERPRISE_DOCLING_BUNDLE=str(synthetic_component(root)),
               APPDATA=str(root / 'config'), XDG_CONFIG_HOME=str(root / 'config'))

    def cli(*args):
        return subprocess.check_output([binary, 'enterprise', '--data-dir', data, *args],
                                       input=password + '\n', text=True, env=env, timeout=60).strip().split()[-1]

    admin = cli('init', '--login', 'owner', '--tenant', '行政部', '--system-admin', '--password-stdin')
    finance, tech = uid(), uid()
    for name in ('employee', 'reviewer', 'applicant'):
        cli('add-user', '--login', name, '--password-stdin')
    for tid, name in [(finance, '财务部'), (tech, '技术部')]:
        cli('add-tenant', '--tenant-id', tid, '--tenant', name, '--owner', 'owner')
    if live:
        subprocess.run([binary,'enterprise','--data-dir',data,'configure-model','--tenant-id',tech,
                       '--kind','answer','--url',live['base'],'--model',live['model'],'--key-stdin'],
                       check=True,env=env,input=live['key']+'\n',text=True,stdout=subprocess.DEVNULL,timeout=45)
    elif model:
        for kind in ('answer','jev'):
            cli('configure-model','--tenant-id',tech,'--kind',kind,'--url',model.base,
                '--model','fixture-'+kind,'--key-stdin')
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = str(sock.getsockname()[1])
    origin = 'http://127.0.0.1:' + port
    server = subprocess.Popen([binary, 'enterprise', '--data-dir', data, 'serve', '--port', port],
                              env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    db = sqlite3.connect(data / 'control.sqlite', isolation_level=None)

    class Client:
        def __init__(self, name='owner', tenant=None):
            self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
            self.headers = {'Origin': origin}
            self.state = self.call('login', dict(login=name, password=password))
            if tenant:
                self.select(tenant)

        def select(self, tid):
            self.state = self.call('switch', dict(tenant_id=tid, scope_version=self.state['scope_version']))
            self.headers.update({'X-Sag-Tenant': tid, 'X-Sag-Scope': str(self.state['scope_version'])})

        def call(self, path, body=None, method=None, status=200):
            headers = self.headers.copy()
            if isinstance(body, bytes):
                headers['Content-Type'] = 'application/octet-stream'
            elif body is not None:
                headers['Content-Type'] = 'application/json'
                body = json.dumps(body).encode()
            request = urllib.request.Request(origin + '/enterprise/' + path, method=method, headers=headers,
                                              data=body)
            try:
                response = self.opener.open(request, timeout=20)
            except urllib.error.HTTPError as ex:
                response = ex
            with response:
                value = json.load(response)
                assert response.code == status or status is None, (path, status, response.code, value.get('error') if isinstance(value,dict) else '')
                return value if status else response.code

        def role_change(self, mid, role):
            row = next(m for m in self.call('members') if m['id'] == mid)
            return dict(member_id=mid, action=role, acl_version=row['acl_version'])

        def org(self, path='', *args, **kwargs):
            return self.call('organizations' + path, *args, **kwargs)

    def snapshot(*names):
        return [list(db.execute('SELECT * FROM ' + t + ' ORDER BY rowid')) for t in names]

    def organizations():
        return snapshot('organizations', 'organization_tenant_members', 'organization_join_requests')

    def employees():
        return snapshot('tenant_members', 'folders', 'folder_permissions')

    def compete(first, second):
        start = threading.Barrier(2, timeout=10)

        def fire(action):
            start.wait()
            return action()

        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            return list(pool.map(fire, (first, second)))

    def pending_review():
        company = uid()
        issued = a.org('', dict(operation_id=company, name='隔离审批验证'))
        a.org('/' + company, dict(version=1, require_approval=True), 'PUT')
        request = t.org('/join-request', dict(organization_id=company, invite_code=issued['invite_code'],
                                              version=2))['request']['id']
        return company, request, f'/{company}/join-requests/{request}/review'

    def check_review(company, request, state):
        expected = 3 if state == 'pending' else 4
        assert a.org('/' + company)['version'] == expected
        assert db.execute('SELECT status FROM organization_join_requests WHERE id=?', (request,)).fetchone() == (state,)
        links = list(db.execute('SELECT role FROM organization_tenant_members WHERE organization_id=? AND tenant_id=?',
                                (company, tech)))
        assert links == ([('editor',)] if state == 'approved' else [])
        reviews = list(db.execute("""SELECT id,action FROM audit_logs WHERE resource_id=? AND result='ok'
                                     AND action IN ('organization_join_approved','organization_join_rejected')""",
                                  (request,)))
        assert [action for _, action in reviews] == ([] if state == 'pending' else ['organization_join_' + state])
        return reviews[0][0] if reviews else None

    try:
        for _ in range(100):
            try:
                with socket.create_connection(('127.0.0.1', int(port)), .2):
                    break
            except OSError:
                assert server.poll() is None
                time.sleep(.1)
        a, f, t = [Client(tenant=i) for i in (admin, finance, tech)]
        reader, reviewer, applicant = [Client(i) for i in ('employee', 'reviewer', 'applicant')]
        for who, name, owner, tid in [(reader,'employee',f,finance), (reader,'employee',t,tech),
                                      (reviewer,'reviewer',a,admin), (applicant,'applicant',f,finance)]:
            mid = owner.call('invite', dict(login=name))['member_id']
            who.state = who.call('accept', dict(member_id=mid))
            if who != reader:
                owner.call('member', owner.role_change(mid, 'admin'))
            who.select(tid)
        for owner in (f,t):
            owner.call('folder/create', dict(name='部门资料', parent_id=None, operation_id=uid()))
        if limits:
            from enterprise_permission_limits import run
            run(f, t, reader, applicant, Client, db, compete, password, origin, browser)
            return
        if sharing_ui:
            from enterprise_sharing_ui import verify
            verify(a, f, t, reader, model, origin, password, env, live)
            return
        if model:
            from enterprise_shared_reads import verify
            verify(a, f, t, reader, model, data, origin, password, env, browser)
            return
        if shares:
            from enterprise_folder_shares import verify
            verify(a, f, t, reader, applicant, Client, db, compete, origin, password, env, browser)
            return
        if share_preview:
            from enterprise_share_preview import verify
            verify(a, f, t, reader, applicant, snapshot, origin, password, env, browser)
            return
        if joint:
            mid = next(row['id'] for row in f.call('members') if row['login'] == 'employee')
            folder, = f.call('folders')
            topic = folder['id']
            start = f.call('folder/permissions?folder_id='+topic)['acl_version']
            other = t.call('folder/permissions?folder_id='+t.call('folders')[0]['id'])
            cutoff = db.execute('SELECT max(id) FROM audit_logs').fetchone()[0]
            subprocess.run(['node', Path(__file__).with_name('enterprise-permissions-joint-browser.cjs')],
                           input=json.dumps(dict(origin=origin, password=password, finance=finance, tech=tech,
                                                 folder=topic, mid=mid, version=start)), env=env, text=True,
                           check=True, timeout=180)
            end = f.call('folder/permissions?folder_id='+topic)
            assert end['grants'] == [dict(member_id=f.state['member_id'], level=3)]
            assert end['acl_version'] == start + 5
            assert next(m['role'] for m in f.call('members') if m['id']==mid) == 'member'
            assert other == t.call('folder/permissions?folder_id='+t.call('folders')[0]['id'])
            changes = list(db.execute("""SELECT action, resource_id, actor_id FROM audit_logs
                WHERE id>? AND tenant_id=? AND action IN ('admin','member','folder_acl_changed')
                AND result='ok' ORDER BY id""", (cutoff, finance)))
            actor = f.state['member_id']
            grant = ('folder_acl_changed', topic, actor)
            assert changes == [('admin', mid, actor), grant, ('member', mid, actor), grant, grant], changes
            original = data/'tenants'/finance/'web-library'/'部门资料'/'joint.txt'
            assert original.read_bytes() == b'Joint access check 7289'
            assert not (data/'tenants'/tech/'web-library'/'部门资料'/'joint.txt').exists()
            print('PASS five permission versions and audit entries, final grants, source bytes, separate department')
            return
        if access:
            from enterprise_folder_access import check_access
            check_access(a, f, t, reader, applicant, reviewer, snapshot, origin, password, env, browser)
            return
        if departure_download:
            from enterprise_handover import check_departure_download
            check_departure_download(f, t, Client('employee', finance), reader, origin)
            return
        if recovery:
            from enterprise_recovery import check_recovery
            check_recovery(binary, data, env, db, snapshot, Client, a, f, t, reader, applicant,
                           origin, password, browser)
            return
        if handover:
            from enterprise_handover import check_handover
            check_handover(db, snapshot, a, f, t, reader, applicant, origin, password, env, browser, Client, compete)
            return
        if browser:
            subprocess.run(['node', Path(__file__).with_name('enterprise-organizations-browser.cjs')],
                           input=json.dumps(dict(origin=origin, password=password, admin=admin, finance=finance,
                                                 tech=tech)), env=env, text=True, check=True, timeout=150)
            return

        before = employees()
        oid, other = uid(), uid()
        path = '/' + oid
        create = dict(operation_id=oid, name=' 合成公司 ')
        reader.org('', create, status=403)
        a.org('', dict(create, tenant_id=tech), status=400)
        response = a.org('', create)
        code = response['invite_code']
        assert len(code)==16 and response['organization']['name']=='合成公司' and response['organization']['version']==1
        assert 'invite_code' not in a.org('', create)
        f.org('', create, status=409)
        f.org(path, status=404)
        assert not f.org()
        a.org('', dict(operation_id=other, name='第二家公司'))
        a.org(path + '/members/' + admin, dict(role='viewer', version=1), 'PUT', 409)
        a.org(path + '/leave', dict(version=1), status=409)
        reader.org('/preview', dict(invite_code=code), status=403)
        join = dict(invite_code=code, organization_id=oid, version=1)
        f.org('/join', dict(join, organization_id=other), status=404)
        f.org('/join', dict(join, role='admin'), status=400)
        assert int(code,16)>=0 and hashlib.sha256(code.encode()).hexdigest() == db.execute(
            'SELECT invite_code_digest FROM organizations WHERE id=?', (oid,)).fetchone()[0]
        assert 0 < f.org('/preview', dict(invite_code=code))['invite_code_expires_at']-time.time() <= 7*86400
        member = f.org('/join', join)['member']
        assert member['role']=='viewer'
        f.org('/join', dict(join,version=2), status=409)
        f.org(path, dict(require_approval=True,version=2), 'PUT', 403)
        snapshot_before = organizations()
        db.execute("""CREATE TRIGGER block_audit BEFORE INSERT ON audit_logs WHEN NEW.action='organization_updated'
                       BEGIN SELECT RAISE(ABORT,'test only'); END""")
        approval=dict(require_approval=True, version=2)
        assert a.org(path, approval, 'PUT', 503)['error']['code']=='audit_unavailable'
        db.execute('DROP TRIGGER block_audit')
        assert organizations()==snapshot_before and employees()==before
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            statuses=list(pool.map(lambda actor:actor.org(path,approval,'PUT',None), (a,reviewer)))
        assert sorted(statuses)==[200,409]
        assert f.org(path+'/leave',dict(version=3))=={'success':True}
        f.org('/join',dict(join,version=4),status=409)
        apply=applicant.org('/join-request',dict(join,version=4,role='editor'))['request']
        f.org('/join-request',dict(join,version=5),status=409)
        route=path+'/join-requests/'+apply['id']+'/review'
        a.org(route.replace(oid,other),dict(version=1,approved=True),'PUT',404)
        a.org(route,dict(version=5,approved=False,role='viewer'),'PUT',400)
        a.org(route,dict(version=5,approved=True,role='root'),'PUT',400)
        assert employees()==before
        print('PASS scoped create and retry, code digest, strict roles, lead protection, audit rollback, competing writes')
        f.call('member', f.role_change(applicant.state['member_id'], 'member'))
        applicant.org('/preview',dict(invite_code=code),status=403)
        a.call('platform/tenant/state',dict(tenant_id=finance,enabled=False))
        a.org(route,dict(version=5,approved=True),'PUT',409)
        a.call('platform/tenant/state',dict(tenant_id=finance,enabled=True))
        f=Client(tenant=finance)
        joined=a.org(route,dict(version=5,approved=True),'PUT')['member']
        assert joined['role']=='editor' and joined['id']!=member['id']
        assert db.execute('SELECT representative_user_id FROM organization_tenant_members WHERE id=?',(joined['id'],)).fetchone()==db.execute(
            "SELECT id FROM users WHERE login='applicant'").fetchone()
        a.org(route,dict(version=6,approved=True),'PUT',409)
        a.org(path+'/members/'+finance,dict(role='admin',version=6),'PUT')
        f.org(path+'/members/'+admin+'?version=7',None,'DELETE',409)
        a.org(path+'/members/'+finance,dict(role='viewer',version=7),'PUT')
        f.org(path+'/invite-code',dict(version=7),status=403)
        a.call('platform/tenant/state',dict(tenant_id=finance,enabled=False))
        a.org(path+'/members/'+finance,dict(role='admin',version=8),'PUT',409)
        a.org(path+'/members/'+finance+'?version=8',None,'DELETE')
        pending=t.org('/join-request',dict(join,version=9))['request']
        assert pending['requested_role']=='viewer'
        new=a.org(path+'/invite-code',dict(version=10))['invite_code']
        t.org('/preview',dict(invite_code=code),status=404)
        a.org(path,dict(version=11,require_approval=False),'PUT')
        t.org('/join',dict(join,invite_code=new,version=12),status=409)
        assert len(a.org(path+'/join-requests')['requests'])==1
        a.org(path+'/join-requests/'+pending['id']+'/review',dict(approved=False,version=12),'PUT')
        t.org('/join',dict(join,invite_code=new,version=13))
        assert 'invite_code_expires_at' not in reader.org(path)
        reader.org(path+'/members',status=403)
        db.execute('UPDATE organizations SET invite_code_expires_at=? WHERE id=?',(int(time.time()),oid))
        a.org('/preview',dict(invite_code=new),status=404)
        assert a.org(path)['version']==14
        audits=list(db.execute("SELECT action,resource_id FROM audit_logs WHERE action LIKE 'organization_%' AND result='ok'"))
        assert len(audits)==15 and len(set(x[0] for x in audits))==10
        assert all(secret not in str(audits) for secret in (code,new,hashlib.sha256(code.encode()).hexdigest()))
        print('PASS departure and rejoin, transfer, suspended tenant, authority loss, default review, rotation, expiry, audit')

        before_review = employees()
        approve = dict(approved=True, version=3, role='editor')
        company, request, route = pending_review()
        owner_result, admin_result = compete(
            lambda: a.org(route, approve, 'PUT', None),
            lambda: reviewer.org(route, dict(approved=False, version=3), 'PUT', None))
        assert sorted((owner_result, admin_result)) == [200, 409]
        outcome = 'approved' if owner_result == 200 else 'rejected'
        check_review(company, request, outcome)
        assert employees() == before_review
        print('PASS competing approval and rejection, one decision and one audit:', outcome)

        company, request, route = pending_review()
        mid = reviewer.state['member_id']
        demote = a.role_change(mid, 'member')
        decision, demotion = compete(
            lambda: reviewer.org(route, approve, 'PUT', None),
            lambda: a.call('member', demote, status=None))
        assert demotion == 200 and decision in (200, 403, 409), (demotion, decision)
        revoked, = db.execute("SELECT id FROM audit_logs WHERE action='member' AND resource_id=? AND result='ok'",
                              (mid,)).fetchone()
        approved = check_review(company, request, 'approved' if decision == 200 else 'pending')
        assert approved is None or approved < revoked
        assert db.execute('SELECT role FROM tenant_members WHERE id=?', (mid,)).fetchone() == ('member',)
        if approved is not None:
            # Also test revocation before an attempt on a request that is still actionable.
            company, request, route = pending_review()
        final = organizations()
        reviewer.org(route, approve, 'PUT', 403)
        assert organizations() == final
        check_review(company, request, 'pending')
        assert employees()[1:] == before_review[1:]
        print('PASS approval and admin demotion, audit order and denied retry:', decision, demotion)

        # Same person in two departments, identical file names, different originals.
        a.call('platform/tenant/state', dict(tenant_id=finance, enabled=True))
        f = Client(tenant=finance)
        shared_company = uid()
        issued = a.org('', dict(operation_id=shared_company, name='并发隔离验证'))
        documents = []
        for client, marker in ((f, 'FinanceACL0274'), (t, 'EngineeringACL3713')):
            invite = dict(invite_code=issued['invite_code'])
            view = client.org('/preview', invite)
            client.org('/join', dict(invite, organization_id=shared_company, version=view['version']))
            folder = client.call('folder/create', dict(name='交接目录', parent_id=None, operation_id=uid()))
            target = dict(folder_id=folder['folder_id'], name='交接.md', operation_id=uid())
            route = 'upload?' + urllib.parse.urlencode({'target': json.dumps(target)})
            doc = client.call(route, ('# HandoverFixture\n\n' + marker + '\n').encode())
            documents.append(doc['id'])
        search = dict(query='HandoverFixture', mode='quick')

        def hits(client):
            return {h.get('file_id', h.get('resource_id')) for h in client.call('search', search)['hits']}

        for client, file_id in zip((f, t), documents):
            deadline = time.monotonic() + 60
            while file_id not in hits(client):
                assert time.monotonic() < deadline, 'fixture was not indexed'
                time.sleep(.2)
        assert documents[0] != documents[1]
        before = employees()
        rounds = 12
        start = threading.Barrier(3, timeout=15)

        def verify_scope(client, local, foreign):
            for _ in range(rounds):
                start.wait()
                assert hits(client) == {local}
                client.call('file/preview?' + urllib.parse.urlencode(dict(file_id=foreign, revision=1)), status=404)

        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            checks = [pool.submit(verify_scope, f, *documents), pool.submit(verify_scope, t, *reversed(documents))]
            try:
                for n in range(rounds):
                    start.wait()
                    a.org('/' + shared_company, dict(version=3+n, require_approval=n % 2 == 0), 'PUT')
            except threading.BrokenBarrierError:
                for job in checks:
                    if job.done():
                        job.result()
                raise
            for job in checks:
                job.result()
        assert a.org('/' + shared_company)['version'] == 3 + rounds
        assert employees() == before
        print('PASS concurrent organization updates, isolated searches and cross-department preview denials:',
              rounds, 2 * rounds, 2 * rounds)


    finally:
        db.close()
        server.terminate()
        server.wait(timeout=15)


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary',required=True,type=lambda s:Path(s).resolve(strict=True))
    parser.add_argument('--browser',action='store_true')
    mode=parser.add_mutually_exclusive_group()
    mode.add_argument('--sharing-ui',action='store_true',help='P2-10 full browser flow, controlled model')
    mode.add_argument('--sharing-live',action='store_true',help='P2-10 one synthetic live browser question, JSON base/model/key via stdin')
    mode.add_argument('--shared-reads', action='store_true', help='check P2-10 access and model consent')
    mode.add_argument('--shares', action='store_true', help='check P2-10 approval, scope, withdrawal and replay')
    mode.add_argument('--share-preview', action='store_true', help='check P2-10 scope and audience without publishing')
    mode.add_argument('--limits', action='store_true', help='run the disposable permission boundary matrix')
    mode.add_argument('--joint', action='store_true', help='run P2-8 joint browser and audit checks')
    mode.add_argument('--access', action='store_true', help='check effective folder access')
    mode.add_argument('--handover',action='store_true',help='exercise normal handover and departure')
    mode.add_argument('--departure-download',action='store_true',help='end membership during a download')
    mode.add_argument('--recovery',action='store_true',help='exercise emergency suspension and recovery')
    with tempfile.TemporaryDirectory(prefix='sag-organizations-') as tmp:
        args=parser.parse_args()
        if args.sharing_live:
            import sys
            exercise(args.binary,Path(tmp),True,sharing_ui=True,live=json.load(sys.stdin))
        elif args.shared_reads or args.sharing_ui:
            from enterprise_shared_reads import fixture
            with fixture() as model:
                exercise(args.binary,Path(tmp),args.browser,model=model,sharing_ui=args.sharing_ui)
        else:
            exercise(args.binary,Path(tmp),args.browser,args.handover,args.recovery,args.departure_download,args.access,args.joint,args.share_preview,args.shares,limits=args.limits)
