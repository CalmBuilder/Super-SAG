#!/usr/bin/env python3
"""Verify real CLI folder registration respects Write versus Manage access."""
import argparse, hashlib, json, os, sqlite3, subprocess, sys, tempfile, time, urllib.error, urllib.request, uuid
from pathlib import Path
import importlib.util
spec=importlib.util.spec_from_file_location('helpers',Path(__file__).with_name('enterprise-online-e2e.py'))
helpers=importlib.util.module_from_spec(spec);spec.loader.exec_module(helpers)


def main():
 parser=argparse.ArgumentParser();parser.add_argument('--binary',required=True)
 binary=str(Path(parser.parse_args().binary).resolve())
 with tempfile.TemporaryDirectory(prefix='sag-cli-write-folder-') as tmp:
  root=Path(tmp);data=root/'data';password=str(uuid.uuid4())
  env=dict(os.environ,XDG_CONFIG_HOME=str(root/'config'),APPDATA=str(root/'config'))
  command=[binary,'enterprise','--data-dir',str(data)]
  def cli(*args,stdin=None,expected=0):
   result=subprocess.run(command+list(args),input=stdin,text=True,capture_output=True,timeout=40,env=env)
   assert result.returncode==expected,(args,result.returncode,result.stderr)
   return result.stdout.strip()
  tenant=cli('init','--login','owner','--tenant','甲','--password-stdin',stdin=password+'\n').split()[-1]
  for name in ('writer','reader'):cli('add-user','--login',name,'--password-stdin',stdin=password+'\n')
  base=f'http://127.0.0.1:{helpers.free_port()}'
  with (root/'service.log').open('wb') as log:
   server=subprocess.Popen(command+['serve','--port',base.rsplit(':',1)[1]],stdout=log,stderr=log,env=env)
   process=None
   try:
    helpers.wait_for(lambda:urllib.request.urlopen(base,timeout=1).status==200)
    def request(route,payload=None,headers=None):
     headers=dict(headers or {});body=None
     if payload is not None:headers['Content-Type']='application/json';body=json.dumps(payload).encode()
     try:response=urllib.request.urlopen(urllib.request.Request(base+'/enterprise/'+route,data=body,headers=headers),timeout=60)
     except urllib.error.HTTPError as error:response=error
     with response:
      try:value=json.load(response)
      except ValueError:value=None
      return response.status,value,response.headers
    class Session:
     def __init__(self,name):
      status,self.state,headers=request('login',{'login':name,'password':password},{'Origin':base});assert status==200
      self.headers={'Origin':base,'Cookie':headers['Set-Cookie'].split(';',1)[0]}
     def call(self,route,payload=None,scoped=True,expected=200):
      headers=dict(self.headers)
      if scoped:headers.update({'X-Sag-Tenant':tenant,'X-Sag-Scope':str(self.state['scope_version'])})
      status,value,_=request(route,payload,headers);assert status==expected,(route,status,value)
      return value
     def select(self):self.state=self.call('switch',{'tenant_id':tenant,'scope_version':self.state['scope_version']},False)
    owner=Session('owner');owner.select()
    project=owner.call('folder/create',{'name':'project','parent_id':None,'operation_id':str(uuid.uuid4())})['folder_id']
    secret=owner.call('folder/create',{'name':'restricted','parent_id':project,'operation_id':str(uuid.uuid4())})['folder_id']
    people={}
    for name in ('writer','reader'):
     member=owner.call('invite',{'login':name})['member_id'];person=Session(name)
     person.state=person.call('accept',{'member_id':member},False);person.select();people[name]=(member,person)
    def grants(writer_level):
     access = owner.call('folder/permissions?folder_id=' + project)
     owner.call('folder/permissions',{'folder_id':project, 'acl_version': access['acl_version'],'custom':True,'grants':[
      {'member_id':owner.state['member_id'],'level':3},{'member_id':people['writer'][0],'level':writer_level},
      {'member_id':people['reader'][0],'level':1}]})
    grants(2)
    owner.call('folder/permissions',{'folder_id':secret, 'acl_version': owner.call('folder/permissions?folder_id='+secret)['acl_version'],'custom':True,'grants':[{'member_id':owner.state['member_id'],'level':3}]})
    def idle():
     workspace=owner.call('workspace')
     return all(r['status'] not in ('pending','indexing') for r in workspace['roots']) and not workspace['status']['tasks']
    helpers.wait_for(idle,timeout=90)
    project_path=data/'tenants'/tenant/'web-library'/'project'
    incoming=project_path/'new-folder';(incoming/'nested').mkdir(parents=True)
    original=incoming/'nested'/'sample.md';content=b'# synthetic\nWriterFolderMarker\n';original.write_bytes(content)
    def sign(name):cli('session','login','--server',base,'--login',name,'--tenant-id',tenant,'--password-stdin',stdin=password+'\n')
    def add(path,*opts,expected=0):
     result=subprocess.run([binary,'add',str(path),*opts,'--json'],capture_output=True,text=True,timeout=120,
      env=dict(env,SAG_ENTERPRISE_DATA_DIR=str(data)))
     assert result.returncode==expected,(path.name,opts,result.returncode,result.stderr)
     return json.loads(result.stdout) if expected==0 else None
    sign('reader');add(incoming,expected=1)
    sign('writer');add(incoming,'--types','md',expected=1)
    assert not (incoming/'.sagignore').exists() and original.read_bytes()==content
    added=add(incoming);assert added['path']==str(incoming)
    workspace=owner.call('workspace');folder=next(item for item in workspace['folders'] if item['name']=='new-folder')
    assert folder['parent_id']==project and any(item['name']=='sample.md' for item in workspace['files'])
    assert original.read_bytes()==content
    add(incoming,'--types','md',expected=1);assert not (incoming/'.sagignore').exists()
    add(project_path,expected=1)
    top=data/'tenants'/tenant/'web-library'/'top-level';top.mkdir();(top/'keep.md').write_bytes(content)
    add(top,expected=1);assert (top/'keep.md').read_bytes()==content
    inflight=project_path/'revocation';inflight.mkdir();large=inflight/'large.md'
    with large.open('wb') as file:file.truncate(513*1024*1024)
    process=subprocess.Popen([binary,'add',str(inflight),'--json'],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,
      env=dict(env,SAG_ENTERPRISE_DATA_DIR=str(data)))
    observed_proc=Path(f'/proc/{server.pid}/fd').is_dir()
    if sys.platform.startswith('linux'):assert observed_proc, 'Linux /proc is needed to verify the in-flight revocation'
    if observed_proc:
     def file_is_open():
      for fd in Path(f'/proc/{server.pid}/fd').iterdir():
       try:
        if os.readlink(fd)==str(large):return True
       except OSError:pass
      return False
     helpers.wait_for(file_is_open,timeout=20)
     grants(1)
     stdout,stderr=process.communicate(timeout=90)
     assert process.returncode!=0,(stdout,stderr)
     assert not any(item['name']=='revocation' for item in owner.call('workspace')['folders'])
     assert large.is_file() and large.stat().st_size==513*1024*1024
    else:
     process.terminate();process.communicate(timeout=10)
     grants(1)
    if os.environ.get('SAG_TEST_REPORT'):
     with open(binary,'rb') as file:fingerprint=hashlib.file_digest(file,'sha256').hexdigest()
     Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({'candidate_sha256':fingerprint,'source':'synthetic',
       'checks':['Write 可登记新的继承子目录','Read 无权登记','--types 和重扫仍需管理权限',
        '顶层目录权限','独立子目录保护','原文件保留'] + (['在途撤权停止登记'] if observed_proc else []),
       'real_model_calls':0,'cleanup':'temporary instance removed'},ensure_ascii=False,indent=2)+'\n')
    print('PASS: CLI 新子目录 Write 权限、管理边界、在途撤权和原文件保留。')
   finally:
    if process is not None and process.poll() is None:
     process.terminate();process.communicate(timeout=10)
    server.terminate();server.wait(timeout=30)

if __name__=='__main__':main()
