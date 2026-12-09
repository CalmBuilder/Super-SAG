#!/usr/bin/env python3
"""Kill an instrumented service at file remove/restore/delete boundaries."""
import argparse,hashlib,http.client,importlib.util,json,os,sqlite3,subprocess,tempfile,urllib.error,urllib.parse,urllib.request,uuid
from pathlib import Path

spec=importlib.util.spec_from_file_location('helpers',Path(__file__).with_name('enterprise-online-e2e.py'))
helpers=importlib.util.module_from_spec(spec);spec.loader.exec_module(helpers)


def main():
    parser=argparse.ArgumentParser();parser.add_argument('--binary',required=True)
    binary=str(Path(parser.parse_args().binary).resolve())
    with tempfile.TemporaryDirectory(prefix='sag-action-crash-') as directory:
        root=Path(directory);data=root/'data';password=str(uuid.uuid4())
        env=dict(os.environ,XDG_CONFIG_HOME=str(root/'config'),APPDATA=str(root/'config'))
        cmd=[binary,'enterprise','--data-dir',str(data)]
        init=subprocess.run(cmd+['init','--login','owner','--tenant','甲','--password-stdin'],
            input=password+'\n',text=True,capture_output=True,check=True,env=env)
        tenant=init.stdout.strip().split()[-1]
        base=f'http://127.0.0.1:{helpers.free_port()}'
        log=(root/'server.log').open('wb')
        def start(point=None):
            variables=dict(env)
            if point:variables['SAG_TEST_FILE_PUBLISH_CRASH']=point
            server=subprocess.Popen(cmd+['serve','--port',base.rsplit(':',1)[1]],stdout=log,stderr=log,env=variables)
            helpers.wait_for(lambda:urllib.request.urlopen(base,timeout=1).status==200)
            return server
        def stop(server):server.terminate();server.wait(timeout=30)
        def request(route,payload=None,headers=None):
            headers=dict(headers or {})
            if payload is None:body=None
            elif isinstance(payload,bytes):body=payload
            else:headers['Content-Type']='application/json';body=json.dumps(payload).encode()
            try:r=urllib.request.urlopen(urllib.request.Request(base+'/enterprise/'+route,data=body,headers=headers),timeout=30)
            except urllib.error.HTTPError as e:r=e
            with r:
                raw=r.read()
                try:value=json.loads(raw)
                except ValueError:value=None
                return r.status,value,r.headers
        control=data/'control.sqlite';tenant_db=data/'tenants'/tenant/'sag.sqlite'
        def stats(action):
            with sqlite3.connect(control) as db:return (
                db.execute('SELECT acl_version FROM tenants WHERE id=?',(tenant,)).fetchone()[0],
                db.execute('SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND action=?',(tenant,action)).fetchone()[0],
                db.execute('SELECT COUNT(*) FROM enterprise_action_intents WHERE tenant_id=?',(tenant,)).fetchone()[0])
        def state(file_id):
            with sqlite3.connect(tenant_db) as db:
                status,path=db.execute('SELECT state,path FROM managed_files WHERE id=?',(file_id,)).fetchone()
                excluded=db.execute('SELECT EXISTS(SELECT 1 FROM root_exclusions WHERE path=?)',(path,)).fetchone()[0]
            return status,bool(excluded),Path(path)
        server=start()
        try:
            status,session,response_headers=request('login',{'login':'owner','password':password},{'Origin':base});assert status==200
            headers={'Origin':base,'Cookie':response_headers['Set-Cookie'].split(';',1)[0]}
            status,session,_=request('switch',{'tenant_id':tenant,'scope_version':session['scope_version']},headers);assert status==200
            headers.update({'X-Sag-Tenant':tenant,'X-Sag-Scope':str(session['scope_version'])})
            def call(route,body=None,expected=200):
                status,value,_=request(route,body,headers);assert status==expected,(route,status,value,expected);return value
            folder=call('folder/create',{'name':'资料','parent_id':None,'operation_id':str(uuid.uuid4())})['folder_id']
            outcomes=[]
            for action in ('remove','restore','delete'):
                points=['action_after_intent','action_after_tenant_commit','action_after_control_commit']
                if action=='delete':points.append('action_after_delete_file')
                for point in points:
                    name=action+'-'+point+'.md';content=b'# Original synthetic content\n'
                    target={'folder_id':folder,'name':name,'operation_id':str(uuid.uuid4())}
                    file=call('upload?'+urllib.parse.urlencode({'target':json.dumps(target)}),content)
                    payload={'file_id':file['id'],'revision':file['revision'],'action':action}
                    if action=='restore':call('file/action',{'file_id':file['id'],'revision':file['revision'],'action':'remove'})
                    before=stats(action);initial=state(file['id'])
                    stop(server);server=start(point)
                    try:
                        call('file/action',payload)
                        raise AssertionError('test build did not exit at '+point)
                    except (urllib.error.URLError,http.client.RemoteDisconnected,ConnectionResetError):pass
                    assert server.wait(timeout=20)==-9
                    server=start();committed=point!='action_after_intent'
                    assert stats(action)==(before[0]+int(committed),before[1]+int(committed),0)
                    now=state(file['id'])
                    if not committed:
                        assert now[:2]==initial[:2] and now[2].read_bytes()==content
                        call('file/action',payload)
                    assert stats(action)==(before[0]+1,before[1]+1,0)
                    status,excluded,path=state(file['id'])
                    assert status==('deleted' if action=='delete' else 'active')
                    assert excluded==(action!='restore')
                    if action=='delete':assert not path.exists()
                    else:assert path.read_bytes()==content
                    outcomes.append({'action':action,'point':point,'signal':'SIGKILL',
                                     'committed_before_recovery':committed,'audit_added_once':True})
            with sqlite3.connect(control) as db:db.executescript('''
                CREATE TABLE inject_parent(id INTEGER PRIMARY KEY);
                CREATE TABLE inject_child(parent_id INTEGER,FOREIGN KEY(parent_id) REFERENCES inject_parent(id)
                    DEFERRABLE INITIALLY DEFERRED);
            ''')
            for action in ('remove','restore','delete'):
                name='commit-failure-'+action+'.md';content=b'# Original synthetic content\n'
                target={'folder_id':folder,'name':name,'operation_id':str(uuid.uuid4())}
                file=call('upload?'+urllib.parse.urlencode({'target':json.dumps(target)}),content)
                payload={'file_id':file['id'],'revision':file['revision'],'action':action}
                if action=='restore':call('file/action',{'file_id':file['id'],'revision':file['revision'],'action':'remove'})
                before=stats(action)
                with sqlite3.connect(control) as db:db.executescript(f'''
                    CREATE TRIGGER inject_commit_failure AFTER INSERT ON audit_logs WHEN NEW.action='{action}'
                    BEGIN INSERT INTO inject_child(parent_id) VALUES(1); END;
                ''')
                call('file/action',payload,expected=500)
                assert stats(action)==(before[0],before[1],1)
                call('workspace',expected=503)
                with sqlite3.connect(control) as db:db.execute('DROP TRIGGER inject_commit_failure')
                stop(server);server=start()
                assert stats(action)==(before[0]+1,before[1]+1,0)
                status,excluded,path=state(file['id'])
                assert status==('deleted' if action=='delete' else 'active') and excluded==(action!='restore')
                if action=='delete':assert not path.exists()
                else:assert path.read_bytes()==content
                outcomes.append({'action':action,'point':'deferred_control_commit_failure','http':500,
                                 'blocked_before_recovery':True,'audit_added_once':True})
            if os.environ.get('SAG_TEST_REPORT'):
                with open(binary,'rb') as executable:fingerprint=hashlib.file_digest(executable,'sha256').hexdigest()
                Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({
                    'instrumented_candidate_sha256':fingerprint,'test_feature':'test-fault-injection',
                    'source':'synthetic fixtures','outcomes':outcomes,
                    'limit':'进程 SIGKILL 与重启，不代表整机断电或硬盘故障测试。'
                },ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
            print('PASS: 移除、恢复和删除在 10 次进程中断及 3 次控制库提交失败后保持状态和审计一致。')
        finally:
            if server.poll() is None:stop(server)
            log.close()


if __name__=='__main__':main()
