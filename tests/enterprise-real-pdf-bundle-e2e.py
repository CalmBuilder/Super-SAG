#!/usr/bin/env python3
"""Real packaged Docling, one user-supplied PDF, and a local simulated model.

The model fixture requests a keyword search without a file name or scope. It
returns an answer only if the expected dates are present in the tool result.
This checks the transport and retrieval loop, not real-model answer quality.
"""
import argparse
import hashlib
import http.server
import json
import os
from pathlib import Path
import re
import socket
import ssl
import subprocess
import sys
import tempfile
import termios
import threading
import time
import unicodedata
import urllib.error
import urllib.parse
import urllib.request
import uuid


class Model(http.server.BaseHTTPRequestHandler):
    calls = 0
    grounded = False
    def log_message(self, *_): pass
    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        Model.calls += 1
        messages = [m for m in request['messages'] if m.get('role') == 'tool']
        if not messages:
            delta = {'role':'assistant','tool_calls':[{'index':0,'id':'pdf-grep','type':'function',
                'function':{'name':'sag2_grep','arguments':json.dumps(
                    {'query':'培训','length':40,'context_lines':20}, ensure_ascii=False)}}]}
            finish = 'tool_calls'
        else:
            text = unicodedata.normalize('NFKC', json.dumps(messages, ensure_ascii=False))
            text = re.sub(r'\s|\\[nrt]', '', text)
            Model.grounded = '2026' in text and bool(re.search(r'6月0?8日',text)) and '6月12日' in text
            delta = {'role':'assistant', 'content':('2026年6月8日至6月12日。[1]' if Model.grounded
                        else '模拟模型未在检索结果中找到预期日期。')}
            finish = 'stop'
        frame = {'choices':[{'index':0,'delta':delta,'finish_reason':finish}]}
        body = ('data: '+json.dumps(frame,ensure_ascii=False)+'\n\ndata: [DONE]\n\n').encode()
        self.send_response(200)
        self.send_header('Content-Type','text/event-stream')
        self.send_header('Content-Length',str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def digest(path):
    with path.open('rb') as stream: return hashlib.file_digest(stream,'sha256').hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--bundle',type=Path,required=True)
    parser.add_argument('--source',type=Path,required=True)
    parser.add_argument('--expected-sha256',required=True)
    parser.add_argument('--question',required=True)
    parser.add_argument('--real-model',action='store_true',help='Read real model credentials as JSON from stdin')
    args = parser.parse_args()
    credentials = None
    if args.real_model:
        if sys.stdin.isatty():
            original = termios.tcgetattr(sys.stdin.fileno())
            hidden = original.copy()
            hidden[3] &= ~termios.ECHO
            termios.tcsetattr(sys.stdin.fileno(),termios.TCSANOW,hidden)
            try:
                print('CREDENTIAL_INPUT_READY',flush=True)
                credentials = json.loads(sys.stdin.readline())
            finally:
                termios.tcsetattr(sys.stdin.fileno(),termios.TCSANOW,original)
        else:
            credentials = json.loads(sys.stdin.readline())
    bundle, source = args.bundle.resolve(strict=True), args.source.resolve(strict=True)
    assert source.is_file() and source.suffix.lower()=='.pdf'
    assert digest(source)==args.expected_sha256
    assert source.name not in args.question
    with tempfile.TemporaryDirectory(prefix='sag-real-pdf-bundle-') as temporary:
        root=Path(temporary)
        data=root/'enterprise'
        with socket.socket() as sock:
            sock.bind(('127.0.0.1',0)); port=sock.getsockname()[1]
        origin=f'https://127.0.0.1:{port}'
        env=dict(os.environ,SAG_ENTERPRISE_DATA_DIR=str(data),SAG_ENTERPRISE_LAN_IP='127.0.0.1',
                 SAG_ENTERPRISE_PORT=str(port),XDG_CONFIG_HOME=str(root/'config'),APPDATA=str(root/'config'))
        env.pop('SAG_ENTERPRISE_DOCLING_BUNDLE',None)
        password=str(uuid.uuid4())
        def app(*arguments, input=None, timeout=600):
            result=subprocess.run([str(bundle/'app.sh'),*arguments],input=input,text=True,
                capture_output=True,env=env,timeout=timeout)
            assert result.returncode==0,(arguments,result.stderr[-1500:])
            return result.stdout
        model=http.server.ThreadingHTTPServer(('127.0.0.1',0),Model)
        model.daemon_threads=True
        thread=threading.Thread(target=model.serve_forever,daemon=True)
        thread.start()
        started=False
        try:
            tenant=app('init','--login','owner','--tenant','PDF验收','--password-stdin',
                       input=password+'\n').split()[-1]
            assert (data/'docling/active.json').is_file()
            assert not (data/'tenants'/tenant/'docling').exists()
            answer_url = credentials['answer_url'] if credentials else f'http://127.0.0.1:{model.server_port}/v1'
            answer_model = 'qwen3.8-flash' if credentials else 'synthetic'
            answer_key = credentials['answer_key'] if credentials else 'fixture-only'
            app('enterprise','--data-dir',str(data),'configure-model','--tenant-id',tenant,
                '--kind','answer','--url',answer_url,'--model',answer_model,
                '--key-stdin',input=answer_key+'\n')
            if credentials:
                app('enterprise','--data-dir',str(data),'configure-model','--tenant-id',tenant,
                    '--kind','jev','--url','https://api.302ai.cn/typesafeai/v1',
                    '--model','jev-latest','--key-stdin',input=credentials['jev_key']+'\n')
            app('start')
            started=True
            opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),
                urllib.request.HTTPSHandler(context=ssl.create_default_context(cafile=str(data/'tls/enterprise-ca.crt'))))
            def request(route,payload=None,headers=None):
                headers=dict(headers or {})
                if payload is None: body=None
                elif isinstance(payload,bytes): body=payload
                else:
                    body=json.dumps(payload,ensure_ascii=False).encode()
                    headers['Content-Type']='application/json'
                try:
                    response=opener.open(urllib.request.Request(origin+'/enterprise/'+route,data=body,headers=headers),timeout=300)
                except urllib.error.HTTPError as error: response=error
                with response:
                    raw=response.read()
                    try: value=json.loads(raw)
                    except ValueError: value=raw
                    return response.status,value,response.headers
            status,state,headers=request('login',{'login':'owner','password':password},{'Origin':origin})
            assert status==200,(status,state)
            auth={'Origin':origin,'Cookie':headers['Set-Cookie'].split(';',1)[0]}
            status,state,_=request('switch',{'tenant_id':tenant,'scope_version':state['scope_version']},auth)
            assert status==200,(status,state)
            scoped=dict(auth,**{'X-Sag-Tenant':tenant,'X-Sag-Scope':str(state['scope_version'])})
            status,folder,_=request('folder/create',{'name':'PDF资料','parent_id':None,
                'operation_id':str(uuid.uuid4())},scoped)
            assert status==200,(status,folder)
            target={'folder_id':folder['folder_id'],'name':source.name,'operation_id':str(uuid.uuid4())}
            status,file,_=request('upload?'+urllib.parse.urlencode({'target':json.dumps(target,ensure_ascii=False)}),
                                  source.read_bytes(),scoped)
            assert status==200,(status,file)
            deadline=time.monotonic()+600
            while True:
                status,workspace,_=request('workspace',headers=scoped)
                assert status==200,workspace
                found=next((item for item in workspace['files'] if item['id']==file['id']),None)
                if found and found['indexed']: break
                assert time.monotonic()<deadline,('PDF indexing timed out',found)
                time.sleep(1)
            status,stream,_=request('ask',{'question':args.question},scoped)
            assert status==200,(status,stream)
            events=[stream] if isinstance(stream,dict) else [json.loads(line) for line in stream.splitlines() if line]
            assert not any(event['type']=='error' for event in events),events
            complete=next(event['value'] for event in events if event['type']=='complete')
            turn=complete['turn']
            if not credentials:
                assert Model.calls>=2 and Model.grounded, 'local fixture did not receive the expected date evidence'
            answer = re.sub(r'\s','',unicodedata.normalize('NFKC',turn['answer']))
            assert '2026' in answer and re.search(r'6月0?8日',answer) and '6月12日' in answer, answer
            assert any(c.get('file_id')==file['id'] for c in turn['citations']),turn['citations']
            assert digest(source)==args.expected_sha256
            if os.environ.get('SAG_TEST_REPORT'):
                report={'candidate_sha256':digest(bundle/'src-tauri/bin/development/sag'),
                    'component_manifest_sha256':digest(bundle/'enterprise-components/docling/manifest.json'),
                    'source_sha256':args.expected_sha256,'question':args.question,
                    'question_has_no_file_name':True,'scope_or_references_specified':False,
                    'docling':'real Docling 2.140.0 linux-x86_64',
                    'model':('qwen3.8-flash + jev-latest' if credentials else
                             'local deterministic fixture; no external model call'),
                    'model_questions':1,'pdf_indexed':True,
                    'expected_dates_found_in_retrieval':(Model.grounded if not credentials else None),
                    'answer':turn['answer'],'cites_exact_uploaded_pdf':True,'original_unchanged':True,
                    'cleanup':'isolated test instance removed'}
                Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps(report,ensure_ascii=False,indent=2)+'\n')
            print('PASS: real bundled Docling PDF index, unscoped retrieval and '
                  + ('real-model' if credentials else 'local-fixture') + ' Q&A citation.')
        finally:
            try:
                if started: app('stop',timeout=60)
            finally:
                model.shutdown(); model.server_close(); thread.join(timeout=5)


if __name__=='__main__': main()
