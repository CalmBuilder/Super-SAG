#!/usr/bin/env python3
"""Verify editing a converted document preserves the original and tenant ACLs."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import urllib.error
import urllib.parse
import urllib.request
import uuid

def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

helpers = load('online_helpers', 'enterprise-online-e2e.py')
fixtures = load('program_helpers', 'enterprise-program-e2e.py')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    binary = str(Path(parser.parse_args().binary).resolve())
    with tempfile.TemporaryDirectory(prefix='sag-converted-edit-') as directory:
        root = Path(directory)
        data, password = root / 'data', str(uuid.uuid4())
        env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'), APPDATA=str(root / 'config'))

        def cli(*args, stdin=None):
            result = subprocess.run([binary,'enterprise','--data-dir',str(data),*args],input=stdin,
                                    text=True,capture_output=True,env=env,timeout=60)
            assert result.returncode == 0, result.stderr
            return result.stdout.strip()

        tenant = cli('init','--login','owner','--tenant','甲','--password-stdin',stdin=password+'\n').split()[-1]
        foreign_tenant = str(uuid.uuid4())
        cli('add-tenant','--tenant-id',foreign_tenant,'--tenant','乙','--owner','owner')
        for login in ('reader','writer'):
            cli('add-user','--login',login,'--password-stdin',stdin=password+'\n')
        base = f'http://127.0.0.1:{helpers.free_port()}'
        with (root / 'service.log').open('wb') as log:
            process = subprocess.Popen([binary,'enterprise','--data-dir',str(data),'serve',
                                        '--port',base.rsplit(':',1)[1]],stdout=log,stderr=log,env=env)
            try:
                helpers.wait_for(lambda: urllib.request.urlopen(base,timeout=1).status==200)

                def request(route,payload=None,headers=None):
                    headers = dict(headers or {})
                    if payload is None: body=None
                    elif isinstance(payload,bytes): body=payload
                    else:
                        headers['Content-Type']='application/json'
                        body=json.dumps(payload).encode()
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
                foreign=Session('owner',foreign_tenant)
                members={}
                sessions={}
                for login in ('reader','writer'):
                    members[login]=owner.call('invite',{'login':login})['member_id']
                    session=Session(login)
                    session.state=session.call('accept',{'member_id':members[login]},False)
                    session.select(tenant)
                    sessions[login]=session
                folder=owner.call('folder/create',{'name':'资料','parent_id':None,
                    'operation_id':str(uuid.uuid4())})['folder_id']
                access = owner.call('folder/permissions?folder_id=' + folder)
                owner.call('folder/permissions',{'folder_id':folder, 'acl_version': access['acl_version'],'custom':True,'grants':[
                    {'member_id':owner.state['member_id'],'level':3},{'member_id':members['reader'],'level':1},
                    {'member_id':members['writer'],'level':2}]})
                raw=fixtures.docx('原始文档标记 OriginalMarker376。')
                target={'folder_id':folder,'name':'原件.docx','operation_id':str(uuid.uuid4())}
                status,file,_=request('upload?'+urllib.parse.urlencode({'target':json.dumps(target)}),raw,owner.headers())
                assert status==200,file
                physical=data/'tenants'/tenant/'web-library'/'资料'/'原件.docx'
                assert hashlib.sha256(physical.read_bytes()).digest()==hashlib.sha256(raw).digest()
                helpers.wait_for(lambda: any(item['id']==file['id'] and item['indexed']
                                             for item in owner.call('workspace')['files']),timeout=90)
                preview_route='file/preview?'+urllib.parse.urlencode({'file_id':file['id'],'revision':file['revision']})
                preview=sessions['writer'].call(preview_route)
                assert preview['converted'] and 'OriginalMarker376' in preview['body']
                initial={'file_id':file['id'],'revision':file['revision'],'expected_hash':preview['hash'],
                         'body':'# 已编辑\n\nConvertedMarker731 是新的转换稿内容。\n'}
                sessions['reader'].call('file/converted',initial,expected=404)
                foreign.call('file/converted',initial,expected=404)
                saved=sessions['writer'].call('file/converted',initial)
                assert saved['hash']!=preview['hash'] and 'ConvertedMarker731' in saved['body']
                assert physical.read_bytes()==raw
                sessions['writer'].call('file/converted',initial,expected=409)
                current=next(item for item in sessions['writer'].call('workspace')['files'] if item['id']==file['id'])
                assert current['revision']==file['revision']+1 and current['converted']
                second={'file_id':file['id'],'revision':current['revision'],'expected_hash':saved['hash'],
                        'body':'# 二次编辑\n\nConvertedMarker852 是最终内容。\n'}
                final=sessions['writer'].call('file/converted',second)
                assert 'ConvertedMarker852' in final['body'] and physical.read_bytes()==raw
                helpers.wait_for(lambda: any(item['id']==file['id'] and item['indexed']
                                             for item in owner.call('workspace')['files']),timeout=90)
                hits=owner.call('search',{'query':'ConvertedMarker852','mode':'quick'})['hits']
                assert any(hit.get('file_id',hit.get('resource_id'))==file['id'] for hit in hits),hits
                latest=next(item for item in owner.call('workspace')['files'] if item['id']==file['id'])
                assert latest['revision']==file['revision']+2 and latest['converted']
                latest_preview=owner.call('file/preview?'+urllib.parse.urlencode({'file_id':file['id'],
                    'revision':latest['revision']}))
                assert latest_preview['hash']==final['hash'] and 'ConvertedMarker852' in latest_preview['body']

                access = owner.call('folder/permissions?folder_id=' + folder)
                owner.call('folder/permissions',{'folder_id':folder, 'acl_version': access['acl_version'],'custom':True,'grants':[
                    {'member_id':owner.state['member_id'],'level':3},{'member_id':members['reader'],'level':1}]})
                sessions['writer'].call('file/converted',{'file_id':file['id'],'revision':latest['revision'],
                    'expected_hash':final['hash'],'body':'不应写入'},expected=404)
                assert physical.read_bytes()==raw
                with sqlite3.connect(data/'tenants'/tenant/'sag.sqlite') as db:
                    output=Path(db.execute('SELECT output FROM conversions WHERE source=? AND valid=1',
                                           (str(physical),)).fetchone()[0])
                output.write_text('未经登记的转换稿修改',encoding='utf-8')
                owner.call('file/preview?'+urllib.parse.urlencode({'file_id':file['id'],
                    'revision':latest['revision']}),expected=409)
                if os.environ.get('SAG_TEST_REPORT'):
                    with open(binary,'rb') as built: fingerprint=hashlib.file_digest(built,'sha256').hexdigest()
                    Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({'candidate_sha256':fingerprint,
                        'source':'synthetic','checks':['原件字节不变','连续编辑与修订','旧版本冲突',
                        '索引与原文回读','只读及跨租户拒绝','撤权后拒绝','未登记转换稿不可预览']},ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
                print('PASS: 转换稿编辑、原件保留、连续修订、索引、租户权限和撤权。')
            finally:
                process.terminate()
                process.wait(timeout=30)


if __name__=='__main__':
    main()
