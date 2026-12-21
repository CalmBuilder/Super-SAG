import hashlib
import json
import platform


def synthetic_component(bundle):
    component = bundle / 'enterprise-components/docling'
    python = component / 'python/bin/python3.12'
    python.parent.mkdir(parents=True)
    (component / 'site-packages').mkdir()
    (component / 'models').mkdir()
    python.write_text(
        '#!/bin/sh\nwhile [ "$#" -gt 0 ]; do\n'
        ' if [ "$1" = "--output-file" ]; then shift; printf "synthetic probe\\n" > "$1"; exit 0; fi\n'
        ' shift\ndone\nexit 1\n'
    )
    python.chmod(0o755)
    raw = python.read_bytes()
    (component / 'manifest.json').write_text(
        json.dumps(
            {
                'schema': 1,
                'component_version': '2.140.0-documents.1',
                'profile': 'documents',
                'platform': f'linux-{platform.machine()}',
                'python': 'python/bin/python3.12',
                'site_packages': 'site-packages',
                'models': 'models',
                'supported_extensions': ['pdf'],
                'files': [
                    {
                        'path': 'python/bin/python3.12',
                        'size': len(raw),
                        'sha256': hashlib.sha256(raw).hexdigest(),
                    }
                ],
            }
        )
    )
    return component
