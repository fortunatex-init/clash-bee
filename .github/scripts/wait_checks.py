"""等待同一提交的 Desktop checks，并记录已经通过的平台。"""

import json
import os
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from release_assets import PLATFORMS, check_job_name


def gh_api(path):
    """只查询当前仓库的检查结果。"""
    return json.loads(subprocess.check_output(["gh", "api", path]))


def latest_checks_run(repo, sha):
    """发布承认同一提交最近一次 Desktop checks，标签推送和手动运行都可以。"""
    runs = json.loads(
        subprocess.check_output(
            [
                "gh",
                "run",
                "list",
                "--repo",
                repo,
                "--workflow",
                "desktop-checks.yml",
                "--commit",
                sha,
                "--limit",
                "1",
                "--json",
                "databaseId,status,conclusion",
            ]
        )
    )
    return runs[0] if runs else None


def passed_platforms(jobs):
    """按任务名收集已经成功的平台，失败或取消的平台留给补发。"""
    by_name = {job["name"]: job for job in jobs}
    passed = []
    for platform in PLATFORMS:
        job = by_name.get(check_job_name(platform["id"]))
        if job and job.get("conclusion") == "success":
            passed.append(platform["id"])
    return passed


def main():
    repo = os.environ["GH_REPO"]
    sha = os.environ["GITHUB_SHA"]
    timeout = int(os.environ.get("CHECK_TIMEOUT_SECONDS", "1800"))
    deadline = time.time() + timeout
    # 标签会同时启动检查和发布，发布任务需要等到检查运行出现。
    run = latest_checks_run(repo, sha)
    while run is None:
        if time.time() >= deadline:
            raise SystemExit("Desktop checks did not start for this commit")
        time.sleep(20)
        run = latest_checks_run(repo, sha)

    while True:
        detail = gh_api(f"repos/{repo}/actions/runs/{run['databaseId']}")
        if detail["status"] == "completed":
            break
        if time.time() >= deadline:
            break
        time.sleep(20)

    jobs = gh_api(f"repos/{repo}/actions/runs/{run['databaseId']}/jobs?filter=latest&per_page=100")["jobs"]
    passed = passed_platforms(jobs)
    if not passed:
        raise SystemExit("No desktop checks passed for this commit")
    output = os.environ["GITHUB_OUTPUT"]
    with open(output, "a", encoding="utf-8") as file:
        file.write("passed=" + ",".join(passed) + "\n")
        file.write("complete=" + ("true" if len(passed) == len(PLATFORMS) else "false") + "\n")
    print("Passed platforms:", ", ".join(passed))


if __name__ == "__main__":
    main()
