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

    /// 拉起虚拟屏（幂等）：socket 已在就当就位。
    /// 尺寸留足 1080x2400——竖屏登录窗 720x1680 完整放下还有余量，
    /// 手机布局的页面才不会被压成横向比例（压扁 → 前端裁切盖边的根源）。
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

    /// 拉起一个有头实例：独立 profile、独立调试口，挂在虚拟屏上。
    /// 返回时调试口已可达。
    pub async fn spawn(&self, profile: &Path, port: u16, headless: bool) -> Result<(), String> {
        std::fs::create_dir_all(profile).map_err(|e| format!("profile 目录创建失败: {e}"))?;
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
            // 有头实例挂在虚拟屏上：禁掉遮挡/后台降载，screencast 才不冻结
            .arg("--disable-backgrounding-occluded-windows")
            .arg("--disable-renderer-backgrounding")
            .arg("--disable-background-timer-throttling")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("XDG_SESSION_TYPE");
        // 本机联调谷歌需要代理时注入（机房直连环境不用设）：
        // TIANTING_CHROME_PROXY=host:port
        if let Ok(proxy) = std::env::var("TIANTING_CHROME_PROXY") {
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
    /// 返回时调试口应已消失；没匹配到进程（本来就未运行）不算错误。
    pub async fn stop(profile: &Path, port: u16) -> Result<(), String> {
        // -A 忽略祖先进程：pattern 也会出现在调用者自己的命令行里；
        // -- 让以 - 开头的 pattern 不被 getopt 当成选项。
        let status = Command::new("pkill")
            .arg("-f")
            .arg("-A")
            .arg("--")
            .arg(format!("--user-data-dir={}", profile.display()))
            .status()
            .await
            .map_err(|e| format!("pkill 调用失败: {e}"))?;
        let _ = status;
        for _ in 0..50 {
            if !Self::alive(port).await {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Err(format!("实例关停超时（端口 {port} 仍在响应）"))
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
        runtime.spawn(&profile, 9399, false).await.expect("拉起");
        assert!(BrowserRuntime::alive(9399).await);

        BrowserRuntime::stop(&profile, 9399).await.expect("关停");
        assert!(!BrowserRuntime::alive(9399).await, "关停后调试口应消失");
        let _ = std::fs::remove_dir_all(&profile);
    }
}
