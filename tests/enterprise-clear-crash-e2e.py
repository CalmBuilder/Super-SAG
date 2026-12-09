#!/usr/bin/env python3
"""Exercise tenant reset recovery with disposable synthetic data only."""
import argparse,hashlib,http.client,importlib.util,json,os,sqlite3,subprocess,tempfile,urllib.error,urllib.parse,urllib.request,uuid
from pathlib import Path

spec=importlib.util.spec_from_file_location('helpers',Path(__file__).with_name('enterprise-online-e2e.py'))
helpers=importlib.util.module_from_spec(spec);spec.loader.exec_module(helpers)


def run_case(binary, root, point):
    data=root/'data';password=str(uuid.uuid4())
    roots=point.startswith('roots_')
    route='roots/remove-all' if roots else 'data/clear'
    audit='tenant_roots_removed' if roots else 'tenant_data_cleared'
    env=dict(os.environ,XDG_CONFIG_HOME=str(root/'config'),APPDATA=str(root/'config'))
    cmd=[binary,'enterprise','--data-dir',str(data)]
    def cli(*args,stdin=None):
        return subprocess.run(cmd+list(args),input=stdin,text=True,capture_output=True,check=True,timeout=30,env=env).stdout.strip()
    tenant=cli('init','--login','owner','--tenant','甲','--password-stdin',stdin=password+'\n').split()[-1]
    other=str(uuid.uuid4());cli('add-tenant','--tenant-id',other,'--tenant','乙','--owner','owner')
    base=f'http://127.0.0.1:{helpers.free_port()}'
    log=(root/'server.log').open('wb')
    def start(crash=None):
        variables=dict(env)
        if crash:variables['SAG_TEST_FILE_PUBLISH_CRASH']=crash
        server=subprocess.Popen(cmd+['serve','--port',base.rsplit(':',1)[1]],stdout=log,stderr=log,env=variables)
        helpers.wait_for(lambda:urllib.request.urlopen(base,timeout=1).status==200)
        return server
    def stop(server):server.terminate();server.wait(timeout=30)
    def request(route,payload=None,headers=None,enterprise=True):
        headers=dict(headers or {})
        if payload is None:body=None
        elif isinstance(payload,bytes):body=payload
        else:headers['Content-Type']='application/json';body=json.dumps(payload).encode()
        try:r=urllib.request.urlopen(urllib.request.Request(base+('/enterprise/' if enterprise else '/')+route,data=body,headers=headers),timeout=30)
        except urllib.error.HTTPError as error:r=error
        with r:
            raw=r.read()
            try:value=json.loads(raw)
            except ValueError:value=None
            return r.status,value,r.headers
    class Session:
        def __init__(self,selected):
            status,state,h=request('login',{'login':'owner','password':password},{'Origin':base});assert status==200
            self.headers={'Origin':base,'Cookie':h['Set-Cookie'].split(';',1)[0]}
            status,state,_=request('switch',{'tenant_id':selected,'scope_version':state['scope_version']},self.headers);assert status==200
            self.headers.update({'X-Sag-Tenant':selected,'X-Sag-Scope':str(state['scope_version'])})
        def call(self,route,payload=None,expected=200):
            status,value,_=request(route,payload,self.headers);assert status==expected,(route,status,value,expected)
            return value
    control=data/'control.sqlite';tenant_db=data/'tenants'/tenant/'sag.sqlite'
    def stats():
        with sqlite3.connect(control) as db:
            return (db.execute('SELECT acl_version FROM tenants WHERE id=?',(tenant,)).fetchone()[0],
                db.execute("SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND action=?",(tenant,audit)).fetchone()[0],
                db.execute('SELECT COUNT(*) FROM enterprise_maintenance_intents WHERE tenant_id=?',(tenant,)).fetchone()[0],
                db.execute("SELECT COUNT(*) FROM enterprise_api_keys WHERE tenant_id=? AND name='synthetic' AND revoked_at IS NULL",(tenant,)).fetchone()[0])
    def file_state(file_id):
        with sqlite3.connect(tenant_db) as db:
            path=db.execute('SELECT path FROM managed_files WHERE id=?',(file_id,)).fetchone()[0]
            excluded=db.execute('SELECT EXISTS(SELECT 1 FROM root_exclusions WHERE ?=path OR ? LIKE path||\'/%\')',(path,path)).fetchone()[0]
        return Path(path),bool(excluded)
    server=start()
    try:
        owner,foreign=Session(tenant),Session(other)
        folder=owner.call('folder/create',{'name':'资料','parent_id':None,'operation_id':str(uuid.uuid4())})['folder_id']
        target={'folder_id':folder,'name':'original.md','operation_id':str(uuid.uuid4())}
        content=b'# Synthetic original\n';item=owner.call('upload?'+urllib.parse.urlencode({'target':json.dumps(target)}),content)
        owner.call('draft',{'question':'甲草稿','images':[]});foreign.call('draft',{'question':'乙草稿','images':[]})
        made=owner.call('api/keys/create',{'name':'synthetic','folders':[folder]})
        key={'Authorization':'Bearer '+made['key']}
        assert request('v1/status',headers=key,enterprise=False)[0]==200
        helpers.wait_for(lambda: all(x['status'] not in ('pending','indexing') for x in owner.call('workspace')['roots'])
            and not owner.call('workspace')['status']['tasks'],timeout=90)
        original,excluded=file_state(item['id']);assert original.read_bytes()==content and not excluded
        before=stats();assert before[2:]==(0,1)
        if point.startswith(('clear_after_','roots_after_')):
            stop(server);server=start(point)
            helpers.wait_for(lambda: all(x['status'] not in ('pending','indexing') for x in owner.call('workspace')['roots'])
                and not owner.call('workspace')['status']['tasks'],timeout=90)
            try:
                owner.call(route,{})
                raise AssertionError('test build did not stop at '+point)
            except (urllib.error.URLError,http.client.RemoteDisconnected,ConnectionResetError):pass
            assert server.wait(timeout=20)==-9
        elif point in ('deferred_control_commit_failure','roots_deferred_control_commit_failure'):
            with sqlite3.connect(control) as db:db.executescript(f'''
                CREATE TABLE inject_parent(id INTEGER PRIMARY KEY);
                CREATE TABLE inject_child(parent_id INTEGER,FOREIGN KEY(parent_id) REFERENCES inject_parent(id)
                    DEFERRABLE INITIALLY DEFERRED);
                CREATE TRIGGER inject_commit_failure AFTER INSERT ON audit_logs WHEN NEW.action='{audit}'
                    BEGIN INSERT INTO inject_child(parent_id) VALUES(1); END;
            ''')
            owner.call(route,{},expected=503)
            assert stats()==(before[0],before[1],1,1)
            owner.call('workspace',expected=503)
            assert foreign.call('draft')['question']=='乙草稿'
            with sqlite3.connect(control) as db:db.execute('DROP TRIGGER inject_commit_failure')
            stop(server)
        elif point=='cleanup_failure':
            bad=data/'tenants'/tenant/'member-data'/'invalid-member';bad.mkdir(parents=True)
            owner.call(route,{},expected=503)
            assert stats()==(before[0],before[1],1,1)
            owner.call('workspace',expected=503)
            assert foreign.call('draft')['question']=='乙草稿'
            stop(server);server=start()
            owner.call('workspace',expected=503)
            assert foreign.call('draft')['question']=='乙草稿'
            stop(server);bad.rmdir()
        else:raise AssertionError(point)
        server=start()
        committed=point not in ('clear_after_intent','roots_after_intent')
        assert stats()==(before[0]+int(committed),before[1]+int(committed),0,0 if committed and not roots else 1),(point,stats(),before)
        if not committed:
            helpers.wait_for(lambda: all(x['status'] not in ('pending','indexing') for x in owner.call('workspace')['roots'])
                and not owner.call('workspace')['status']['tasks'],timeout=90)
            assert owner.call('draft')['question']=='甲草稿'
            assert request('v1/status',headers=key,enterprise=False)[0]==200
            owner.call(route,{})
        assert stats()==(before[0]+1,before[1]+1,0,1 if roots else 0)
        if not roots: assert request('v1/status',headers=key,enterprise=False)[0]==401
        assert owner.call('draft')['question']==('甲草稿' if roots else '')
        assert foreign.call('draft')['question']=='乙草稿'
        original,excluded=file_state(item['id']);assert excluded and original.read_bytes()==content
        return {'point':point,'audit_added_once':True,'key_revocation_correct':True,'original_preserved':True,
                'other_tenant_usable':True,'recovered':True}
    except Exception:
        log.flush()
        print('CASE:',point,'SERVICE LOG:',(root/'server.log').read_text(errors='replace')[-12000:])
        raise
    finally:
        if server.poll() is None:stop(server)
        log.close()


