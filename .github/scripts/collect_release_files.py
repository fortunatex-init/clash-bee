"""汇总本次可发布的附件。已发出的安装包保持原文件，只补缺失平台。"""

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from release_assets import META_FILES, missing_platforms, platform_files, present_platforms, version_of


def release_asset_names(tag):
    """没有 Release 时按首次发布处理。"""
    try:
        data = json.loads(subprocess.check_output(["gh", "release", "view", tag, "--json", "assets"]))
    except subprocess.CalledProcessError:
        return []
    return [asset["name"] for asset in data.get("assets", [])]


def copy_files(source, destination, names):
    """只复制清单中的普通文件。"""
    destination.mkdir(parents=True, exist_ok=True)
    for name in names:
        path = source / name
        if path.is_file():
            shutil.copy2(path, destination / name)


def main():
    tag = os.environ["TAG"]
    version = version_of(tag)
    passed = [item for item in os.environ.get("PASSED_PLATFORMS", "").split(",") if item]
    out = Path("out")
    artifacts = Path("artifacts")
    published = Path("published")
    if out.exists():
        shutil.rmtree(out)
    out.mkdir()

    existing = release_asset_names(tag)
    if published.exists() and existing:
        # 已发布安装包不替换，避免补发时改掉用户已经下载的文件。
        copy_files(published, out, [name for name in existing if name not in META_FILES])

    for platform_id in passed:
        names = platform_files(version, platform_id)
        if all((out / name).is_file() for name in names):
            continue
        if artifacts.exists() and all((artifacts / name).is_file() for name in names):
            copy_files(artifacts, out, names)

    ready = present_platforms(version, [path.name for path in out.iterdir() if path.is_file()])
    if not ready:
        raise SystemExit("No complete platform packages are ready to publish")
    print("Ready platforms:", ", ".join(ready))
    print("Missing platforms:", ", ".join(missing_platforms(version, [path.name for path in out.iterdir()])) or "none")


if __name__ == "__main__":
    main()
