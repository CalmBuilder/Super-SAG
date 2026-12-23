#!/usr/bin/env python3
"""Exercise inherited folder index options and permissions with isolated tenants."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
import urllib.error
import urllib.parse
import urllib.request
import uuid

spec = importlib.util.spec_from_file_location('online_helpers', Path(__file__).with_name('enterprise-online-e2e.py'))
helpers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helpers)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    binary = str(Path(parser.parse_args().binary).resolve())
    with tempfile.TemporaryDirectory(prefix='sag-folder-index-') as directory:
        root = Path(directory)
        data, password = root / 'data', str(uuid.uuid4())
        env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'), APPDATA=str(root / 'config'))

        def cli(*args, stdin=None):
            result = subprocess.run([binary, 'enterprise', '--data-dir', str(data), *args], input=stdin,
                                    text=True, capture_output=True, env=env, timeout=60)
            assert result.returncode == 0, result.stderr
            return result.stdout.strip()

        tenant = cli('init', '--login', 'owner', '--tenant', '甲', '--password-stdin',
                     stdin=password + '\n').split()[-1]
        foreign_tenant = str(uuid.uuid4())
        cli('add-tenant', '--tenant-id', foreign_tenant, '--tenant', '乙', '--owner', 'owner')
        for login in ('reader', 'writer', 'manager'):
            cli('add-user', '--login', login, '--password-stdin', stdin=password + '\n')
        base = f'http://127.0.0.1:{helpers.free_port()}'
        with (root / 'service.log').open('wb') as log:
            process = subprocess.Popen([binary, 'enterprise', '--data-dir', str(data), 'serve',
                                        '--port', base.rsplit(':', 1)[1]], stdout=log, stderr=log, env=env)
            try:
                helpers.wait_for(lambda: urllib.request.urlopen(base, timeout=1).status == 200)

                def request(route, payload=None, headers=None):
                    headers = dict(headers or {})
                    if payload is None:
                        body = None
                    elif isinstance(payload, bytes):
                        body = payload
                    else:
                        headers['Content-Type'] = 'application/json'
                        body = json.dumps(payload).encode()
                    try:
                        response = urllib.request.urlopen(urllib.request.Request(base + '/enterprise/' + route,
                            data=body, headers=headers), timeout=30)
                    except urllib.error.HTTPError as error:
                        response = error
                    with response:
                        raw = response.read()
                        try: value = json.loads(raw)
                        except ValueError: value = raw
                        return response.status, value, response.headers

                class Session:
                    def __init__(self, login, selected=None):
                        status, self.state, headers = request('login', {'login':login,'password':password}, {'Origin':base})
                        assert status == 200, self.state
                        self.cookie = headers['Set-Cookie'].split(';',1)[0]
                        if selected is not None:
                            self.select(selected)

                    def headers(self, scoped=True):
                        result = {'Cookie':self.cookie,'Origin':base}
                        if scoped:
                            result.update({'X-Sag-Tenant':self.state['tenant_id'],
                                           'X-Sag-Scope':str(self.state['scope_version'])})
                        return result

                    def call(self, route, payload=None, scoped=True, expected=200):
                        status, value, _ = request(route, payload, self.headers(scoped))
                        assert status == expected, (route,status,value,expected)
                        return value

                    def select(self, tenant_id):
                        self.state = self.call('switch', {'tenant_id':tenant_id,
                            'scope_version':self.state['scope_version']}, False)

                owner = Session('owner',tenant)
                foreign = Session('owner',foreign_tenant)
                members = {}
                sessions = {}
                for login in ('reader','writer','manager'):
                    members[login] = owner.call('invite', {'login':login})['member_id']
                    session = Session(login)
                    session.state = session.call('accept', {'member_id':members[login]}, False)
                    session.select(tenant)
                    sessions[login] = session

                def folder(session, name, parent=None):
                    return session.call('folder/create', {'name':name,'parent_id':parent,
                                                         'operation_id':str(uuid.uuid4())})['folder_id']

                project = folder(owner, '主项目')
                child = folder(owner, '受限子目录', project)
                foreign_folder = folder(foreign, '其他租户')
                owner_id = owner.state['member_id']
                access = owner.call('folder/permissions?folder_id=' + project)
                owner.call('folder/permissions', {'folder_id':project, 'acl_version': access['acl_version'],'custom':True,'grants':[
                    {'member_id':owner_id,'level':3},{'member_id':members['reader'],'level':1},
                    {'member_id':members['writer'],'level':2}]})
                owner.call('folder/permissions', {'folder_id':child, 'acl_version': owner.call('folder/permissions?folder_id='+child)['acl_version'],'custom':True,'grants':[
                    {'member_id':members['manager'],'level':3}]})

                def index_route(folder_id):
                    return 'folder/index?' + urllib.parse.urlencode({'folder_id':folder_id})

                options = owner.call(index_route(project))
                for login in ('reader','writer'):
                    sessions[login].call(index_route(project), expected=404)
                    sessions[login].call('folder/index', {'folder_id':project,'options':options,'rebuild':True}, expected=404)
                owner.call(index_route(child), expected=404)
                foreign.call(index_route(project), expected=404)
                foreign.call(index_route(foreign_folder))

                physical = data / 'tenants' / tenant / 'web-library' / '主项目'
                rules = physical / '.sagignore'
                rules.write_text('# 保留手写规则\nignored-personal.txt\n',encoding='utf-8')
                before = rules.read_bytes()
                owner.call('folder/index', {'folder_id':project,'options':options,'rebuild':True}, expected=404)
                assert rules.read_bytes() == before
                sessions['manager'].call('folder/permissions', {'folder_id':child, 'acl_version': sessions['manager'].call('folder/permissions?folder_id='+child)['acl_version'],'custom':True,'grants':[
                    {'member_id':members['manager'],'level':3},{'member_id':owner_id,'level':3}]})

                target = {'folder_id':project,'name':'验收样本.md','operation_id':str(uuid.uuid4())}
                route = 'upload?' + urllib.parse.urlencode({'target':json.dumps(target)})
                status, file, _ = request(route, b'# Audit\n\nIndexMarker879\n', owner.headers())
                assert status == 200, file
                helpers.wait_for(lambda: any(item['id']==file['id'] and item['indexed']
                                             for item in owner.call('workspace')['files']), timeout=90)
                helpers.wait_for(lambda: all(item['status'] not in ('pending','indexing')
                                             for item in owner.call('workspace')['roots']), timeout=90)
                options['file_types']['markdown'] = False
                owner.call('folder/index', {'folder_id':project,'options':options,'rebuild':True})
                assert '# 保留手写规则' in rules.read_text(encoding='utf-8')
                assert (physical / '验收样本.md').is_file()
                helpers.wait_for(lambda: not any(item['id']==file['id'] and item['indexed']
                                                 for item in owner.call('workspace')['files']), timeout=90)
                helpers.wait_for(lambda: all(item['status'] not in ('pending','indexing')
                                             for item in owner.call('workspace')['roots']), timeout=90)
                assert owner.call(index_route(project))['file_types']['markdown'] is False
                assert foreign.call(index_route(foreign_folder))['file_types']['markdown'] is True
                options['file_types']['markdown'] = True
                owner.call('folder/index', {'folder_id':project,'options':options,'rebuild':True})
                helpers.wait_for(lambda: any(item['id']==file['id'] and item['indexed']
                                             for item in owner.call('workspace')['files']), timeout=90)
                helpers.wait_for(lambda: all(item['status'] not in ('pending','indexing')
                                             for item in owner.call('workspace')['roots']), timeout=90)

                access = owner.call('folder/permissions?folder_id=' + project)
                owner.call('folder/permissions', {'folder_id':project, 'acl_version': access['acl_version'],'custom':True,'grants':[
                    {'member_id':owner_id,'level':3},{'member_id':members['reader'],'level':1}]})
                rules_before = rules.read_bytes()
                sessions['writer'].call('folder/index', {'folder_id':project,'options':options,'rebuild':True}, expected=404)
                assert rules.read_bytes() == rules_before
                if os.name != 'nt':
                    rules.unlink()
                    sentinel = root / 'external-rules'
                    sentinel.write_text('不应被修改\n',encoding='utf-8')
                    rules.symlink_to(sentinel)
                    owner.call(index_route(project), expected=409)
                    owner.call('folder/index', {'folder_id':project,'options':options,'rebuild':False}, expected=409)
                    assert sentinel.read_text(encoding='utf-8') == '不应被修改\n'
                if os.environ.get('SAG_TEST_REPORT'):
                    with open(binary, 'rb') as built:
                        fingerprint = hashlib.file_digest(built, 'sha256').hexdigest()
                    Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({
                        'candidate_sha256': fingerprint, 'source': 'synthetic',
                        'checks': ['规则继承与保存','手写规则和原件保留','重新索引','角色和子目录权限',
                                   '撤权','跨租户隔离','规则文件符号链接防护']
                    }, ensure_ascii=False, indent=2)+'\n', encoding='utf-8')
                print('PASS: 目录规则的原文件与手写规则保留、重建、角色与子目录权限、撤权、租户隔离及符号链接防护。')
            finally:
                process.terminate()
                process.wait(timeout=30)


if __name__ == '__main__':
    main()
