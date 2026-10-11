# -*- coding: utf-8 -*-
"""
账号开通工具（独立小工具）——天庭账号托管的唯一正规开通通道。

流程（用户只做两件事：起工具、登录一次）：
  1. 自动检查 WSL 发行版与 Linux Chrome（缺就静默装好，加密走 basic 不绑机器）
  2. 弹出纯净 Linux 浏览器窗口（WSLg，显示在 Windows 桌面；它是真 Linux 浏览器）
  3. 用户在窗口里登录谷歌账号（密码+验证码，每账号一次）
  4. 自动检测登录完成（轮询 CDP 等 SAPISID/SID 出现）
  5. 打包 profile 为一个文件（排除缓存，几 MB）→ data/hosting/packages/<账号名>.tgz
  6. 打印服务器部署命令（scp + 解压），照抄即可

为什么是 Linux 浏览器：要托管的服务器是 Linux。cookie 加密跟操作系统走，
Windows 生的 profile 服务器解不开；Linux 生 → Linux 用，同族通吃。
"""
import hashlib
import os
import subprocess
import sys
import time
import urllib.request

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PACKAGES_DIR = os.path.join(REPO, "data", "hosting", "packages")
CDP_PORT = 9222
WIN_PROXY = "http://127.0.0.1:7897"  # 本机 clash（下载 Chrome 安装包用）
CHROME_DEB_URL = "https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb"


def run(cmd, timeout=60, **kw):
    for attempt in (1, 2):  # wsl.exe 在管道下偶发挂死：超时自动重试一次
        try:
            return subprocess.run(cmd, capture_output=True, timeout=timeout, **kw)
        except subprocess.TimeoutExpired:
            if attempt == 2:
                raise RuntimeError(f"命令超时（{timeout}s×2）：{' '.join(cmd[:4])}…")
            print(f"  （{' '.join(cmd[:3])} 超时一次，重试…）")


def wsl_list_distros():
    """列出 WSL 发行版——走注册表（wsl.exe -l 在管道下有挂死怪癖，绕开）。"""
    import winreg
    try:
        root = winreg.OpenKey(
            winreg.HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Lxss",
        )
    except FileNotFoundError:
        return []  # WSL 平台从未装过
    names = []
    index = 0
    while True:
        try:
            sub = winreg.OpenKey(root, winreg.EnumKey(root, index))
        except OSError:
            break
        try:
            name, _ = winreg.QueryValueEx(sub, "DistributionName")
            names.append(name)
        except FileNotFoundError:
            pass
        index += 1
    return names


def wsl_bash(distro, script, root=False):
    """在发行版里跑一段 bash（默认当前用户，root=True 时免密 root）。"""
    args = ["wsl", "-d", distro]
    if root:
        args += ["-u", "root"]
    args += ["-e", "bash", "-c", script]
    r = run(args, timeout=300)
    return r.stdout.decode("utf-8", errors="ignore").strip(), r.returncode


def ensure_wsl():
    distros = wsl_list_distros()
    if not distros:
        print("× 没有可用的 WSL 发行版（这是账号浏览器的家，必须装）。")
        print("  我可以帮你装：会弹出一次管理员授权（UAC），装完 Ubuntu 首次启动")
        print("  会让你设置一个用户名密码——设完再重新运行本工具即可。")
        ans = input("现在自动安装 Ubuntu 吗？[Y/n]：").strip().lower()
        if ans in ("", "y", "yes"):
            subprocess.run(
                ["powershell", "-NoProfile", "-Command",
                 "Start-Process -Verb RunAs wsl -ArgumentList '--install','-d','Ubuntu'"],
                check=False,
            )
            print("已发起安装。等 Ubuntu 装完并完成首次初始化后，再运行本工具。")
        else:
            print("  自装：管理员 PowerShell 运行  wsl --install -d Ubuntu")
        sys.exit(1)
    print(f"✓ WSL 就绪（{distros[0]}）")
    return distros[0]


def ensure_chrome(distro):
    out, _ = wsl_bash(
        distro,
        "which google-chrome || which google-chrome-stable || which chromium-browser || which chromium",
    )
    if out.strip():
        print("✓ Linux Chrome 已就绪")
        return
    print("… 未装 Linux Chrome，正在自动安装（一次性，约 1-2 分钟）")
    deb_win = os.path.join(os.environ.get("TEMP", "."), "chrome-stable.deb")
    if not os.path.exists(deb_win) or os.path.getsize(deb_win) < 50 * 1024 * 1024:
        try:
            opener = urllib.request.build_opener(
                urllib.request.ProxyHandler({"https": WIN_PROXY, "http": WIN_PROXY})
            )
            with opener.open(CHROME_DEB_URL, timeout=120) as resp, open(deb_win, "wb") as f:
                f.write(resp.read())
        except Exception as e:  # 代理失败就直连再试一次
            print(f"  走代理下载失败（{e}），改直连…")
            with urllib.request.urlopen(CHROME_DEB_URL, timeout=180) as resp, open(deb_win, "wb") as f:
                f.write(resp.read())
    deb_wsl = run(["wsl", "-d", distro, "-e", "wslpath", "-a", deb_win]).stdout.decode(
        "utf-8", errors="ignore"
    ).strip()
    _, code = wsl_bash(
        distro,
        f"apt-get update -y -qq && apt-get install -y -qq '{deb_wsl}' >/dev/null 2>&1 "
        f"&& which google-chrome || which google-chrome-stable",
        root=True,
    )
    out, _ = wsl_bash(distro, "which google-chrome || which google-chrome-stable")
    if not out.strip():
        print("× Chrome 安装失败，请手动在 WSL 里执行：")
        print(f"    sudo apt install -y '{deb_wsl}'")
        sys.exit(1)
    print("✓ Linux Chrome 安装完成")


