"""补发时跳过已经完整发布的平台，避免替换已上传的安装包。"""

import json
import os
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from release_assets import platform_files, version_of


def main():
    tag = os.environ["TAG"]
    platform = os.environ["PLATFORM"]
    version = version_of(tag)
    result = subprocess.run(
        ["gh", "release", "view", tag, "--json", "assets"],
        text=True,
        capture_output=True,
    )
    published = set()
    if result.returncode == 0:
        published = {asset["name"] for asset in json.loads(result.stdout).get("assets", [])}
    skip = all(name in published for name in platform_files(version, platform))
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as file:
        file.write("skip=" + ("true" if skip else "false") + "\n")
    print("Skip published platform" if skip else "Build platform", platform)


if __name__ == "__main__":
    main()
