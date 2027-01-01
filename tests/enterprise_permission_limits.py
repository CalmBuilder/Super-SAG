"""Exercise permission decisions on the disposable enterprise-organizations-e2e.py fixture."""

import hashlib
import json
import secrets
import subprocess
import time
from itertools import product
from pathlib import Path
from urllib.parse import urlencode
from uuid import uuid4


def uid():
    return str(uuid4())


def run(owner, other, employee, admin, client, db, compete, password, origin, browser):
    tenant = owner.state["tenant_id"]
    owner_id = owner.state["member_id"]
    foreign = employee.state["member_id"]
    employee.select(tenant)
    mid = employee.state["member_id"]
    assert mid != foreign

    def create(name, parent=None, status=200):
        response = owner.call(
            "folder/create", {"name": name, "parent_id": parent, "operation_id": uid()}, status=status
        )
        return response.get("folder_id")

    def panel(folder):
        return owner.call("folder/permissions?folder_id=" + folder)

    def permission(folder, grants, custom=True, **changes):
        body = {
            "folder_id": folder,
            "grants": grants,
            "custom": custom,
            "acl_version": panel(folder)["acl_version"],
        }
        return {**body, **changes}

    def grant(member, level):
        return {"member_id": member, "level": level}

    def set_acl(folder, grants, custom=True):
        owner.call("folder/permissions", permission(folder, grants, custom))

    def upload(actor, folder, name, status):
        value = {"folder_id": folder, "name": name, "operation_id": uid()}
        return actor.call(
            "upload?" + urlencode({"target": json.dumps(value)}), b"fixture-only", status=status
        )

    def counts():
        return tuple(
            db.execute("SELECT count(*) FROM " + name).fetchone()[0]
            for name in ["folder_permissions", "enterprise_api_keys", "enterprise_api_key_folders"]
        )

    root = create("权限表")
    child = create("继承", root)
    independent = create("独立", child)
    manager = grant(owner_id, 3)
    set_acl(independent, [manager])
    for direct, group in product(range(4), range(3)):
        grants = (
            [manager] + ([grant(mid, direct)] if direct else []) + ([grant(None, group)] if group else [])
        )
        set_acl(root, grants)
        expected = max(direct, group)
        for folder in (root, child):
            explanation = owner.call("folder/access?folder_id=" + folder + "&member_id=" + mid)
            assert explanation["level"] == expected and explanation["inherited"] == (folder == child)
            assert explanation["direct"] == (direct or None) and explanation["tenant_all"] == (group or None)
            employee.call("files?folder_id=" + folder, status=200 if expected else 404)
            employee.call("folder/permissions?folder_id=" + folder, status=200 if expected == 3 else 404)
        upload(employee, child, f"write-{direct}-{group}.txt", 200 if expected >= 2 else 404)
        employee.call("files?folder_id=" + independent, status=404)
        assert owner.call("folder/access?folder_id=" + independent + "&member_id=" + mid)["level"] == 0
        assert (
            admin.call("folder/access?folder_id=" + root, status=200 if group else 404).get("level", 0)
            == group
        )
    assert len(owner.call("files?folder_id=" + child)) == 8
    print(
        "PASS P2A all 12 direct x all-member combinations, inherited and independent ACL, 8 allowed uploads and 4 denied"
    )
    set_acl(root, [manager, grant(mid, 2)])
    set_acl(child, [manager])
    employee.call("files?folder_id=" + child, status=404)
    set_acl(child, [], False)
    assert len(employee.call("files?folder_id=" + child)) == 8
    stable = (counts(), panel(root))

    def reject(body, status):
        owner.call("folder/permissions", body, status=status)
        assert stable == (counts(), panel(root))

    for n in (-1, 0, 4, 2**31 - 1):
        reject(permission(root, [manager, grant(mid, n)]), 400)
    for grants in ([manager, manager], [manager, grant(None, 3)], [manager, grant(None, 1), grant(None, 2)]):
        reject(permission(root, grants), 400)
    for grants in ([], [grant(mid, 1)]):
        reject(permission(root, grants), 409)
    for principal in (foreign, uid()):
        reject(permission(root, [manager, grant(principal, 1)]), 404)
    reject(permission(root, [], False), 400)
    for version in (-1, 0, None, stable[1]["acl_version"] - 1, 2**63 - 1):
        reject(permission(root, [manager], acl_version=version), 400 if not version or version < 0 else 409)
    update = permission(root, [manager])
    del update["acl_version"]
    reject(update, 400)
    peer = client("owner", tenant)
    writes = [permission(root, [manager, grant(mid, l)]) for l in (1, 3)]
    successes = db.execute(
        "select count(*) from audit_logs where action='folder_acl_changed' and result='ok'"
    ).fetchone()[0]
    result = compete(
        lambda: owner.call("folder/permissions", writes[0], status=None),
        lambda: peer.call("folder/permissions", writes[1], status=None),
    )
    assert sorted(result) == [200, 409]
    assert panel(root)["acl_version"] == stable[1]["acl_version"] + 1
    assert (
        db.execute(
            "select count(*) from audit_logs where action='folder_acl_changed' and result='ok'"
        ).fetchone()[0]
        == successes + 1
    )
    print(
        "PASS P2B levels -1/0/1/2/3/4, duplicate and foreign members, invalid ACL versions, last manager protection, concurrent writer"
    )
    for n in (0, 1, 254, 255, 256):
        create("a" * n, status=200 if 0 < n <= 255 else 400)
    create("合" * 85)
    create("合" * 85 + "a", status=400)
    path = root
    for i in range(32):
        path = create(f"d{i}", path)
    set_acl(root, [manager, grant(mid, 1)])
    assert employee.call("folder/access?folder_id=" + path)["level"] == 1
    set_acl(root, [manager])
    employee.call("files?folder_id=" + path, status=404)
    print("PASS P2C 255-byte folder limit including multibyte, 32-level inherited revocation")
    for length in (0, 1, 254, 255, 256):
        name = "名" * length
        operation = {"operation_id": uid(), "name": name}
        result = owner.org("", operation, status=200 if 0 < length <= 255 else 400)
        if 0 < length <= 255:
            assert "invite_code" in result
            assert "invite_code" not in owner.org("", operation)
            owner.org("", dict(operation, name="changed"), status=409)
    print("PASS P2D organization names 0/1/254/255/256 characters and operation replay")
    shares(owner, other, db, create)
    for limit in (-1, 0, 1, 99, 100, 101):
        page = owner.call("audit?limit=" + str(limit), status=200 if 1 <= limit <= 100 else 400)
        if 1 <= limit <= 100:
            assert len(page["items"]) == limit
    employee.call("audit?limit=1", status=403)
    print("PASS P2F department audit limits -1/0/1/99/100/101 and member denied")
    if browser:
        topic = create("财务制度")
        upload(owner, topic, "报销指南.txt", 200)
        set_acl(topic, [manager, grant(mid, 1)])
        subprocess.run(
            ["node", Path(__file__).with_name("enterprise-permission-limits-browser.cjs")],
            input=json.dumps(
                {
                    "origin": origin,
                    "password": password,
                    "tenant": tenant,
                    "folder": topic,
                    "owner": owner_id,
                    "member": mid,
                }
            ),
            text=True,
            check=True,
            timeout=115,
        )
        assert panel(topic)["grants"] == [manager]
    key_limits(owner, other, db, root, counts)
    credential_limits(client, db, password)
    assert not db.execute("PRAGMA foreign_key_check").fetchall()


