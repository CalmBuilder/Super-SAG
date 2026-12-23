"""Exercise P2-10 preview on the disposable three-department organization fixture."""
import json
import subprocess
import time
import urllib.parse
from pathlib import Path
from uuid import uuid4


def verify(lead, source, recipient, employee, admin, snapshot, origin, password, env, browser):
    finance, tech = source.state['tenant_id'], recipient.state['tenant_id']
    company = str(uuid4())
    invite = lead.org('', dict(operation_id=company, name='共享范围测试'))
    org = '/' + company

    def join(client):
        preview = client.org('/preview', dict(invite_code=invite['invite_code']))
        return client.org('/join', dict(organization_id=company, invite_code=invite['invite_code'],
                                        version=preview['version']))['member']['id']

    def set_role(role):
        lead.org(org + '/members/' + finance, dict(version=lead.org(org)['version'], role=role), 'PUT')

    def child(name, parent):
        return source.call('folder/create', dict(name=name, parent_id=parent, operation_id=str(uuid4())))['folder_id']

    def grant(folder, *others):
        acl = source.call('folder/permissions?folder_id=' + folder)['acl_version']
        grants = [dict(member_id=source.state['member_id'], level=3)]
        grants.extend(dict(member_id=user.state['member_id'], level=level) for user, level in others)
        source.call('folder/permissions', dict(folder_id=folder, custom=True, grants=grants, acl_version=acl))

    def versions():
        return snapshot('organizations', 'organization_tenant_members', 'tenant_members', 'tenants',
                        'folders', 'folder_permissions')

    base = 'folder/share-preview?'
    parent = source.call('folders')[0]['id']
    root = child('报销指南', parent)
    leaf = child('流程', root)
    deep = child('标准', leaf)
    private = child('报销凭证', root)
    secret = child('单据', private)
    route = base + urllib.parse.urlencode(dict(folder_id=root, organization_id=company))
    employee.select(finance)
    grant(parent, (employee, 3), (admin, 2))
    grant(private)
    target = dict(name='差旅.md', folder_id=leaf, operation_id=str(uuid4()))
    file = source.call('upload?' + urllib.parse.urlencode({'target': json.dumps(target)}),
                       b'# Guide\n\nFinancePreviewOnly7204\n')
    search = dict(mode='quick', query='FinancePreviewOnly7204')
    end = time.monotonic() + 45
    while not source.call('search', search)['hits']:
        assert time.monotonic() < end
        time.sleep(.15)
    source.call(route, status=404)
    first = join(source)
    source.call(route, status=403)
    join(recipient)
    set_role('editor')
    assert not recipient.call('search', search)['hits']
    before = versions()
    expected = dict(folder_id=root, folder_ids=sorted([root, leaf, deep]), organization_id=company,
                    organization_version=lead.org(org)['version'], permission='viewer',
                    acl_version=source.call('folder/permissions?folder_id='+root)['acl_version'])
    audience = sorted([dict(tenant_id=lead.state['tenant_id'], name='行政部'),
                       dict(tenant_id=tech, name='技术部')], key=lambda r: r['name'])
    full = dict(expected, can_confirm=True, recipients=audience)
    limited = dict(expected, can_confirm=False)
    assert source.call(route) == full
    assert employee.call(route) == limited
    admin.call(route, status=404)
    recipient.call(route, status=404)
    lead.call(route, status=404)
    assert secret not in full['folder_ids'] and private not in full['folder_ids']
    for bad in [base+'folder_id='+root, route+'&organization_id='+company, route+'&folder_id='+leaf,
                route+'&member_id='+employee.state['member_id'], route.replace(root,'invalid')]:
        source.call(bad, status=400)
    assert versions() == before
    assert not recipient.call('search', search)['hits']
    recipient.call('file/preview?file_id='+file['id'],status=404)
    recipient.call('file/download?file_id='+file['id'],status=404)
    print('PASS selected inherited root, nested scope, private subtree, two independent roles, no grants or foreign documents')
    if browser:
        subprocess.run(['node', Path(__file__).with_name('enterprise-share-preview-browser.cjs')],
                       input=json.dumps(dict(origin=origin,password=password,finance=finance,tech=tech,
                                             route=route,full=full,limited=limited)), env=env,
                       text=True, check=True, timeout=90)
        assert versions() == before
    grant(parent, (employee, 2), (admin, 3))
    employee.call(route, status=404)
    assert admin.call(route)['recipients'] == audience
    extra = child('新流程', root)
    assert source.call(route)['folder_ids'] == sorted([root, leaf, deep, extra])
    grant(leaf)
    assert source.call(route)['folder_ids'] == sorted([root, extra])
    lead.call('platform/tenant/state', dict(tenant_id=tech, enabled=False))
    assert [r['name'] for r in source.call(route)['recipients']] == ['行政部']
    lead.call('platform/tenant/state', dict(tenant_id=tech, enabled=True))
    assert source.call(route)['recipients'] == audience
    set_role('viewer')
    source.call(route, status=403)
    set_role('admin')
    assert source.call(route)['can_confirm']
    source.org(org+'/leave', dict(version=lead.org(org)['version']))
    source.call(route, status=404)
    assert join(source) != first
    source.call(route, status=403)
    print('PASS source and organization role changes, folder changes, paused recipients, leave and fresh viewer rejoin')
