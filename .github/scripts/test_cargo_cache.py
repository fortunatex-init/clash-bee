"""核对跨版本缓存复用与 master 预热条件。"""

import unittest
from unittest.mock import patch

from cargo_cache import dependencies_changed, dependency_key


class CargoCacheTest(unittest.TestCase):
    """用最小的工作区覆盖应用版本、外部依赖和特性变化。"""

    def setUp(self):
        """模拟应用、Windows 服务和一个注册表依赖。"""
        self.files = {
            "src-tauri/Cargo.lock": """
                [[package]]
                name = "clash-bee"
                version = "1.0.0-rc.1"
                dependencies = ["example"]
                [[package]]
                name = "example"
                version = "1.2.3"
                source = "registry+test"
                checksum = "abc"
            """,
            "src-tauri/Cargo.toml": """
                [package]
                name = "clash-bee"
                version = "1.0.0-rc.1"
                [dependencies]
                example = { version = "1", features = ["a"] }
            """,
            "src-tauri/service/Cargo.toml": '[package]\nname = "service"\nversion = "1.0.0"',
        }
        self.key = dependency_key(self.files.__getitem__)

    def test_application_version_only(self):
        """发布只改版本号时不会触发矩阵，缓存键也不随换行符变化。"""
        current = dependency_key(
            lambda path: self.files[path].replace("1.0.0-rc.1", "1.0.0").replace("\n", "\r\n")
        )
        self.assertEqual(self.key, current)
        with patch("cargo_cache.subprocess.check_output",
                   side_effect=lambda args: self.files[args[-1].split(":", 1)[1]].encode()):
            self.assertFalse(dependencies_changed("before", current))

    def test_dependency_changes(self):
        """依赖升级、校验值变化和不改变锁文件的特性变更都要更新缓存。"""
        for old, new in (("1.2.3", "1.2.4"), ("abc", "def"), ('["a"]', '["b"]')):
            with self.subTest(change=old):
                current = dependency_key(lambda path: self.files[path].replace(old, new))
                self.assertNotEqual(self.key, current)
