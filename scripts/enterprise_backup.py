"""Linux offline backup format 1. Only regular files and directories, never extractall."""

from contextlib import closing, contextmanager
import ctypes
import fcntl
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import sqlite3
import stat
import subprocess
import tarfile
import tempfile
import time
from uuid import UUID, uuid4

ROOT = Path(__file__).resolve().parents[1]
LIMIT = 64 * 1024 * 1024
INTENTS = (
    'file',
    'conversion',
    'folder',
    'action',
    'maintenance',
    'folder_delete',
    'folder_rename',
    'folder_action',
    'cli_registration',
)
DB = re.compile(r'(control\.sqlite|tenants/[0-9a-f-]{36}/sag\.sqlite)(-wal|-journal)?')
DIGEST = re.compile('[0-9a-f]{64}')


class BackupError(Exception):
    pass


def exclusive_maintenance(parent):
    try:
        fcntl.flock(parent, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        raise BackupError('实例正在使用，无法取得独占维护锁，请先停服并停止其他写入') from None


def require(condition, message='备份清单或成员不符合格式 1'):
    if not condition:
        raise BackupError(message)


def encode(value):
    return json.dumps(
        value, ensure_ascii=False, sort_keys=True, separators=(',', ':'), allow_nan=False
    ).encode()


def decode(raw):
    def unique(pairs):
        obj = dict(pairs)
        require(len(obj) == len(pairs))
        return obj

    return json.loads(raw.decode('utf-8'), object_pairs_hook=unique)


def relative(name):
    require(
        isinstance(name, str)
        and name
        and '\\' not in name
        and '\x00' not in name
        and not name.startswith('/')
        and not re.match(r'^[a-zA-Z]:', name)
        and all(p not in ('', '.', '..') for p in name.split('/')),
        '归档路径无效',
    )
    return name


def uuid(value):
    require(isinstance(value, str) and str(UUID(value)) == value and UUID(value).int)
    return value


def absolute(path):
    path = Path(path).absolute()
    require(
        '..' not in path.parts and path.name and path.parent.resolve(strict=True) == path.parent,
        '请使用不经过链接的绝对路径',
    )
    return path


@contextmanager
def regular(path, *, single_link=True):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    try:
        info = os.fstat(fd)
        require(
            stat.S_ISREG(info.st_mode) and (not single_link or info.st_nlink == 1), '拒绝链接或非常规文件'
        )
        with os.fdopen(fd, 'rb', closefd=False) as source:
            yield source
    finally:
        os.close(fd)


def transfer(source, size, output=None):
    digest = hashlib.sha256()
    while size:
        chunk = source.read(min(size, 1024 * 1024))
        require(chunk, '归档或源文件提前结束')
        digest.update(chunk)
        if output is not None:
            output.write(chunk)
        size -= len(chunk)
    return digest.hexdigest()


def sha(path, *, single_link=True):
    with regular(path, single_link=single_link) as stream:
        return transfer(stream, os.fstat(stream.fileno()).st_size)


def deployment(cli, data, staging=None):
    info = ROOT / 'bundle-info.json'
    identity = dict(platform='linux-' + platform.machine(), cli_sha256=sha(cli, single_link=False))
    component = ROOT / 'enterprise-components/docling/manifest.json'
    identity['docling_manifest_sha256'] = sha(component) if component.exists() else None
    if info.exists():
        meta = decode(info.read_bytes())
        require(
            identity['docling_manifest_sha256']
            and all(meta[k] == v for k, v in identity.items())
            and isinstance(meta['enterprise_version'], str)
            and meta['enterprise_version'],
            '部署包身份与实际程序或组件不符',
        )
        return dict(identity, kind='bundle', enterprise_version=meta['enterprise_version'])

    def git(*args):
        return subprocess.run(['git', *args], cwd=ROOT, capture_output=True, check=True).stdout

    commit = git('rev-parse', '--verify', 'HEAD^{commit}').decode().strip()
    digest = hashlib.sha256()
    tracked = set(git('ls-files', '-z').split(b'\0')[:-1])
    others = git('ls-files', '--others', '--exclude-standard', '-z').split(b'\0')[:-1]
    maintenance = data.with_name(f'.{data.name}.maintenance')
    for raw in sorted(tracked.union(others)):
        path = ROOT / os.fsdecode(raw)
        # Backups and their in-progress files are deployment outputs.
        if raw not in tracked:
            if (
                data in path.parents
                or maintenance in path.parents
                or staging in path.parents
                or re.fullmatch(r'\.sag-backup-[0-9a-f-]{36}\.partial', path.name)
            ):
                continue
            with regular(path) as candidate:
                if candidate.read(100) == b'manifest.json'.ljust(100, b'\0'):
                    continue
        if not path.exists() and not path.is_symlink():
            continue
        digest.update(raw + b'\0' + sha(path).encode() + b'\0')
    return dict(identity, kind='source', commit=commit, worktree_sha256=digest.hexdigest())


def inventory(root):
    rows = []

    def visit(directory):
        for path in sorted(directory.iterdir()):
            name = relative(path.relative_to(root).as_posix())
            meta = path.lstat()
            if stat.S_ISDIR(meta.st_mode):
                rows.append(dict(path=name, kind='dir', size=0, mode=0o700, sha256=None))
                visit(path)
            else:
                require(stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1, '数据目录含链接或特殊文件')
                rows.append(
                    dict(
                        path=name,
                        kind='file',
                        size=meta.st_size,
                        mode=0o700 if meta.st_mode & 0o111 else 0o600,
                        sha256=sha(path),
                    )
                )

    visit(root)
    return rows


def members(rows):
    index = {}
    for row in rows:
        require(set(row) == {'path', 'kind', 'mode', 'size', 'sha256'})
        name = relative(row['path'])
        parent = name.rpartition('/')[0]
        require(name not in index and (not parent or index[parent]['kind'] == 'dir'))
        require(type(row['size']) is int and 0 <= row['size'] < 2**63 and type(row['mode']) is int)
        if row['kind'] == 'dir':
            require(row['sha256'] is None and row['size'] == 0 and row['mode'] == 0o700)
        else:
            require(
                row['kind'] == 'file' and row['mode'] in (0o600, 0o700) and DIGEST.fullmatch(row['sha256'])
            )
        index[name] = row
    return index


def selected(name):
    return (
        DB.fullmatch(name)
        or name in ('.maintenance-id', 'enterprise-instance.json')
        or re.fullmatch(r'tenants/[0-9a-f-]{36}/enterprise-tenant.json', name)
        or (name.startswith('docling/') and name.split('/')[-1] in ('active.json', 'manifest.json', 'ready'))
    )


def scratch(work, name):
    # Never turn archive input into an extraction path. WAL sidecars must share
    # the main file's generated basename. SQLite reconstructs SHM in private.
    match = DB.fullmatch(name)
    key = match[1] if match else name
    return work / (hashlib.sha256(key.encode()).hexdigest() + ((match[2] or '') if match else ''))


@contextmanager
def database(work, name):
    path = scratch(work, name)
    require(path.is_file() and path.stat().st_size > 0, '缺少数据库')
    journal = Path(str(path) + '-journal')
    require(not journal.exists() or not journal.stat().st_size, '发现未完成的数据库日志，请先隔离恢复')
    with closing(sqlite3.connect(path.as_uri() + '?mode=ro', uri=True)) as db:
        db.execute('PRAGMA trusted_schema=OFF')
        db.execute('PRAGMA query_only=ON')
        require(
            db.execute('PRAGMA integrity_check').fetchone() == ('ok',)
            and db.execute('PRAGMA foreign_key_check').fetchone() is None,
            '数据库完整性检查失败',
        )
        yield db, db.execute('PRAGMA user_version').fetchone()[0]


def check_control_schema(db, version):
    require(version in (1, 2, 3, 4, 5, 6, 7, 8, 9), '控制库版本不匹配')
    access = [sql for sql, in db.execute(
        "SELECT sql FROM sqlite_schema WHERE name GLOB 'access_*' OR name GLOB 'identity_*' ORDER BY name")]
    if version < 7:
        require(not access, '旧库含未知接入授权')
    else:
        signature = hashlib.sha256('\n'.join(' '.join(sql.split()) for sql in access).encode()).hexdigest()
        expected = ('72ced0915037e3f360ad72167ec66ada7af6b0267ba61eca847d2850471114e8' if version == 7
                    else '0fac60805ede2f4ab9fc1f427128457bd2b5c0c668416b6918aff8b687e54f6b' if version == 8
                    else '64c39dbcc1ba9f6fa6977d7e8dec123389f2c036bbd343365475fbb8d391d149')
        require(signature == expected, '应用接入结构不匹配')
        require(not db.execute("PRAGMA foreign_key_check").fetchone(), '应用接入关联检查失败')
        if version >= 8:
            # The key never enters the archive. The restore review clears the
            # encrypted settings before the isolated instance can be released.
            require(not db.execute("""SELECT 1 FROM identity_settings
 WHERE id!=1 OR typeof(version)!='integer' OR version<1 OR typeof(cipher)!='blob' OR length(cipher)<28
 UNION ALL SELECT 1 FROM access_mappings r
 JOIN access_enables e ON e.id=r.enabled JOIN tenant_members m ON m.id=r.member
 WHERE m.tenant_id!=e.tenant OR length(r.external_id) NOT BETWEEN 1 AND 128
 OR trim(r.external_id)!=r.external_id OR instr(r.external_id,char(0))>0
 UNION ALL SELECT 1 FROM access_flows g JOIN access_mapping_mode mode ON mode.enabled=g.enabled
 LEFT JOIN access_mappings r ON r.enabled=g.enabled AND r.member=g.member
 WHERE r.id IS NULL LIMIT 1""").fetchone(), '统一身份设置或员工映射无效')
        require(not db.execute("""SELECT 1 FROM access_flows g
 JOIN access_enables e ON e.id=g.enabled
 JOIN tenant_members m ON m.id=g.member
 LEFT JOIN access_permits p ON p.id=g.permit
 LEFT JOIN sessions s ON s.digest=g.session
 WHERE m.tenant_id!=e.tenant OR p.enabled!=e.id OR m.user_id!=s.user_id
 OR (g.scope_version=s.scope_version AND (s.tenant_id IS NOT e.tenant OR s.member_id IS NOT g.member))
 OR length(g.snapshot)!=64 OR length(g.challenge)!=43 OR typeof(g.calls)!='integer' OR g.calls<0
 OR typeof(g.chars)!='integer' OR g.chars<0 OR length(g.token)!=64 OR length(g.code)!=64
 UNION ALL SELECT 1 FROM access_permits p JOIN access_enables e ON e.id=p.enabled
 LEFT JOIN folder_shares f ON f.id=p.share
 WHERE (p.share='' AND (p.source!=e.tenant OR p.receiver!='' OR p.share_version!=0))
 OR (p.share!='' AND (p.source=e.tenant OR p.receiver='' OR p.share_version<1 OR f.id IS NULL
 OR f.source_tenant_id!=p.source OR f.folder_id!=p.folder))
 OR (p.target!='' AND (NOT json_valid(p.target) OR json_type(p.target,'$.model') IS NOT 'text'
 OR json_type(p.target,'$.url') IS NOT 'text' OR json_type(p.target,'$.proxy') IS NOT 'text'))
 UNION ALL SELECT 1 FROM access_evidence v JOIN access_flows g ON g.id=v.flow
 LEFT JOIN access_permits p ON p.id=g.permit
 WHERE g.token IS NULL OR p.id IS NULL OR p.evidence!=1 OR NOT json_valid(v.proof)
 OR json_type(v.proof,'$.file') IS NOT 'text'
 OR json_type(v.proof,'$.revision') IS NOT 'integer' OR json_extract(v.proof,'$.revision')<1
 OR length(json_extract(v.proof,'$.original')) IS NOT 64 OR length(json_extract(v.proof,'$.indexed')) IS NOT 64
 OR json_type(v.proof,'$.start') IS NOT 'integer' OR json_extract(v.proof,'$.start')<0
 OR json_type(v.proof,'$.end') IS NOT 'integer' OR json_extract(v.proof,'$.end')<json_extract(v.proof,'$.start')
 OR json_type(v.proof,'$.line') IS NOT 'integer'
 LIMIT 1""").fetchone(), '授权链或知识证据无效')
    # The offline package has no source checkout. Pin the normalized schema of
    # the three sharing tables and two indexes in control.sql, including constraints.
    share_ddl = [r[0] for r in db.execute(
        "SELECT sql FROM sqlite_schema WHERE name='folder_shares' OR name GLOB 'folder_share_*' ORDER BY name"
    )]
    if version < 5:
        require(not share_ddl, '旧库含未知共享记录')
    else:
        signature = hashlib.sha256('\n'.join(' '.join(sql.split()) for sql in share_ddl).encode()).hexdigest()
        expected = ('2500992531d4c89eded7203db2a5b5a72c5ea1aff5b75f5baf28477fc3e5d00c'
                    if version == 5 else '80df5db21a32bde1ef863b4c3aefc91829936d4ed48b49ad0bd6e07ad4276a5a')
        require(signature == expected, '目录共享结构不匹配')
        require(not db.execute("""SELECT 1 FROM folder_shares s WHERE s.state!='revoked' AND (
            NOT EXISTS (SELECT 1 FROM organization_tenant_members m WHERE m.id=s.source_membership_id
                AND m.tenant_id=s.source_tenant_id AND m.organization_id=s.organization_id
                AND m.role IN ('editor','admin')) OR
            NOT EXISTS (SELECT 1 FROM folders f WHERE f.id=s.folder_id AND f.tenant_id=s.source_tenant_id
                AND f.state='active') OR
            (s.state='active' AND NOT EXISTS (SELECT 1 FROM folder_share_scope r
                WHERE r.share_id=s.id AND r.folder_id=s.folder_id))) LIMIT 1""").fetchone(),
            '共享的来源关系或目录范围无效')
        require(not db.execute("""WITH RECURSIVE approved(share_id, tenant_id, folder_id) AS (
                SELECT id, source_tenant_id, folder_id FROM folder_shares WHERE state='active'
                UNION
                SELECT a.share_id, a.tenant_id, f.id FROM approved a
                JOIN folders f ON f.tenant_id=a.tenant_id AND f.parent_id=a.folder_id
                JOIN folder_share_scope r ON r.share_id=a.share_id AND r.folder_id=f.id
                WHERE f.state='active' AND f.permission_mode='inherit'
            ) SELECT 1 FROM folder_share_scope r WHERE NOT EXISTS (
                SELECT 1 FROM approved a WHERE a.share_id=r.share_id
                AND a.tenant_id=r.source_tenant_id AND a.folder_id=r.folder_id) LIMIT 1""").fetchone(),
                '共享含未确认或不再继承的目录')
    policy = 'restrict_original_downloads'
    fields = {row[1] for row in db.execute('PRAGMA table_info(tenants)')}
    require((policy in fields) == (version >= 4), '控制库原件下载策略与版本不匹配')
    if version >= 4:
        table = db.execute("SELECT sql FROM sqlite_schema WHERE type='table' AND name='tenants'").fetchone()
        require(table and 'restrict_original_downloads INTEGER NOT NULL DEFAULT 0 '
                'CHECK(restrict_original_downloads IN (0,1))' in ' '.join(table[0].split())
                and not db.execute("SELECT 1 FROM tenants WHERE restrict_original_downloads IS NULL "
                                   "OR restrict_original_downloads NOT IN (0,1) LIMIT 1").fetchone(),
                '控制库原件下载策略无效')

    names = {row[0] for row in db.execute(
        "SELECT name FROM sqlite_schema WHERE name='organizations' OR name GLOB 'organization_*'"
    )}
    if version in (1, 2):
        require(not names, '旧控制库含未知组织记录')
        return
    require(names == {
        'organizations', 'organization_tenant_members', 'organization_join_requests',
        'organization_pending', 'organization_members_by_tenant',
    }, '控制库组织结构不匹配')
    pending = db.execute("SELECT sql FROM sqlite_schema WHERE type='index' AND name='organization_pending'").fetchone()
    require(pending and ' '.join(pending[0].split()) ==
            "CREATE UNIQUE INDEX organization_pending ON organization_join_requests(organization_id,tenant_id) WHERE status='pending'",
            '控制库组织待审约束不匹配')
    db.execute("SELECT id,name,owner_tenant_id,owner_id,require_approval,invite_code_digest,"
               "invite_code_expires_at,version,created_at,updated_at FROM organizations LIMIT 0")
    db.execute("SELECT id,organization_id,tenant_id,role,representative_user_id,joined_at "
               "FROM organization_tenant_members LIMIT 0")
    db.execute("SELECT id,organization_id,tenant_id,user_id,requested_role,status,reviewed_by,"
               "reviewed_at,created_at FROM organization_join_requests LIMIT 0")
    require(not db.execute("""SELECT 1 FROM organizations o WHERE NOT EXISTS (
        SELECT 1 FROM organization_tenant_members m WHERE m.organization_id=o.id
        AND m.tenant_id=o.owner_tenant_id AND m.role='admin') LIMIT 1""").fetchone(),
        '公司牵头部门缺失或角色异常')
    require(not db.execute("""SELECT 1 FROM organization_join_requests r
        JOIN organization_tenant_members m USING(organization_id,tenant_id)
        WHERE r.status='pending' LIMIT 1""").fetchone(), '已加入组织的部门仍有待审申请')


def inspect_databases(work, files, data):
    schemas = {}
    with database(work, 'control.sqlite') as (control, version):
        check_control_schema(control, version)
        if version >= 2:
            control.execute('SELECT stage,source FROM audit_logs LIMIT 0')
            control.execute(
                'SELECT was_active,previous_auto_sync,reason FROM enterprise_job_suspensions JOIN enterprise_job_stop_reasons USING(job_id) LIMIT 0'
            )
            require(
                control.execute('SELECT generation FROM audit_retention WHERE id=1').fetchone() is not None,
                '缺少审计清理代',
            )
        schemas['control.sqlite'] = version
        for kind in INTENTS:
            if kind == 'folder_rename' and version < 3 and not control.execute(
                "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='enterprise_folder_rename_intents'"
            ).fetchone():
                continue  # Published 0.1.3 and 0.1.4 do not have this table.
            require(
                not control.execute(f'SELECT 1 FROM enterprise_{kind}_intents LIMIT 1').fetchone(),
                '存在未完成操作，请在隔离副本用同版程序恢复后重新检查',
            )
        require(
            not control.execute("SELECT 1 FROM folders WHERE state='pending' LIMIT 1").fetchone(),
            '目录操作未完成',
        )
        tenants = dict(control.execute('SELECT id,state FROM tenants'))
        boot = control.execute('SELECT tenant_id FROM bootstrap WHERE id=1').fetchone()
        require(
            boot and boot[0] in tenants and set(tenants.values()) <= {'active', 'paused'}, '租户初始化未完成'
        )
        require(
            {p.split('/')[1] for p in files if p.startswith('tenants/')} == set(tenants),
            '租户目录与控制库不符',
        )
        for tenant in tenants:
            base = 'tenants/' + uuid(tenant)
            marker = decode(scratch(work, base + '/enterprise-tenant.json').read_bytes())
            require(marker == dict(version=1, tenant_id=tenant), '租户标识不符')
            library = base + '/web-library'
            require(files[library]['kind'] == 'dir')
            folders = {
                fid: (parent, storage)
                for fid, parent, storage in control.execute(
                    "SELECT id,parent_id,storage_name FROM folders WHERE tenant_id=? AND state='active'",
                    (tenant,),
                )
            }
            paths = {}
            for folder in folders:
                current, parts, seen = folder, [], set()
                while current is not None:
                    require(current not in seen and current in folders, '目录关系无效')
                    seen.add(current)
                    current, segment = folders[current]
                    require('/' not in relative(segment))
                    parts.append(segment)
                paths[folder] = library + '/' + ('/'.join(reversed(parts)))
                require(files[paths[folder]]['kind'] == 'dir', '已登记目录缺失')
            name = base + '/sag.sqlite'
            with database(work, name) as (index, version):
                require(
                    0 < version <= 13
                    and index.execute('SELECT tenant_id FROM enterprise_identity WHERE id=1').fetchone()
                    == (tenant,),
                    '租户库版本或身份不符',
                )
                schemas[name] = version
                for folder, leaf, path, digest, state in index.execute(
                    "SELECT folder_id,name,path,sha256,state FROM managed_files WHERE state!='deleted'"
                ):
                    require(
                        state == 'active' and folder in paths and '/' not in relative(leaf),
                        '存在未完成的文件操作或目录不符',
                    )
                    key = paths[folder] + '/' + leaf
                    require(
                        str(data / key) == path
                        and key in files
                        and files[key]['kind'] == 'file'
                        and files[key]['sha256'] == digest,
                        '登记原件路径、内容或摘要不符',
                    )
    return schemas


def inspect(work, files, data, instance):
    require(
        scratch(work, '.maintenance-id').read_bytes() == uuid(instance).encode()
        and decode(scratch(work, 'enterprise-instance.json').read_bytes()) == {'version': 1},
        '实例身份不符',
    )
    if 'tls' in files:
        for leaf in ('enterprise-ca.crt', 'enterprise-ca.key', 'server.crt', 'server.key', 'server.json'):
            require(files.get('tls/' + leaf, {}).get('size', 0) > 0, 'TLS 文件不完整')
    components = {}
    for home in ('docling', 'docling/media'):
        active = home + '/active.json'
        if active not in files:
            require(
                not any(
                    path.startswith(home + '/')
                    and path.endswith('/ready')
                    and (home != 'docling' or not path.startswith('docling/media/'))
                    for path in files
                ),
                '组件激活记录缺失',
            )
            continue
        item = decode(scratch(work, active).read_bytes())
        base = home + '/' + relative(item['directory']) + '/'
        name = base + 'manifest.json'
        manifest = decode(scratch(work, name).read_bytes())
        require(
            item['schema'] == manifest['schema'] == 1
            and item['component_version'] == manifest['component_version']
            and scratch(work, base + 'ready').read_text().strip() == item['component_version'],
            '组件版本不符',
        )
        profile = 'documents' if home == 'docling' else 'media'
        version = item['component_version']
        revision = re.fullmatch(r'2\.140\.0-documents\.([0-9]+)', version)
        require(
            manifest['profile'] == profile
            and manifest['platform'] == 'linux-' + platform.machine()
            and (
                (profile == 'media' and version == '2.140.0-media.1')
                or (profile == 'documents' and revision and 0 < int(revision[1]) <= 4294967295)
            ),
            '组件能力、平台或版本不符',
        )
        for key in ('models', 'site_packages'):
            require(
                files.get(base + relative(manifest[key]), {}).get('kind') == 'dir', '组件模型或运行时目录缺失'
            )
        seen = set()
        for row in manifest['files']:
            require(row['path'] not in ('ready', 'manifest.json'))
            path = base + relative(row['path'])
            require(
                path not in seen
                and files[path]['kind'] == 'file'
                and (files[path]['size'], files[path]['sha256']) == (row['size'], row['sha256']),
                '组件文件校验失败',
            )
            seen.add(path)
        require(base + relative(manifest['python']) in seen, '组件解释器缺失')
        actual = {path for path, row in files.items() if path.startswith(base) and row['kind'] == 'file'}
        require(actual == seen | {name, base + 'ready'}, '组件含清单外文件')
        components[home] = files[name]['sha256']
    return dict(schemas=inspect_databases(work, files, data), components=components)


def header(name, size, mode, directory=False):
    item = tarfile.TarInfo(name)
    item.size = size
    item.mode = mode
    item.type = tarfile.DIRTYPE if directory else tarfile.REGTYPE
    return item.tobuf(format=tarfile.PAX_FORMAT)


def member_header(row):
    return header('data/' + row['path'], row['size'], row['mode'], row['kind'] == 'dir')


def padding(size):
    return bytes(-size % 512)


def snapshot(data, record, cli):
    rows = inventory(data)
    files = members(rows)
    with tempfile.TemporaryDirectory(prefix='sag-inspect-', dir='/tmp') as tmp:
        work = Path(tmp)
        for name, row in files.items():
            if row['kind'] == 'file' and selected(name):
                with regular(data / name) as source, scratch(work, name).open('xb') as dest:
                    require(transfer(source, row['size'], dest) == row['sha256'], '备份期间文件发生变化')
        checked = inspect(work, files, data, record['instance_id'])
    identity = deployment(cli, data)
    if identity['kind'] == 'bundle':
        require('docling' in checked['components'], '部署包实例缺少已激活的文档组件')
    return dict(
        format=1,
        data_dir=str(data),
        instance_id=record['instance_id'],
        operation_id=record['operation_id'],
        deployment=identity,
        members=rows,
        **checked,
    )


def write_archive(stream, data, snapshot):
    raw = encode(dict(snapshot, created_at=int(time.time())))
    require(len(raw) <= LIMIT, '归档清单超过 64 MiB')
    stream.write(header('manifest.json', len(raw), 0o600))
    stream.write(raw)
    stream.write(padding(len(raw)))
    for row in snapshot['members']:
        stream.write(member_header(row))
        if row['kind'] == 'file':
            with regular(data / row['path']) as source:
                require(
                    transfer(source, row['size'], stream) == row['sha256'] and not source.read(1),
                    '备份期间文件发生变化',
                )
            stream.write(padding(row['size']))
    stream.write(bytes(1024))
    stream.flush()
    os.fsync(stream.fileno())


def verify(stream, expected, cli, staging=None):
    require(isinstance(expected, str) and DIGEST.fullmatch(expected.lower()), '需要可信的 SHA-256')
    size = os.fstat(stream.fileno()).st_size
    stream.seek(0)
    require(transfer(stream, size) == expected.lower(), '归档 SHA-256 不符')
    stream.seek(0)
    # Check the exact format emitted by write_archive, including PAX extension
    # bytes. This also rejects hidden type/path overrides and concatenated tars.
    first = stream.read(512)
    length = int(first[124:135], 8)
    require(0 < length <= LIMIT and first == header('manifest.json', length, 0o600))
    raw = stream.read(length)
    manifest = decode(raw)
    require(stream.read(-length % 512) == padding(length) and encode(manifest) == raw)
    require(
        set(manifest)
        == {
            'format',
            'created_at',
            'data_dir',
            'instance_id',
            'operation_id',
            'deployment',
            'schemas',
            'components',
            'members',
        }
    )
    require(
        type(manifest['format']) is int
        and manifest['format'] == 1
        and type(manifest['created_at']) is int
        and manifest['created_at'] > 0
    )
    uuid(manifest['operation_id'])
    data = Path(manifest['data_dir'])
    require(data.is_absolute() and data.name and '..' not in data.parts and str(data) == manifest['data_dir'])
    require(manifest['deployment'] == deployment(cli, data, staging), '归档与当前部署版本、程序或组件不匹配')
    files = members(manifest['members'])
    with tempfile.TemporaryDirectory(prefix='sag-check-', dir='/tmp') as tmp:
        work = Path(tmp)
        for name, row in files.items():
            block = member_header(row)
            require(stream.read(len(block)) == block, '归档成员缺失、顺序或类型不符')
            if row['kind'] == 'file':
                if selected(name):
                    with scratch(work, name).open('xb') as output:
                        digest = transfer(stream, row['size'], output)
                else:
                    digest = transfer(stream, row['size'])
                require(
                    digest == row['sha256'] and stream.read(-row['size'] % 512) == padding(row['size']),
                    '归档成员长度或内容不符',
                )
        require(stream.read(1025) == bytes(1024), '归档尾部损坏或存在额外成员')
        details = inspect(work, files, data, manifest['instance_id'])
        if manifest['deployment']['kind'] == 'bundle':
            require('docling' in details['components'], '部署包实例缺少已激活的文档组件')
        require(all(encode(details[key]) == encode(manifest[key]) for key in details), '库版本或组件清单不符')
    stream.seek(0)
    require(transfer(stream, size) == expected.lower() and not stream.read(1), '校验期间归档发生变化')
    return manifest


def result(manifest, digest):
    return dict(
        operation_id=manifest['operation_id'],
        sha256=digest.lower(),
        members=len(manifest['members']),
        created_at=manifest['created_at'],
    )


def publish(directory, temporary, target):
    # Linux renameat2 with RENAME_NOREPLACE has no intermediate two-link state.
    rename = ctypes.CDLL(None, use_errno=True).renameat2
    rename.argtypes = (ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint)
    if rename(directory, os.fsencode(temporary), directory, os.fsencode(target), 1):
        raise OSError(ctypes.get_errno(), '无法原子改名，原目标未覆盖')
    os.fsync(directory)


def save(api, parent, path, obj):
    api.atomic_json(path, obj)
    os.fsync(parent)


def directory_id(path):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None
    require(stat.S_ISDIR(info.st_mode), '恢复目录不能是链接或文件')
    return [info.st_dev, info.st_ino]


def empty_target(data):
    identity = directory_id(data)
    require(identity is None or not any(data.iterdir()), '恢复目标必须不存在或为空目录')
    return identity


def space(fd, rows):
    stats = os.fstatvfs(fd)
    require(
        stats.f_bavail * stats.f_frsize >= sum(row['size'] for row in rows) + 2**30,
        '恢复空间不足，展开后需保留 1 GiB',
    )


def unpack(stream, manifest, stage, directory):
    # A crash may leave an unpublished private file. Never truncate a staged member.
    length = len(encode(manifest))
    stream.seek(512 + length + (-length % 512))
    directories = [stage]
    for row in manifest['members']:
        block = member_header(row)
        require(stream.read(len(block)) == block)
        path = stage / row['path']
        if row['kind'] == 'dir':
            if directory_id(path) is None:
                path.mkdir(mode=0o700)
            directories.append(path)
            continue
        size = row['size']
        if os.path.lexists(path):
            require(sha(path) == row['sha256'], '暂存内容变化，保持隔离')
            stream.seek(size, os.SEEK_CUR)
        else:
            with tempfile.NamedTemporaryFile(dir=directory, prefix='.restore-', delete=False) as dest:
                require(transfer(stream, size, dest) == row['sha256'])
                dest.flush()
                os.fchmod(dest.fileno(), row['mode'])
                os.fsync(dest.fileno())
            with closing_fd(os.open(path.parent, os.O_DIRECTORY | os.O_NOFOLLOW)) as parent:
                publish(parent, dest.name, path.name)
        require(stream.read(-size % 512) == padding(size))
    require(stream.read(1025) == bytes(1024))
    for path in reversed(directories):
        with closing_fd(os.open(path, os.O_DIRECTORY | os.O_NOFOLLOW)) as fd:
            os.fsync(fd)


def restore(api, cli, path, archive, expected):
    data, archive = absolute(path), absolute(archive)
    require(data != Path('/tmp'))
    directory = data.with_name(f'.{data.name}.maintenance')
    require(directory not in archive.parents)
    with regular(archive) as source:
        with closing_fd(os.open(data.parent, os.O_DIRECTORY | os.O_NOFOLLOW)) as base:
            try:
                directory.mkdir(mode=0o700)
                os.fsync(base)
            except FileExistsError:
                pass
        with closing_fd(api.maintenance_directory(data)) as parent:
            exclusive_maintenance(parent)
            api.check_private(parent)
            require(os.fstat(parent).st_dev == data.parent.stat().st_dev, '维护目录须同文件系统')
            target = empty_target(data)
            manifest = verify(source, expected, cli)
            require(manifest['data_dir'] == str(data), '只能恢复到原绝对路径')
            space(parent, manifest['members'])
            if os.listdir(parent):
                previous = api.maintenance_record(data, parent)
                require(
                    previous['phase'] == 'ready' and previous['instance_id'] == manifest['instance_id'],
                    '已有维护操作或实例不匹配',
                )
            operation = str(uuid4())
            stage = data.with_name(f'.{data.name}.staging-{operation}')
            require(directory_id(stage) is None)
            record = dict(
                version=1,
                data_dir=str(data),
                phase='staging',
                operation_id=operation,
                instance_id=manifest['instance_id'],
                staging_dir=str(stage),
                source_sha256=expected.lower(),
            )
            receipt = directory / f'restore-{operation}.json'
            plan = dict(record=record, archive=str(archive), target=target, stage=None, prepared=False)
            save(api, parent, receipt, plan)
            save(api, parent, directory / 'state.json', record)
            return finish_restore(api, parent, receipt, plan, source, manifest)


def resume_restore(api, cli, data, parent, record):
    receipt = data.with_name(f'.{data.name}.maintenance') / f'restore-{record["operation_id"]}.json'
    plan = decode(api.read_private(receipt))
    require(plan['record'] == record, '恢复凭据不匹配')
    with regular(absolute(plan['archive'])) as source:
        manifest = verify(source, record['source_sha256'], cli, Path(record['staging_dir']))
        require(manifest['data_dir'] == str(data) and manifest['instance_id'] == record['instance_id'])
        return finish_restore(api, parent, receipt, plan, source, manifest)


def finish_restore(api, parent, receipt, plan, source, manifest):
    record = plan['record']
    data, stage = Path(record['data_dir']), Path(record['staging_dir'])
    rows = manifest['members']
    with closing_fd(os.open(data.parent, os.O_DIRECTORY | os.O_NOFOLLOW)) as base:
        current, staged = directory_id(data), directory_id(stage)
        switched = plan['prepared'] and staged is None and current is not None and current == plan['stage']
        if not switched:
            require(
                empty_target(data) == plan['target'] or (plan['prepared'] and current is None),
                '目标已变化，拒绝覆盖',
            )
            if plan['stage'] is None:
                require(not plan['prepared'])
                empty_target(stage)
                if staged is None:
                    stage.mkdir(mode=0o700)
                os.fsync(base)
                plan['stage'] = directory_id(stage)
                save(api, parent, receipt, plan)
            require(
                directory_id(stage) == plan['stage'] and plan['stage'][0] == os.fstat(base).st_dev,
                '暂存目录已变化',
            )
            with closing_fd(os.open(stage, os.O_DIRECTORY | os.O_NOFOLLOW)) as fd:
                api.check_private(fd)
            if not plan['prepared']:
                existing = members(inventory(stage))
                expected = members(rows)
                require(all(expected.get(k) == v for k, v in existing.items()), '暂存内容变化')
                space(base, [row for row in rows if row['path'] not in existing])
                unpack(source, manifest, stage, receipt.parent)
            require(inventory(stage) == rows, '落盘内容与已验归档不符')
            space(base, [])
            plan['prepared'] = True
            save(api, parent, receipt, plan)
            require(directory_id(stage) == plan['stage'])
            if empty_target(data) is not None:
                require(directory_id(data) == plan['target'], '目标已变化，拒绝覆盖')
                data.rmdir()
            publish(base, stage.name, data.name)
        # If the rename survived a crash, only recheck the published tree.
        space(base, [])
        require(directory_id(data) == plan['stage'] and inventory(data) == rows, '切换后目标核验失败')
        os.fsync(base)
        save(api, parent, receipt.parent / 'state.json', dict(record, phase='isolated', staging_dir=None))
        return dict(operation_id=record['operation_id'], phase='isolated')


def backup(api, cli, path, output=None, resume=None):
    data = absolute(path)
    require(not data.is_symlink() and data != Path('/tmp'))
    directory = data.with_name(f'.{data.name}.maintenance')
    with closing_fd(api.maintenance_directory(data)) as parent:
        exclusive_maintenance(parent)
        record = api.maintenance_record(data, parent)
        if resume is not None and record['phase'] == 'staging':
            require(record['operation_id'] == uuid(resume), '操作 ID 不符')
            return resume_restore(api, cli, data, parent, record)
        if resume is None:
            require(not api.unit_busy(data), 'systemd 服务尚未停止，请先执行 ./app.sh stop')
            require(record['phase'] == 'ready', '实例尚未放行，请先执行 diagnose')
            target = absolute(output)
            require(
                data not in target.parents
                and directory not in target.parents
                and not os.path.lexists(target),
                '归档必须在实例和维护目录之外，且不能覆盖已有文件',
            )
            record['operation_id'] = str(uuid4())
        else:
            require(
                record['phase'] == 'backing_up' and record['operation_id'] == uuid(resume),
                '阶段或操作 ID 不符',
            )
        operation = record['operation_id']
        tmpname = '.sag-backup-' + operation + '.partial'
        state = directory / 'state.json'
        receipt = directory / ('backup-' + operation + '.json')
        require(api.read_private(data / '.maintenance-id') == record['instance_id'].encode(), '实例身份不符')
        current = snapshot(data, record, cli)
        fingerprint = hashlib.sha256(encode(current)).hexdigest()
        ready = dict(record, phase='ready', source_sha256=None)
        if resume is not None:
            plan = decode(api.read_private(receipt))
            require(
                record['source_sha256'] == fingerprint == plan['snapshot']
                and plan['operation_id'] == operation,
                '原实例或部署发生变化，保持阻断',
            )
            target = absolute(plan['output'])
            published = os.path.lexists(target)
            partial = target.parent / tmpname
            if published or plan['sha256'] is not None:
                with regular(target if published else partial) as source:
                    manifest = verify(source, plan['sha256'], cli)
                require(
                    manifest['operation_id'] == operation
                    and all(manifest[k] == v for k, v in current.items()),
                    '已发布归档身份不符',
                )
            if published:
                response = result(manifest, plan['sha256'])
            else:
                if plan['sha256'] is None and os.path.lexists(partial):
                    with regular(partial):
                        pass
                response = dict(operation_id=operation, published=False, retry_new_output=True)
            save(api, parent, state, ready)
            return response

        plan = dict(operation_id=operation, snapshot=fingerprint, output=str(target), sha256=None)
        with closing_fd(os.open(target.parent, os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY)) as dest:
            size = (
                len(encode(current))
                + 2048
                + sum(len(member_header(r)) + r['size'] + (-r['size'] % 512) for r in current['members'])
            )
            free = os.fstatvfs(dest)
            require(free.f_bavail * free.f_frsize >= size, '归档所在磁盘空间不足')
            save(api, parent, receipt, plan)
            save(api, parent, state, dict(record, phase='backing_up', source_sha256=fingerprint))
            try:
                fd = os.open(tmpname, os.O_RDWR | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600, dir_fd=dest)
                with os.fdopen(fd, 'w+b') as stream:
                    write_archive(stream, data, current)
                    size = stream.tell()
                    stream.seek(0)
                    digest = transfer(stream, size)
                    manifest = verify(stream, digest, cli)
                    require(all(manifest[k] == v for k, v in current.items()))
                    require(inventory(data) == current['members'], '原实例发生变化')
                    plan['sha256'] = digest
                    save(api, parent, receipt, plan)
                    require(
                        os.path.samestat(os.fstat(dest), target.parent.stat())
                        and os.path.samestat(
                            os.fstat(fd), os.stat(tmpname, dir_fd=dest, follow_symlinks=False)
                        )
                    )
                    publish(dest, tmpname, target.name)
            except FileExistsError:
                # A concurrent publisher won RENAME_NOREPLACE. Our output is
                # still temporary, and we must not open or replace the winner.
                if snapshot(data, record, cli) == current:
                    save(api, parent, state, ready)
                raise BackupError('目标已存在，未覆盖') from None
            except Exception:
                # Never clear an uncertain publication. A later resume must
                # revalidate the snapshot, operation and published digest.
                if not os.path.lexists(target) and snapshot(data, record, cli) == current:
                    save(api, parent, state, ready)
                raise
            save(api, parent, state, ready)
            return result(manifest, digest)


@contextmanager
def closing_fd(fd):
    try:
        yield fd
    finally:
        os.close(fd)


def run(api, args):
    try:
        if args.action == 'verify-backup':
            with regular(absolute(args.archive)) as source:
                response = result(verify(source, args.sha256, args.cli), args.sha256)
        elif args.action == 'restore-release':
            import enterprise_review

            response = enterprise_review.release(api, args)
        elif args.action == 'restore-review':
            import enterprise_review

            response = enterprise_review.review(api, args)
        elif args.action == 'restore':
            response = restore(api, args.cli, args.data_dir, args.archive, args.sha256)
        else:
            response = backup(api, args.cli, args.data_dir, args.output, args.operation)
        print(json.dumps(response))
        return 0
    except BlockingIOError:
        raise api.LaunchError('维护操作遇到资源暂不可用，请检查系统资源与维护阶段') from None
    except BackupError as error:
        raise api.LaunchError(str(error)) from None
    except (
        ValueError,
        TypeError,
        KeyError,
        IndexError,
        AttributeError,
        OverflowError,
        RuntimeError,
        sqlite3.Error,
        subprocess.SubprocessError,
        OSError,
        tarfile.TarError,
    ):
        raise api.LaunchError(
            '备份、恢复或复核失败，请检查归档、实例、组件、权限和磁盘空间，并运行 diagnose'
        ) from None
