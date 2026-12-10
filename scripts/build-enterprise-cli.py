#!/usr/bin/env python3
"""Build the native enterprise release CLI from a clean, committed checkout."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location('enterprise_package', ROOT/'scripts/package-enterprise.py')
package = importlib.util.module_from_spec(spec)
spec.loader.exec_module(package)


def build():
    if platform.system() != 'Linux' or platform.machine() not in ('x86_64', 'aarch64'):
        raise ValueError('请在目标架构的 Linux 上构建企业 CLI')
    revision = package.clean_source_revision()
    subprocess.run(['npm', 'run', 'build:cli'], cwd=ROOT, check=True)
    if package.clean_source_revision() != revision:
        raise ValueError('构建期间源码提交发生变化')
    cli = ROOT/'src-tauri/bin/sag'
    identity = package.release_identity(cli)
    record = {'schema': 1, 'source_commit': revision, 'cli_sha256': package.digest(cli), 'cli_build': identity}
    destination = cli.parent/'enterprise-build-provenance.json'
    with tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', dir=cli.parent,
                                     prefix='.enterprise-build-', delete=False) as file:
        temp = Path(file.name)
        try:
            json.dump(record, file, ensure_ascii=False, indent=2)
            file.write('\n')
        except BaseException:
            temp.unlink(missing_ok=True)
            raise
    try:
        os.replace(temp, destination)
    finally:
        temp.unlink(missing_ok=True)
    return record


def main():
    argparse.ArgumentParser(description=__doc__).parse_args()
    try:
        record = build()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f'企业 CLI 构建失败：{error}', file=sys.stderr)
        return 1
    print('企业正式 CLI 已构建，源码提交：'+record['source_commit'])
    return 0


if __name__ == '__main__':
    sys.exit(main())
