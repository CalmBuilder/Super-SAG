"""Live HTTP isolation checks with synthetic data and a counting local model endpoint."""
from contextlib import contextmanager
import concurrent.futures
import http.server
import json
from pathlib import Path
import subprocess
import sqlite3
import threading
import time
import urllib.request
from urllib.parse import urlencode
from uuid import uuid4


def uid():
    return str(uuid4())


@contextmanager
def fixture():
    class Model(http.server.BaseHTTPRequestHandler):
        def log_message(self,*args):
            pass

        def do_POST(self):
            body=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            self.server.seen.append((self.path,body))
            if body['model']=='fixture-jev':
                self.send_response(200)
                self.send_header('Content-Type','application/json')
                self.end_headers()
                answers={key:dict(type='noul',noul=.95) for key in body['questions']}
                self.wfile.write(json.dumps(dict(answers=answers)).encode())
                return
            messages=[m for m in body['messages'] if m['role']=='tool']
            if self.server.redirect and messages and self.path.endswith('/chat/completions'):
                self.send_response(307)
                self.send_header('Location',self.server.base+'/not-approved')
                self.end_headers()
                return
            self.send_response(200)
            self.send_header('Content-Type','text/event-stream')
            self.end_headers()
            if not messages or (self.server.pages and len(messages)==1):
                args=dict(query='ApprovalText740')
                if self.server.pages:
                    args.update(offset=len(messages),length=1)
                func=dict(name='sag2_grep',arguments=json.dumps(args))
                call=dict(index=0,id='call'+str(len(messages)),type='function',function=func)
                delta=dict(role='assistant',tool_calls=[call])
                finish='tool_calls'
            else:
                if self.server.pause:
                    self.server.in_flight.set()
                    self.server.resume.wait(12)
                delta=dict(role='assistant',content='VerifiedApproval740 [1]')
                finish='stop'
            raw=json.dumps(dict(choices=[dict(index=0,delta=delta,finish_reason=finish)]))
            try:
                self.wfile.write(('data: '+raw+'\n\ndata: [DONE]\n\n').encode())
            except BrokenPipeError:
                pass

    with http.server.ThreadingHTTPServer(('127.0.0.1',0),Model) as mock:
        mock.base='http://127.0.0.1:'+str(mock.server_port)+'/v1'
        mock.seen=[]
        mock.redirect=False
        mock.pages=False
        mock.pause=False
        mock.in_flight=threading.Event()
        mock.resume=threading.Event()
        thread=threading.Thread(target=mock.serve_forever,daemon=True)
        thread.start()
        try:
            yield mock
        finally:
            mock.resume.set()
            mock.shutdown()
            thread.join()


