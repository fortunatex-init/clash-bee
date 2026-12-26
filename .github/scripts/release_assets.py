"""发布附件清单。检查、打包和补发都按同一组平台与文件名判断是否齐全。"""

from pathlib import Path

# 检查和打包使用同一台型，打包矩阵与补发判断共用平台和附件清单。
PLATFORMS = (
    {
        "id": "windows-x64",
        "check_os": "windows-2025",
        "bundle": "nsis",
        "files": ("windows-x64.exe", "windows-x64-portable.zip"),
        "updates": (
            ("windows-x86_64", "windows-x64.exe"),
            ("windows-x86_64-portable", "windows-x64-portable.zip"),
        ),
    },
    {
        "id": "windows-arm64",
        "check_os": "windows-11-arm",
        "bundle": "nsis",
        "files": ("windows-arm64.exe", "windows-arm64-portable.zip"),
        "updates": (
            ("windows-aarch64", "windows-arm64.exe"),
            ("windows-aarch64-portable", "windows-arm64-portable.zip"),
        ),
    },
    {
        "id": "macos-arm64",
        "check_os": "macos-15",
        "bundle": "dmg",
        "files": ("macos-arm64.dmg", "macos-arm64.app.tar.gz"),
        "updates": (("darwin-aarch64", "macos-arm64.app.tar.gz"),),
    },
    {
        "id": "macos-x64",
        "check_os": "macos-15-intel",
        "bundle": "dmg",
        "files": ("macos-x64.dmg", "macos-x64.app.tar.gz"),
        "updates": (("darwin-x86_64", "macos-x64.app.tar.gz"),),
    },
    {
        "id": "linux-x64",
        "check_os": "ubuntu-24.04",
        "bundle": "appimage",
        "files": ("linux-x64.AppImage",),
        "updates": (("linux-x86_64", "linux-x64.AppImage"),),
    },
    {
        "id": "linux-arm64",
        "check_os": "ubuntu-24.04-arm",
        "bundle": "appimage",
        "files": ("linux-arm64.AppImage",),
        "updates": (("linux-aarch64", "linux-arm64.AppImage"),),
    },
)

META_FILES = ("latest.json", "SHA256SUMS.txt")
MAX_RELEASE_RUNS = 5
MAX_CHECK_ATTEMPTS = 5


def version_of(tag):
    """标签带 v 前缀，附件名使用源码版本号。"""
    if not tag.startswith("v"):
        raise ValueError("Release tag must start with v")
    return tag[1:]


def asset_name(version, suffix):
    """安装包和更新包使用固定前缀，避免和校验文件混在一起。"""
    return f"Clash-Bee-{version}-{suffix}"


def platform_files(version, platform_id):
    """一个平台缺任意一个附件时，这一端视为尚未发布。"""
    platform = next(item for item in PLATFORMS if item["id"] == platform_id)
    return [asset_name(version, suffix) for suffix in platform["files"]]


def installer_names(version):
    """完整发布需要的全部安装包和更新包。"""
    names = []
    for platform in PLATFORMS:
        names.extend(asset_name(version, suffix) for suffix in platform["files"])
    return names


def expected_names(version):
    """完整发布还包含更新清单和校验文件。"""
    return [*installer_names(version), *META_FILES]


def present_platforms(version, names):
    """只把附件齐全的平台算作已发布，避免半套 Windows 包进入更新清单。"""
    available = set(names)
    return [
        platform["id"]
        for platform in PLATFORMS
        if all(name in available for name in platform_files(version, platform["id"]))
    ]


def missing_platforms(version, names):
    """补发只重打这些平台。"""
    published = set(present_platforms(version, names))
    return [platform["id"] for platform in PLATFORMS if platform["id"] not in published]


def build_matrix(version, names):
    """只为附件未齐的平台申请 runner。每组首个附件是 Tauri 原生安装包。"""
    missing = missing_platforms(version, names)
    return [
        {
            "os": platform["check_os"],
            "platform": platform["id"],
            "bundle": platform["bundle"],
            "ext": platform["files"][0].rsplit(".", 1)[1],
        }
        for platform in PLATFORMS
        if platform["id"] in missing
    ]


def is_complete(version, names):
    """12 个平台附件和两份元数据都在，才算完整发布。"""
    available = set(names)
    return all(name in available for name in expected_names(version))


def check_job_name(platform_id):
    """Desktop checks 的任务名由 runner 标签生成。"""
    platform = next(item for item in PLATFORMS if item["id"] == platform_id)
    return f"{platform['check_os']} · native debug"


def platform_by_check_os(check_os):
    """按检查任务的 runner 标签找回发布平台。"""
    return next(item["id"] for item in PLATFORMS if item["check_os"] == check_os)


def local_names(folder):
    """只收集当前目录中的普通文件名。"""
    return [path.name for path in Path(folder).iterdir() if path.is_file()]