def main():
    parser=argparse.ArgumentParser();parser.add_argument('--binary',required=True)
    binary=str(Path(parser.parse_args().binary).resolve())
    points=['clear_after_intent','clear_after_tenant_commit','clear_after_files','clear_after_control_commit',
            'deferred_control_commit_failure','cleanup_failure','roots_after_intent','roots_after_tenant_commit',
            'roots_after_control_commit','roots_deferred_control_commit_failure']
    outcomes=[]
    with tempfile.TemporaryDirectory(prefix='sag-clear-crash-') as directory:
        for index,point in enumerate(points):
            root=Path(directory)/str(index);root.mkdir()
            outcomes.append(run_case(binary,root,point))
    if os.environ.get('SAG_TEST_REPORT'):
        with open(binary,'rb') as executable:fingerprint=hashlib.file_digest(executable,'sha256').hexdigest()
        Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({
            'instrumented_candidate_sha256':fingerprint,'test_feature':'test-fault-injection',
            'source':'synthetic fixtures','outcomes':outcomes,
            'limit':'进程 SIGKILL、清理错误和数据库提交失败；不代表整机断电或硬盘故障测试。'
        },ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
    print('PASS: 清空及批量移除在 7 次进程中断、2 次数据库提交失败及清理失败后均可恢复，其他租户可访问。')

if __name__=='__main__':main()
