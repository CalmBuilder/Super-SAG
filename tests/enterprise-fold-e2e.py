#!/usr/bin/env python3
"""Exercise document folding with a local fake model and isolated tenants."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import http.server
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

spec=importlib.util.spec_from_file_location('online_helpers',Path(__file__).with_name('enterprise-online-e2e.py'))
helpers=importlib.util.module_from_spec(spec)
spec.loader.exec_module(helpers)


class Model(http.server.BaseHTTPRequestHandler):
    calls=[]
    started=threading.Event()
    release=threading.Event()
    def log_message(self,*_): pass
    def do_POST(self):
        data=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        prompt=data['messages'][1]['content']
        self.calls.append(prompt)
        if 'WAIT_REVOCATION' in prompt:
            self.started.set()
            self.release.wait(15)
        units=[{'id':'U'+index,'role':'claim','takeaway':'示例结论','reason':'示例依据',
                'topic':'示例','evidence':[0]} for index in re.findall(r'\[U(\d+)\]',prompt)]
        reply={'section':{'takeaway':'示例章节','topic':'示例'}}
        if 'Its units in reading order' in prompt: reply['units']=units
        event=json.dumps({'choices':[{'delta':{'content':json.dumps(reply,ensure_ascii=False)},
                                      'finish_reason':'stop'}]},ensure_ascii=False)
        body=('data: '+event+'\n\ndata: [DONE]\n\n').encode()
        try:
            self.send_response(200)
            self.send_header('Content-Type','text/event-stream')
            self.send_header('Content-Length',str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except (BrokenPipeError,ConnectionResetError): pass


def check_ticket_eviction(owner, folder):
    # A full page of 20 hits, issued 205 times, crosses the 4096-ticket limit by four.
    expected=set()
    for index in range(20):
        target={'folder_id':folder,'name':f'样本{index}.txt','operation_id':str(uuid.uuid4())}
        file=owner.call('upload?'+urllib.parse.urlencode({'target':json.dumps(target)}),
                        f'ticketlimitfixture {index}'.encode())
        expected.add(file['id'])
    helpers.wait_for(lambda:expected <= {f['id'] for f in owner.call('workspace')['files'] if f['indexed']},
                     timeout=90)
    for index in range(205):
        hits=owner.call('search',{'query':'ticketlimitfixture','mode':'quick'})['hits']
        assert len(hits)==20 and {hit['file_id'] for hit in hits}==expected
        if index==0:
            first=[hit['candidate']['summary_ticket'] for hit in hits]
    calls=len(Model.calls)
    denied=owner.call('summary',{'question':'总结样本','tickets':[first[3]]})
    assert denied[-1].get('code')=='scope_changed' and len(Model.calls)==calls,denied
    allowed=owner.call('summary',{'question':'总结样本','tickets':[first[4]]})
    assert allowed[-1]['type']=='complete' and len(Model.calls)>calls,allowed
    print('PASS: ticket 4 evicted, ticket 5 usable after 4100 results')


def document(title):
    return {'title':title,'sections':[{'id':0,'title':'测试章节','depth':2,'tables':[],
        'units':[{'id':0,'kind':'paragraph','sentences':['这是合成文档的一段内容。']}]}]}


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--binary',required=True)
    binary=str(Path(parser.parse_args().binary).resolve())
    with tempfile.TemporaryDirectory(prefix='sag-fold-') as directory:
        root=Path(directory)
        data,password=root/'data',str(uuid.uuid4())
        env=dict(os.environ,XDG_CONFIG_HOME=str(root/'config'),APPDATA=str(root/'config'))
        model=http.server.ThreadingHTTPServer(('127.0.0.1',0),Model)
        thread=threading.Thread(target=model.serve_forever,daemon=True)
        thread.start()
        def cli(*args,stdin=None):
            result=subprocess.run([binary,'enterprise','--data-dir',str(data),*args],input=stdin,
                                  text=True,capture_output=True,env=env,timeout=60)
            assert result.returncode==0,result.stderr
            return result.stdout.strip()
        tenant=cli('init','--login','owner','--tenant','甲','--password-stdin',stdin=password+'\n').split()[-1]
        other=str(uuid.uuid4())
        cli('add-tenant','--tenant-id',other,'--tenant','乙','--owner','owner')
        cli('add-user','--login','reader','--password-stdin',stdin=password+'\n')
        cli('configure-model','--tenant-id',tenant,'--kind','answer','--url',
            f'http://127.0.0.1:{model.server_port}/v1','--model','fixture','--key-stdin',stdin='fixture-only\n')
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
                        if route in ('file/fold','summary'):
                            value=[json.loads(line) for line in raw.splitlines() if line]
                        else:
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
                foreign=Session('owner',other)
                reader_id=owner.call('invite',{'login':'reader'})['member_id']
                reader=Session('reader')
                reader.state=reader.call('accept',{'member_id':reader_id},False)
                reader.select(tenant)
                folder=owner.call('folder/create',{'name':'合成资料','parent_id':None,
                    'operation_id':str(uuid.uuid4())})['folder_id']
                access = owner.call('folder/permissions?folder_id=' + folder)
                owner.call('folder/permissions',{'folder_id':folder, 'acl_version': access['acl_version'],'custom':True,'grants':[
                    {'member_id':owner.state['member_id'],'level':3},{'member_id':reader_id,'level':1}]})
                target={'folder_id':folder,'name':'说明.md','operation_id':str(uuid.uuid4())}
                status,file,_=request('upload?'+urllib.parse.urlencode({'target':json.dumps(target)}),
                    '# 标题\n\n这是合成文档的一段内容。\n'.encode(),owner.headers())
                assert status==200,file
                helpers.wait_for(lambda:any(item['id']==file['id'] and item['indexed']
                                            for item in owner.call('workspace')['files']),timeout=90)
                # Summary tickets must not outlive the reader's session or directory grant.
                page=reader.call('search',{'query':'合成文档','mode':'quick'})
                hit=next(row for row in page['hits'] if row.get('file_id')==file['id'])
                summary={'question':'总结资料','tickets':[hit['candidate']['summary_ticket']]}
                for unauthorized in (owner,foreign):
                    denied=unauthorized.call('summary',summary)
                    assert denied[-1].get('code')=='scope_changed',denied
                assert not Model.calls
                allowed=reader.call('summary',summary)
                assert allowed[-1]['type']=='complete' and Model.calls,allowed
                Model.calls.clear()
                preview=owner.call('file/preview?'+urllib.parse.urlencode({'file_id':file['id']}))
                item={'file_id':file['id'],'revision':file['revision'],'source_hash':preview['hash'],
                      'document':document('初次折叠')}
                frames=reader.call('file/fold',item)
                assert any(event['type']=='progress' for event in frames),frames
                complete=next(event for event in frames if event['type']=='complete')
                assert len(complete['value']['units'])==1 and len(complete['value']['sections'])==1,complete
                first_count=len(Model.calls)
                assert first_count>0
                again=reader.call('file/fold',item)
                assert any(event['type']=='complete' for event in again) and len(Model.calls)==first_count
                stale={**item,'source_hash':'0'*64,'document':document('过期来源')}
                assert not any(event['type']=='complete' for event in owner.call('file/fold',stale))
                assert not any(event['type']=='complete' for event in foreign.call('file/fold',item))
                assert len(Model.calls)==first_count
                draft={'folder_id':folder,'document':document('草稿折叠')}
                assert not any(event['type']=='complete' for event in reader.call('file/fold',draft))
                assert any(event['type']=='complete' for event in owner.call('file/fold',draft))

                pending={**item,'document':document('WAIT_REVOCATION')}
                with ThreadPoolExecutor(max_workers=1) as pool:
                    future=pool.submit(reader.call,'file/fold',pending)
                    assert Model.started.wait(15),'model was not called'
                    access = owner.call('folder/permissions?folder_id=' + folder)
                    owner.call('folder/permissions',{'folder_id':folder, 'acl_version': access['acl_version'],'custom':True,'grants':[
                        {'member_id':owner.state['member_id'],'level':3}]})
                    time.sleep(.3)
                    Model.release.set()
                    result=future.result(timeout=20)
                    assert not any(event['type']=='complete' for event in result),result
                calls=len(Model.calls)
                denied=reader.call('summary',summary)
                assert denied[-1].get('code')=='scope_changed' and len(Model.calls)==calls,denied
                print('PASS: quick search summary ticket, session isolation, tenant isolation and revocation')
                check_ticket_eviction(owner,folder)
                if os.environ.get('SAG_TEST_REPORT'):
                    with open(binary,'rb') as built: fingerprint=hashlib.file_digest(built,'sha256').hexdigest()
                    Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({'candidate_sha256':fingerprint,
                        'source':'synthetic','model':'local fixture','checks':['折叠与进度','缓存复用','来源修订检查',
                        '跨租户拒绝','草稿写权限','模型处理中撤权阻止结果']},ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
                print('PASS: 折叠结果、缓存、来源版本、租户范围和进行中撤权。')
            finally:
                Model.release.set()
                process.terminate()
                process.wait(timeout=30)
                model.shutdown()
                model.server_close()


if __name__=='__main__':
    main()
