"""Exercise existing department isolation tests after joining the same company."""
from uuid import uuid4


def connect_departments(lead, peer):
    before = [session.call('folders') for session in (lead, peer)]
    assert all(status == 200 for status, _ in before)
    company = str(uuid4())
    status, created = lead.call('organizations', {'operation_id': company, 'name': '隔离验证公司'})
    assert status == 200
    code = created['invite_code']
    status, preview = peer.call('organizations/preview', {'invite_code': code})
    assert status == 200 and preview['id'] == company
    status, joined = peer.call('organizations/join', {
        'invite_code': code, 'organization_id': company, 'version': preview['version']})
    assert status == 200 and joined['member']['role'] == 'viewer'
    assert before == [session.call('folders') for session in (lead, peer)]
    print('PASS organization admission preserves both department folder lists')
    return company
