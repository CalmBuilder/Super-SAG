"""Exercise the Linux maintenance reader without a CLI or writable business database."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from uuid import uuid4


ROOT = Path(__file__).resolve().parents[1]


class Diagnose(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.data = self.root / 'tenant data'
        self.directory = self.root / '.tenant data.maintenance'
        self.directory.mkdir(mode=0o700)
        self.state = self.directory / 'state.json'
        self.operation = str(uuid4())
        self.record = dict(version=1, data_dir=str(self.data), instance_id=str(uuid4()),
                           operation_id=self.operation, phase='ready', source_sha256=None, staging_dir=None)
        # Simulate a deployment missing the executable and component bundle.
        self.app = self.root / 'app.sh'
        shutil.copy2(ROOT / 'app.sh', self.app)
        (self.root / 'scripts').mkdir()
        shutil.copy2(ROOT / 'scripts/enterprise-launcher.py', self.root / 'scripts')
        (self.root / 'bundle-info.json').write_text('{}')

    def write(self, **changes):
        self.state.write_text(json.dumps({**self.record, **changes}))
        self.state.chmod(0o600)

    def check(self, phase):
        def snapshot():
            return {p: (p.lstat().st_mtime_ns, p.lstat().st_size, p.lstat().st_mode)
                    for p in self.root.rglob('*')}
        before = snapshot()
        result = subprocess.run([self.app, 'diagnose', '--phase-only'], cwd=self.root, timeout=5,
                                env=dict(os.environ, SAG_ENTERPRISE_DATA_DIR=self.data.name,
                                         SAG_ENTERPRISE_PORT='bad'), text=True, capture_output=True)
        self.assertEqual(before, snapshot())
        self.assertEqual(result.returncode, 0 if phase == 'ready' else 1, result.stderr)
        self.assertEqual(result.stderr, '')
        self.assertEqual(json.loads(result.stdout), dict(
            phase=phase, operation_id=None if phase in ('missing', 'invalid') else self.operation))

    def test_missing_and_legacy(self):
        self.directory.rmdir()
        self.check('missing')
        self.data.mkdir()
        (self.data / 'enterprise-instance.json').write_text('{"version":1}')
        (self.data / 'control.sqlite').write_bytes(b'not a database')
        self.check('missing')

    def test_all_phases(self):
        self.write(phase='staging', source_sha256='a'*64,
                   staging_dir=str(self.root / f'.tenant data.staging-{self.operation}'))
        self.check('staging')
        self.data.mkdir()
        os.mkfifo(self.data / 'control.sqlite')
        for phase in ['backing_up', 'isolated', 'reviewed', 'ready']:
            self.write(phase=phase, source_sha256=None if phase == 'ready' else 'b'*64)
            self.check(phase)

    def test_corruption_and_redaction(self):
        for changes in [dict(phase='secret'), dict(operation_id='secret'), dict(instance_id=None),
                        dict(version=True), dict(data_dir='/other'), dict(source_sha256='secret'),
                        dict(phase='isolated'), dict(phase='staging', source_sha256='a'*64),
                        dict(staging_dir='/secret')]:
            self.write(**changes)
            self.check('invalid')
        for raw in [b'{', b'\xff', b' '*65537, json.dumps(self.record)[:-1].encode()+b',"phase":"ready"}']:
            self.state.write_bytes(raw)
            self.check('invalid')

    def test_private_regular_files_only(self):
        self.write()
        self.directory.chmod(0o755)
        self.check('invalid')
        self.directory.chmod(0o700)
        self.state.chmod(0o644)
        self.check('invalid')
        self.state.chmod(0o600)
        target = self.state.rename(self.root / 'secret')
        self.state.symlink_to(target)
        self.check('invalid')
        self.state.unlink()
        os.link(target, self.state)
        self.check('invalid')
        self.state.unlink()
        os.mkfifo(self.state, 0o600)
        self.check('invalid')
        original = self.directory.rename(self.root / 'original')
        self.directory.symlink_to(original)
        self.check('invalid')


class RuntimeBoundaries(unittest.TestCase):
    def test_disk_queue_and_tenant_identity(self):
        from importlib.util import module_from_spec, spec_from_file_location
        from types import SimpleNamespace
        from unittest.mock import patch
        import sqlite3

        spec = spec_from_file_location('launcher', ROOT/'scripts/enterprise-launcher.py')
        api = module_from_spec(spec)
        spec.loader.exec_module(api)
        tenant = str(uuid4())
        gib = 1024**3
        metrics = dict(oldest_wait_ms=999, waiting=1, rejected=2, retries=3, active_requests=4)
        snapshot = dict(connections=1, limit=2, log_ok=True, tenants={tenant:metrics})
        usage = SimpleNamespace(total=10*gib, free=gib)
        with tempfile.TemporaryDirectory() as tmp, patch.object(
            api, 'active', return_value={'pid':os.getpid()}
        ), patch.object(api, 'operator_snapshot', return_value=snapshot), patch.object(
            api.shutil, 'disk_usage', return_value=usage
        ):
            root = Path(tmp)
            folder = root/'tenants'/tenant
            folder.mkdir(parents=True)
            with sqlite3.connect(root/'control.sqlite') as db:
                db.execute('CREATE TABLE tenants(id TEXT)')
                db.execute('INSERT INTO tenants VALUES (?)', (tenant,))
            db.close()
            with sqlite3.connect(folder/'sag.sqlite') as db:
                db.execute('CREATE TABLE enterprise_identity(id INTEGER,tenant_id TEXT)')
                db.execute('INSERT INTO enterprise_identity VALUES(1,?)', (tenant,))
            db.close()
            report = api.runtime_report(root, {})
            for name in ('disk', 'queue', 'database'):
                self.assertTrue(report['checks'][name])
            self.assertEqual(report['tenants'][tenant], dict(metrics, database=True, writable=True))
            for usage.total, usage.free in [(5*gib, gib-1), (20*gib, 2*gib-1)]:
                self.assertIn('disk', api.runtime_report(root, {})['reasons'])
            metrics['oldest_wait_ms'] = 1000
            self.assertIn('queue', api.runtime_report(root, {})['reasons'])
            with sqlite3.connect(folder/'sag.sqlite') as db:
                db.execute('UPDATE enterprise_identity SET tenant_id=?', (str(uuid4()),))
            db.close()
            self.assertIn('database', api.runtime_report(root, {})['reasons'])


if __name__ == '__main__':
    unittest.main()
