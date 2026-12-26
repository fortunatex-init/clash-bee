"""Windows 探针联调靶窗口。仅连接测试内核和本进程在回环地址上创建的监听器。"""

import ctypes
import os
import socket
import sys
import threading
import time
import tkinter as tk
from ctypes import wintypes


def listener():
    """由系统分配空闲端口，整个用例不修改系统代理。"""
    server = socket.socket()
    server.bind(("127.0.0.1", 0))
    server.listen()
    server.settimeout(8)
    return server


def headers(stream):
    """只读 CONNECT 响应头，保留后续数据用于校验实际路径。"""
    line = b""
    while not line.endswith(b"\r\n\r\n"):
        part = stream.recv(1)
        if not part or len(line) > 8192:
            raise RuntimeError("本机握手失败")
        line += part
    return line


def transfer(port, target, endpoint, amount):
    """向同一个内核发送真实 TCP 流量，分别在直连目标和代理节点验证接收字节。"""
    client = socket.create_connection(("127.0.0.1", port), timeout=8)
    address = "127.0.0.1:%d" % target.getsockname()[1]
    client.sendall(f"CONNECT {address} HTTP/1.1\r\nHost: {address}\r\n\r\n".encode())
    peer, _ = endpoint.accept()
    peer.settimeout(8)
    if endpoint is not target:
        assert headers(peer).startswith(f"CONNECT {address} ".encode())
        peer.sendall(b"HTTP/1.1 200 Connection established\r\n\r\n")
    assert b" 200 " in headers(client)
    client.sendall(b"a" * amount)
    received = 0
    while received < amount:
        chunk = peer.recv(amount - received)
        if not chunk:
            raise RuntimeError("测试流量提前结束")
        received += len(chunk)
    active.extend([client, peer])


def drag(x, y, probe_hwnd):
    """仅当起点和终点均属于本次测试窗口时执行短距离拖拽，结束后恢复指针。"""
    user = ctypes.WinDLL("user32", use_last_error=True)
    user.WindowFromPoint.argtypes = [wintypes.POINT]
    user.WindowFromPoint.restype = wintypes.HWND
    user.GetAncestor.argtypes = [wintypes.HWND, wintypes.UINT]
    user.GetAncestor.restype = wintypes.HWND

    def top(px, py):
        return user.GetAncestor(user.WindowFromPoint(wintypes.POINT(px, py)), 2)

    dest = (root.winfo_rootx() + 80, root.winfo_rooty() + 64)
    assert top(*dest) == user.GetAncestor(root.winfo_id(), 2), "测试窗口被遮挡"
    assert top(x, y) == probe_hwnd, "准星被遮挡"
    assert not any(user.GetAsyncKeyState(key) & 0x8000 for key in (1, 2, 4))
    old = wintypes.POINT()
    assert user.GetCursorPos(ctypes.byref(old))
    try:
        assert user.SetCursorPos(x, y)
        time.sleep(0.08)
        actual = wintypes.POINT()
        assert user.GetCursorPos(ctypes.byref(actual))
        assert (actual.x, actual.y) == (x, y) and top(x, y) == probe_hwnd
        user.mouse_event(2, 0, 0, 0, 0)
        try:
            time.sleep(0.08)
            for step in range(1, 11):
                user.SetCursorPos(x + (dest[0] - x) * step // 10, y + (dest[1] - y) * step // 10)
                time.sleep(0.015)
        finally:
            user.mouse_event(4, 0, 0, 0, 0)
        time.sleep(0.35)
    finally:
        user.SetCursorPos(old.x, old.y)


def commands():
    """父进程在规则保存并重载后再次连接此前走代理的目标。"""
    try:
        for line in sys.stdin:
            operation, *params = line.split()
            if operation == "split":
                transfer(int(params[0]), direct, direct, 16384)
                transfer(int(params[0]), routed, node, 49152)
            elif operation == "drag":
                drag(*map(int, params))
            elif operation == "verify":
                transfer(int(params[0]), routed, routed, 32768)
            else:
                raise ValueError(operation)
            print("ok", flush=True)
    finally:
        root.after(0, root.quit)


if __name__ == "__main__":
    if not os.getenv("CLASH_BEE_TEST_DIR") or sys.stdin.isatty():
        raise SystemExit("仅供独立桌面测试调用")
    ctypes.windll.user32.SetProcessDPIAware()
    direct, routed, node = listener(), listener(), listener()
    active = []
    root = tk.Tk()
    root.title("Clash Bee · 回环验证")
    root.geometry("270x150+28+60")
    root.attributes("-topmost", True)
    tk.Label(root, text="Clash Bee\n127.0.0.1", font=("Segoe UI", 17)).pack(expand=True)
    root.update()
    print(routed.getsockname()[1], node.getsockname()[1], flush=True)
    threading.Thread(target=commands, daemon=True).start()
    root.after(120000, root.quit)
    root.mainloop()
