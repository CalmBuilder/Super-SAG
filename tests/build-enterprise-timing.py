#!/usr/bin/env python3
"""Build a disposable A3 diagnostic from the exact Git commit named in a Linux candidate."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
PATCH = Path(__file__).with_name("enterprise-a3-timing.patch").resolve()
PROBE_FILES = {
    "core/src/enterprise/control.rs", "core/src/enterprise/mod.rs",
    "core/src/enterprise/a3_probe.rs", "core/src/http_api/enterprise/program.rs",
}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def build(candidate, source_bundle, output):
    manifest = candidate / "bundle-info.json"
    info = json.loads(manifest.read_text())
    revision = info["source_checkout_commit"]
    if not re.fullmatch("[0-9a-f]{40}", revision) or info["cli_build"]["channel"] != "release":
        raise ValueError("需要正式构建的候选清单和完整源码提交号")
    if digest(candidate / "src-tauri/bin/sag") != info["cli_sha256"]:
        raise ValueError("候选程序与清单不符")
    if output.is_relative_to(candidate) or output.is_relative_to(ROOT):
        raise ValueError("诊断输出目录必须位于候选和开发工作树之外")
    output.parent.mkdir(parents=True, exist_ok=True)
    if output.exists():
        raise FileExistsError(output)
    with tempfile.TemporaryDirectory(prefix="sag-timing-") as work:
        src = Path(work) / "src"
        env = {k: v for k, v in os.environ.items() if not k.startswith(("SAG_", "GIT_"))}
        env.update(CARGO_TARGET_DIR=str(Path(work) / "target"), CARGO_INCREMENTAL="0",
                   CARGO_PROFILE_DEV_DEBUG="0", CARGO_NET_OFFLINE="true")
        subprocess.run(["git", "clone", "-q", "--shared", "--no-checkout", ROOT, src],
                       env=env, check=True)

        def run(*args):
            subprocess.run(args, cwd=src, env=env, check=True)

        def read(*args):
            return subprocess.check_output(args, cwd=src, env=env, text=True).strip()

        if source_bundle:
            run("git", "fetch", "-q", source_bundle, "HEAD")
            if read("git", "rev-parse", "FETCH_HEAD") != revision:
                raise ValueError("离线源码包与候选提交不符")
        run("git", "checkout", "-q", "--detach", revision)
        tree = read("git", "rev-parse", "HEAD^{tree}")
        patch_hash = digest(PATCH)
        run("git", "apply", "--index", PATCH)
        changed = set(read("git", "diff", "--cached", "--name-only").splitlines())
        if changed != PROBE_FILES or digest(PATCH) != patch_hash:
            raise ValueError("计时补丁范围或内容发生变化")
        instrumented = read("git", "write-tree")
        run("npm", "ci", "--offline", "--ignore-scripts", "--no-audit", "--no-fund")
        run("npm", "run", "build:importer")
        run("node", "node_modules/vite/bin/vite.js", "build", "--outDir", "dist-web")
        env["SAG_WEB_DIST"] = str(src / "dist-web")
        run("cargo", "build", "--locked", "--offline", "--manifest-path", "cli/Cargo.toml")
        run("git", "diff", "--exit-code", "--quiet")
        if read("git", "write-tree") != instrumented or read("git", "ls-files", "-o", "--exclude-standard"):
            raise ValueError("构建中源码发生变化")
        cli = Path(env["CARGO_TARGET_DIR"]) / "debug/sag"
        identity = json.loads(read(cli, "--build-info"))
        if identity["channel"] != "development":
            raise ValueError("计时程序必须使用开发通道")
        record = dict(schema=1, purpose="A3 diagnostic only", source_commit=revision,
                      source_tree=tree, instrumented_tree=instrumented,
                      patch_sha256=patch_hash, changed_files=sorted(changed),
                      candidate_sha256=info["cli_sha256"], diagnostic_sha256=digest(cli),
                      diagnostic_build=identity, rustc=read("rustc", "-Vv"), node=read("node", "-v"),
                      npm=read("npm", "-v"), cargo=read("cargo", "-V"))
        output.mkdir(mode=0o700)
        shutil.copy2(cli, output / "sag-a3")
        if digest(output / "sag-a3") != record["diagnostic_sha256"]:
            raise ValueError("计时程序复制校验失败")
        (output / "timing-build.json").write_text(json.dumps(record, indent=2) + "\n")
        print(json.dumps(record))


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", type=Path, required=True, help="installed release bundle")
    parser.add_argument("--source-bundle", type=Path, help="Git bundle for an isolated acceptance commit")
    parser.add_argument("--output", type=Path, required=True, help="new directory outside the project")
    args = parser.parse_args()
    build(args.candidate.resolve(strict=True),
          args.source_bundle.resolve(strict=True) if args.source_bundle else None,
          args.output.resolve())
