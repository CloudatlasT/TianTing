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
import asyncio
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
DISTRO_NAME = "Ubuntu-Tianting"
ROOTFS_URL = ("https://cloud-images.ubuntu.com/wsl/releases/24.04/current/"
              "ubuntu-noble-wsl-amd64-wsl.rootfs.tar.gz")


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


def download_with_progress(url, dest_win):
    """走 clash 分块下载，打印百分比。"""
    handler = urllib.request.ProxyHandler({"https": WIN_PROXY, "http": WIN_PROXY})
    opener = urllib.request.build_opener(handler)
    resp = opener.open(url, timeout=60)
    total = int(resp.headers.get("Content-Length", "0")) or None
    done = 0
    with open(dest_win, "wb") as f:
        while True:
            chunk = resp.read(1024 * 1024)
            if not chunk:
                break
            f.write(chunk)
            done += len(chunk)
            if total:
                print(f"    下载 {done / 1024 / 1024:.0f}/{total / 1024 / 1024:.0f} MB",
                      end="\r", flush=True)
    print()


def ensure_wsl():
    distros = wsl_list_distros()
    if distros:
        print(f"✓ WSL 就绪（{distros[0]}）")
        return distros[0], distros[0] == DISTRO_NAME
    print("× 没有可用的 WSL 发行版（这是账号浏览器的家，必须装）。")
    print("  推荐路线：走你的 clash 下载 Ubuntu 系统包（340MB）→ 导入为专属发行版")
    print("  （不经微软下载器、无初始化向导、导入即用）。")
    ans = input("现在自动安装吗？[Y/n]：").strip().lower()
    if ans not in ("", "y", "yes"):
        print("  自装：管理员 PowerShell 运行  wsl --install -d Ubuntu")
        sys.exit(1)
    rootfs_win = os.path.join(os.environ.get("TEMP", "."), "ubuntu-rootfs.tar.gz")
    print("→ 下载 Ubuntu 系统包（走 clash）")
    download_with_progress(ROOTFS_URL, rootfs_win)
    import_dir = os.path.join(REPO, "data", "wsl", DISTRO_NAME)
    os.makedirs(import_dir, exist_ok=True)
    print("→ 导入为 WSL 发行版（几十秒）")
    run(["wsl", "--import", DISTRO_NAME, import_dir, rootfs_win], timeout=600)
    if DISTRO_NAME not in wsl_list_distros():
        print("× 导入失败，把上面的输出发给天庭。")
        sys.exit(1)
    os.remove(rootfs_win)
    # 导入的发行版默认用户是 root：浏览器要配 --no-sandbox（脚本里已带）
    print(f"✓ 专属发行版就绪（{DISTRO_NAME}）")
    return DISTRO_NAME, True


def ensure_chrome(distro, root_mode=False):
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


def wsl_home(distro, root_mode=False):
    out, _ = wsl_bash(distro, "echo $HOME", root=root_mode)
    return out.strip() or "/root"


def wait_for_login(distro, profile_wsl):
    """轮询 profile 的 cookie 库：登录票（SAPISID/1PSID）的名字是明文的，
    值才是加密的——在 WSL 内部直接读文件，不跨系统、零依赖。"""
    print("✓ 浏览器就绪，等你在窗口里完成登录（最多 15 分钟）")
    deadline = time.time() + 15 * 60
    while time.time() < deadline:
        # Edge/Chromium 的库在 Default/Network/Cookies，Google Chrome 在 Default/Cookies
        out, _ = wsl_bash(
            distro,
            "found=NO; for f in '" + profile_wsl + "/Default/Network/Cookies' '"
            + profile_wsl + "/Default/Cookies'; do "
            "[ -f \"$f\" ] && grep -aq SAPISID \"$f\" && "
            "grep -aq '__Secure-1PSID' \"$f\" && found=YES; done; echo $found",
        )
        if out.endswith("YES"):
            return True
        print("… 等待登录完成", end="\r", flush=True)
        time.sleep(3)
    return False


