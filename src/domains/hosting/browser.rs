//! 浏览器运行时：内置 Chrome for Testing + 自包含 Xvfb。
//!
//! 与 mihomo 内核同一形态——二进制放在 `data/browser/` 随数据目录走，
//! 由 `tools/fetch-browser.sh` 获取；天庭只负责定位、拉起、探活、关停，
//! 不依赖系统安装的浏览器，也不依赖系统 X server。
//!
//! 本模块只做进程托管，不含任何账号/协议逻辑。

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

/// data/browser 下的固定布局（tools/fetch-browser.sh 的产物）。
const CHROME_BIN: &str = "chrome-linux64/chrome";
const XVFB_BIN: &str = "xvfb/bin/Xvfb";
const XVFB_LIB: &str = "xvfb/lib";
const XVFB_XKB: &str = "xvfb/share/X11/xkb";

/// 本机 CDP 探活客户端：短超时、绕过系统代理。
fn probe_client() -> Option<&'static reqwest::Client> {
    static CLIENT: std::sync::OnceLock<Option<reqwest::Client>> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(2))
                .no_proxy()
                .build()
                .ok()
        })
        .as_ref()
}

/// 浏览器运行时：一个数据目录 + 一个虚拟显示号。
/// 虚拟屏由天庭拉起、常驻；每个账号实例挂同一个显示号，各自独立 profile/端口。
pub struct BrowserRuntime {
    root: PathBuf,
    display: String,
}

