#!/usr/bin/env python3
"""Exercise persisted settings, source, index and conversation across an upgrade."""
import argparse
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import threading
import time
import uuid

ROOT = Path(os.environ.get('SAG_TEST_SOURCE_ROOT', Path(__file__).resolve().parents[1])).resolve()
wire_spec = importlib.util.spec_from_file_location('native_upgrade_wire', ROOT / 'tests' / 'local-jev-e2e.py')
wire = importlib.util.module_from_spec(wire_spec)
wire_spec.loader.exec_module(wire)
MARKER = 'NativeUpgradeEvidence4826'
QUESTION = 'Native upgrade question 4826?'
ANSWER = 'Native upgrade saved answer 4826.'

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass
    def do_POST(self):
        length = int(self.headers.get('Content-Length', '0'))
        json.loads(self.rfile.read(length))
        answer = {'choices': [{'index': 0, 'delta': {'role': 'assistant', 'content': ANSWER}, 'finish_reason': 'stop'}]}
        body = ('data: ' + json.dumps(answer) + '\n\ndata: [DONE]\n\n').encode()
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('phase', choices=['before','after'])
    parser.add_argument('--cli', type=Path, required=True)
    parser.add_argument('--root', type=Path, required=True)
    args = parser.parse_args()
    root = args.root.resolve()
    data, docs = root/'data', root/'documents'
    data.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, SAG_DATA_DIR=str(data), SAG_DESKTOP_DATA_DIR=str(data))
    def cli(*argv):
        result = subprocess.run([str(args.cli.resolve()), *argv], env=env, text=True, encoding='utf-8', capture_output=True, timeout=120)
        if result.returncode: raise RuntimeError(f'CLI {argv} failed: {result.stderr}')
        return result.stdout
    endpoint = data/'sag-service.json'
    if args.phase == 'before':
        docs.mkdir(exist_ok=False)
        source = docs/'upgrade.md'
        source.write_text('# Upgrade fixture\n\n'+MARKER+' keeps the original text.\n', encoding='utf-8')
        cli('add', str(docs), '--types', 'md')
        server = ThreadingHTTPServer(('127.0.0.1', 0), Fixture)
        thread = threading.Thread(target=server.serve_forever, daemon=True); thread.start()
        try:
            with wire.CoreClient(data) as core:
                settings = core.call('get_settings')
                # In v0.1.4, setting the already-false default to false does not
                # create a stored choice. Exercise a real explicit opt-out.
                settings['index_hidden_excel_rows'] = True
                settings['answer']['url'] = f'http://127.0.0.1:{server.server_port}/v1'
                settings['answer']['model'] = 'upgrade-fixture'
                settings['answer']['models'] = ['upgrade-fixture']
                core.call('save_settings', {'settings':settings, 'answer_key':'local-test-key', 'jev_key':'', 'mcp_credentials':None})
                assert core.call('get_settings').get('index_hidden_excel_rows') is True, 'old version did not save explicit opt-in'
                settings['index_hidden_excel_rows'] = False
                core.call('save_settings', {'settings':settings, 'answer_key':'local-test-key', 'jev_key':'', 'mcp_credentials':None})
                assert core.call('get_settings').get('index_hidden_excel_rows') is False, 'old version did not save explicit opt-out'
                query={'id':str(uuid.uuid4()), 'kind':'ask', 'question':QUESTION, 'scope':[], 'references':[],
                       'model':'upgrade-fixture', 'conversation_id':None, 'replace_from':None, 'page':None, 'images':[]}
                result=core.call('run_query', {'query':query})
                conversation=result.get('conversation')
                if not conversation or ANSWER not in json.dumps(conversation): raise AssertionError('answer not persisted')
                conversation_id=conversation['id']
        finally:
            server.shutdown();server.server_close();thread.join(timeout=5)
        state={'conversation_id':conversation_id,'source_sha256':sha256(source.read_bytes()).hexdigest()}
        (root/'expected.json').write_text(json.dumps(state),encoding='utf-8')
        print(json.dumps({'phase':'before','conversation_created':True,'explicit_excel_off':True,'indexed_source':True}))
    else:
        state=json.loads((root/'expected.json').read_text(encoding='utf-8'))
        source=docs/'upgrade.md'
        assert sha256(source.read_bytes()).hexdigest()==state['source_sha256'], 'source changed during upgrade'
        # The new version can rebuild an existing index asynchronously after migration.
        deadline=time.monotonic()+180
        while True:
            check=subprocess.run([str(args.cli.resolve()),'check',str(docs),'--json'],env=env,text=True,encoding='utf-8',capture_output=True,timeout=120)
            try: coverage=json.loads(check.stdout)
            except json.JSONDecodeError: coverage={}
            if check.returncode==0 and coverage.get('index_ready') and coverage.get('indexed_files',0)>=1: break
            if time.monotonic()>=deadline: raise AssertionError(f'index not ready after upgrade: {coverage}; {check.stderr}')
            time.sleep(1)
        with wire.CoreClient(data) as core:
            settings=core.call('get_settings')
            assert settings.get('index_hidden_excel_rows') is False, 'explicit off choice was not preserved'
            conversations=core.call('list_conversations')
            saved=next((c for c in conversations if c['id']==state['conversation_id']),None)
            assert saved and ANSWER in json.dumps(saved), 'conversation was not preserved'
            matches=core.call('search_quick', {'id':str(uuid.uuid4()), 'query':MARKER, 'scope':[], 'page':1})
            assert matches['pagination']['total']>=1, 'indexed source is not searchable after upgrade'
        print(json.dumps({'phase':'after','source_unchanged':True,'explicit_excel_off_preserved':True,'conversation_preserved':True,'index_searchable':True}))
if __name__=='__main__': main()
