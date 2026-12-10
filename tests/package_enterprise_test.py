"""Enterprise deployment bundles must contain a verified platform component."""
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import tarfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / 'scripts/package-enterprise.py'
SOURCE_ROOT = SCRIPT.parent.parent


@unittest.skipUnless(platform.system() == 'Linux' and platform.machine() in ('x86_64', 'aarch64'),
                     'enterprise package is built on its target Linux architecture')
class EnterprisePackageTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='sag-enterprise-package-test-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        # A release package must describe a clean, committed source checkout.
        self.repo = self.root/'repo'
        (self.repo/'scripts').mkdir(parents=True)
        for name in ('package-enterprise.py', 'package-enterprise-release.py',
                     'package-docling-component.py', 'enterprise-launcher.py'):
            shutil.copy2(SOURCE_ROOT/'scripts'/name, self.repo/'scripts'/name)
        shutil.copy2(SOURCE_ROOT/'app.sh', self.repo/'app.sh')
        shutil.copy2(SOURCE_ROOT/'LICENSE', self.repo/'LICENSE')
        shutil.copytree(SOURCE_ROOT/'src-tauri/licenses', self.repo/'src-tauri/licenses')
        (self.repo/'cli').mkdir()
        (self.repo/'cli/Cargo.toml').write_text('[package]\nname = "sag-cli"\nversion = "0.1.4"\n')
        subprocess.run(['git', 'init', '-q', str(self.repo)], check=True)
        subprocess.run(['git', 'add', '.'], cwd=self.repo, check=True)
        subprocess.run(['git', '-c', 'user.name=Package Test', '-c', 'user.email=package@example.invalid',
                        '-c', 'core.hooksPath=/dev/null', 'commit', '-qm', 'fixture'], cwd=self.repo, check=True)
        self.script = self.repo/'scripts/package-enterprise.py'
        self.cli = self.root/'sag'
        self.identity = {'version': '0.1.4', 'build_id': 'release-test', 'channel': 'release', 'protocol_version': 2}
        self.write_identity(self.identity)
        self.cli.chmod(0o755)
        revision = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=self.repo, text=True).strip()
        self.provenance = self.root/'enterprise-build-provenance.json'
        self.provenance.write_text(json.dumps({'schema': 1, 'source_commit': revision,
            'cli_sha256': hashlib.sha256(self.cli.read_bytes()).hexdigest(), 'cli_build': self.identity}))
        (self.root/'qpdf/bin').mkdir(parents=True)
        (self.root/'qpdf/bin/qpdf').write_text('#!/bin/sh\nexit 0\n')
        (self.root/'qpdf/bin/qpdf').chmod(0o755)
        (self.root/'pdfium').mkdir()
        (self.root/'pdfium/libpdfium.so').write_bytes(b'synthetic library')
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

    def write_identity(self, identity):
        self.cli.write_text('#!/bin/sh\nprintf \'%s\\n\' \'%s\'\n' % ('%s', json.dumps(identity)))

    def run_package(self, output='bundle', version='0.1.0'):
        return subprocess.run([sys.executable, str(self.script), '--cli', str(self.cli),
            '--qpdf', str(self.root/'qpdf'), '--pdfium', str(self.root/'pdfium'),
            '--component', str(self.root/'component'), '--output', str(self.root/output),
            '--enterprise-version', version],
            capture_output=True, text=True)

    def test_bundle_contains_the_verified_component_and_never_overwrites(self):
        result = self.run_package()
        self.assertEqual(result.returncode, 0, result.stderr)
        bundle = self.root/'bundle'
        self.assertTrue((bundle/'app.sh').is_file())
        self.assertTrue((bundle/'LICENSE').is_file())
        self.assertTrue((bundle/'licenses/LUCIDE.txt').is_file())
        self.assertTrue((bundle/'scripts/enterprise-launcher.py').is_file())
        self.assertTrue((bundle/'enterprise-components/docling/manifest.json').is_file())
        info = json.loads((bundle/'bundle-info.json').read_text())
        self.assertEqual(info['platform'], f'linux-{platform.machine()}')
        self.assertEqual(info['cli_sha256'], hashlib.sha256(self.cli.read_bytes()).hexdigest())
        self.assertEqual(info['cli_build'], self.identity)
        self.assertEqual(info['enterprise_version'], '0.1.0')
        revision = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=self.repo, text=True).strip()
        self.assertEqual(info['source_checkout_commit'], revision)
        before = (bundle/'bundle-info.json').read_bytes()
        self.assertNotEqual(self.run_package().returncode, 0)
        self.assertEqual((bundle/'bundle-info.json').read_bytes(), before)

    def test_corrupt_component_is_not_packaged(self):
        (self.root/'component/python/bin/python3.12').write_bytes(b'corrupted')
        self.assertNotEqual(self.run_package().returncode, 0)
        self.assertFalse((self.root/'bundle').exists())

    def test_missing_pdf_runtime_is_not_packaged(self):
        (self.root/'pdfium/libpdfium.so').unlink()
        self.assertNotEqual(self.run_package().returncode, 0)
        self.assertFalse((self.root/'bundle').exists())

    def test_stale_build_provenance_is_rejected(self):
        info = json.loads(self.provenance.read_text())
        info['source_commit'] = '0'*40
        self.provenance.write_text(json.dumps(info))
        self.assertNotEqual(self.run_package().returncode, 0)
        self.assertFalse((self.root/'bundle').exists())

    def test_bundle_marker_keeps_missing_component_visible_to_cli(self):
        self.assertEqual(self.run_package().returncode, 0)
        bundle = self.root/'bundle'
        shutil.rmtree(bundle/'enterprise-components/docling')
        cli = bundle/'src-tauri/bin/sag'
        cli.write_text('#!/bin/sh\n[ "$SAG_ENTERPRISE_DOCLING_BUNDLE" = "$PWD/enterprise-components/docling" ]\n')
        cli.chmod(0o755)
        result = subprocess.run([str(bundle/'app.sh'), 'enterprise', 'serve'],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_development_binary_and_invalid_build_identity_are_rejected(self):
        self.write_identity({**self.identity, 'channel': 'development', 'build_id': 'development-test'})
        self.assertNotEqual(self.run_package().returncode, 0)
        self.assertFalse((self.root/'bundle').exists())
        self.cli.write_text('#!/bin/sh\nprintf not-json\n')
        self.assertNotEqual(self.run_package().returncode, 0)
        self.write_identity({**self.identity, 'version': '9.9.9'})
        self.assertNotEqual(self.run_package().returncode, 0)

    def test_dirty_source_and_non_stable_version_are_rejected(self):
        self.assertNotEqual(self.run_package(version='0.1.0-rc1').returncode, 0)
        (self.repo/'app.sh').write_text('uncommitted change')
        self.assertNotEqual(self.run_package().returncode, 0)
        self.assertFalse((self.root/'bundle').exists())

    def test_dangling_output_symlink_is_not_replaced(self):
        link = self.root/'bundle'
        link.symlink_to(self.root/'missing-destination')
        self.assertNotEqual(self.run_package().returncode, 0)
        self.assertTrue(link.is_symlink())

    def test_release_parts_verify_and_reassemble(self):
        self.assertEqual(self.run_package().returncode, 0)
        result = subprocess.run([sys.executable, str(self.repo/'scripts/package-enterprise-release.py'),
            '--bundle', str(self.root/'bundle'), '--output', str(self.root/'assets'), '--chunk-size', '500'],
            capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        assets = self.root/'assets'
        parts = sorted(assets.glob('*.part-*'))
        checksums = next(assets.glob('*.SHA256SUMS')).name
        self.assertEqual(json.loads(next(assets.glob('*.bundle-info.json')).read_text())['enterprise_version'], '0.1.0')
        self.assertGreater(len(parts), 1)
        self.assertTrue(all(part.stat().st_size <= 500 for part in parts))
        self.assertEqual(subprocess.run(['sha256sum', '-c', checksums], cwd=assets,
                                       capture_output=True).returncode, 0)
        with tarfile.open(fileobj=io.BytesIO(b''.join(part.read_bytes() for part in parts)), mode='r:gz') as archive:
            names = archive.getnames()
            self.assertTrue(any(name.endswith('/app.sh') for name in names))
            self.assertTrue(any(name.endswith('/enterprise-components/docling/manifest.json') for name in names))
        parts[-1].unlink()
        self.assertNotEqual(subprocess.run(['sha256sum', '-c', checksums], cwd=assets,
                                          capture_output=True).returncode, 0)

    def test_changed_bundle_cannot_become_release_assets(self):
        self.assertEqual(self.run_package().returncode, 0)
        (self.root/'bundle/app.sh').write_text('modified')
        result = subprocess.run([sys.executable, str(self.repo/'scripts/package-enterprise-release.py'),
            '--bundle', str(self.root/'bundle'), '--output', str(self.root/'assets')],
            capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.root/'assets').exists())


if __name__ == '__main__':
    unittest.main()
