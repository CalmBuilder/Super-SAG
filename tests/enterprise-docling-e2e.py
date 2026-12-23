#!/usr/bin/env python3
"""Check the platform-shared component lifecycle with an isolated synthetic runtime."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import subprocess
import tempfile
import urllib.error
import urllib.parse
import urllib.request
import uuid

spec=importlib.util.spec_from_file_location('online_helpers',Path(__file__).with_name('enterprise-online-e2e.py'))
helpers=importlib.util.module_from_spec(spec)
spec.loader.exec_module(helpers)


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--binary',required=True)
    binary=str(Path(parser.parse_args().binary).resolve())
    with tempfile.TemporaryDirectory(prefix='sag-docling-operator-') as directory:
        root=Path(directory)
        data,password=root/'data',str(uuid.uuid4())
        env=dict(os.environ,XDG_CONFIG_HOME=str(root/'config'),APPDATA=str(root/'config'))
        def cli(*args,stdin=None,ok=True):
            result=subprocess.run([binary,'enterprise','--data-dir',str(data),*args],input=stdin,
                text=True,capture_output=True,env=env,timeout=90)
            assert (result.returncode==0)==ok,(args,result.stdout,result.stderr)
            return result.stdout.strip()
        tenant=cli('init','--login','owner','--tenant','甲','--password-stdin',stdin=password+'\n').split()[-1]
        other=str(uuid.uuid4())
        cli('add-tenant','--tenant-id',other,'--tenant','乙','--owner','owner')
        cli('add-user','--login','reader','--password-stdin',stdin=password+'\n')

        component=root/'synthetic-component'
        executable=component/'python'/'bin'/'python3.12'
        executable.parent.mkdir(parents=True)
        (component/'site-packages').mkdir()
        (component/'models').mkdir()
        executable.write_text('#!/bin/sh\nwhile [ "$#" -gt 0 ]; do\n'
            ' if [ "$1" = "--output-file" ]; then shift; printf "synthetic probe\\n" > "$1"; exit 0; fi\n'
            ' shift\ndone\nexit 1\n',encoding='utf-8')
        executable.chmod(0o755)
        raw=executable.read_bytes()
        manifest={'schema':1,'component_version':'2.140.0-documents.1','profile':'documents',
            'platform':f'{platform.system().lower()}-{platform.machine()}',
            'python':'python/bin/python3.12','site_packages':'site-packages','models':'models',
            'supported_extensions':['pdf'],'files':[{'path':'python/bin/python3.12','size':len(raw),
            'sha256':hashlib.sha256(raw).hexdigest()}]}
        (component/'manifest.json').write_text(json.dumps(manifest),encoding='utf-8')

        # A packaged deployment activates its single bundled component at init.
        bundled_data=root/'bundled-data'
        bundled_env=dict(env,SAG_ENTERPRISE_DOCLING_BUNDLE=str(component))
        bundled_cmd=[binary,'enterprise','--data-dir',str(bundled_data)]
        initialized=subprocess.run(bundled_cmd+['init','--login','bundled-owner','--tenant','共享平台',
            '--password-stdin'],input=password+'\n',text=True,capture_output=True,env=bundled_env,timeout=90)
        assert initialized.returncode==0,initialized.stderr
        bundled_active=bundled_data/'docling'/'active.json'
        assert bundled_active.is_file()
        initial_active=bundled_active.read_bytes()
        missing_env=dict(env,SAG_ENTERPRISE_DOCLING_BUNDLE=str(root/'missing-component'))
        refused=subprocess.run(bundled_cmd+['serve','--port',str(helpers.free_port())],
            text=True,capture_output=True,env=missing_env,timeout=30)
        assert refused.returncode!=0 and bundled_active.read_bytes()==initial_active

        cli('import-docling','--component',str(component))
        active=data/'docling'/'active.json'
        assert active.is_file()
        assert not (data/'tenants'/tenant/'docling'/'active.json').exists()
        assert not (data/'tenants'/other/'docling'/'active.json').exists()

        base=f'http://127.0.0.1:{helpers.free_port()}'
        with (root/'service.log').open('wb') as log:
            process=subprocess.Popen([binary,'enterprise','--data-dir',str(data),'serve',
                '--port',base.rsplit(':',1)[1]],stdout=log,stderr=log,env=env)
            try:
                helpers.wait_for(lambda:urllib.request.urlopen(base,timeout=1).status==200)
                def request(route,payload=None,headers=None):
                    headers=dict(headers or {})
                    if payload is None: body=None
                    elif isinstance(payload,bytes): body=payload
                    else:
                        headers['Content-Type']='application/json'
                        body=json.dumps(payload,ensure_ascii=False).encode()
                    try:
                        response=urllib.request.urlopen(urllib.request.Request(base+'/enterprise/'+route,
                            data=body,headers=headers),timeout=30)
                    except urllib.error.HTTPError as error: response=error
                    with response:
                        raw=response.read()
                        try: value=json.loads(raw)
                        except ValueError: value=raw
                        return response.status,value,response.headers
                class Session:
                    def __init__(self,login,selected=None):
                        status,self.state,headers=request('login',{'login':login,'password':password},{'Origin':base})
                        assert status==200,self.state
                        self.cookie=headers['Set-Cookie'].split(';',1)[0]
                        if selected is not None: self.select(selected)
                    def headers(self,scoped=True):
                        result={'Cookie':self.cookie,'Origin':base}
                        if scoped: result.update({'X-Sag-Tenant':self.state['tenant_id'],
                                                  'X-Sag-Scope':str(self.state['scope_version'])})
                        return result
                    def call(self,route,payload=None,scoped=True,expected=200):
                        status,value,_=request(route,payload,self.headers(scoped))
                        assert status==expected,(route,status,value,expected)
                        return value
                    def select(self,tenant_id):
                        self.state=self.call('switch',{'tenant_id':tenant_id,
                            'scope_version':self.state['scope_version']},False)
                owner=Session('owner',tenant)
                other_owner=Session('owner',other)
                reader_id=owner.call('invite',{'login':'reader'})['member_id']
                reader=Session('reader')
                reader.state=reader.call('accept',{'member_id':reader_id},False)
                reader.select(tenant)
                folder=owner.call('folder/create',{'name':'保留原件','parent_id':None,
                    'operation_id':str(uuid.uuid4())})['folder_id']
                access = owner.call('folder/permissions?folder_id=' + folder)
                owner.call('folder/permissions',{'folder_id':folder, 'acl_version': access['acl_version'],'custom':True,'grants':[
                    {'member_id':owner.state['member_id'],'level':3},{'member_id':reader_id,'level':1}]})
                status=reader.call('settings/operation',{'operation':'docling_status'})
                assert status['installed'] and status['message']==''
                other_status=other_owner.call('settings/operation',{'operation':'docling_status'})
                assert other_status['installed'] and other_status['message']==''
                reader.call('settings/operation',{'operation':'set_conversion_workers','args':{'workers':3}},expected=403)
                owner.call('settings/operation',{'operation':'set_conversion_workers','args':{'workers':3}})
                assert owner.call('workspace')['settings']['conversion_workers']==3
                owner.call('settings/operation',{'operation':'install_docling'},expected=403)
                owner.call('settings/operation',{'operation':'uninstall_docling'},expected=403)
                target={'folder_id':folder,'name':'保留.md','operation_id':str(uuid.uuid4())}
                status,_,_=request('upload?'+urllib.parse.urlencode({'target':json.dumps(target)}),
                                   b'# Keep\n',owner.headers())
                assert status==200
                cli('uninstall-docling',ok=False)
                cli('install-docling-media',ok=False)
                cli('import-docling','--component',str(component),ok=False)
                assert active.is_file()
            finally:
                process.terminate()
                process.wait(timeout=30)
        broken=root/'broken-component'
        broken.mkdir()
        (broken/'manifest.json').write_text('{}',encoding='utf-8')
        previous=active.read_bytes()
        cli('import-docling','--component',str(broken),ok=False)
        assert active.read_bytes()==previous
        cli('import-docling','--component',str(component))
        assert active.is_file()
        assert not (data/'tenants'/other/'docling'/'active.json').exists()
        cli('uninstall-docling')
        assert not active.exists()
        assert (data/'tenants'/tenant/'web-library'/'保留原件'/'保留.md').read_bytes()==b'# Keep\n'
        if os.environ.get('SAG_TEST_REPORT'):
            with open(binary,'rb') as built: fingerprint=hashlib.file_digest(built,'sha256').hexdigest()
            Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({'candidate_sha256':fingerprint,
                'component':'synthetic runtime, not real Docling OCR','checks':['随包组件初始化','缺失组件拒绝启动',
                '平台单份离线组件安装',
                '两个租户共享状态','运行时阻止维护','无效升级保留旧激活','成员只读状态','配置权限',
                '组件卸载保留租户原件','音视频安装入口在服务运行中拒绝'],
                'not_tested':['真实文档组件或音视频组件安装与转换']},
                ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
        print('PASS: 平台单份组件、双租户共享、失败回退、服务互斥和原件保留。')


if __name__=='__main__':
    main()