def pack_profile(distro, profile_wsl, out_win, root_mode=False):
    parent = os.path.dirname(profile_wsl)
    base = os.path.basename(profile_wsl)
    out_wsl = run(["wsl", "-d", distro, "-e", "wslpath", "-a", out_win]).stdout.decode(
        "utf-8", errors="ignore"
    ).strip()
    excludes = " ".join(
        "--exclude='profile/" + name + "'"
        for name in [
            "Cache", "Code Cache", "GrShaderCache", "GraphiteDawnCache",
            "Crashpad", "optimization_guide_model_store", "component_crx_cache",
            "WasmTtsEngine", "Safe Browsing", "OnDeviceHeadSuggestModel",
            "BrowserMetrics-spare.pma", "ActorSafetyLists", "hyphen-data",
            "ZxcvbnData", "EdgeCoupons", "SegmentationPlatform",
        ]
    )
    script = (
        f"cd '{parent}' && tar -czf '{out_wsl}' {excludes} {base}"
    )
    _, code = wsl_bash(distro, script, root=root_mode)
    return code == 0


def main():
    print("═══ 天庭·账号开通工具 ═══")
    print("流程：自动装环境 → 弹出 Linux 浏览器 → 你登录一次 → 自动打包交付\n")
    os.makedirs(PACKAGES_DIR, exist_ok=True)
    distro, root_mode = ensure_wsl()
    ensure_chrome(distro, root_mode)

    name = ""
    while not name:
        name = input("\n账号名（将作为这个账号的身份，如：muxue）：").strip()
    for ch in '\\/:*?"<>|':
        name = name.replace(ch, "")
    if not name:
        print("× 名字不能为空")
        sys.exit(1)

    home = wsl_home(distro, root_mode)
    profile_wsl = f"{home}/tianting-onboard/{name}/profile"
    wsl_bash(distro, f"mkdir -p '{profile_wsl}'")

    print(f"\n→ 弹出 Linux 浏览器（纯净 profile，账号：{name}）")
    print("  请在窗口里登录谷歌账号；登录完成后本工具会自动继续。")
    sandbox = " --no-sandbox" if root_mode else ""
    launch = (
        f"google-chrome --user-data-dir='{profile_wsl}' --password-store=basic "
        f"--no-first-run --no-default-browser-check"
        f"{sandbox} https://accounts.google.com/signin"
    )
    subprocess.Popen(["wsl", "-d", distro, "-e", "bash", "-lc", launch])

    if not wait_for_login(distro, profile_wsl):
        print("\n× 超时未检测到登录（15 分钟）。重跑本工具即可重来。")
        sys.exit(1)

    print("\n✓ 检测到登录完成，关浏览器（资料落盘）并打包…")
    wsl_bash(distro, f"pkill -f 'user-data-dir={profile_wsl}'", root=root_mode)
    time.sleep(2)  # 给 SQLite 收尾时间
    out_win = os.path.join(PACKAGES_DIR, f"{name}.tgz")
    if not pack_profile(distro, profile_wsl, out_win, root_mode):
        print("× 打包失败")
        sys.exit(1)

    size_mb = os.path.getsize(out_win) / 1024 / 1024
    fingerprint = hashlib.sha1(name.encode()).hexdigest()[:16]

    # 账号落位：真文件直接写进天庭数据目录（面板刷新即见，零粘贴零搬运）。
    # 实测 13MB 剪贴板粘贴会被浏览器吞成空文本——大文件走文件系统，不走剪贴板。
    fingerprint = hashlib.sha1(name.encode()).hexdigest()[:16]
    station_profile = os.path.join(REPO, "data", "hosting", ".browser", fingerprint, "profile")
    station_account = os.path.join(REPO, "data", "hosting", name)
    os.makedirs(station_profile, exist_ok=True)
    os.makedirs(station_account, exist_ok=True)
    unpack = subprocess.run(
        ["tar", "-xzf", out_win, "-C", station_profile, "--strip-components=1"],
        capture_output=True,
    )
    if unpack.returncode != 0:
        print("× 落位解包失败：" + unpack.stderr.decode("utf-8", errors="ignore")[:200])
        sys.exit(1)
    import json as jsonlib
    meta = {"name": name, "created_at": int(time.time()), "display_name": name}
    with open(os.path.join(station_account, "meta.json"), "w", encoding="utf-8") as f:
        f.write(jsonlib.dumps(meta, ensure_ascii=False, indent=1))

    print(f"\n✓ 完成：账号「{name}」已入驻天庭（profile {size_mb:.1f} MB 落位）")
    print("─" * 56)
    print("✓ 刷新 plove 页面（F5）——左列会看到这个账号，名字已就位。")
    print(f"  留档包：{out_win}")
    print("  服务器部署：把留档包传上服务器解压到同一布局（面板将接入文件上传）。")
    print("─" * 56)


if __name__ == "__main__":
    main()
