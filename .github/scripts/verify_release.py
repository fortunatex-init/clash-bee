"""核验 GitHub 上的安装包。完整发布后才清理同版本候选版。"""

import hashlib
import json
import os
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from release_assets import expected_names, is_complete, version_of


def api(path, *args):
    """复用当前工作流的 GitHub CLI 身份，仅查询目标仓库。"""
    endpoint = f"repos/{os.environ['GH_REPO']}/{path}"
    return json.loads(subprocess.check_output(["gh", "api", endpoint, *args]))


def verify(tag):
    """标签、发布渠道、源码提交和已上传文件的摘要必须与构建结果一致。"""
    release = api(f"releases/tags/{tag}")
    version = version_of(tag)
    if (release["draft"] or release["tag_name"] != tag
            or release["prerelease"] != ("-rc." in tag)
            or api(f"commits/{tag}")["sha"] != os.environ["GITHUB_SHA"]):
        raise SystemExit("Published version or revision does not match the build")

    assets = {asset["name"]: asset for asset in release["assets"]}
    expected = set(expected_names(version))
    # 签名步骤会留下 .sig，发布页只核对应上传的安装包和元数据。
    local = [path.name for path in Path(".").iterdir() if path.is_file() and path.name in expected]
    if "latest.json" not in local or "SHA256SUMS.txt" not in local:
        raise SystemExit("Missing release metadata")
    for name in local:
        if name not in assets:
            raise SystemExit(f"Unverified release asset: {name}")
        asset = assets[name]
        with Path(name).open("rb") as file:
            digest = hashlib.file_digest(file, "sha256").hexdigest()
        if asset["state"] != "uploaded" or asset["digest"] != f"sha256:{digest}":
            raise SystemExit(f"Unverified release asset: {name}")

    remote_names = list(assets)
    complete = is_complete(version, remote_names)
    if complete:
        for name in expected_names(version):
            if name not in assets:
                raise SystemExit(f"Unverified release asset: {name}")
        print(f"Verified all release files for {tag}")
    else:
        print(f"Verified partial release files for {tag}")
    return complete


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
    if verify(tag):
        retire_candidates(tag)
