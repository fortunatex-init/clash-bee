"""在 Ubuntu 准备任务中统一计算六端的 Rust 依赖缓存键。"""

import hashlib
import json
import os
import subprocess
import tomllib
from pathlib import Path


def dependency_key(read):
    """忽略工作区自身的版本，保留外部包校验值、依赖关系、目标和特性配置。"""
    lock = tomllib.loads(read("src-tauri/Cargo.lock"))
    for package in lock["package"]:
        if "source" not in package:
            package.pop("version", None)
    manifests = []
    for path in ("src-tauri/Cargo.toml", "src-tauri/service/Cargo.toml"):
        manifest = tomllib.loads(read(path))
        # 服务协议、描述等应用元数据不影响第三方依赖的编译。
        package = manifest.pop("package")
        manifest["edition"] = package.get("edition")
        manifests.append(manifest)
    content = json.dumps([lock, *manifests], sort_keys=True).encode()
    return hashlib.sha256(content).hexdigest()


def dependencies_changed(before, current):
    """与本次推送前的 master 比较，覆盖一次推送多个提交的情况。"""
    if not before.strip("0"):
        return True

    def previous(path):
        """读取推送前的文件，不切换工作区。"""
        return subprocess.check_output(["git", "show", f"{before}:{path}"]).decode()

    try:
        return dependency_key(previous) != current
    except subprocess.CalledProcessError:
        # 新增清单或改写历史时没有可比较的旧文件，按新依赖处理。
        return True


def main():
    """发布与检查直接使用当前键，预热入口额外判断是否需要启动矩阵。"""
    key = dependency_key(lambda path: Path(path).read_text(encoding="utf-8"))
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as file:
        file.write(f"key={key}\n")
        if "BEFORE_SHA" in os.environ:
            changed = dependencies_changed(os.environ["BEFORE_SHA"], key)
            file.write(f"changed={str(changed).lower()}\n")


if __name__ == "__main__":
    main()
