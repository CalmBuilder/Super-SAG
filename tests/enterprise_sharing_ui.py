"""Build a synthetic organization. Only its browser users can perform the share workflow."""
import hashlib
import json
from pathlib import Path
import subprocess
import time
from urllib.parse import urlencode
from uuid import uuid4


def verify(lead, finance, tech, staff, model, origin, password, env, live):
    def uid():
        return str(uuid4())

    org = uid()
    ticket = lead.org('', dict(operation_id=org, name='星河实业'))
    for user in (finance, tech):
        user.org('/join', dict(invite_code=ticket['invite_code'], organization_id=org,
                               version=lead.org('/'+org)['version']))
    source = finance.state['tenant_id']
    recipient = tech.state['tenant_id']
    lead.org('/'+org+'/members/'+source, dict(role='editor', version=lead.org('/'+org)['version']), 'PUT')
    base = finance.call('folders')[0]['id']
    staff.select(source)

    reviewer = next(m['id'] for m in finance.call('members') if m['login']=='applicant')

    def grant(folder, extra):
        items = [dict(member_id=finance.state['member_id'], level=3)]
        if extra:
            items.append(dict(member_id=staff.state['member_id'], level=3))
            items.append(dict(member_id=reviewer, level=3))
        finance.call('folder/permissions', dict(folder_id=folder, custom=True, grants=items,
                     acl_version=finance.call('folder/permissions?folder_id='+folder)['acl_version']))

    def create(name):
        return finance.call('folder/create', dict(operation_id=uid(), name=name, parent_id=base))['folder_id']

    def upload(folder, name, text):
        target = dict(operation_id=uid(), folder_id=folder, name=name)
        return finance.call('upload?'+urlencode(dict(target=json.dumps(target))), text.encode())['id']

    grant(base, True)
    public = create('差旅制度')
    restricted = create('个人单据')
    grant(restricted, False)
    body = '# 差旅报销指南\n\n青岚计划的差旅报销须在返程后 17 个工作日内提交。\n\n流程编号 ApprovalText740。\n'
    file = upload(public, '报销指南.md', body)
    upload(restricted, '凭证.md', '不可共享的单据')
    deadline = time.monotonic()+45
    while not any(r['id']==file and r['indexed'] for r in finance.call('workspace')['files']):
        assert time.monotonic()<deadline
        time.sleep(.15)
    assert not tech.call('shared')['files']
    endpoint = (live['base'] if live else model.base)+'/chat/completions'
    data = dict(origin=origin, password=password, source=source, recipient=recipient, live=bool(live),
                endpoint=endpoint, model=live['model'] if live else 'fixture-answer', folders=sorted([base,public]),
                recipients=sorted([recipient,lead.state['tenant_id']]), sha256=hashlib.sha256(body.encode()).hexdigest())
    subprocess.run(['node',Path(__file__).with_name('enterprise-sharing-ui.cjs')],check=True,
                   env=env, input=json.dumps(data), text=True,timeout=390)
    assert not tech.call('shared')['files']
    assert not finance.call('folder/shares?organization_id='+org)['shares']
    if model:
        assert len(model.seen)==2 and all(b['model']=='fixture-answer' for _,b in model.seen)
    print('PASS publication and withdrawal persisted, no remaining recipient access')
