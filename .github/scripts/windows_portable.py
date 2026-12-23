"""只打包已签名客户端、对应架构的内核、服务和随包许可说明，不收集工作区或用户数据。"""
from hashlib import sha256
import json
from pathlib import Path
import struct
import sys
from zipfile import ZIP_DEFLATED, ZipFile


FILES = ("clash-bee.exe", "mihomo.exe", "ClashBeeService.exe", "ClashBeeService.sig")
MARKER = "ClashBee.portable"
# 便携包与安装包使用同一组许可和对应源码说明。
NOTICES = ("LICENSE", "SOURCE.txt", "THIRD_PARTY_NOTICES.md")
ROOT = Path(__file__).resolve().parents[2]


def core_version():
    """便携包中的源码说明必须对应当前构建脚本锁定的内核版本。"""
    for line in (ROOT / "src-tauri" / "build.rs").read_text(encoding="utf-8").splitlines():
        if line.startswith("const VERSION:"):
            return line.split('"')[1]
    raise ValueError("Missing Mihomo version in build.rs")


def machine(file):
    """直接读取 PE 头验证架构，不启动程序或服务。"""
    with file.open("rb") as stream:
        if stream.read(2) != b"MZ":
            raise ValueError(f"{file.name} is not a PE file")
        stream.seek(0x3C)
        stream.seek(struct.unpack("<I", stream.read(4))[0])
        if stream.read(4) != b"PE\0\0":
            raise ValueError(f"Invalid PE header in {file.name}")
        return struct.unpack("<H", stream.read(2))[0]


def notice_files():
    """从仓库读取许可文本，避免依赖尚未复制资源的调试目录。"""
    files = [(ROOT / name, name) for name in NOTICES]
    licenses = ROOT / "public" / "licenses"
    files.extend((path, f"licenses/{path.name}") for path in sorted(licenses.iterdir()) if path.is_file())
    missing = [str(path) for path, _ in files if not path.is_file()]
    if missing:
        raise ValueError("Missing license files: " + ", ".join(missing))
    return files


def package(folder, platform, output):
    """根目录只含固定程序、许可说明和空标记。解压到旧目录时不会写入 data。"""
    expected = {"windows-x64": 0x8664, "windows-arm64": 0xAA64}[platform]
    for name in FILES[:3]:
        if machine(folder / name) != expected:
            raise ValueError(f"Wrong architecture for {name} on {platform}")
    proof = json.loads((folder / FILES[3]).read_text(encoding="utf-8"))
    digest = sha256((folder / FILES[0]).read_bytes()).hexdigest()
    if not proof.get("service") or not proof["clients"].get(digest):
        raise ValueError("Missing signature for this client or service")
    notices = notice_files()
    expected_names = [*FILES, MARKER, *[name for _, name in notices]]
    with ZipFile(output, "w", compression=ZIP_DEFLATED, compresslevel=9) as bundle:
        for name in FILES:
            bundle.write(folder / name, name)
        bundle.writestr(MARKER, b"")
        for path, name in notices:
            bundle.write(path, name)
    with ZipFile(output) as bundle:
        if bundle.namelist() != expected_names or bundle.testzip() is not None:
            raise ValueError("Unexpected portable ZIP contents")
        if "GNU GENERAL PUBLIC LICENSE" not in bundle.read("LICENSE").decode("utf-8"):
            raise ValueError("Portable ZIP is missing the GPLv3 text")
        version = core_version().encode("ascii")
        if version not in bundle.read("SOURCE.txt") or version not in bundle.read("licenses/mihomo.txt"):
            raise ValueError("Portable ZIP source notice does not match the bundled core")


if __name__ == "__main__":
    package(Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3]))
