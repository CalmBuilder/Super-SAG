#!/usr/bin/env python3
"""Exercise folder remove/restore and CLI rules recovery with synthetic fixtures."""
import argparse,hashlib,http.client,importlib.util,json,os,sqlite3,subprocess,tempfile,urllib.error,urllib.parse,urllib.request,uuid
from pathlib import Path
spec=importlib.util.spec_from_file_location('helpers',Path(__file__).with_name('enterprise-online-e2e.py'))
helpers=importlib.util.module_from_spec(spec);spec.loader.exec_module(helpers)


def run_case(binary, root, kind, point):
    data=root/'data';password=str(uuid.uuid4())
    env=dict(os.environ,XDG_CONFIG_HOME=str(root/'config'),APPDATA=str(root/'config'))
    cmd=[binary,'enterprise','--data-dir',str(data)]
    def cli(*args,stdin=None):return subprocess.run(cmd+list(args),input=stdin,text=True,capture_output=True,check=True,timeout=30,env=env).stdout.strip()
    tenant=cli('init','--login','owner','--tenant','甲','--password-stdin',stdin=password+'\n').split()[-1]
    other=str(uuid.uuid4());cli('add-tenant','--tenant-id',other,'--tenant','乙','--owner','owner')
    base=f'http://127.0.0.1:{helpers.free_port()}';log=(root/'server.log').open('wb')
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
        try:r=urllib.request.urlopen(urllib.request.Request(base+'/enterprise/'+route,data=body,headers=headers),timeout=60)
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
    audit={'web_restore':'folder_restored','cli_remove':'cli_folder_removed',
           'cli_restore_types':'cli_folder_restored','cli_reindex_types':'cli_folder_reindexed'}[kind]
    def stats():
        with sqlite3.connect(control) as db:return (
            db.execute('SELECT acl_version FROM tenants WHERE id=?',(tenant,)).fetchone()[0],
            db.execute('SELECT COUNT(*) FROM audit_logs WHERE tenant_id=? AND action=?',(tenant,audit)).fetchone()[0],
            db.execute('SELECT COUNT(*) FROM enterprise_folder_action_intents WHERE tenant_id=?',(tenant,)).fetchone()[0])
    def excluded(path):
        with sqlite3.connect(tenant_db) as db:return bool(db.execute('SELECT EXISTS(SELECT 1 FROM root_exclusions WHERE path=?)',(str(path),)).fetchone()[0])
    server=start()
    try:
        owner,foreign=Session(tenant),Session(other)
        parent=owner.call('folder/create',{'name':'project','parent_id':None,'operation_id':str(uuid.uuid4())})['folder_id']
        child=owner.call('folder/create',{'name':'child','parent_id':parent,'operation_id':str(uuid.uuid4())})['folder_id']
        target={'folder_id':child,'name':'original.md','operation_id':str(uuid.uuid4())};content=b'# Synthetic\nMarker514\n'
        item=owner.call('upload?'+urllib.parse.urlencode({'target':json.dumps(target)}),content)
        foreign.call('draft',{'question':'另一个租户的草稿','images':[]})
        def idle():
            value=owner.call('workspace');return all(x['status'] not in ('pending','indexing') for x in value['roots']) and not value['status']['tasks']
        helpers.wait_for(idle,timeout=90)
        with sqlite3.connect(tenant_db) as db:original=Path(db.execute('SELECT path FROM managed_files WHERE id=?',(item['id'],)).fetchone()[0])
        child_path=original.parent;project=child_path.parent;path=project if kind=='web_restore' else child_path
        old_rules=b'# handwritten rule\n';rules=path/'.sagignore'
        if kind.endswith('_types'):rules.write_bytes(old_rules)
        def cli_folder(command,extensions=None):
            payload={'path':str(child_path),'command':{'command':command}}
            if extensions is not None:payload['command']['extensions']=extensions
            return payload
        if kind=='web_restore':
            owner.call('roots/remove-all',{});route='folder/restore';payload={'folder_id':parent}
        elif kind=='cli_remove':route='cli/execute';payload=cli_folder('remove')
        elif kind=='cli_restore_types':
            owner.call('cli/execute',cli_folder('remove'));route='cli/execute';payload=cli_folder('add_with_types',['md'])
        else:route='cli/execute';payload=cli_folder('add_with_types',['md'])
        helpers.wait_for(idle,timeout=90)
        initial=excluded(path);assert initial==(kind in ('web_restore','cli_restore_types'))
        before=stats();assert before[2]==0
        if point.startswith('folder_action_after_'):
            stop(server);server=start(point);helpers.wait_for(idle,timeout=90)
            try:owner.call(route,payload);raise AssertionError('test build did not stop at '+point)
            except (urllib.error.URLError,http.client.RemoteDisconnected,ConnectionResetError):pass
            assert server.wait(timeout=20)==-9
        elif point=='deferred_control_commit_failure':
            with sqlite3.connect(control) as db:db.executescript(f'''
                CREATE TABLE inject_parent(id INTEGER PRIMARY KEY);
                CREATE TABLE inject_child(parent_id INTEGER,FOREIGN KEY(parent_id) REFERENCES inject_parent(id) DEFERRABLE INITIALLY DEFERRED);
                CREATE TRIGGER inject_commit_failure AFTER INSERT ON audit_logs WHEN NEW.action='{audit}'
                    BEGIN INSERT INTO inject_child VALUES(1); END;
            ''')
            owner.call(route,payload,expected=503)
            assert stats()==(before[0],before[1],1)
            owner.call('workspace',expected=503)
            assert foreign.call('draft')['question']=='另一个租户的草稿'
            with sqlite3.connect(control) as db:db.execute('DROP TRIGGER inject_commit_failure')
            stop(server)
        elif point=='external_rules':
            stop(server);server=start('folder_action_after_rules');helpers.wait_for(idle,timeout=90)
            try:owner.call(route,payload)
            except (urllib.error.URLError,http.client.RemoteDisconnected,ConnectionResetError):pass
            assert server.wait(timeout=20)==-9
            expected_new=rules.read_bytes();rules.write_bytes(b'# external edit must survive\n')
            server=start();owner.call('workspace',expected=503)
            assert foreign.call('draft')['question']=='另一个租户的草稿'
            assert rules.read_bytes()==b'# external edit must survive\n'
            stop(server);rules.write_bytes(expected_new)
        else:raise AssertionError(point)
        server=start()
        committed=point not in ('folder_action_after_intent','folder_action_after_rules','external_rules')
        assert stats()==(before[0]+int(committed),before[1]+int(committed),0),(kind,point,stats(),before)
        assert original.read_bytes()==content and foreign.call('draft')['question']=='另一个租户的草稿'
        if not committed:
            assert excluded(path)==initial
            if kind.endswith('_types'):assert rules.read_bytes()==old_rules
            helpers.wait_for(idle,timeout=90);owner.call(route,payload)
        assert stats()==(before[0]+1,before[1]+1,0)
        assert excluded(path)==(kind=='cli_remove')
        if kind.endswith('_types'):
            result=rules.read_bytes();assert result.startswith(old_rules) and b'Super-SAG index options' in result
        assert original.read_bytes()==content
        return {'action':kind,'point':point,'single_audit':True,'original_preserved':True,
                'rules_preserved':True,'other_tenant_usable':True,'recovered':True}
    except Exception:
        log.flush();print('CASE:',kind,point,'SERVICE LOG:',(root/'server.log').read_text(errors='replace')[-10000:])
        raise
    finally:
        if server.poll() is None:stop(server)
        log.close()


