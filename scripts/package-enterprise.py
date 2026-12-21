#!/usr/bin/env python3
"""Build a Linux enterprise deployment directory with a verified Docling runtime."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def digest(path):
    value = hashlib.sha256()
    with path.open('rb') as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b''):
            value.update(block)
    return value.hexdigest()


def clean_source_revision():
    """Record the checked-out source, refusing an uncommitted release bundle."""
    revision = subprocess.run(['git', 'rev-parse', '--verify', 'HEAD^{commit}'], cwd=ROOT,
                              capture_output=True, text=True, check=True).stdout.strip()
    status = subprocess.run(['git', 'status', '--porcelain', '--untracked-files=all'], cwd=ROOT,
                            capture_output=True, text=True, check=True).stdout
    if not re.fullmatch(r'[0-9a-f]{40}', revision) or status:
        raise ValueError('正式部署包要求源码已提交且工作树干净')
    return revision


def release_identity(cli):
    try:
        result = subprocess.run([str(cli), '--build-info'], capture_output=True, text=True,
                                check=True, timeout=15)
        identity = json.loads(result.stdout)
    except (subprocess.SubprocessError, json.JSONDecodeError) as error:
        raise ValueError('无法读取 CLI 构建身份') from error
    manifest = (ROOT/'cli/Cargo.toml').read_text(encoding='utf-8')
    versions = re.findall(r'^version = "([^"]+)"$', manifest, re.MULTILINE)
    if (len(versions) != 1 or not isinstance(identity, dict) or identity.get('channel') != 'release'
            or not isinstance(identity.get('build_id'), str)
            or not identity['build_id'].startswith('release-')
            or not isinstance(identity.get('version'), str)
            or identity['version'] != versions[0]
            or type(identity.get('protocol_version')) is not int):
        raise ValueError('企业正式部署包必须使用身份完整的 release CLI')
    return identity


def assemble(cli, component, qpdf, pdfium, output, enterprise_version):
    expected = f'{platform.system().lower()}-{platform.machine()}'
    if expected not in ('linux-x86_64', 'linux-aarch64'):
        raise ValueError('企业部署包需在对应架构的 Linux 上构建')
    if output.exists() or output.is_symlink():
        raise ValueError('输出目录已存在，未覆盖')
    if not cli.is_file() or not os.access(cli, os.X_OK):
        raise ValueError('缺少可执行的 Super-SAG CLI')
    if not re.fullmatch(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)', enterprise_version):
        raise ValueError('企业版本须为正式版本号，例如 0.1.0')
    revision = clean_source_revision()
    identity = release_identity(cli)
    provenance_path = cli.parent/'enterprise-build-provenance.json'
    if not provenance_path.is_file():
        raise ValueError('缺少企业版构建记录，请先运行 scripts/build-enterprise-cli.py')
    provenance = json.loads(provenance_path.read_text(encoding='utf-8'))
    if (provenance.get('schema') != 1 or provenance.get('source_commit') != revision
            or provenance.get('cli_sha256') != digest(cli)
            or provenance.get('cli_build') != identity):
        raise ValueError('CLI 构建记录与当前源码或程序不一致，请重新构建')
    for resource in (qpdf, pdfium):
        if not resource.is_dir():
            raise ValueError(f'缺少运行资源目录：{resource}')
    splitter = qpdf/'bin/qpdf'
    if not splitter.is_file() or not os.access(splitter, os.X_OK):
        raise ValueError('缺少可执行的 QPDF 拆页程序')
    if not (pdfium/'libpdfium.so').is_file():
        raise ValueError('缺少 Linux PDFium 动态库')
    verify = [sys.executable, str(ROOT/'scripts/package-docling-component.py'), '--verify']
    subprocess.run(verify + [str(component)], stdout=subprocess.DEVNULL, check=True)
    metadata = json.loads((component/'manifest.json').read_text())
    if metadata['platform'] != expected:
        raise ValueError('Docling 组件架构与构建主机不一致')
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.enterprise-package-', dir=output.parent) as temp:
        staging = Path(temp)/'bundle'
        binary_dir = staging/'src-tauri/bin'
        binary_dir.mkdir(parents=True)
        shutil.copy2(ROOT/'app.sh', staging/'app.sh')
        shutil.copy2(ROOT/'LICENSE', staging/'LICENSE')
        shutil.copytree(ROOT/'src-tauri/licenses', staging/'licenses')
        (staging/'scripts').mkdir()
        shutil.copy2(ROOT/'scripts/enterprise-launcher.py', staging/'scripts/enterprise-launcher.py')
        shutil.copy2(ROOT/'scripts/enterprise_backup.py', staging/'scripts/enterprise_backup.py')
        shutil.copy2(ROOT/'scripts/enterprise_review.py', staging/'scripts/enterprise_review.py')
        shutil.copy2(cli, binary_dir/'sag')
        shutil.copytree(qpdf, binary_dir/'qpdf')
        shutil.copytree(pdfium, binary_dir/'pdfium')
        bundled = staging/'enterprise-components/docling'
        bundled.parent.mkdir(parents=True)
        shutil.copytree(component, bundled)
        subprocess.run(verify + [str(bundled)], stdout=subprocess.DEVNULL, check=True)
        other_files = {
            path.relative_to(staging).as_posix(): digest(path)
            for path in sorted(staging.rglob('*'))
            if path.is_file() and not path.is_relative_to(bundled)
        }
        (staging/'bundle-info.json').write_text(json.dumps({
            'enterprise_version': enterprise_version,
            'source_checkout_commit': revision,
            'cli_build': identity,
            'platform': expected, 'cli_sha256': digest(binary_dir/'sag'),
            'docling_version': metadata['component_version'],
            'docling_manifest_sha256': digest(bundled/'manifest.json'),
            'other_files_sha256': other_files,
        }, ensure_ascii=False, indent=2)+'\n')
        if output.exists() or output.is_symlink():
            raise ValueError('输出目录已存在，未覆盖')
        staging.rename(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--component', type=Path, required=True,
                        help='已构建且含 manifest.json 的真实 Docling 文档组件')
    parser.add_argument('--output', type=Path, required=True, help='尚不存在的部署目录')
    parser.add_argument('--enterprise-version', required=True, help='企业版正式版本号，例如 0.1.0')
    parser.add_argument('--cli', type=Path, default=ROOT/'src-tauri/bin/sag')
    parser.add_argument('--qpdf', type=Path, default=ROOT/'src-tauri/bin/qpdf')
    parser.add_argument('--pdfium', type=Path, default=ROOT/'src-tauri/bin/pdfium')
    args = parser.parse_args()
    try:
        assemble(args.cli.resolve(), args.component.resolve(), args.qpdf.resolve(),
                 args.pdfium.resolve(), args.output.absolute(), args.enterprise_version)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f'企业部署包构建失败：{error}', file=sys.stderr)
        return 1
    print(f'企业部署包已生成：{args.output}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
