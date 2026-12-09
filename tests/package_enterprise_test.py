"""Enterprise deployment bundles must contain a verified platform component."""
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / 'scripts/package-enterprise.py'


@unittest.skipUnless(platform.system() == 'Linux' and platform.machine() in ('x86_64', 'aarch64'),
                     'enterprise package is built on its target Linux architecture')
class EnterprisePackageTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='sag-enterprise-package-test-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.cli = self.root/'sag'
        self.cli.write_text('#!/bin/sh\nexit 0\n')
        self.cli.chmod(0o755)
        for name in ('qpdf', 'pdfium'):
            (self.root/name).mkdir()
            (self.root/name/'fixture').write_text(name)
        component = self.root/'component'
        (component/'python/bin').mkdir(parents=True)
        (component/'site-packages').mkdir()
        (component/'models').mkdir()
        executable = component/'python/bin/python3.12'
        executable.write_bytes(b'synthetic runtime')
        raw = executable.read_bytes()
        (component/'manifest.json').write_text(json.dumps({
            'schema': 1, 'profile': 'documents', 'component_version': '2.140.0-documents.1',
            'platform': f'linux-{platform.machine()}', 'python': 'python/bin/python3.12',
            'site_packages': 'site-packages', 'models': 'models',
            'files': [{'path': 'python/bin/python3.12', 'size': len(raw),
                       'sha256': hashlib.sha256(raw).hexdigest()}],
        }))

    def run_package(self, output='bundle'):
        return subprocess.run([sys.executable, str(SCRIPT), '--cli', str(self.cli),
            '--qpdf', str(self.root/'qpdf'), '--pdfium', str(self.root/'pdfium'),
            '--component', str(self.root/'component'), '--output', str(self.root/output)],
            capture_output=True, text=True)

    def test_bundle_contains_the_verified_component_and_never_overwrites(self):
        result = self.run_package()
        self.assertEqual(result.returncode, 0, result.stderr)
        bundle = self.root/'bundle'
        self.assertTrue((bundle/'app.sh').is_file())
        self.assertTrue((bundle/'scripts/enterprise-launcher.py').is_file())
        self.assertTrue((bundle/'enterprise-components/docling/manifest.json').is_file())
        info = json.loads((bundle/'bundle-info.json').read_text())
        self.assertEqual(info['platform'], f'linux-{platform.machine()}')
        self.assertEqual(info['cli_sha256'], hashlib.sha256(self.cli.read_bytes()).hexdigest())
        before = (bundle/'bundle-info.json').read_bytes()
        self.assertNotEqual(self.run_package().returncode, 0)
        self.assertEqual((bundle/'bundle-info.json').read_bytes(), before)

    def test_corrupt_component_is_not_packaged(self):
        (self.root/'component/python/bin/python3.12').write_bytes(b'corrupted')
        self.assertNotEqual(self.run_package().returncode, 0)
        self.assertFalse((self.root/'bundle').exists())

    def test_bundle_marker_keeps_missing_component_visible_to_cli(self):
        self.assertEqual(self.run_package().returncode, 0)
        bundle = self.root/'bundle'
        shutil.rmtree(bundle/'enterprise-components/docling')
        cli = bundle/'src-tauri/bin/development/sag'
        cli.write_text('#!/bin/sh\n[ "$SAG_ENTERPRISE_DOCLING_BUNDLE" = "$PWD/enterprise-components/docling" ]\n')
        cli.chmod(0o755)
        result = subprocess.run([str(bundle/'app.sh'), 'enterprise', 'serve'],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == '__main__':
    unittest.main()