def main():
    parser=argparse.ArgumentParser();parser.add_argument('--binary',required=True);binary=str(Path(parser.parse_args().binary).resolve())
    basic=['folder_action_after_intent','folder_action_after_tenant_commit','folder_action_after_control_commit','deferred_control_commit_failure']
    with_rules=['folder_action_after_intent','folder_action_after_rules','folder_action_after_tenant_commit',
                'folder_action_after_control_commit','deferred_control_commit_failure','external_rules']
    cases=[(kind,point) for kind in ('web_restore','cli_remove') for point in basic]
    cases += [(kind,point) for kind in ('cli_restore_types','cli_reindex_types') for point in with_rules]
    outcomes=[]
    with tempfile.TemporaryDirectory(prefix='sag-folder-action-crash-') as directory:
        for index,(kind,point) in enumerate(cases):
            root=Path(directory)/str(index);root.mkdir();outcomes.append(run_case(binary,root,kind,point))
    if os.environ.get('SAG_TEST_REPORT'):
        with open(binary,'rb') as executable:fingerprint=hashlib.file_digest(executable,'sha256').hexdigest()
        Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({'instrumented_candidate_sha256':fingerprint,
            'test_feature':'test-fault-injection','source':'synthetic fixtures','outcomes':outcomes,
            'limit':'进程 SIGKILL、控制库提交失败和外部规则改动，不代表整机断电或硬盘故障测试。'},ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
    print('PASS: 网页恢复、CLI 移除与恢复、重索引规则在中断、提交失败和外部改动后可恢复。')

if __name__=='__main__':main()
