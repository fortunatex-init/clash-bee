"""汇总本次可发布的附件。已发出的安装包保持原文件，只补缺失平台。"""

import os
import shutil
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from release_assets import installer_names, missing_platforms, platform_files, present_platforms, version_of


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

    # 上一步已下载原附件。这里直接按当前版本的文件名收集，不再依赖第二次 GitHub 鉴权。
    copy_files(published, out, installer_names(version))

    for platform_id in passed:
        names = platform_files(version, platform_id)
        if all((out / name).is_file() for name in names):
            continue
        if artifacts.exists() and all((artifacts / name).is_file() for name in names):
            # 即使上次只上传了半套，也不能用本次构建替换已经发布的文件。
            copy_files(artifacts, out, [name for name in names if not (out / name).exists()])

    ready = present_platforms(version, [path.name for path in out.iterdir() if path.is_file()])
    if not ready:
        raise SystemExit("No complete platform packages are ready to publish")
    print("Ready platforms:", ", ".join(ready))
    print("Missing platforms:", ", ".join(missing_platforms(version, [path.name for path in out.iterdir()])) or "none")


if __name__ == "__main__":
    main()
