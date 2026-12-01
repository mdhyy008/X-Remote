#!/usr/bin/env python3
"""XRemote 编译与启动脚本（避免每次手工执行多条命令）。

用法:
  python scripts/build_run.py            # release 编译并启动
  python scripts/build_run.py --dev      # tauri dev 调试模式（前台，改前端热更新）
  python scripts/build_run.py --skip-tsc # 跳过 tsc 类型检查
"""

import argparse
import os
import shutil
import subprocess
import sys

DESKTOP = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TAURI = r"D:\develop\Tauri\tauri.cmd"
PATH_EXTRA = [r"D:\develop\Tauri", r"D:\develop\rust\cargo\bin"]


def shell_env():
    env = os.environ.copy()
    env["PATH"] = os.pathsep.join(PATH_EXTRA + [env.get("PATH", "")])
    return env


def run(cmd):
    print("> " + cmd, flush=True)
    subprocess.run(cmd, cwd=DESKTOP, env=shell_env(), shell=True, check=True)


def kill(name):
    subprocess.run(
        "taskkill /F /IM " + name,
        shell=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )


def main():
    ap = argparse.ArgumentParser(description="编译并启动 XRemote")
    ap.add_argument("--dev", action="store_true", help="以 tauri dev 调试模式运行")
    ap.add_argument("--skip-tsc", action="store_true", help="跳过 TypeScript 类型检查")
    args = ap.parse_args()

    if args.dev:
        run(f'"{TAURI}" dev')
        return 0

    if not args.skip_tsc:
        run("npx tsc --noEmit")
    run(f'"{TAURI}" build --no-bundle')

    for name in ("XRemote.exe", "xremote.exe"):
        kill(name)

    src = os.path.join(DESKTOP, "src-tauri", "target", "release", "xremote.exe")
    dst_dir = os.path.join(DESKTOP, "release")
    os.makedirs(dst_dir, exist_ok=True)
    dst = os.path.join(dst_dir, "XRemote.exe")
    shutil.copy2(src, dst)

    print("启动 " + dst, flush=True)
    os.startfile(dst)
    return 0


if __name__ == "__main__":
    sys.exit(main())
