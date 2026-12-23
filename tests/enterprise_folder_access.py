"""P2-8. Run with enterprise-organizations-e2e.py --access [--browser]."""
import json
import subprocess
from pathlib import Path
from urllib.parse import urlencode
from uuid import uuid4


def check_access(admin, finance, tech, employee, applicant, reviewer, snapshot, origin, password, env, browser):
    def create(actor, name, parent=None):
        return actor.call('folder/create', dict(operation_id=str(uuid4()), name=name,
                                                parent_id=parent))['folder_id']

    def grant(actor, folder, *entries):
        panel = actor.call('folder/permissions?folder_id=' + folder)
        grants = [dict(member_id=m, level=level) for m, level in entries]
        actor.call('folder/permissions', dict(folder_id=folder, custom=True, grants=grants,
                                               acl_version=panel['acl_version']))

    def read(actor, folder, member=None, status=200):
        return actor.call('folder/access?folder_id=' + folder + ('&member_id=' + member if member else ''),
                          status=status)

    def visible(actor):
        return {row['id']: row for row in actor.call('folders')}

    tech_mid = employee.state['member_id']
    employee.select(finance.state['tenant_id'])
    mid, other = employee.state['member_id'], applicant.state['member_id']
    owner = finance.state['member_id']
    assert mid != tech_mid
    private = create(finance, '未公开预算')
    root = create(finance, '差旅报销', private)
    leaf = create(finance, '报销指南', root)
    hidden = create(finance, '独立复核', leaf)
    grant(finance, hidden, (owner, 3))
    grant(finance, root, (owner, 3), (mid, 2), (None, 1))
    different = create(tech, '差旅报销')
    grant(tech, different, (tech.state['member_id'], 3), (tech_mid, 1))
    third = create(admin, '差旅报销')
    before = snapshot('tenants', 'tenant_members', 'folder_permissions', 'folders')
    folders = visible(employee)
    assert folders[root]['parent_id'] is None and private not in folders and hidden not in folders
    info = read(employee, leaf)
    assert info == dict(acl_version=info['acl_version'], level=2, direct=2, tenant_all=1,
                        source_name='差旅报销', inherited=True)
    assert info['level'] == folders[leaf]['level'] and info == read(finance, leaf, mid)
    assert read(employee, root) == dict(info, inherited=False)
    assert read(applicant, leaf) == dict(info, direct=None, level=1)
    assert read(finance, hidden, mid)['level'] == 0
    assert read(finance, hidden)['source_name'] == '独立复核'
    for folder in [hidden, private, third, different]:
        read(employee, folder, status=404)
    for actor in [applicant, employee]:
        read(actor, leaf, owner, 404)
    for member in [tech_mid, reviewer.state['member_id'], str(uuid4())]:
        read(finance, leaf, member, 404)
    for suffix in ['&folder_id='+root, '&member_id='+mid+'&member_id='+owner, '&actor='+owner, '&member_id=']:
        finance.call('folder/access?folder_id='+leaf+suffix, status=400)
    assert snapshot('tenants', 'tenant_members', 'folder_permissions', 'folders') == before
    employee.select(tech.state['tenant_id'])
    assert read(employee, different)['level'] == 1
    read(employee, leaf, status=404)
    employee.select(finance.state['tenant_id'])
    print('PASS identity, inherited access, independent boundary, manager visibility, three departments and no writes')
    # Compare the explanation to the actual actions, not just to the folder list.
    def upload(actor, name):
        target = dict(folder_id=leaf, name=name, operation_id=str(uuid4()))
        return actor.call('upload?' + urlencode({'target': json.dumps(target)}), b'Access check', status=None)

    assert upload(employee, 'allowed.txt') == 200
    assert upload(applicant, 'read-only.txt') == 404
    assert [item['name'] for item in applicant.call('files?folder_id=' + leaf)] == ['allowed.txt']
    print('PASS edit upload, read-only listing and denied upload match displayed permissions')
    if browser:
        subprocess.run(['node', Path(__file__).with_name('enterprise-folder-access-browser.cjs')],
                       input=json.dumps(dict(origin=origin, password=password, finance=finance.state['tenant_id'])),
                       text=True, env=env, timeout=120, check=True)
    grant(finance, root, (owner, 3), (mid, 1), (None, 2))
    changed = read(employee, leaf)
    assert changed['acl_version'] > info['acl_version']
    assert changed == dict(info, direct=1, tenant_all=2, acl_version=changed['acl_version'])
    assert visible(employee)[leaf]['level'] == changed['level']
    grant(finance, root, (owner, 3), (mid, 3))
    assert read(employee, leaf, other)['level'] == 0
    read(employee, private, other, 404)
    grant(finance, root, (owner, 3), (mid, 1))
    read(employee, leaf, other, 404)
    grant(finance, root, (owner, 3))
    read(employee, leaf, status=404)
    employee.call('files?folder_id=' + leaf, status=404)
    assert leaf not in visible(employee)
    print('PASS highest grant in both orders, manager demotion and full revocation')