def shares(owner, other, db, create):
    org = uid()
    invite = owner.org("", {"operation_id": org, "name": "联测公司"})
    other.org("/join", {"organization_id": org, "invite_code": invite["invite_code"], "version": 1})
    folder = create("策略样本")

    def trial(models, ok):
        v = owner.call("folder/share-preview?folder_id=" + folder + "&organization_id=" + org)
        args = {"acl_version": v["acl_version"], "organization_version": v["organization_version"]}
        current = owner.call(
            "folder/shares",
            dict(args, action="apply", operation_id=uid(), folder_id=folder, organization_id=org),
        )
        v = owner.call("folder/share-preview?folder_id=" + folder + "&organization_id=" + org)
        args.update(acl_version=v["acl_version"], organization_version=v["organization_version"])
        command = dict(
            args,
            action="confirm",
            operation_id=uid(),
            folder_ids=v["folder_ids"],
            recipient_ids=[r["tenant_id"] for r in v["recipients"]],
            models=models,
            **current,
        )
        active = owner.call("folder/shares", command, status=200 if ok else 400)
        state, policy = db.execute(
            "select state,model_policy from folder_shares where id=?", [current["share_id"]]
        ).fetchone()
        assert state == ("active" if ok else "pending")
        assert json.loads(policy) == (models if ok else [])
        receipt = active if ok else current
        v = owner.call("folder/share-preview?folder_id=" + folder + "&organization_id=" + org)
        args.update(acl_version=v["acl_version"], organization_version=v["organization_version"])
        owner.call("folder/shares", dict(args, action="revoke", operation_id=uid(), **receipt))

    allowed = {"url": "https://model.invalid/", "model": "standard", "proxy": "direct"}
    for size in (0, 1, 31, 32, 33):
        trial([dict(allowed, model=str(i)) for i in range(size)], size <= 32)
    for field, maximum in (("url", 2048), ("model", 256), ("proxy", 512)):
        for n in (maximum - 1, maximum, maximum + 1):
            if field == "url":
                value = allowed["url"].ljust(n, "x")
            elif field == "proxy":
                value = "https://" + "a" * (n - 9) + "/"
            else:
                value = "x" * n
            trial([{**allowed, field: value}], n <= maximum)
    print("PASS P2E model counts 0/1/31/32/33, URL, model and proxy byte limits, stored policy and rollback")