impl BrowserRuntime {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            display: ":99".to_string(),
        }
    }

    /// 两个二进制都在才算就位。
    pub fn available(&self) -> bool {
        self.chrome().is_file() && self.xvfb().is_file()
    }

    pub fn chrome(&self) -> PathBuf {
        self.root.join(CHROME_BIN)
    }

    pub fn xvfb(&self) -> PathBuf {
        self.root.join(XVFB_BIN)
    }

    pub fn xvfb_lib(&self) -> PathBuf {
        self.root.join(XVFB_LIB)
    }

    pub fn xvfb_xkb(&self) -> PathBuf {
        self.root.join(XVFB_XKB)
    }

    /// 显示号对应的 socket（:99 → /tmp/.X11-unix/X99）。
    fn display_socket(&self) -> PathBuf {
        let n = self.display.trim_start_matches(':');
        PathBuf::from(format!("/tmp/.X11-unix/X{n}"))
    }

    /// 拉起虚拟屏（幂等）：headless 模式下已不需要（不再调用），
    /// 仅为有头逃生门保留。
    pub async fn ensure_display(&self) -> Result<(), String> {
        if self.display_socket().exists() {
            return Ok(());
        }
        let mut child = Command::new(self.xvfb())
            .arg(&self.display)
            .arg("-screen")
            .arg("0")
            .arg("1080x2400x24")
            .arg("-nolisten")
            .arg("tcp")
            .arg("-xkbdir")
            .arg(self.xvfb_xkb())
            .env("LD_LIBRARY_PATH", self.xvfb_lib())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Xvfb 拉起失败: {e}"))?;
        // 虚拟屏是常驻设施：控制器退出它照活（tokio 会回收退出后的僵尸）
        drop(child);
        for _ in 0..25 {
            if self.display_socket().exists() {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Err("Xvfb 虚拟屏就绪超时（5s）".into())
    }

    /// 拉起一个实例（有头，挂虚拟屏）：独立 profile、独立调试口。
    /// 有头是 screencast 帧产出的前提——headless=new 的 compositor 只在
    /// 页面加载初期产帧，之后静止（实测导航级变化都零帧），接屏不可用。
    /// `proxy` = 该槽位 mihomo 内核的 mixed 端口（Some("127.0.0.1:292xx")）；
    /// None 时兜底走 TIANTING_CHROME_PROXY（联调环境）。返回时调试口已可达。
    pub async fn spawn(
        &self,
        profile: &Path,
        port: u16,
        headless: bool,
        proxy: Option<&str>,
    ) -> Result<(), String> {
        std::fs::create_dir_all(profile).map_err(|e| format!("profile 目录创建失败: {e}"))?;
        // 禁 tab 恢复：Chrome 157 的恢复数据在 Default/Sessions/ 的
        // Session_*/Tabs_*，旧版在 Default/ 根下（Current Session 等）。
        // 恢复页（尤其谷歌登录页）在无 GPU 环境下渲染进程可能僵死——接屏
        // attach 到死页 → 画面冻结、泵全判死（实测 F0D 页 CDP 连不上）。
        // 全清后启动只有 about:blank，接屏按 URL 开干净新页
        let default_dir = profile.join("Default");
        let _ = std::fs::remove_dir_all(default_dir.join("Sessions"));
        let _ = std::fs::remove_dir_all(default_dir.join("Sessions_Encrypted"));
        for name in ["Current Session", "Current Tabs", "Last Session", "Last Tabs"] {
            let _ = std::fs::remove_file(default_dir.join(name));
        }
        let mut command = Command::new(self.chrome());
        command
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg(format!("--remote-debugging-port={port}"))
            .arg("--password-store=basic")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-session-crashed-bubble")
            .arg("--disable-dev-shm-usage")
            .arg("--disable-gpu")
            // 窗口贴合竖屏取景框（1368:3192 取景，720 宽对 screencast 够清晰）
            .arg("--window-size=720,1680")
            // 显式 X11：开发机若带 WAYLAND_DISPLAY，Chrome 会先试 Wayland
            .arg("--ozone-platform=x11")
            // 挂虚拟屏的实例：禁遮挡/后台降载——NativeWindowOcclusionTracker
            // 在 Xvfb（无窗口管理器）下会误判窗口被遮挡 → compositor 停产帧
            // → screencast 卡在旧画面（注入都生效，就是画面不推新帧）
            .arg("--disable-backgrounding-occluded-windows")
            .arg("--disable-renderer-backgrounding")
            .arg("--disable-background-timer-throttling")
            .arg("--disable-features=NativeWindowOcclusionTracker,CalculateNativeWinOcclusion")
            // screencast 帧输出只跟这个 flag（实测 Emulation 的 DPR 不影响
            // 帧尺寸，帧恒 CSS 尺寸）——2 倍帧 = 取景框物理分辨率
            .arg("--force-device-scale-factor=2")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("XDG_SESSION_TYPE");
        // 槽位内核代理优先（每槽位独立出口）；没接上时兜底走
        // TIANTING_CHROME_PROXY=host:port（本机联调谷歌用，机房直连不用设）
        if let Some(proxy) = proxy {
            command.arg(format!("--proxy-server={proxy}"));
        } else if let Ok(proxy) = std::env::var("TIANTING_CHROME_PROXY") {
            if !proxy.is_empty() {
                command.arg(format!("--proxy-server={proxy}"));
            }
        }
        if headless {
            command.arg("--headless=new");
        } else {
            command.env("DISPLAY", &self.display);
        }
        let child = command
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("浏览器拉起失败: {e}"))?;
        // 守护语义：控制器退出实例照活（下次按 profile 重新接管）
        drop(child);
        for _ in 0..50 {
            if Self::alive(port).await {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        Err(format!("浏览器调试端口就绪超时（端口 {port}）"))
    }

    /// CDP 调试口是否在听（GET /json/version，直连不走代理）。
    pub async fn alive(port: u16) -> bool {
        let Some(client) = probe_client() else {
            return false;
        };
        matches!(
            client
                .get(format!("http://127.0.0.1:{port}/json/version"))
                .send()
                .await,
            Ok(response) if response.status().is_success()
        )
    }

    /// 关停一个实例：按 profile 路径发 SIGTERM，Chrome 会正常落盘后退出。
    /// 返回时进程要**真消失**，不只是调试口关闭——调试口在主进程退出一开始就关，
    /// 而落盘还要几秒；此时 spawn 会读到写了一半的会话数据，Chrome 恢复出旧
    /// 标签页（多个登录页互相踢，实测账号 7 一次恢复出 4 个）。
    /// 没匹配到进程（本来就未运行）不算错误。
    pub async fn stop(profile: &Path, port: u16) -> Result<(), String> {
        // -A 忽略祖先进程：pattern 也会出现在调用者自己的命令行里；
        // -- 让以 - 开头的 pattern 不被 getopt 当成选项。
        let pattern = format!("--user-data-dir={}", profile.display());
        let status = Command::new("pkill")
            .arg("-f")
            .arg("-A")
            .arg("--")
            .arg(&pattern)
            .status()
            .await
            .map_err(|e| format!("pkill 调用失败: {e}"))?;
        let _ = status;
        // 一阶段：等进程真退出（僵尸不算活——父进程没 wait，进程表里会挂 Z）
        for _ in 0..50 {
            if !Self::profile_processes_alive(&pattern).await {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        // 二阶段：调试口关闭兜底（进程没了调试口一定没了，这里防遗漏）
        for _ in 0..25 {
            if !Self::alive(port).await {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Err(format!("实例关停超时（端口 {port} 仍在响应）"))
    }

    /// 该 profile 下还有没有活进程（SIGTERM 已发，只差落盘）。
    /// 读 `/proc/<pid>/stat` 第三字段排僵尸：`pgrep` 会把 Z 也算命中。
    async fn profile_processes_alive(pattern: &str) -> bool {
        let output = Command::new("pgrep")
            .arg("-f")
            .arg("-A")
            .arg("--")
            .arg(pattern)
            .output()
            .await;
        let Ok(output) = output else {
            return false;
        };
        if !output.status.success() {
            return false; // 无匹配 = 已退出
        }
        String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .any(|pid| {
                std::fs::read_to_string(format!("/proc/{pid}/stat"))
                    .map(|stat| stat.split_whitespace().nth(2) != Some("Z"))
                    .unwrap_or(false)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_paths_match_fetcher() {
        let runtime = BrowserRuntime::new(PathBuf::from("/tmp/browser"));
        assert_eq!(
            runtime.chrome(),
            PathBuf::from("/tmp/browser/chrome-linux64/chrome")
        );
        assert_eq!(runtime.xvfb(), PathBuf::from("/tmp/browser/xvfb/bin/Xvfb"));
        assert_eq!(runtime.xvfb_lib(), PathBuf::from("/tmp/browser/xvfb/lib"));
        assert_eq!(
            runtime.xvfb_xkb(),
            PathBuf::from("/tmp/browser/xvfb/share/X11/xkb")
        );
    }

    #[test]
    fn missing_root_is_not_available() {
        assert!(!BrowserRuntime::new(PathBuf::from("/nonexistent/browser")).available());
    }

    /// 真实拉起：需要先跑 tools/fetch-browser.sh。默认跳过，手动 `cargo test -- --ignored`。
    #[tokio::test]
    #[ignore = "需要 data/browser 已落地（tools/fetch-browser.sh）"]
    async fn real_launch_and_probe() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/browser");
        let runtime = BrowserRuntime::new(root);
        assert!(runtime.available(), "先跑 tools/fetch-browser.sh");

        runtime.ensure_display().await.expect("虚拟屏");
        let profile = std::env::temp_dir().join("tianting-browser-it");
        let _ = std::fs::remove_dir_all(&profile);
        runtime
            .spawn(&profile, 9399, false, None)
            .await
            .expect("拉起");
        assert!(BrowserRuntime::alive(9399).await);

        BrowserRuntime::stop(&profile, 9399).await.expect("关停");
        assert!(!BrowserRuntime::alive(9399).await, "关停后调试口应消失");
        let _ = std::fs::remove_dir_all(&profile);
    }
}
