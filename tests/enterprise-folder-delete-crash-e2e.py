#!/usr/bin/env python3
"""Verify recoverable folder deletion with isolated, synthetic fixtures."""
import argparse,hashlib,http.client,importlib.util,json,os,sqlite3,subprocess,tempfile,urllib.error,urllib.parse,urllib.request,uuid
from pathlib import Path

spec=importlib.util.spec_from_file_location('helpers',Path(__file__).with_name('enterprise-online-e2e.py'))
helpers=importlib.util.module_from_spec(spec);spec.loader.exec_module(helpers)


def run_case(binary, root, kind, point):
    data=root/'data';password=str(uuid.uuid4())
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
    def request(route,payload=None,headers=None):
        headers=dict(headers or {})
        if payload is None:body=None
        elif isinstance(payload,bytes):body=payload
        else:headers['Content-Type']='application/json';body=json.dumps(payload).encode()
        try:r=urllib.request.urlopen(urllib.request.Request(base+'/enterprise/'+route,data=body,headers=headers),timeout=30)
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
        with sqlite3.connect(control) as db:return (
            db.execute('SELECT acl_version FROM tenants WHERE id=?',(tenant,)).fetchone()[0],
            db.execute("SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND action='folder_deleted'",(tenant,)).fetchone()[0],
            db.execute('SELECT COUNT(*) FROM enterprise_folder_delete_intents WHERE tenant_id=?',(tenant,)).fetchone()[0])
    def intent():
        with sqlite3.connect(control) as db:return db.execute(
            'SELECT operation_id,path FROM enterprise_folder_delete_intents WHERE tenant_id=?',(tenant,)).fetchone()
    server=start();changed_permissions=None;replacement=None;backup=None
    try:
        owner,foreign=Session(tenant),Session(other)
        parent=owner.call('folder/create',{'name':'project','parent_id':None,'operation_id':str(uuid.uuid4())})['folder_id']
        folder=parent
        if kind=='child':
            folder=owner.call('folder/create',{'name':'child','parent_id':parent,'operation_id':str(uuid.uuid4())})['folder_id']
        target={'folder_id':folder,'name':'original.md','operation_id':str(uuid.uuid4())}
        content=b'# Synthetic original\n';item=owner.call('upload?'+urllib.parse.urlencode({'target':json.dumps(target)}),content)
        foreign.call('draft',{'question':'另一个租户的草稿','images':[]})
        helpers.wait_for(lambda: all(x['status'] not in ('pending','indexing') for x in owner.call('workspace')['roots'])
            and not owner.call('workspace')['status']['tasks'],timeout=90)
        with sqlite3.connect(tenant_db) as db:
            original=Path(db.execute('SELECT path FROM managed_files WHERE id=?',(item['id'],)).fetchone()[0])
        directory=original.parent;assert original.read_bytes()==content
        before=stats();assert before[2]==0
        if point.startswith('folder_delete_after_'):
            stop(server);server=start(point)
            helpers.wait_for(lambda: all(x['status'] not in ('pending','indexing') for x in owner.call('workspace')['roots'])
                and not owner.call('workspace')['status']['tasks'],timeout=90)
            try:
                owner.call('folder/delete',{'folder_id':folder})
                raise AssertionError('test build did not stop at '+point)
            except (urllib.error.URLError,http.client.RemoteDisconnected,ConnectionResetError):pass
            assert server.wait(timeout=20)==-9
        elif point=='filesystem_failure':
            directory.chmod(0o555);changed_permissions=directory
            owner.call('folder/delete',{'folder_id':folder},expected=503)
            assert stats()==(before[0]+1,before[1]+1,1)
            owner.call('workspace',expected=503)
            assert foreign.call('draft')['question']=='另一个租户的草稿'
            op,_=intent();quarantine=data/'tenants'/tenant/'.staging'/('folder-delete-'+op)
            changed_permissions=quarantine if quarantine.is_dir() else directory
            assert changed_permissions.is_dir()
            changed_permissions.chmod(0o755)
            stop(server)
        elif point=='deferred_cleanup_commit_failure':
            with sqlite3.connect(control) as db:db.executescript('''
                CREATE TABLE inject_parent(id INTEGER PRIMARY KEY);
                CREATE TABLE inject_child(parent_id INTEGER,FOREIGN KEY(parent_id) REFERENCES inject_parent(id)
                    DEFERRABLE INITIALLY DEFERRED);
                CREATE TRIGGER inject_commit_failure AFTER DELETE ON enterprise_folder_delete_intents
                    BEGIN INSERT INTO inject_child(parent_id) VALUES(1); END;
            ''')
            owner.call('folder/delete',{'folder_id':folder},expected=503)
            assert stats()==(before[0]+1,before[1]+1,1) and not directory.exists()
            owner.call('workspace',expected=503)
            assert foreign.call('draft')['question']=='另一个租户的草稿'
            with sqlite3.connect(control) as db:db.execute('DROP TRIGGER inject_commit_failure')
            stop(server)
        elif point=='external_replacement':
            stop(server);server=start('folder_delete_after_control_commit')
            helpers.wait_for(lambda: all(x['status'] not in ('pending','indexing') for x in owner.call('workspace')['roots'])
                and not owner.call('workspace')['status']['tasks'],timeout=90)
            try:owner.call('folder/delete',{'folder_id':folder})
            except (urllib.error.URLError,http.client.RemoteDisconnected,ConnectionResetError):pass
            assert server.wait(timeout=20)==-9
            backup=directory.with_name(directory.name+'-external-backup');directory.rename(backup)
            directory.mkdir();replacement=directory/'unrelated.txt';replacement.write_text('do not delete',encoding='utf-8')
            server=start()
            owner.call('workspace',expected=503)
            assert foreign.call('draft')['question']=='另一个租户的草稿'
            assert replacement.read_text(encoding='utf-8')=='do not delete' and (backup/'original.md').read_bytes()==content
            stop(server);replacement.unlink();directory.rmdir();backup.rename(directory);replacement=backup=None
        else:raise AssertionError(point)
        server=start()
        assert stats()==(before[0]+1,before[1]+1,0),(point,stats(),before)
        assert not directory.exists() and foreign.call('draft')['question']=='另一个租户的草稿'
        with sqlite3.connect(control) as db:
            assert db.execute('SELECT state FROM folders WHERE id=?',(folder,)).fetchone()[0]=='deleted'
        owner.call('workspace')
        return {'folder':kind,'point':point,'single_audit':True,'recovered':True,'other_tenant_usable':True}
    except Exception:
        log.flush();print('CASE:',kind,point,'SERVICE LOG:',(root/'server.log').read_text(errors='replace')[-10000:])
        raise
    finally:
        if changed_permissions and changed_permissions.exists():changed_permissions.chmod(0o755)
        if server.poll() is None:stop(server)
        log.close()


