"""核对部分发布时的平台齐全判断，避免半套附件被当成完整版本。"""

import contextlib
import hashlib
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import collect_release_files
import publish_release
from wait_checks import passed_platforms
from release_assets import (
    PLATFORMS,
    check_job_name,
    expected_names,
    installer_names,
    is_complete,
    missing_platforms,
    platform_files,
    present_platforms,
)


class CombinedMacChecksTest(unittest.TestCase):
    """打包任务内测试必须通过，不能用独立检查替代本次 ARM64 验证。"""

    def setUp(self):
        self.other_ids = [p["id"] for p in PLATFORMS if p["id"] != "macos-arm64"]
        self.jobs = [{"name": check_job_name(item), "conclusion": "success"} for item in self.other_ids]
        self.step = {"name": "Test macOS ARM64 before packaging", "conclusion": "success"}
        self.mac = {
            "name": "Package · macos-arm64", "head_sha": "current",
            "conclusion": "success", "steps": [self.step],
        }

    def test_release_can_pass_all_six_or_mac_only(self):
        self.assertCountEqual(
            passed_platforms(self.jobs, [self.mac], "current"),
            [*self.other_ids, "macos-arm64"],
        )
        self.assertEqual(passed_platforms([], [self.mac], "current"), ["macos-arm64"])

    def test_missing_stale_failed_or_skipped_mac_does_not_block_others(self):
        self.jobs.append({"name": check_job_name("macos-arm64"), "conclusion": "success"})
        for condition in [
            [], [dict(self.mac, head_sha="old")], [dict(self.mac, conclusion="cancelled")],
            [dict(self.mac, conclusion="failure")], [dict(self.mac, steps=[])],
            [dict(self.mac, steps=[dict(self.step, conclusion="skipped")])],
            [dict(self.mac, steps=[dict(self.step, conclusion="failure")])],
        ]:
            with self.subTest(condition=condition):
                self.assertEqual(passed_platforms(self.jobs, condition, "current"), self.other_ids)


class RefillTest(unittest.TestCase):
    """模拟先发布五端，再只补发 macOS ARM64 的实际目录结构。"""

    def setUp(self):
        self.version = "0.0.3-rc.4"
        self.tag = "v" + self.version
        self.enterContext(contextlib.chdir(self.enterContext(tempfile.TemporaryDirectory())))
        self.enterContext(patch.dict(os.environ, TAG=self.tag, GH_REPO="test/repo",
                                     PASSED_PLATFORMS="macos-arm64"))
        os.environ.pop("GH_TOKEN", None)
        Path("published").mkdir()
        Path("artifacts").mkdir()
        self.mac = platform_files(self.version, "macos-arm64")
        for name in installer_names(self.version):
            folder = "artifacts" if name in self.mac else "published"
            (Path(folder) / name).write_bytes(name.encode())

    def test_refill_without_credentials_keeps_all_published_files(self):
        Path("published/latest.json").write_text("obsolete")
        Path("published/SHA256SUMS.txt").write_text("obsolete")
        collect_release_files.main()
        self.assertCountEqual([p.name for p in Path("out").iterdir()], installer_names(self.version))
        for path in Path("out").iterdir():
            self.assertEqual(path.read_bytes(), path.name.encode())

    def test_refill_rejects_missing_or_changed_published_file_before_upload(self):
        collect_release_files.main()
        name = platform_files(self.version, "windows-x64")[0]
        digest = hashlib.sha256(name.encode()).hexdigest()
        asset = {"name": name, "digest": "sha256:" + digest}
        with contextlib.chdir("out"), patch.object(publish_release, "run") as api:
            api.return_value.stdout = json.dumps({"assets": [asset]})
            verify = publish_release.verified_release_assets
            self.assertEqual(verify(self.tag, self.version, [name]), {name})
            with self.assertRaisesRegex(SystemExit, "omit"):
                verify(self.tag, self.version, self.mac)
            Path(name).write_bytes(b"changed")
            with self.assertRaisesRegex(SystemExit, "differs"):
                verify(self.tag, self.version, [name])


class ReleaseAssetsTest(unittest.TestCase):
    def test_complete_release_requires_every_platform_and_metadata(self):
        version = "0.0.3-rc.1"
        names = expected_names(version)
        self.assertTrue(is_complete(version, names))
        self.assertEqual(missing_platforms(version, names), [])

    def test_missing_macos_arm64_keeps_other_platforms(self):
        version = "0.0.3-rc.1"
        names = [
            name
            for name in expected_names(version)
            if "macos-arm64" not in name
        ]
        self.assertFalse(is_complete(version, names))
        self.assertEqual(missing_platforms(version, names), ["macos-arm64"])
        self.assertIn("windows-x64", present_platforms(version, names))
        self.assertNotIn("macos-arm64", present_platforms(version, names))

    def test_windows_platform_needs_installer_and_portable_zip(self):
        version = "0.0.3-rc.1"
        names = platform_files(version, "windows-x64")[:1]
        self.assertEqual(present_platforms(version, names), [])
        self.assertIn("windows-x64", missing_platforms(version, names))


if __name__ == "__main__":
    unittest.main()
