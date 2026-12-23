#!/usr/bin/env python3
"""Exercise Agent artifact import in a real, isolated enterprise service."""
import argparse
import concurrent.futures
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

spec = importlib.util.spec_from_file_location('enterprise_online_e2e', Path(__file__).with_name('enterprise-online-e2e.py'))
helpers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helpers)
wait_for, free_port = helpers.wait_for, helpers.free_port


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    binary = str(Path(parser.parse_args().binary).resolve())
    with tempfile.TemporaryDirectory(prefix='sag-enterprise-artifacts-') as temporary:
        root, password = Path(temporary), str(uuid.uuid4())
        data = root / 'data'
        env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'), APPDATA=str(root / 'config'))

        def cli(*args, stdin=None):
            result = subprocess.run([binary, 'enterprise', '--data-dir', str(data), *args],
                                    input=stdin, text=True, capture_output=True, timeout=60, env=env)
            assert result.returncode == 0, result.stderr
            return result.stdout.strip()

        tenant = cli('init', '--login', 'owner', '--tenant', '甲', '--system-admin',
                     '--password-stdin', stdin=password+'\n').split()[-1]
        other = str(uuid.uuid4())
        cli('add-tenant', '--tenant-id', other, '--tenant', '乙', '--owner', 'owner')
        for user in ['writer', 'peer']:
            cli('add-user', '--login', user, '--password-stdin', stdin=password+'\n')
        base = f'http://127.0.0.1:{free_port()}'
        log = (root / 'service.log').open('ab')

        def launch():
            process = subprocess.Popen([binary, 'enterprise', '--data-dir', str(data), 'serve',
                '--port', base.rsplit(':',1)[1]], stdout=log, stderr=log, env=env)
            wait_for(lambda: urllib.request.urlopen(base,timeout=1).status == 200)
            return process

        process = launch()
        try:
            def request(route, payload=None, headers=None):
                headers = dict(headers or {})
                if payload is None: body = None
                elif isinstance(payload,bytes): body = payload
                else:
                    headers['Content-Type'] = 'application/json'
                    body = json.dumps(payload).encode()
                try:
                    response = urllib.request.urlopen(urllib.request.Request(base+'/enterprise/'+route,
                        data=body,headers=headers),timeout=180)
                except urllib.error.HTTPError as error:
                    response = error
                with response:
                    raw = response.read()
                    try: value = json.loads(raw)
                    except ValueError: value = raw
                    return response.status,value,response.headers

            class Session:
                def __init__(self,login,secret=password):
                    status,self.state,headers = request('login',{'login':login,'password':secret},{'Origin':base})
                    assert status == 200
                    self.cookie = headers['Set-Cookie'].split(';',1)[0]
                def headers(self,scoped=True):
                    value = {'Cookie':self.cookie,'Origin':base}
                    if scoped: value.update({'X-Sag-Tenant':self.state['tenant_id'],'X-Sag-Scope':str(self.state['scope_version'])})
                    return value
                def call(self,route,payload=None,scoped=True):
                    status,value,_ = request(route,payload,self.headers(scoped))
                    return status,value
                def select(self,tenant_id):
                    status,self.state = self.call('switch',{'tenant_id':tenant_id,'scope_version':self.state['scope_version']},False)
                    assert status == 200

            owner,writer,peer,beta = Session('owner'),Session('writer'),Session('peer'),Session('owner')
            owner.select(tenant)
            beta.select(other)
            for user,session in [('writer',writer),('peer',peer)]:
                status,invited=owner.call('invite',{'login':user});assert status == 200
                status,session.state=session.call('accept',{'member_id':invited['member_id']},False);assert status == 200
                session.select(tenant)

            def folder(name,parent=None):
                status,value=owner.call('folder/create',{'name':name,'parent_id':parent,'operation_id':str(uuid.uuid4())})
                assert status == 200,value
                return value['folder_id']

            source,dest=folder('交付目录'),folder('归档目录')
            bundle,secret=folder('网页包',source),None
            secret=folder('受限附件',bundle)
            def grant(folder_id,writer_level,peer_level=0):
                grants=[{'member_id':owner.state['member_id'],'level':3}]
                if writer_level: grants.append({'member_id':writer.state['member_id'],'level':writer_level})
                if peer_level: grants.append({'member_id':peer.state['member_id'],'level':peer_level})
                status,value=owner.call('folder/permissions',{'folder_id':folder_id, 'acl_version': owner.call('folder/permissions?folder_id='+folder_id)[1]['acl_version'],'custom':True,'grants':grants})
                assert status == 200,value

            grant(source,1,1)
            grant(dest,2,2)
            grant(secret,0)
            def upload(session,folder_id,name,contents,replace=None):
                target={'folder_id':folder_id,'name':name,'operation_id':str(uuid.uuid4()),'replace':replace}
                status,value,_=request('upload?'+urllib.parse.urlencode({'target':json.dumps(target)}),contents,session.headers())
                assert status == 200,value
                return value

            original=upload(owner,source,'public.md',b'# initial public content\n')
            source_index=upload(owner,bundle,'index.html',b'<img src="restricted/secret.png">')
            source_asset=upload(owner,secret,'secret.png',b'secret image')

            def scan(session):
                return session.call('artifacts',{'type':'scan','options':{'sources':[{'agent':'codex','enabled':True,
                    'directory':source}],'formats':['markdown','html','image'],'destination':dest}})
            def start(session,token,auto=False):
                return session.call('artifacts',{'type':'start','scan':token,'exclude_all':False,
                    'exceptions':[],'auto_sync':auto})
            def workspace(session):
                status,value=session.call('workspace');assert status == 200,value
                return value
            def output_files(session):
                value=workspace(session)
                folder_ids={f['id'] for f in value['folders'] if f['parent_id']==dest and f['name']=='codex'}
                return [f for f in value['files'] if f['folder_id'] in folder_ids]

            status,preview=scan(writer);assert status == 200,preview
            assert [item['name'] for item in preview['candidates']] == ['public.md'],preview
            assert str(root) not in json.dumps(preview,ensure_ascii=False)
            assert 'secret' not in json.dumps(preview,ensure_ascii=False)
            assert peer.call('artifacts',{'type':'page','scan':preview['scan'],'page':0})[0] != 200
            status,report=start(writer,preview['scan']);assert status == 200 and report['changed'] == 1,report
            copied=wait_for(lambda: next((f for f in output_files(writer) if f['name']=='public.md'),None))
            assert not workspace(beta)['files']

            # A fully authorized HTML bundle follows the original collector's
            # update rules, including removed assets and an edited archive.
            status,preview=scan(owner);assert status == 200,preview
            bundle_item=next(item for item in preview['candidates'] if item['name']=='网页包')
            status,report=owner.call('artifacts',{'type':'start','scan':preview['scan'],'exclude_all':True,
                'exceptions':[bundle_item['id']],'auto_sync':False})
            assert status == 200 and report['failed']==0,report
            view=workspace(owner)
            codex=next(f['id'] for f in view['folders'] if f['parent_id']==dest and f['name']=='codex')
            archived=next(f['id'] for f in view['folders'] if f['parent_id']==codex and f['name']=='网页包')
            archived_sub=next(f['id'] for f in view['folders'] if f['parent_id']==archived and f['name']=='受限附件')
            asset=next(f for f in view['files'] if f['folder_id']==archived_sub and f['name']=='secret.png')
            assert owner.call('file/action',{'file_id':source_asset['id'],'revision':source_asset['revision'],'action':'delete'})[0] == 200
            status,preview=scan(owner);assert status == 200,preview
            bundle_item=next(item for item in preview['candidates'] if item['name']=='网页包')
            status,report=owner.call('artifacts',{'type':'start','scan':preview['scan'],'exclude_all':True,
                'exceptions':[bundle_item['id']],'auto_sync':False})
            assert status == 200 and report['failed']==0,report
            assert all(f['id']!=asset['id'] for f in workspace(owner)['files'])
            old_index=next(f for f in workspace(owner)['files'] if f['folder_id']==archived and f['name']=='index.html')
            upload(owner,archived,'index.html',b'<p>member edit</p>',
                   {'file_id':old_index['id'],'revision':old_index['revision']})
            source_index=upload(owner,bundle,'index.html',b'<p>new source</p>',
                                {'file_id':source_index['id'],'revision':source_index['revision']})
            status,preview=scan(owner);assert status == 200,preview
            bundle_item=next(item for item in preview['candidates'] if item['name']=='网页包')
            status,report=owner.call('artifacts',{'type':'start','scan':preview['scan'],'exclude_all':True,
                'exceptions':[bundle_item['id']],'auto_sync':False})
            assert status == 200 and report['failed']==0,report
            view=workspace(owner)
            revised=next(f['id'] for f in view['folders'] if f['parent_id']==codex and f['name']=='网页包 (2)')
            revised_index=next(f for f in view['files'] if f['folder_id']==revised and f['name']=='index.html')
            status,content,_=request('file/download?'+urllib.parse.urlencode({'file_id':old_index['id']}),headers=owner.headers())
            assert status == 200 and b'member edit' in content
            source_index=upload(owner,bundle,'index.html',b'<p>newer source</p>',
                                {'file_id':source_index['id'],'revision':source_index['revision']})
            status,preview=scan(owner);assert status == 200,preview
            bundle_item=next(item for item in preview['candidates'] if item['name']=='网页包')
            status,report=owner.call('artifacts',{'type':'start','scan':preview['scan'],'exclude_all':True,
                'exceptions':[bundle_item['id']],'auto_sync':False})
            assert status == 200 and report['failed']==0,report
            view=workspace(owner)
            assert not any(f['parent_id']==codex and f['name']=='网页包 (3)' for f in view['folders'])
            updated_index=next(f for f in view['files'] if f['folder_id']==revised and f['name']=='index.html')
            assert updated_index['id']==revised_index['id'] and updated_index['revision']>revised_index['revision']
            assert all('sag-user-edit-marker' not in f['name'] for f in view['files'])

            # Revoke a descendant while the root remains readable and a large
            # bundle is actually being copied. No part may be published.
            slow_bundle=folder('耗时网页',source)
            slow_child=folder('资源',slow_bundle)
            grant(slow_child,1,1)
            upload(owner,slow_bundle,'index.html','<img src="资源/large.png">'.encode())
            slow_file=upload(owner,slow_child,'large.png',b'placeholder')
            tenant_db=data/'tenants'/tenant/'sag.sqlite'
            size=384*1024*1024
            digest=hashlib.sha256()
            zeros=bytes(1024*1024)
            for _ in range(size//len(zeros)): digest.update(zeros)
            with sqlite3.connect(tenant_db) as db:
                source_path=Path(db.execute('SELECT path FROM managed_files WHERE id=?',(slow_file['id'],)).fetchone()[0])
                with source_path.open('wb') as file: file.truncate(size)
                db.execute('UPDATE managed_files SET sha256=?,revision=revision+1 WHERE id=?',
                           (digest.hexdigest(),slow_file['id']))
                db.commit()
            status,preview=scan(writer);assert status == 200,preview
            slow_item=next(item for item in preview['candidates'] if item['name']=='耗时网页')
            def import_slow():
                return writer.call('artifacts',{'type':'start','scan':preview['scan'],'exclude_all':True,
                    'exceptions':[slow_item['id']],'auto_sync':False})
            def copying():
                parent=data/'tenants'/tenant/'.artifact-staging'
                for candidate in parent.glob('*/codex/.agent-artifact-*/output/资源/large.png'):
                    try:
                        if 0<candidate.stat().st_size<size: return candidate
                    except FileNotFoundError: pass
                return None
            with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                future=pool.submit(import_slow)
                deadline=time.monotonic()+150
                while not copying() and time.monotonic()<deadline:
                    if future.done(): raise AssertionError(f'import ended before the copy began: {future.result()}')
                    time.sleep(.01)
                assert copying(), 'the large bundle did not enter the copy stage'
                grant(slow_child,0,1)
                status,report=future.result(timeout=60)
            assert status == 200 and report['failed']>0,report
            assert any('停止' in error for error in report['errors']),report
            view=workspace(writer)
            assert any(f['id']==source for f in view['folders'])
            assert not any(f['parent_id']==codex and f['name']=='耗时网页' for f in view['folders'])

            # Simulate a crash after an obsolete file was moved to its
            # recoverable backup, but before deletion committed.
            recovery=upload(owner,dest,'recovery.md',b'# recover me\n')
            recovery_deleted=upload(owner,dest,'deleted-on-recovery.md',b'# pending removal\n')
            process.terminate();process.wait(timeout=30)
            tenant_db=data/'tenants'/tenant/'sag.sqlite'
            with sqlite3.connect(tenant_db) as db:
                path,sha,revision=db.execute('SELECT path,sha256,revision FROM managed_files WHERE id=?',(recovery['id'],)).fetchone()
                original_path=Path(path)
                backup=data/'tenants'/tenant/'.staging'/f"artifact-delete-{recovery['id']}-r{revision}.backup"
                os.link(original_path,backup)
                os.unlink(original_path)
                root_path=db.execute("SELECT path FROM roots WHERE ? LIKE path || '/%' ORDER BY length(path) DESC LIMIT 1",(path,)).fetchone()[0]
                db.execute('INSERT INTO enterprise_artifact_deletions(file_id,revision,sha256,original,backup) VALUES(?,?,?,?,?)',
                           (recovery['id'],revision,sha,path,str(backup)))
                db.execute('INSERT OR IGNORE INTO root_exclusions(path,root) VALUES(?,?)',(path,root_path))
                deleted_path,deleted_sha,deleted_revision=db.execute('SELECT path,sha256,revision FROM managed_files WHERE id=?',
                    (recovery_deleted['id'],)).fetchone()
                deleted_backup=data/'tenants'/tenant/'.staging'/f"artifact-delete-{recovery_deleted['id']}-r{deleted_revision}.backup"
                os.link(deleted_path,deleted_backup)
                db.execute('INSERT INTO enterprise_artifact_deletions(file_id,revision,sha256,original,backup) VALUES(?,?,?,?,?)',
                           (recovery_deleted['id'],deleted_revision,deleted_sha,deleted_path,str(deleted_backup)))
                db.execute("UPDATE managed_files SET state='deleted' WHERE id=?",(recovery_deleted['id'],))
                db.commit()
            process=launch()
            workspace(owner)  # Opening the tenant performs recovery.
            assert original_path.read_bytes()==b'# recover me\n' and not backup.exists()
            assert not Path(deleted_path).exists() and not deleted_backup.exists()
            with sqlite3.connect(tenant_db) as db:
                assert db.execute('SELECT COUNT(*) FROM enterprise_artifact_deletions').fetchone()[0]==0
                assert db.execute('SELECT COUNT(*) FROM root_exclusions WHERE path=?',(path,)).fetchone()[0]==0

            # A scanned token cannot survive a loss of source permission.
            upload(owner,source,'pending.md',b'# pending\n')
            status,preview=scan(writer);assert status == 200,preview
            grant(source,0,1)
            assert start(writer,preview['scan'])[0] != 200
            assert not any(f['name']=='pending.md' for f in output_files(writer))
            ticket=writer.call('artifacts',{'type':'status','agent':'codex'})[1]['_resume']
            assert writer.call('jobs/resume',ticket)[0]==403
            grant(source,1,1)
            status,preview=scan(writer);assert status==200
            assert start(writer,preview['scan'])[0]==403
            ticket=writer.call('artifacts',{'type':'status','agent':'codex'})[1]['_resume']
            assert writer.call('jobs/resume',ticket)[0]==200
            print("PASS restored ACL requires explicit creator resume")

            # A changed source never overwrites a destination edited by a member.
            upload(writer,copied['folder_id'],copied['name'],b'# member edit\n',
                   {'file_id':copied['id'],'revision':copied['revision']})
            original=upload(owner,source,'public.md',b'# revised public content\n',
                            {'file_id':original['id'],'revision':original['revision']})
            status,preview=scan(writer);assert status == 200,preview
            status,report=start(writer,preview['scan'],True);assert status == 200 and report['failed']==0,report
            files=output_files(writer)
            assert {'public.md','public (2).md','pending.md'}.issubset({f['name'] for f in files}),files
            alternative=next(f for f in files if f['name']=='public (2).md')
            status,content,_=request('file/download?'+urllib.parse.urlencode({'file_id':copied['id']}),headers=writer.headers())
            assert status == 200 and b'member edit' in content
            upload(owner,source,'public.md',b'# newer public content\n',
                   {'file_id':original['id'],'revision':original['revision']})
            status,preview=scan(writer);assert status == 200,preview
            status,report=start(writer,preview['scan'],True);assert status == 200 and report['failed']==0,report
            files=output_files(writer)
            updated=next(f for f in files if f['name']=='public (2).md')
            assert updated['id']==alternative['id'] and updated['revision']>alternative['revision']
            assert not any(f['name']=='public (3).md' for f in files)

            # Scheduled jobs survive restart, recheck permissions, and import new files.
            upload(owner,source,'after-restart.md',b'# scheduled\n')
            process.terminate();process.wait(timeout=30);process=launch()
            wait_for(lambda:any(f['name']=='after-restart.md' for f in output_files(writer)),timeout=35)
            grant(source,0,1)
            upload(owner,source,'revoked.md',b'# must not import\n')
            process.terminate();process.wait(timeout=30);process=launch()
            wait_for(lambda:writer.call('artifacts',{'type':'status','agent':'codex'})[1].get('_enterprise_disabled'))
            time.sleep(2)
            assert not any(f['name']=='revoked.md' for f in output_files(writer))

            # Reauthorizing the folder is insufficient after a password reset.
            grant(source, 1)
            account=next(u for u in owner.call('platform/users',scoped=False)[1] if u['login']=='writer')
            replacement=str(uuid.uuid4())
            assert owner.call('platform/user/reset-password',dict(user_id=account['id'],
                expected_version=account['session_version'],admin_password=password,
                new_password=replacement,confirm_password=replacement),False)[0]==200
            writer=Session('writer',replacement)
            writer.select(tenant)
            status,preview=scan(writer)
            assert status==200
            assert start(writer,preview['scan'],True)[0]==403
            assert writer.call('artifacts',{'type':'status','agent':'codex'})[1]['_enterprise_disabled']
            resume=writer.call('artifacts',{'type':'status','agent':'codex'})[1]['_resume']
            with sqlite3.connect(data/'control.sqlite') as db:
                assert set(db.execute('SELECT reason FROM enterprise_job_stop_reasons WHERE job_id=?',[resume['job_id']]))=={('acl',),('security',)}
            assert writer.call('jobs/resume',resume)[0]==200
            assert writer.call('jobs/resume',resume)[0]==409
            with sqlite3.connect(data/'control.sqlite') as db:
                assert db.execute('SELECT auto_sync FROM enterprise_artifact_jobs WHERE job_id=?',[resume['job_id']]).fetchone()==(1,)
            print('PASS stacked ACL and security reasons, restore previous Agent schedule')
            print('PASS password reset prevents restarting a suspended Agent job via save')

            # A conflicting newer original is never replaced by recovery; a
            # damaged tenant must not prevent another tenant from serving.
            status,created=beta.call('folder/create',{'name':'乙恢复','parent_id':None,'operation_id':str(uuid.uuid4())})
            assert status==200
            conflict=upload(beta,created['folder_id'],'conflict.md',b'# before crash\n')
            process.terminate();process.wait(timeout=30)
            foreign_db=data/'tenants'/other/'sag.sqlite'
            with sqlite3.connect(foreign_db) as db:
                conflict_path,conflict_sha,conflict_revision=db.execute('SELECT path,sha256,revision FROM managed_files WHERE id=?',
                    (conflict['id'],)).fetchone()
                conflict_backup=data/'tenants'/other/'.staging'/f"artifact-delete-{conflict['id']}-r{conflict_revision}.backup"
                os.link(conflict_path,conflict_backup)
                db.execute('INSERT INTO enterprise_artifact_deletions(file_id,revision,sha256,original,backup) VALUES(?,?,?,?,?)',
                           (conflict['id'],conflict_revision,conflict_sha,conflict_path,str(conflict_backup)))
                db.commit()
                changed=Path(conflict_path).with_name('new-version.tmp')
                changed.write_bytes(b'# newer user content\n')
                os.replace(changed,conflict_path)
            process=launch()
            assert beta.call('workspace')[0] != 200
            assert Path(conflict_path).read_bytes()==b'# newer user content\n'
            assert conflict_backup.read_bytes()==b'# before crash\n'
            assert owner.call('workspace')[0] == 200
            print('PASS: restricted scan, session-bound tickets, managed archive, conflict handling, restart and revocation')
        finally:
            process.terminate();process.wait(timeout=30);log.close()


if __name__ == '__main__':
    main()