def main():
    parser=argparse.ArgumentParser();parser.add_argument('--binary',required=True)
    binary=str(Path(parser.parse_args().binary).resolve())
    points=['folder_delete_after_control_commit','folder_delete_after_index_commit','folder_delete_after_quarantine',
            'folder_delete_after_delete','folder_delete_after_intent_cleanup']
    cases=[(kind,point) for kind in ('root','child') for point in points]
    cases += [('child','filesystem_failure'),('child','deferred_cleanup_commit_failure'),('child','external_replacement')]
    outcomes=[]
    with tempfile.TemporaryDirectory(prefix='sag-folder-delete-crash-') as directory:
        for index,(kind,point) in enumerate(cases):
            root=Path(directory)/str(index);root.mkdir();outcomes.append(run_case(binary,root,kind,point))
    if os.environ.get('SAG_TEST_REPORT'):
        with open(binary,'rb') as executable:fingerprint=hashlib.file_digest(executable,'sha256').hexdigest()
        Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({
            'instrumented_candidate_sha256':fingerprint,'test_feature':'test-fault-injection',
            'source':'synthetic fixtures','outcomes':outcomes,
            'limit':'进程 SIGKILL、文件权限与数据库提交失败；不代表整机断电或硬盘故障测试。'
        },ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
    print('PASS: 根目录和子目录删除在 10 次进程中断、权限和提交失败后可恢复，外部替换被保留。')

if __name__=='__main__':main()
