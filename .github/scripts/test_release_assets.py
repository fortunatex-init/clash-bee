"""核对部分发布时的平台齐全判断，避免半套附件被当成完整版本。"""

import unittest

from release_assets import (
    expected_names,
    is_complete,
    missing_platforms,
    platform_files,
    present_platforms,
)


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
