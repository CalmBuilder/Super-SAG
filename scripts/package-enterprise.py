#!/usr/bin/env python3
"""Build a Linux enterprise deployment directory with a verified Docling runtime."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def assemble(cli, component, qpdf, pdfium, output):
    expected = f'{platform.system().lower()}-{platform.machine()}'
    if expected not in ('linux-x86_64', 'linux-aarch64'):
        raise ValueError('企业部署包需在对应架构的 Linux 上构建')
    if output.exists():
        raise ValueError('输出目录已存在，未覆盖')
    if not cli.is_file() or not os.access(cli, os.X_OK):
        raise ValueError('缺少可执行的 Super-SAG CLI')
    for resource in (qpdf, pdfium):
        if not resource.is_dir():
            raise ValueError(f'缺少运行资源目录：{resource}')
    verify = [sys.executable, str(ROOT/'scripts/package-docling-component.py'), '--verify']
    subprocess.run(verify + [str(component)], stdout=subprocess.DEVNULL, check=True)
    metadata = json.loads((component/'manifest.json').read_text())
    if metadata['platform'] != expected:
        raise ValueError('Docling 组件架构与构建主机不一致')
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.enterprise-package-', dir=output.parent) as temp:
        staging = Path(temp)/'bundle'
        binary_dir = staging/'src-tauri/bin/development'
        binary_dir.mkdir(parents=True)
        shutil.copy2(ROOT/'app.sh', staging/'app.sh')
        (staging/'scripts').mkdir()
        shutil.copy2(ROOT/'scripts/enterprise-launcher.py', staging/'scripts/enterprise-launcher.py')
        shutil.copy2(cli, binary_dir/'sag')
        shutil.copytree(qpdf, binary_dir/'qpdf')
        shutil.copytree(pdfium, binary_dir/'pdfium')
        bundled = staging/'enterprise-components/docling'
        bundled.parent.mkdir(parents=True)
        shutil.copytree(component, bundled)
        subprocess.run(verify + [str(bundled)], stdout=subprocess.DEVNULL, check=True)
        (staging/'bundle-info.json').write_text(json.dumps({
            'platform': expected, 'cli_sha256': digest(binary_dir/'sag'),
            'docling_version': metadata['component_version'],
            'docling_manifest_sha256': digest(bundled/'manifest.json'),
        }, ensure_ascii=False, indent=2)+'\n')
        staging.rename(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--component', type=Path, required=True,
                        help='已构建且含 manifest.json 的真实 Docling 文档组件')
    parser.add_argument('--output', type=Path, required=True, help='尚不存在的部署目录')
    parser.add_argument('--cli', type=Path, default=ROOT/'src-tauri/bin/development/sag')
    parser.add_argument('--qpdf', type=Path, default=ROOT/'src-tauri/bin/development/qpdf')
    parser.add_argument('--pdfium', type=Path, default=ROOT/'src-tauri/bin/development/pdfium')
    args = parser.parse_args()
    try:
        assemble(args.cli.resolve(), args.component.resolve(), args.qpdf.resolve(),
                 args.pdfium.resolve(), args.output.absolute())
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f'企业部署包构建失败：{error}', file=sys.stderr)
        return 1
    print(f'企业部署包已生成：{args.output}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
