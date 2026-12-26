"""准备发布标签。已有完整版本不能覆盖；未完成的版本允许补发。"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from release_assets import build_matrix, is_complete


def main():
    """一次查询确定发布目标，只有元数据缺失时直接进入汇总和签名。"""
    version = json.loads(Path("package.json").read_text(encoding="utf-8"))["version"]
    number = r"(?:0|[1-9][0-9]*)"
    if not re.fullmatch(rf"{number}\.{number}\.{number}(?:-rc\.[1-9][0-9]*)?", version):
        raise SystemExit("Expected X.Y.Z or X.Y.Z-rc.N")
    try:
        import tomllib
    except ImportError:
        import tomli as tomllib
    cargo = tomllib.loads(Path("src-tauri/Cargo.toml").read_text(encoding="utf-8"))
    if cargo["package"]["version"] != version:
        raise SystemExit("package.json and Cargo.toml versions differ")

    tag = "v" + version
    if os.environ.get("GITHUB_REF_TYPE") == "tag" and os.environ.get("GITHUB_REF_NAME") != tag:
        raise SystemExit(f"Version mismatch. Source expects {tag}")

    repo = os.environ["GITHUB_REPOSITORY"]
    sha = os.environ["GITHUB_SHA"]
    view = subprocess.run(
        ["gh", "release", "view", tag, "--repo", repo, "--json", "assets"],
        text=True,
        capture_output=True,
    )
    assets = []
    # 只有明确未找到 Release 才是首次发布。查询失败时不要误申请六台 runner。
    if view.returncode != 0 and "release not found" not in view.stderr.lower():
        raise SystemExit(view.stderr.strip() or "Cannot query existing release")
    if view.returncode == 0:
        assets = [asset["name"] for asset in json.loads(view.stdout).get("assets", [])]
        current = subprocess.check_output(
            ["gh", "api", f"repos/{repo}/commits/{tag}", "--jq", ".sha"],
            text=True,
        ).strip()
        if current != sha:
            raise SystemExit("Existing release does not point to this commit")
        if is_complete(version, assets):
            raise SystemExit(f"Release {tag} already exists")
        print(f"Refilling incomplete release {tag}")
    status = subprocess.check_output(
        ["gh", "api", f"repos/{repo}/compare/{sha}...master", "--jq", ".status"],
        text=True,
    ).strip()
    if status not in {"identical", "ahead"}:
        raise SystemExit("Release commit is not on master")
    matrix = build_matrix(version, assets)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as file:
        file.write(f"tag={tag}\n")
        file.write(f"matrix={json.dumps(matrix)}\n")
    print("Platforms to build:", ", ".join(item["platform"] for item in matrix) or "metadata only")


if __name__ == "__main__":
    main()
