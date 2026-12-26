"""创建或部分更新 GitHub Release。已有安装包不覆盖，清单和校验文件可以重写。"""

import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from release_assets import (
    META_FILES,
    PLATFORMS,
    installer_names,
    is_complete,
    missing_platforms,
    present_platforms,
    version_of,
)


def run(args, check=True):
    """发布命令统一走 GitHub CLI，失败时把错误打到日志。"""
    result = subprocess.run(args, check=False, text=True, capture_output=True)
    if result.stdout:
        print(result.stdout, end="")
    if result.returncode != 0:
        if result.stderr:
            print(result.stderr, end="", file=sys.stderr)
        if check:
            raise SystemExit(result.returncode or 1)
    return result


def release_exists(tag):
    result = run(["gh", "release", "view", tag], check=False)
    return result.returncode == 0


def verified_release_assets(tag, version, files):
    """覆盖清单前，确认本地确实包含原有安装包，且内容与线上完全一致。"""
    repo = os.environ["GH_REPO"]
    data = json.loads(run(["gh", "api", f"repos/{repo}/releases/tags/{tag}"]).stdout)
    assets = {asset["name"]: asset for asset in data["assets"]}
    for name in installer_names(version):
        if name not in assets:
            continue
        if name not in files:
            raise SystemExit(f"Refusing to omit a published package: {name}")
        with Path(name).open("rb") as package:
            digest = hashlib.file_digest(package, "sha256").hexdigest()
        if assets[name]["digest"] != f"sha256:{digest}":
            raise SystemExit(f"Published package differs from the update manifest input: {name}")
    return set(assets)


def changelog_section(version):
    """只摘录本次版本说明。"""
    lines = Path("../CHANGELOG.md").read_text(encoding="utf-8").splitlines()
    collected = []
    found = False
    for line in lines:
        if line.startswith("## "):
            if found:
                break
            found = line.split()[1] == version
            continue
        if found:
            collected.append(line)
    text = "\n".join(collected).strip()
    return text


def download_table(tag, version, platforms):
    """下载表只列出已经上传的平台，避免指向还不存在的附件。"""
    url = f"https://github.com/{os.environ['GH_REPO']}/releases/download/{tag}"
    rows = [
        "| 系统 | 下载 | 说明 |",
        "| --- | --- | --- |",
    ]
    grouped = {}
    for platform in PLATFORMS:
        if platform["id"] not in platforms:
            continue
        if platform["id"].startswith("windows-"):
            grouped.setdefault("Windows 安装包", []).append(platform["id"])
            grouped.setdefault("Windows 便携 ZIP", []).append(platform["id"] + "-portable")
        elif platform["id"].startswith("macos-"):
            grouped.setdefault("macOS DMG", []).append(platform["id"])
        else:
            grouped.setdefault("Linux AppImage", []).append(platform["id"])

    order = ("Windows 安装包", "Windows 便携 ZIP", "macOS DMG", "Linux AppImage")
    notes = {
        "Windows 安装包": "使用 TUN 需授权安装系统服务。",
        "Windows 便携 ZIP": "解压到可写目录，退出后覆盖升级，保留 data 文件夹。使用 TUN 同样需要系统服务。",
        "macOS DMG": "未公证。",
        "Linux AppImage": "运行前请赋予执行权限。",
    }
    labels = {
        "windows-x64": "x64",
        "windows-arm64": "ARM64",
        "windows-x64-portable": "x64",
        "windows-arm64-portable": "ARM64",
        "macos-arm64": "Apple 芯片",
        "macos-x64": "Intel",
        "linux-x64": "x64",
        "linux-arm64": "ARM64",
    }
    files = {
        "windows-x64": f"Clash-Bee-{version}-windows-x64.exe",
        "windows-arm64": f"Clash-Bee-{version}-windows-arm64.exe",
        "windows-x64-portable": f"Clash-Bee-{version}-windows-x64-portable.zip",
        "windows-arm64-portable": f"Clash-Bee-{version}-windows-arm64-portable.zip",
        "macos-arm64": f"Clash-Bee-{version}-macos-arm64.dmg",
        "macos-x64": f"Clash-Bee-{version}-macos-x64.dmg",
        "linux-x64": f"Clash-Bee-{version}-linux-x64.AppImage",
        "linux-arm64": f"Clash-Bee-{version}-linux-arm64.AppImage",
    }
    for title in order:
        keys = grouped.get(title)
        if not keys:
            continue
        links = " · ".join(f"[{labels[key]}]({url}/{files[key]})" for key in keys)
        rows.append(f"| {title} | {links} | {notes[title]} |")
    return "\n".join(rows)