def wsl_home(distro):
    out, _ = wsl_bash(distro, "echo $HOME")
    return out.strip() or "/root"


def wait_for_login(distro, profile_wsl):
    """轮询 CDP 等 SAPISID+SID 出现（登录完成的铁证）。"""
    import websockets  # 复用仓库环境里已有的库

    async def cookies_once():
        try:
            version = json.loads(
                urllib.request.urlopen(f"http://127.0.0.1:{CDP_PORT}/json/version", timeout=2).read()
            )
        except Exception:
            return None  # 调试端口还没就绪
        async with websockets.connect(version["webSocketDebuggerUrl"], max_size=32 * 1024 * 1024) as ws:
            await ws.send(json.dumps({"id": 1, "method": "Storage.getCookies", "params": {}}))
            while True:
                msg = json.loads(await ws.recv())
                if msg.get("id") == 1:
                    return {c["name"] for c in msg["result"]["cookies"]}

    async def loop():
        deadline = time.time() + 15 * 60
        cdp_up = False
        while time.time() < deadline:
            names = await cookies_once()
            if names is None:
                if not cdp_up:
                    print("… 等浏览器调试端口就绪", end="\r", flush=True)
                await asyncio.sleep(2)
                continue
            if not cdp_up:
                cdp_up = True
                print("\n✓ 浏览器就绪，等你在窗口里完成登录（最多 15 分钟）")
            if "SAPISID" in names and "SID" in names:
                return True
            print("… 等待登录完成", end="\r", flush=True)
            await asyncio.sleep(3)
        return False

    return asyncio.run(loop())


def pack_profile(distro, profile_wsl, out_win):
    parent = os.path.dirname(profile_wsl)
    base = os.path.basename(profile_wsl)
    out_wsl = run(["wsl", "-d", distro, "-e", "wslpath", "-a", out_win]).stdout.decode(
        "utf-8", errors="ignore"
    ).strip()
    script = (
        f"cd '{parent}' && tar -czf '{out_wsl}' "
        f"--exclude='profile/Cache' --exclude='profile/Code Cache' "
        f"--exclude='profile/GrShaderCache' --exclude='profile/GraphiteDawnCache' "
        f"--exclude='profile/Crashpad' {base}"
    )
    _, code = wsl_bash(distro, script)
    return code == 0


def main():
    print("═══ 天庭·账号开通工具 ═══")
    print("流程：自动装环境 → 弹出 Linux 浏览器 → 你登录一次 → 自动打包交付\n")
    os.makedirs(PACKAGES_DIR, exist_ok=True)
    distro = ensure_wsl()
    ensure_chrome(distro)

    name = ""
    while not name:
        name = input("\n账号名（将作为这个账号的身份，如：muxue）：").strip()
    for ch in '\\/:*?"<>|':
        name = name.replace(ch, "")
    if not name:
        print("× 名字不能为空")
        sys.exit(1)

    home = wsl_home(distro)
    profile_wsl = f"{home}/tianting-onboard/{name}/profile"
    wsl_bash(distro, f"mkdir -p '{profile_wsl}'")

    print(f"\n→ 弹出 Linux 浏览器（纯净 profile，账号：{name}）")
    print("  请在窗口里登录谷歌账号；登录完成后本工具会自动继续。")
    launch = (
        f"google-chrome --user-data-dir='{profile_wsl}' --password-store=basic "
        f"--remote-debugging-port={CDP_PORT} --no-first-run --no-default-browser-check "
        f"https://accounts.google.com/signin"
    )
    subprocess.Popen(["wsl", "-d", distro, "-e", "bash", "-lc", launch])

    if not wait_for_login(distro, profile_wsl):
        print("\n× 超时未检测到登录（15 分钟）。重跑本工具即可重来。")
        sys.exit(1)

    print("\n✓ 检测到登录完成，打包 profile（排除缓存）…")
    time.sleep(3)  # 等最后的 Set-Cookie 落盘
    out_win = os.path.join(PACKAGES_DIR, f"{name}.tgz")
    if not pack_profile(distro, profile_wsl, out_win):
        print("× 打包失败")
        sys.exit(1)
    wsl_bash(distro, f"pkill -f 'user-data-dir={profile_wsl}'")  # 收工关浏览器

    size_mb = os.path.getsize(out_win) / 1024 / 1024
    fingerprint = hashlib.sha1(name.encode()).hexdigest()[:16]

    # 账号包进剪贴板（面板粘贴上传的交付物）
    import base64 as b64lib
    encoded = b64lib.b64encode(open(out_win, "rb").read()).decode()
    clip_file = os.path.join(os.environ.get("TEMP", "."), "tianting-account-clip.txt")
    with open(clip_file, "w") as f:
        f.write("TIANTING-ACCOUNT-V1:" + encoded)
    subprocess.run(
        ["powershell", "-NoProfile", "-Command",
         "Set-Clipboard -Value ([IO.File]::ReadAllText('" + clip_file.replace("'", "''") + "'))"],
        check=False,
    )

    print(f"\n✓ 完成：{out_win}（{size_mb:.1f} MB）")
    print("─" * 56)
    print("✓ 账号包已复制到剪贴板。接下来：")
    print("  打开天庭面板（本地或服务器的 /plove）→ 拖出条目 → 点登录钮 → Ctrl+V")
    print("  条目会显示：上传中… → 解包中… → 成功。完成即活卡入驻。")
    print(f"（包文件也在 {out_win}，剪贴板被覆盖就用它重新复制）")
    print("─" * 56)


if __name__ == "__main__":
    main()
