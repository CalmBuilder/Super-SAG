"""P1-2 isolated launcher paths. Synthetic probe component, real CLI and HTTPS."""
import argparse
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
import sqlite3
import subprocess
import tempfile

from enterprise_test_component import synthetic_component

ROOT = Path(__file__).resolve().parents[1]


def exercise(root, binary, packaged):
    tree, data = root/'app', root/'data'
    (tree/'scripts').mkdir(parents=True)
    for name in ('app.sh', 'scripts/enterprise-launcher.py'):
        shutil.copy2(ROOT/name, tree/name)
    cli = tree/('src-tauri/bin/sag' if packaged else 'src-tauri/bin/development/sag')
    cli.parent.mkdir(parents=True)
    if packaged:
        (tree/'bundle-info.json').write_text('{}')
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    env = dict(os.environ, SAG_ENTERPRISE_DATA_DIR=str(data), SAG_ENTERPRISE_LAN_IP='127.0.0.1',
               SAG_ENTERPRISE_PORT=str(port), XDG_CONFIG_HOME=str(root/'config'))
    env.pop('SAG_ENTERPRISE_DOCLING_BUNDLE', None)
    password = secrets.token_urlsafe(24)

    def app(*args, fail=None):
        result = subprocess.run([tree/'app.sh', *args], cwd=root, env=env, text=True,
                                input=password+'\n', capture_output=True, timeout=150)
        assert password not in result.stdout + result.stderr
        if fail is not None:
            assert result.returncode and fail in result.stderr, (args, result.stderr)
        else:
            assert not result.returncode, (args, result.stderr)
        return result.stdout

    init = ('init', '--login', 'owner', '--tenant', 'fixture', '--password-stdin')
    app(*init, fail='SHA256SUMS' if packaged else './app.sh build')
    cli.symlink_to(binary)
    hint = 'SHA256SUMS' if packaged else 'SAG_ENTERPRISE_DOCLING_BUNDLE'
    app(*init, fail=hint)
    app('start', fail=hint)
    assert not data.exists()
    local = synthetic_component(tree)
    if packaged:
        env['SAG_ENTERPRISE_DOCLING_BUNDLE'] = 'missing-override'
        component = local
    else:
        component = synthetic_component(root/'external')
        env['SAG_ENTERPRISE_DOCLING_BUNDLE'] = str(component.relative_to(root))
        (local/'manifest.json').write_text('invalid')
    app('start', fail='./app.sh init')
    manifest = component/'manifest.json'
    saved = manifest.read_bytes()
    manifest.write_text('invalid')
    app(*init, fail='')
    app('start', fail='初始化中断')
    with sqlite3.connect(data/'control.sqlite') as db:
        tenant = db.execute('SELECT tenant_id FROM bootstrap').fetchone()[0]
    manifest.write_bytes(saved)
    assert tenant in app(*init)
    assert json.loads(app('diagnose', '--phase-only'))['phase'] == 'ready'
    app('start')
    try:
        app('status')
        manifest.rename(root/'saved')
        app(*init, fail='已有实例不要重新 init')
        app('restart', fail='已有实例不要重新 init')
        app('status')
    finally:
        app('stop')
    metadata = json.loads(saved)
    metadata['component_version'] = '2.140.0-documents.2'
    manifest.write_text(json.dumps(metadata))
    app('start', fail='import-docling')
    app('enterprise', '--data-dir', str(data), 'import-docling', '--component', str(component))
    app('start')
    try:
        app('status')
        with sqlite3.connect(data/'control.sqlite') as db:
            assert db.execute('SELECT id FROM tenants').fetchall() == [(tenant,)]
    finally:
        app('stop')
    print('PASS', 'bundle' if packaged else 'source override', 'missing, resume, restart, update, tenant')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    binary = parser.parse_args().binary.resolve(strict=True)
    for packaged in (False, True):
        with tempfile.TemporaryDirectory() as root:
            exercise(Path(root), binary, packaged)
