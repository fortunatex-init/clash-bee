"""核验 GitHub 上的安装包，正式版完整发布后才清理同版本候选版。"""

import hashlib
import json
import os
import re
import subprocess
from pathlib import Path


def api(path, *args):
    """复用当前工作流的 GitHub CLI 身份，仅查询目标仓库。"""
    endpoint = f"repos/{os.environ['GH_REPO']}/{path}"
    return json.loads(subprocess.check_output(["gh", "api", endpoint, *args]))


def verify(tag):
    """标签、发布渠道、源码提交和全部文件的摘要必须全部与构建结果一致。"""
    release = api(f"releases/tags/{tag}")
    if (release["draft"] or release["tag_name"] != tag
            or release["prerelease"] != ("-rc." in tag)
            or api(f"commits/{tag}")["sha"] != os.environ["GITHUB_SHA"]):
        raise SystemExit("Published version or revision does not match the build")

    assets = {asset["name"]: asset for asset in release["assets"]}
    names = [f"Clash-Bee-{tag[1:]}-{suffix}" for cpu in ("x64", "arm64") for suffix in (
        f"windows-{cpu}.exe", f"windows-{cpu}-portable.zip", f"macos-{cpu}.dmg",
        f"linux-{cpu}.AppImage", f"macos-{cpu}.app.tar.gz"
    )]
    for name in [*names, "latest.json", "SHA256SUMS.txt"]:
        asset = assets[name]
        with Path(name).open("rb") as file:
            digest = hashlib.file_digest(file, "sha256").hexdigest()
        if asset["state"] != "uploaded" or asset["digest"] != f"sha256:{digest}":
            raise SystemExit(f"Unverified release asset: {name}")
    print(f"Verified all release files for {tag}")


def retire_candidates(tag):
    """只清理已发布且明确标记为预发行的同版本 rc.N，保留草稿和其他版本。"""
    if not re.fullmatch(r"v[0-9]+[.][0-9]+[.][0-9]+", tag):
        return
    pattern = re.compile(re.escape(tag) + r"-rc[.][1-9][0-9]*")
    # 先读取所有页再删除，避免分页内容移动导致漏删。
    pages = api("releases?per_page=100", "--paginate", "--slurp")
    for page in pages:
        for release in page:
            name = release["tag_name"]
            if not pattern.fullmatch(name) or release["draft"] or not release["prerelease"]:
                continue
            # 重新核对发布身份，保留清理期间被手动转正或替换的版本。
            current = api(f"releases/tags/{name}")
            if current["id"] != release["id"] or current["draft"] or not current["prerelease"]:
                continue
            subprocess.run(["gh", "release", "delete", name, "--cleanup-tag", "--yes"], check=True)


if __name__ == "__main__":
    tag = os.environ["TAG"]
    verify(tag)
    retire_candidates(tag)
