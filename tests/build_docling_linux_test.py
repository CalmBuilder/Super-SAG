"""Document component builds recover from transient download failures."""
import importlib.util
from pathlib import Path
import platform
import subprocess
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).resolve().parents[1]/'scripts/build-docling-linux.py'
spec = importlib.util.spec_from_file_location('build_docling_linux', SCRIPT)
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)


@unittest.skipUnless(platform.system() == 'Linux' and platform.machine() in ('x86_64', 'aarch64'),
                     'the builder requires a supported native Linux architecture')
class DoclingBuildTests(unittest.TestCase):
    def test_download_retry_keeps_partial_stage_and_cleans_temporary_cache(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory)/'component'
            model_attempts = []
            def command(args, **kwargs):
                if '-m' in args:
                    model_attempts.append(kwargs['env']['HF_HOME'])
                    self.assertIn('.docling-linux-build-', kwargs['env']['UV_CACHE_DIR'])
                    if len(model_attempts) < 3:
                        raise subprocess.CalledProcessError(1, args)
                if any(str(arg).endswith('package-docling-component.py') for arg in args):
                    assembled = Path(args[args.index('--output')+1])
                    assembled.mkdir()
                    (assembled/'manifest.json').write_text('{}')
            with patch.object(builder.shutil, 'which', return_value='/usr/bin/uv'), \
                 patch.object(builder.subprocess, 'run', side_effect=command), \
                 patch.object(builder.time, 'sleep') as sleep:
                builder.build(output)
            self.assertEqual(len(model_attempts), 3)
            self.assertEqual(len(set(model_attempts)), 1)
            self.assertEqual([call.args[0] for call in sleep.call_args_list], [60, 120])
            self.assertTrue((output/'manifest.json').is_file())
            self.assertEqual(list(Path(directory).iterdir()), [output])


if __name__ == '__main__':
    unittest.main()