def key_limits(owner, other, db, root, counts):
    tenant = owner.state["tenant_id"]
    ids = [uid() for _ in range(1001)]
    # Synthetic metadata in the disposable database, no index or file access.
    db.execute("BEGIN")
    try:
        db.executemany(
            """INSERT INTO folders(id,tenant_id,parent_id,name,storage_name,state,created_by,permission_mode)
        SELECT ?,tenant_id,id,?,?,'active',created_by,'inherit' FROM folders WHERE id=?""",
            [(i, i, i, root) for i in ids],
        )
        db.commit()
    except Exception:
        db.rollback()
        raise

    def new(folders, expected, expires=None):
        before = counts()
        payload = {"name": "批量范围", "folders": folders, "expires_at": expires}
        print("KEY request", len(folders), len(set(folders)), len(json.dumps(payload).encode()), expected)
        result = owner.call("api/keys/create", payload, status=expected)
        if expected != 200:
            assert counts() == before
            return
        raw = result["key"]
        h = hashlib.sha256(raw.encode()).hexdigest()
        assert db.execute(
            """SELECT count(*) FROM enterprise_api_key_folders f JOIN enterprise_api_keys k ON k.id=f.key_id
            WHERE k.digest=? AND f.tenant_id=?""",
            [h, tenant],
        ).fetchone()[0] == len(set(folders))
        assert raw not in json.dumps(owner.call("api/keys"))

    for expiry in (8_640_000_000_001, 2**63 - 1):
        new(ids[:1], 400, expiry)
    new(ids[:1], 200, 8_640_000_000_000)
    for size in (0, 1, 405, 407, 408, 409, 999, 1000, 1001):
        new(ids[:size], 200 if 1 <= size <= 1000 else 400)
    new(ids[:1000] + [ids[0]], 200)
    one = next(r for r in owner.call("api/keys") if len(r["scope"]["paths"]) == 1)
    for size in (999, 1000, 1001):
        before = counts()
        owner.call(
            "api/keys/update", {"id": one["id"], "folders": ids[:size]}, status=200 if size <= 1000 else 400
        )
        actual = db.execute(
            "select count(*) from enterprise_api_key_folders where key_id=?", [one["id"]]
        ).fetchone()[0]
        assert actual == min(size, 1000)
        if size > 1000:
            assert before == counts()
    for n in (65535, 65536, 65537):
        payload = {"name": "A", "folders": ids[:1]}
        payload["name"] += " " * (n - len(json.dumps(payload).encode()))
        assert len(json.dumps(payload).encode()) == n
        owner.call("api/keys/create", payload, status=200 if n <= 65536 else 400)
    print("PASS P2G create/update 1000 folders, HTTP 65535/65536/65537 bytes")
    new(ids[:999] + [other.call("folders")[0]["id"]], 404)
    for expiry in (-1, 0, int(time.time())):
        new(ids[:1], 400, expiry)
    new(ids[:1], 200, int(time.time()) + 60)
    print(
        "PASS P2G API keys 0/1/999/1000/1001 distinct folders, duplicates, mixed tenant, expiry and stored digests"
    )


def credential_limits(client, db, password):
    actor = client("applicant")
    previous = password
    for length in (0, 7, 8, 9, 1023, 1024, 1025):
        chosen = secrets.token_hex(520)[:length]
        ok = 8 <= length <= 1024
        before = db.execute("select session_version from users where login='applicant'").fetchone()[0]
        actor.call(
            "password/change",
            {"old_password": previous, "new_password": chosen, "confirm_password": chosen},
            status=200 if ok else 400,
        )
        after = db.execute("select session_version from users where login='applicant'").fetchone()[0]
        assert after == before + int(ok)
        if ok:
            previous = chosen
            actor.state = actor.call("login", {"login": "applicant", "password": previous})
    print("PASS P2H password byte lengths 0/7/8/9/1023/1024/1025, session invalidation and re-login")
