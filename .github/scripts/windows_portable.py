"""只打包已签名客户端、对应架构的内核和服务，不收集工作区或用户数据。"""
from hashlib import sha256
import json
from pathlib import Path
import struct
import sys
from zipfile import ZIP_DEFLATED, ZipFile


FILES = ("clash-bee.exe", "mihomo.exe", "ClashBeeService.exe", "ClashBeeService.sig")
MARKER = "ClashBee.portable"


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


def package(folder, platform, output):
    """根目录只含固定文件和空标记。解压到旧目录时不会写入 data。"""
    expected = {"windows-x64": 0x8664, "windows-arm64": 0xAA64}[platform]
    for name in FILES[:3]:
        if machine(folder / name) != expected:
            raise ValueError(f"Wrong architecture for {name} on {platform}")
    proof = json.loads((folder / FILES[3]).read_text(encoding="utf-8"))
    digest = sha256((folder / FILES[0]).read_bytes()).hexdigest()
    if not proof.get("service") or not proof["clients"].get(digest):
        raise ValueError("Missing signature for this client or service")
    with ZipFile(output, "w", compression=ZIP_DEFLATED, compresslevel=9) as bundle:
        for name in FILES:
            bundle.write(folder / name, name)
        bundle.writestr(MARKER, b"")
    with ZipFile(output) as bundle:
        if bundle.namelist() != [*FILES, MARKER] or bundle.testzip() is not None:
            raise ValueError("Unexpected portable ZIP contents")


if __name__ == "__main__":
    package(Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3]))
