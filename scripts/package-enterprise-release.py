#!/usr/bin/env python3
"""Create checksummed, size-limited GitHub assets from a verified enterprise bundle."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location('enterprise_package', ROOT/'scripts/package-enterprise.py')
package = importlib.util.module_from_spec(spec)
spec.loader.exec_module(package)


class SplitWriter:
    def __init__(self, directory, prefix, limit):
        self.directory, self.prefix, self.limit = directory, prefix, limit
        self.current, self.hash, self.size = None, None, 0
        self.parts = []

    def write(self, data):
        view = memoryview(data)
        total = len(view)
        while view:
            if self.current is None:
                if len(self.parts) >= 997:
                    raise ValueError('发布分卷数量过多，请使用更大的分卷尺寸')
                name = f'{self.prefix}.part-{len(self.parts):04d}'
                self.current = (self.directory/name).open('xb')
                self.hash, self.size = hashlib.sha256(), 0
            block = view[:self.limit-self.size]
            self.current.write(block)
            self.hash.update(block)
            self.size += len(block)
            view = view[len(block):]
            if self.size == self.limit:
                self.finish_part()
        return total

    def finish_part(self):
        if self.current is not None:
            name = Path(self.current.name).name
            self.current.close()
            self.parts.append((self.hash.hexdigest(), name))
            self.current = None

    def close(self):
        self.finish_part()


def verify_bundle(bundle):
    info = json.loads((bundle/'bundle-info.json').read_text())
    if (not re.fullmatch(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)',
                         info.get('enterprise_version', ''))
            or info.get('platform') != f'linux-{platform.machine()}'):
        raise ValueError('部署包版本号或平台不符合要求')
    if info.get('source_checkout_commit') != package.clean_source_revision():
        raise ValueError('部署包与当前干净源码提交不一致')
    if any(path.is_symlink() for path in bundle.rglob('*')):
        raise ValueError('部署包不能包含符号链接')
    cli = bundle/'src-tauri/bin/sag'
    if package.release_identity(cli) != info.get('cli_build') or package.digest(cli) != info.get('cli_sha256'):
        raise ValueError('部署包 CLI 身份或校验值不匹配')
    component = bundle/'enterprise-components/docling'
    subprocess.run([sys.executable, str(ROOT/'scripts/package-docling-component.py'), '--verify', str(component)],
                   stdout=subprocess.DEVNULL, check=True)
    if package.digest(component/'manifest.json') != info.get('docling_manifest_sha256'):
        raise ValueError('Docling 组件与部署包记录不一致')
    component_info = json.loads((component/'manifest.json').read_text())
    if (component_info.get('platform') != info['platform']
            or component_info.get('component_version') != info.get('docling_version')):
        raise ValueError('Docling 组件平台或版本与部署包记录不一致')
    actual = {
        path.relative_to(bundle).as_posix(): package.digest(path)
        for path in sorted(bundle.rglob('*'))
        if path.is_file() and not path.is_relative_to(component) and path != bundle/'bundle-info.json'
    }
    if actual != info.get('other_files_sha256'):
        raise ValueError('部署包文件不完整或已更改')
    return info


def archive(bundle, output, chunk_size):
    if output.exists() or output.is_symlink():
        raise ValueError('输出目录已存在，未覆盖')
    if not (1 <= chunk_size < 2 * 1024**3):
        raise ValueError('每个分卷必须小于 2 GiB')
    if output.resolve().is_relative_to(bundle.resolve()):
        raise ValueError('输出目录不能位于部署包内')
    info = verify_bundle(bundle)
    name = f"super-sag-enterprise-v{info['enterprise_version']}-{info['platform']}"
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.enterprise-release-', dir=output.parent) as temp:
        staging = Path(temp)/'assets'
        staging.mkdir()
        writer = SplitWriter(staging, name + '.tar.gz', chunk_size)
        try:
            with tarfile.open(fileobj=writer, mode='w|gz', compresslevel=6) as tar:
                tar.add(bundle, arcname=name, recursive=True)
        finally:
            writer.close()
        metadata = staging/(name + '.bundle-info.json')
        shutil.copy2(bundle/'bundle-info.json', metadata)
        checksums = name + '.SHA256SUMS'
        entries = writer.parts + [(package.digest(metadata), metadata.name)]
        (staging/checksums).write_text(''.join(f'{digest}  {part}\n' for digest, part in entries))
        (staging/(name + '.README.txt')).write_text(
            '请在空目录中下载本版本、同一架构的全部分卷、bundle-info 和校验文件，然后执行：\n'
            'Download all parts, bundle-info and checksums for this version and architecture into an empty directory.\n'
            f'  sha256sum -c {checksums} && cat {name}.tar.gz.part-* | tar -xz\n'
            f'  cd {name}\n'
            '  ./app.sh init --login admin --tenant 组织知识库\n'
            '  ./app.sh start\n', encoding='utf-8')
        if output.exists() or output.is_symlink():
            raise ValueError('输出目录已存在，未覆盖')
        staging.rename(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bundle', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--chunk-size', type=int, default=1900 * 1024**2,
                        help='maximum bytes per part, strictly less than 2 GiB')
    args = parser.parse_args()
    try:
        archive(args.bundle.resolve(), args.output.absolute(), args.chunk_size)
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        print(f'企业发布分卷生成失败：{error}', file=sys.stderr)
        return 1
    print(f'企业发布分卷已生成：{args.output}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