def verify(lead,finance,tech,employee,model,data,origin,password,env,browser):
    org=uid()
    ticket=lead.org('',dict(operation_id=org,name='共享阅读测试'))
    route='/'+org
    def join(who):
        who.org('/join',dict(invite_code=ticket['invite_code'],organization_id=org,version=lead.org(route)['version']))
    join(finance)
    join(tech)
    lead.org(route+'/members/'+finance.state['tenant_id'],dict(role='editor',version=lead.org(route)['version']),'PUT')
    base=finance.call('folders')[0]['id']
    local=tech.call('folders')[0]['id']
    private=finance.call('folder/create',dict(name='独立授权',parent_id=base,operation_id=uid()))['folder_id']
    finance.call('folder/permissions',dict(folder_id=private,custom=True,
        grants=[dict(member_id=finance.state['member_id'],level=3)],
        acl_version=finance.call('folder/permissions?folder_id='+private)['acl_version']))

    def upload(who,folder,name,text):
        target=dict(operation_id=uid(),folder_id=folder,name=name)
        f=who.call('upload?'+urlencode(dict(target=json.dumps(target))),text.encode())
        deadline=time.monotonic()+45
        while not any(r['id']==f['id'] and r['indexed'] for r in who.call('workspace')['files']):
            assert time.monotonic()<deadline, name
            time.sleep(.15)
        return f['id']

    orig=upload(finance,base,'报销.md','# Guide\nApprovalText740 FinanceOnly827\n')
    other=upload(tech,local,'报销.md','# Local\nApprovalText740 LocalOnly184\n')
    upload(finance,private,'未公开.md','# Private\nSecretDoc666\n')
    upload(finance,base,'旧笔记.md','---\nsag_note: 1\n---\nForbiddenNote767\n')
    preview='folder/share-preview?folder_id='+base+'&organization_id='+org
    def submit(action,record=None,models=None):
        v=finance.call(preview)
        cmd=dict(action=action,operation_id=uid(),acl_version=v['acl_version'],organization_version=v['organization_version'])
        if action=='apply':
            cmd.update(folder_id=base,organization_id=org)
        else:
            cmd.update(record)
        if action=='confirm':
            cmd.update(folder_ids=v['folder_ids'],recipient_ids=[r['tenant_id'] for r in v['recipients']],models=models or [])
        return finance.call('folder/shares',cmd)

    def pick(who=tech):
        row,=who.call('shared')['files']
        assert row['name']=='报销.md' and not row['can_download_original']
        assert row['file_id'] not in (orig,other)
        return row['file_id']

    def ask(ids,prior=None):
        body=dict(question='Check ApprovalText740',scope=ids,conversation_id=prior)
        req=urllib.request.Request(origin+'/enterprise/ask',data=json.dumps(body).encode(),
            headers=dict(tech.headers,**{'Content-Type':'application/json'}))
        with tech.opener.open(req,timeout=30) as stream:
            return [json.loads(row) for row in stream if row.strip()]

    def completed(ids):
        frames=ask(ids)
        assert frames and frames[-1]['type']=='complete',frames[-1:] and str(frames[-1])[:240]
        turn=frames[-1]['value']['turn']
        assert 'VerifiedApproval740' in turn['answer'] and turn['citations'], str(turn)[:160]
        return frames[-1]['value']['conversation_id']

    def search(ids,mode='quick',query='ApprovalText740',status=200):
        return tech.call('search',dict(mode=mode,scope=ids,query=query),status=status)

    def open_file(fid,status=200):
        return tech.call('file/preview?file_id='+fid,status=status)

    # Reproduce the same local primary key and name in two independent tenant stores.
    # Only these three tables refer to this newly uploaded, never edited fixture.
    with sqlite3.connect(data/'tenants'/finance.state['tenant_id']/'sag.sqlite') as index:
        index.execute('PRAGMA foreign_keys=ON')
        index.execute('BEGIN IMMEDIATE')
        index.execute('PRAGMA defer_foreign_keys=ON')
        for table,col in [('managed_files','id'),('managed_operations','file_id'),('enterprise_documents','file_id')]:
            assert index.execute(f'UPDATE {table} SET {col}=? WHERE {col}=?',(other,orig)).rowcount==1
        assert not index.execute('PRAGMA foreign_key_check').fetchall()
    orig=other
    assert 'FinanceOnly827' in finance.call('file/preview?file_id='+orig)['body']
    waiting=submit('apply')
    assert tech.call('shared')==dict(files=[])
    current=submit('confirm',waiting)
    remote=pick()
    assert pick(employee)==remote
    assert 'FinanceOnly827' in open_file(remote)['body']
    assert 'LocalOnly184' in open_file(orig)['body']
    print('PASS distinct identities with identical names and file IDs across two tenants')
    tech.call('file/download?file_id='+remote,status=404)
    assert [h['file_id'] for h in search([])['hits']]==[other]
    assert [h['file_id'] for h in search([remote,other])['hits']]==[other,remote]
    hits=search([remote])['hits']
    assert len(hits)==1 and 'summary_ticket' not in hits[0]['candidate']
    assert '/tenants/' not in json.dumps(hits)
    assert [r['resource_id'] for r in search([remote],'name','报销')['hits']]==[remote]
    search([remote],'deep',status=403)
    assert ask([remote])[-1]['code']=='shared_model_denied'
    assert not model.seen
    print('PASS explicit scope, same name, inherited/private folders, no notes, no original, default-deny answer and scorer with zero calls')
    submit('revoke',current)
    open_file(remote,404)
    search([remote],status=404)
    answer=dict(url=model.base+'/chat/completions',model='fixture-answer',proxy='direct')
    scorer=dict(url=model.base+'/systemone',model='fixture-jev',proxy='direct')
    for wrong in (dict(answer,model='other'),dict(answer,proxy='http://127.0.0.1:38332'),dict(answer,url=model.base+'/other')):
        current=submit('confirm',submit('apply'),[wrong])
        assert ask([pick()])[-1]['code']=='shared_model_denied'
        submit('revoke',current)
    assert not model.seen
    current=submit('confirm',submit('apply'),[answer,scorer])
    remote=pick()
    hits=search([remote],'deep')['hits']
    assert hits and hits[0]['file_id']==remote and model.seen
    # A second source in this company grants text only. It must not inherit the
    # model destination approved by finance. The intersection is empty.
    folder=lead.call('folder/create',dict(operation_id=uid(),name='公开指南',parent_id=None))['folder_id']
    upload(lead,folder,'计划.md','# Plan\nApprovalText740 PlansPrivate361\n')
    def lead_change(action,receipt=None):
        v=lead.call('folder/share-preview?folder_id='+folder+'&organization_id='+org)
        cmd=dict(action=action,operation_id=uid(),acl_version=v['acl_version'],organization_version=v['organization_version'])
        if receipt:
            cmd.update(receipt)
        else:
            cmd.update(folder_id=folder,organization_id=org)
        if action=='confirm':
            cmd.update(folder_ids=v['folder_ids'],recipient_ids=[r['tenant_id'] for r in v['recipients']])
        return lead.call('folder/shares',cmd)
    second=lead_change('confirm',lead_change('apply'))
    extra,=[r['file_id'] for r in tech.call('shared')['files'] if r['file_id']!=remote]
    assert 'PlansPrivate361' in open_file(extra)['body']
    n=len(model.seen)
    assert ask([remote,extra])[-1]['code']=='shared_model_denied'
    search([remote,extra],'deep',status=403)
    assert len(model.seen)==n
    lead_change('revoke',second)
    print('PASS two independent sources with disjoint consent, no outbound answer or scoring request')
    model.redirect=True
    seen=len(model.seen)
    denied=ask([remote])
    model.redirect=False
    assert any('FinanceOnly827' in json.dumps(body) for _,body in model.seen[seen:])
    assert all(path=='/v1/chat/completions' for path,_ in model.seen[seen:])
    assert not any(event.get('type')=='complete' for event in denied)
    print('PASS unapproved 307 redirect receives zero shared requests')
    cid=completed([remote])
    chat=tech.call('chat?conversation_id='+cid)
    assert chat['turns'][0]['citations'][0]['file_id']==remote
    assert cid in json.dumps(tech.call('conversations'))
    sent=json.dumps(model.seen)
    assert 'FinanceOnly827' in sent and all(s not in sent for s in ('LocalOnly184','SecretDoc666','ForbiddenNote767','/tenants/'))
    print('PASS exact destination, model and proxy, authorized scorer, answer, citation and history')
    model.pages=True
    mix=completed([other,remote])
    model.pages=False
    calls=[m['content'] for m in model.seen[-1][1]['messages'] if m['role']=='tool']
    assert len(calls)==2 and 'LocalOnly184' in calls[0] and 'FinanceOnly827' not in calls[0]
    assert 'FinanceOnly827' in calls[1] and 'LocalOnly184' not in calls[1]
    assert '/tenants/' not in json.dumps(calls)
    print('PASS mixed grep offsets 0 and 1, one result per page across stores, no server paths')
    assert 'LocalOnly184' in json.dumps(model.seen)
    dest=data/'tenants'/tech.state['tenant_id']/'web-library'
    before=sorted(dest.rglob('*'))
    for history in (cid,mix):
        assert tech.call('note/save',dict(operation_id=uid(),folder_id=local,conversation_id=history,
                         message_index=0,file_name='不允许.md'),status=None) in (403,404)
    assert sorted(dest.rglob('*'))==before and not tech.call('notes')
    print('PASS mixed sources, blocked shared and mixed notes without writes')
    local_id=completed([other])
    tech.call('note/save',dict(operation_id=uid(),folder_id=local,conversation_id=local_id,
              message_index=0,file_name='本部门.md'))
    assert len(tech.call('notes'))==1
    print('PASS local-only note still saves and can be listed')
    if browser:
        subprocess.run(['node',Path(__file__).with_name('enterprise-shared-reads-browser.cjs')],
            input=json.dumps(dict(origin=origin,password=password,tech=tech.state['tenant_id'],remote=remote,cid=cid)),
            text=True,env=env,check=True,timeout=70)
    tech.org(route+'/leave',dict(version=lead.org(route)['version']))
    open_file(remote,404)
    join(tech)
    assert pick()!=remote
    open_file(remote,404)
    tech.call('chat?conversation_id='+cid,status=404)
    before=len(model.seen)
    blocked=ask([other],cid)
    assert blocked[-1]['type']=='error' and len(model.seen)==before
    print('PASS invalidated prior context stops local follow-up before any model call')
    remote=pick()
    model.pause=True
    with concurrent.futures.ThreadPoolExecutor(1) as pool:
        run=pool.submit(ask,[remote])
        assert model.in_flight.wait(15)
        submit('revoke',current)
        model.resume.set()
        frames=run.result(timeout=20)
        assert 'VerifiedApproval740' not in json.dumps(frames)
    assert tech.call('shared')==dict(files=[])
    assert cid not in json.dumps(tech.call('chats'))
    assert mix not in json.dumps(tech.call('conversations'))
    assert local_id in json.dumps(tech.call('conversations'))
    print('PASS recipient leave and rejoin, old references hidden, mid-answer withdrawal stops output')
