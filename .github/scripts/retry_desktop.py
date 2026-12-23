"""检查或发布失败后自动再试。只重跑未完成的任务，完整发布不再触发。"""

import base64
import json
import os
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from release_assets import MAX_CHECK_ATTEMPTS, MAX_RELEASE_RUNS, is_complete


def gh(args, check=True):
    """重试脚本只操作当前仓库，失败时把错误打到日志。"""
    result = subprocess.run(["gh", *args], check=False, text=True, capture_output=True)
    if result.stdout:
        print(result.stdout, end="")
    if result.returncode != 0:
        if result.stderr:
            print(result.stderr, end="", file=sys.stderr)
        if check:
            raise SystemExit(result.returncode or 1)
    return result


def run_json(args):
    return json.loads(gh(args).stdout)


def jobs_of(repo, run_id):
    return run_json(["api", f"repos/{repo}/actions/runs/{run_id}/jobs?filter=latest&per_page=100"])["jobs"]


def rerun_unfinished(repo, run_id):
    """失败和取消的任务分别重跑。单任务重跑失败时，整次运行再试一次。"""
    failed = False
    reran = False
    for job in jobs_of(repo, run_id):
        if job.get("conclusion") not in {"cancelled", "failure", "timed_out"}:
            continue
        result = gh(
            ["api", "-X", "POST", f"repos/{repo}/actions/jobs/{job['id']}/rerun"],
            check=False,
        )
        if result.returncode == 0:
            reran = True
        else:
            failed = True
    if failed or not reran:
        gh(["run", "rerun", str(run_id), "--repo", repo])
    return True


def retry_checks(repo, run_id, attempt, conclusion):
    """整次运行被手动或并发取消时不重试。缺机器导致的取消会再跑未完成任务。"""
    if attempt >= MAX_CHECK_ATTEMPTS:
        return
    jobs = jobs_of(repo, run_id)
    succeeded = [job for job in jobs if job.get("conclusion") == "success"]
    unfinished = [
        job
        for job in jobs
        if job.get("conclusion") in {"cancelled", "failure", "timed_out"}
    ]
    if not unfinished:
        return
    if conclusion == "cancelled" and not succeeded:
        return
    rerun_unfinished(repo, run_id)
    print(f"Reran unfinished Desktop checks jobs in {run_id}")


def release_runs(repo, sha):
    return run_json(
        [
            "run",
            "list",
            "--repo",
            repo,
            "--workflow",
            "release.yml",
            "--commit",
            sha,
            "--limit",
            "20",
            "--json",
            "databaseId,status,conclusion",
        ]
    )


def release_info(repo, tag):
    result = gh(["release", "view", tag, "--repo", repo, "--json", "assets,tagName"], check=False)
    if result.returncode != 0:
        return None
    return json.loads(result.stdout)


def package_version(repo, sha):
    data = run_json(["api", f"repos/{repo}/contents/package.json?ref={sha}"])
    content = json.loads(base64.b64decode(data["content"]))
    return content["version"]


def trigger_refill(repo, sha, tag):
    """补发固定到已有标签；标签还不存在时，只允许 master 仍指向同一提交。"""
    refs = gh(["api", f"repos/{repo}/git/matching-refs/tags/{tag}", "--jq", ".[].ref"], check=False)
    if f"refs/tags/{tag}" in refs.stdout.splitlines():
        current = gh(["api", f"repos/{repo}/commits/{tag}", "--jq", ".sha"]).stdout.strip()
        if current != sha:
            raise SystemExit("Existing tag does not point to this commit")
        gh(["workflow", "run", "release.yml", "--repo", repo, "--ref", tag])
        print(f"Dispatched Desktop release refill for {tag}")
        return
    master = gh(["api", f"repos/{repo}/branches/master", "--jq", ".commit.sha"]).stdout.strip()
    if master != sha:
        print("Skip refill because master moved")
        return
    gh(["workflow", "run", "release.yml", "--repo", repo, "--ref", "master"])
    print("Dispatched Desktop release refill from master")


def retry_release(repo, run_id, attempt, conclusion, sha):
    if conclusion == "cancelled":
        return
    version = package_version(repo, sha)
    tag = "v" + version
    info = release_info(repo, tag)
    names = [asset["name"] for asset in info["assets"]] if info else []
    if info and is_complete(version, names):
        print(f"{tag} is already complete")
        return
    runs = release_runs(repo, sha)
    if any(item["status"] != "completed" for item in runs):
        print("Skip retry because another Desktop release run is active")
        return
    if len(runs) >= MAX_RELEASE_RUNS:
        print("Skip retry because Desktop release already ran enough times for this commit")
        return
    # 发布页已经创建时，重跑失败任务不一定会再次进入 publish，改为按标签补发。
    if info:
        trigger_refill(repo, sha, tag)
        return
    if conclusion != "success" and attempt < MAX_RELEASE_RUNS:
        rerun_unfinished(repo, run_id)
        print(f"Reran unfinished Desktop release jobs in {run_id}")
        return
    trigger_refill(repo, sha, tag)


def refill_after_checks(repo, sha, conclusion):
    """检查补齐后，如果对应版本还缺附件，再启动一次补发。"""
    if conclusion != "success":
        return
    version = package_version(repo, sha)
    tag = "v" + version
    info = release_info(repo, tag)
    if not info:
        return
    names = [asset["name"] for asset in info["assets"]]
    if is_complete(version, names):
        return
    runs = release_runs(repo, sha)
    if any(item["status"] != "completed" for item in runs) or len(runs) >= MAX_RELEASE_RUNS:
        return
    trigger_refill(repo, sha, tag)


def main():
    repo = os.environ["GH_REPO"]
    event = json.loads(open(os.environ["GITHUB_EVENT_PATH"], encoding="utf-8").read())
    run = event["workflow_run"]
    name = run["name"]
    if name == "Desktop checks":
        retry_checks(repo, run["id"], run["run_attempt"], run["conclusion"])
        refill_after_checks(repo, run["head_sha"], run["conclusion"])
    elif name == "Desktop release":
        retry_release(repo, run["id"], run["run_attempt"], run["conclusion"], run["head_sha"])


if __name__ == "__main__":
    main()