def write_notes(tag, version, platforms):
    """部分发布时写明还缺哪些平台，补齐后恢复完整说明。"""
    repo = os.environ["GH_REPO"]
    source = f"https://github.com/{repo}/blob/{tag}"
    url = f"https://github.com/{repo}/releases/download/{tag}"
    parts = []
    if "-rc." in version:
        parts.append("预发行版，供测试使用。")
    missing = [platform["id"] for platform in PLATFORMS if platform["id"] not in platforms]
    if missing:
        parts.append("当前为部分发布，缺失平台会在构建成功后自动补进本页。")
        parts.append("尚未发布：" + "、".join(missing) + "。")
    parts.append("")
    parts.append("## 下载")
    parts.append("")
    parts.append(download_table(tag, version, platforms))
    parts.append("")
    parts.append(
        f"请自备订阅或 YAML 配置。[SHA-256 校验值]({url}/SHA256SUMS.txt) · [更新日志]({source}/CHANGELOG.md) · [第三方许可]({source}/THIRD_PARTY_NOTICES.md)"
    )
    parts.append("")
    parts.append("## 许可与对应源码")
    parts.append("")
    parts.append(f"Clash Bee 自有代码按 [GNU GPL 第 3 版]({source}/LICENSE) 发布。本版本对应源码见 [Git 标签 {tag}](https://github.com/{repo}/tree/{tag})。")
    parts.append("安装包内含 Mihomo 正式版内核。当前构建使用的内核版本、源码归档和路由数据来源见 [SOURCE.txt]({0})。".format(f"{source}/SOURCE.txt"))
    parts.append("接收本页安装包即可按上述地址免费取得对应源码。第三方组件的许可原文见 [THIRD_PARTY_NOTICES.md]({0})。".format(f"{source}/THIRD_PARTY_NOTICES.md"))
    changes = changelog_section(version)
    if changes:
        parts.append("")
        parts.append("## 本次更新")
        parts.append("")
        parts.append(changes)
    Path("notes.md").write_text("\n".join(parts) + "\n", encoding="utf-8")


def write_sums(version, platforms):
    """校验文件只覆盖本次实际发布的附件。"""
    names = ["latest.json"]
    for platform in PLATFORMS:
        if platform["id"] in platforms:
            names.extend(f"Clash-Bee-{version}-{suffix}" for suffix in platform["files"])
    lines = []
    for name in names:
        digest = hashlib.sha256(Path(name).read_bytes()).hexdigest()
        lines.append(f"{digest}  {name}")
    Path("SHA256SUMS.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
    return [*names, "SHA256SUMS.txt"]


def ensure_tag(tag):
    """已有标签必须指向本次提交。手动发布可在发布时创建标签。"""
    repo = os.environ["GH_REPO"]
    sha = os.environ["GITHUB_SHA"]
    refs = run(["gh", "api", f"repos/{repo}/git/matching-refs/tags/{tag}", "--jq", ".[].ref"], check=False)
    existing = [line for line in refs.stdout.splitlines() if line]
    if f"refs/tags/{tag}" in existing:
        current = run(["gh", "api", f"repos/{repo}/commits/{tag}", "--jq", ".sha"]).stdout.strip()
        if current != sha:
            raise SystemExit("Existing tag does not point to this commit")
        return ["--verify-tag"]
    if os.environ.get("GITHUB_EVENT_NAME") != "workflow_dispatch" or os.environ.get("GITHUB_REF") != "refs/heads/master":
        raise SystemExit("Only master workflow_dispatch can create a missing tag")
    master = run(["gh", "api", f"repos/{repo}/branches/master", "--jq", ".commit.sha"]).stdout.strip()
    if master != sha:
        raise SystemExit("Master moved before the tag was created")
    return ["--target", sha]


def main():
    tag = os.environ["TAG"]
    version = version_of(tag)
    names = [path.name for path in Path(".").iterdir() if path.is_file()]
    platforms = present_platforms(version, names)
    if not platforms:
        raise SystemExit("No complete platform packages are ready to publish")
    if "latest.json" not in names:
        raise SystemExit("Missing latest.json")

    write_notes(tag, version, platforms)
    files = write_sums(version, platforms)
    complete = is_complete(version, files)
    prerelease = "-rc." in version

    if release_exists(tag):
        current = verified_release_assets(tag, version, files)
        uploads = []
        for name in files:
            if name in META_FILES or name not in current:
                uploads.append(name)
        if uploads:
            args = ["gh", "release", "upload", tag, *uploads]
            if any(name in current for name in uploads):
                args.append("--clobber")
            run(args)
        run(["gh", "release", "edit", tag, "--notes-file", "notes.md"])
    else:
        flags = ensure_tag(tag)
        args = ["gh", "release", "create", tag, *flags, *files, "--title", f"Clash Bee {tag}", "--notes-file", "notes.md"]
        if prerelease or not complete:
            args.extend(["--prerelease"] if prerelease else [])
            args.extend(["--latest=false"])
        run(args)

    if complete and not prerelease:
        run(["gh", "release", "edit", tag, "--latest"])
    print("Published", "complete" if complete else "partial", "release", tag)
    print("Missing platforms:", ", ".join(missing_platforms(version, files)) or "none")


if __name__ == "__main__":
    main()
