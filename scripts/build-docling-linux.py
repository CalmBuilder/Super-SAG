#!/usr/bin/env python3
"""Build one verified, offline Docling document component on its target Linux architecture."""
import argparse
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
PYTHON_VERSION = '3.12.13'


def build(output):
    arch = platform.machine()
    if platform.system() != 'Linux' or arch not in ('x86_64', 'aarch64'):
        raise ValueError('请在目标架构的 Linux 上构建文档组件')
    if output.exists() or output.is_symlink():
        raise ValueError('输出目录已存在，未覆盖')
    uv = shutil.which('uv')
    if not uv:
        raise ValueError('缺少 uv，请先安装 uv')
    lock = ROOT/f'scripts/docling/requirements-documents-linux-{arch}.txt'
    if not lock.is_file():
        raise ValueError('缺少对应架构的依赖锁文件')
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.docling-linux-build-', dir=output.parent) as directory:
        stage = Path(directory)
        runtime_home = stage/'python-install'
        runtime = runtime_home/f'cpython-{PYTHON_VERSION}-linux-{arch}-gnu'
        interpreter = runtime/'bin/python3.12'
        packages, models = stage/'site-packages', stage/'models'
        env = dict(os.environ, UV_PYTHON_INSTALL_DIR=str(runtime_home), UV_CACHE_DIR=str(stage/'uv-cache'))
        subprocess.run([uv, 'python', 'install', PYTHON_VERSION, '--no-bin', '--no-registry', '--no-config'],
                       env=env, check=True)
        subprocess.run([uv, 'pip', 'install', '--python', str(interpreter), '--managed-python',
                        '--no-python-downloads', '--target', str(packages), '--link-mode', 'copy',
                        '--no-config', '--no-build', '--require-hashes', '--index',
                        'https://download.pytorch.org/whl/cpu', '--index-strategy', 'unsafe-best-match',
                        '--requirements', str(lock)], env=env, check=True)
        env.update(PYTHONPATH=str(packages), PYTHONDONTWRITEBYTECODE='1', HF_HOME=str(stage/'huggingface'))
        model_command = [str(interpreter), '-m', 'docling.cli.tools', 'models', 'download', 'layout',
                         'tableformer', 'rapidocr', '--rapidocr-backend-lang', 'onnxruntime:ch',
                         '--output-dir', str(models)]
        for attempt in range(3):
            try:
                subprocess.run(model_command, env=env, check=True)
                break
            except subprocess.CalledProcessError:
                if attempt == 2:
                    raise
                delay = 60 * (attempt + 1)
                print(f'模型下载中断，{delay} 秒后复用已下载内容重试。', file=sys.stderr, flush=True)
                time.sleep(delay)
        assembled = stage/'component'
        subprocess.run([sys.executable, str(ROOT/'scripts/package-docling-component.py'),
                        '--python-runtime', str(runtime), '--site-packages', str(packages),
                        '--models', str(models), '--requirements-lock', str(lock),
                        '--platform', f'linux-{arch}', '--output', str(assembled)], check=True)
        if output.exists() or output.is_symlink():
            raise ValueError('输出目录已存在，未覆盖')
        assembled.rename(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True, help='尚不存在的文档组件输出目录')
    args = parser.parse_args()
    try:
        build(args.output.absolute())
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f'Linux 文档组件构建失败：{error}', file=sys.stderr)
        return 1
    print(f'Linux 文档组件已生成：{args.output}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
