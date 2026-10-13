//! hosting 域·浏览器守护层：每账号一个常驻 Chrome（独立进程，控制器死了
//! 它也活着），控制器用最小 CDP 按需重连——断点续跑的基石。
//!
//! 只做三件事：拉起（detached）、收 cookie（Storage.getCookies，含 httpOnly）、
//! 优雅关闭（Browser.close）。不驱动页面、不截图——那是"浏览器+人"层的活，
//! 登录走 cookie 搬家，这里永远不需要 Playwright。

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(not(windows))]
trait DetachFlags {
    fn creation_flags(&mut self, _: u32) -> &mut Self { self }
}
#[cfg(not(windows))]
impl DetachFlags for Command {}

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use tokio_tungstenite::tungstenite::Message;

use super::error::RuntimeFailure;
use super::protocol::{CookieJar, COLAB_ORIGIN};

fn daemon_failure(message: impl std::fmt::Display) -> RuntimeFailure {
    RuntimeFailure::Daemon(message.to_string())
}

fn wsl_failure(message: impl std::fmt::Display) -> RuntimeFailure {
    RuntimeFailure::Wsl(message.to_string())
}

/// Chrome/Edge 的常见安装位（按序探测，hosting.json 的 browser 最优先）。
pub fn detect_browser(configured: Option<&str>) -> Option<String> {
    if let Some(path) = configured {
        if Path::new(path).is_file() {
            return Some(path.to_string());
        }
    }
    let candidates = [
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    ];
    candidates
        .into_iter()
        .find(|path| Path::new(path).is_file())
        .map(str::to_string)
}

/// 调试端口是否有浏览器在听（GET /json/version，直连不走代理）。
pub async fn debug_alive(port: u16) -> bool {
    let url = format!("http://127.0.0.1:{port}/json/version");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(800))
        .build()
        .expect("localhost client");
    matches!(client.get(&url).send().await, Ok(response) if response.status().is_success())
}

/// 拉起常驻浏览器（detached：本进程退出它照活），等调试端口就绪。
/// headless=true 用于灌种等无人值守场景——零可见窗口；有头模式留给"人到场"
/// 的守护浏览器。有头 × 中文 profile 路径会触发 Edge 单例转交（启动请求被
/// 塞进用户已开着的浏览器，独立实例起不来，2026-10-11 实测）——有头调用
/// 必须配 ASCII profile 路径（见 AccountStore::browser_profile_dir）。
pub async fn spawn_daemon(
    browser_exe: &str,
    profile_dir: &Path,
    port: u16,
    headless: bool,
) -> Result<(), RuntimeFailure> {
    if debug_alive(port).await {
        return Ok(());
    }
    std::fs::create_dir_all(profile_dir).map_err(|e| daemon_failure(format!("profile 目录创建失败: {e}")))?;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    let mut command = Command::new(browser_exe);
    command
        .arg(format!("--user-data-dir={}", profile_dir.display()))
        .arg(format!("--remote-debugging-port={port}"))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-session-crashed-bubble");
    if headless {
        command.arg("--headless=new");
    }
    let child = command
        .arg("about:blank")
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map_err(|e| daemon_failure(format!("浏览器拉起失败（{browser_exe}）: {e}")))?;
    std::mem::forget(child); // 守护进程语义：控制器不管它的死活
    // 冷启动（profile 首建/刚重建）在磁盘忙时可能拖过 15 秒——预算放宽到 40 秒
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(40);
    while tokio::time::Instant::now() < deadline {
        if debug_alive(port).await {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    Err(daemon_failure(format!("浏览器守护进程启动超时（端口 {port}）")))
}

/// CDP 单发一收：连 browser 端 ws、发一条方法、收同 id 的首个结果。
/// `session` 传 Some 时消息带上 sessionId（flatten 会话，页面级调用用）。
async fn cdp_session_call(
    port: u16,
    session: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value, RuntimeFailure> {
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .map_err(|e| daemon_failure(format!("localhost client: {e}")))?;
    let version: Value = http
        .get(format!("http://127.0.0.1:{port}/json/version"))
        .send()
        .await
        .map_err(|e| daemon_failure(format!("调试端口不可达: {e}")))?
        .json()
        .await
        .map_err(|e| daemon_failure(format!("调试端点响应异常: {e}")))?;
    let ws_url = version["webSocketDebuggerUrl"]
        .as_str()
        .ok_or_else(|| daemon_failure("调试端点缺少 webSocketDebuggerUrl"))?
        .to_string();

    let (mut stream, _) = tokio_tungstenite::connect_async(&ws_url)
        .await
        .map_err(|e| daemon_failure(format!("CDP 连接失败: {e}")))?;
    let mut request = json!({ "id": 1, "method": method, "params": params });
    if let Some(session) = session {
        request["sessionId"] = json!(session);
    }
    stream
        .send(Message::text(request.to_string()))
        .await
        .map_err(|e| daemon_failure(format!("CDP 发送失败: {e}")))?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        let timeout = tokio::time::sleep_until(deadline);
        tokio::select! {
            _ = timeout => return Err(daemon_failure("CDP 响应超时")),
            message = stream.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        let value: Value = serde_json::from_str(&text)
                            .map_err(|e| daemon_failure(format!("CDP 响应非 JSON: {e}")))?;
                        if value["id"].as_i64() == Some(1) {
                            if let Some(error) = value.get("error") {
                                return Err(daemon_failure(format!("CDP 错误: {error}")));
                            }
                            return Ok(value["result"].clone());
                        }
                        // 事件/其它 id 的消息：继续等
                    }
                    Some(Ok(_)) => continue,
                    Some(Err(error)) => return Err(daemon_failure(format!("CDP 通道错误: {error}"))),
                    None => return Err(daemon_failure("CDP 通道提前关闭")),
                }
            }
        }
    }
    Err(daemon_failure("CDP 响应超时"))
}

async fn cdp_call(port: u16, method: &str, params: Value) -> Result<Value, RuntimeFailure> {
    cdp_session_call(port, None, method, params).await
}

/// 读一页的 innerText：开新标签页 → 等渲染 → 收文本 → 关页。
/// 用于谷歌账号页这类"真实浏览器才肯给真页"的身份来源（纯协议请求会被
/// 反爬壳打发去登录页）。
pub async fn page_inner_text(port: u16, url: &str) -> Result<String, RuntimeFailure> {
    let created = cdp_call(port, "Target.createTarget", json!({ "url": url })).await?;
    let target_id = created["targetId"]
        .as_str()
        .ok_or_else(|| daemon_failure("createTarget 缺 targetId"))?
        .to_string();
    let read = async {
        tokio::time::sleep(std::time::Duration::from_millis(4500)).await;
        let attached = cdp_call(
            port,
            "Target.attachToTarget",
            json!({ "targetId": target_id, "flatten": true }),
        )
        .await?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or_else(|| daemon_failure("attachToTarget 缺 sessionId"))?;
        let value = cdp_session_call(
            port,
            Some(session),
            "Runtime.evaluate",
            json!({ "expression": "document.body ? document.body.innerText : ''",
                    "returnByValue": true }),
        )
        .await?;
        Ok(value["result"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_string())
    }
    .await;
    let _ = cdp_call(port, "Target.closeTarget", json!({ "targetId": target_id })).await;
    read
}

/// 从常驻浏览器收割全部 cookie（含 httpOnly 的 SID/HSID/SSID）。
pub async fn harvest_cookies(port: u16) -> Result<Vec<CdpCookie>, RuntimeFailure> {
    let result = cdp_call(port, "Storage.getCookies", json!({})).await?;
    let cookies = result["cookies"]
        .as_array()
        .ok_or_else(|| daemon_failure("Storage.getCookies 响应缺 cookies"))?;
    Ok(cookies
        .iter()
        .filter_map(|cookie| {
            Some(CdpCookie {
                name: cookie["name"].as_str()?.to_string(),
                value: cookie["value"].as_str()?.to_string(),
                domain: cookie["domain"].as_str().unwrap_or_default().to_string(),
            })
        })
        .collect())
}

/// 把罐子灌进常驻浏览器（CDP Storage.setCookies，httpOnly 可直写——2026-10-11
/// 实测通过）。这是"导入即登录"的落点：profile 从此持有登录态本体，粘贴的
/// cookie 是一次性种子。SAPISID 保持 JS 可读（页面要靠它算 SAPISIDHASH）。
pub async fn inject_cookies(port: u16, jar: &CookieJar) -> Result<(), RuntimeFailure> {
    fn push(cookies: &mut Vec<Value>, name: &str, value: &str, http_only: bool) {
        if value.is_empty() {
            return;
        }
        cookies.push(json!({
            "name": name, "value": value, "domain": ".google.com",
            "path": "/", "secure": true, "httpOnly": http_only,
        }));
    }
    let mut cookies = Vec::new();
    push(&mut cookies, "SAPISID", &jar.SAPISID, false);
    push(&mut cookies, "__Secure-1PSID", &jar.__Secure_1PSID, true);
    push(&mut cookies, "__Secure-3PSID", &jar.__Secure_3PSID, true);
    for (name, value) in &jar.extra {
        if name.starts_with("__Host-") {
            // __Host- 前缀铁律：宿主域、无 Domain 属性、路径 /
            cookies.push(json!({
                "name": name, "value": value, "url": COLAB_ORIGIN,
                "path": "/", "secure": true,
            }));
        } else {
            push(&mut cookies, name, value, true);
        }
    }
    cdp_call(port, "Storage.setCookies", json!({ "cookies": cookies }))
        .await
        .map(|_| ())
}

/// 优雅关闭常驻浏览器（profile 数据照常落盘）。
pub async fn close_daemon(port: u16) -> Result<(), RuntimeFailure> {
    cdp_call(port, "Browser.close", json!({})).await.map(|_| ())
}

/// CDP 收回来的一条 cookie（只留认账三要素）。
#[derive(Debug, Clone)]
pub struct CdpCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
}

/// 认账的 cookie 域：只要 .google.com 正主与 colab 本域。
/// 谷歌会塞 .google.com.sg 之类的寄生副本（同名不同值），混进罐里必 401。
pub fn good_domain(domain: &str) -> bool {
    domain == ".google.com" || domain == "google.com" || domain.ends_with("colab.research.google.com")
}

// ── WSL 账号浏览器（Linux profile 账号的守护：真登录的活卡住在 WSL 的
//    Linux Chrome 里；服务器部署后同构替换为原生 Linux Chrome） ──

pub const WSL_DISTRO: &str = "Ubuntu-Tianting";

/// 跑一段 WSL bash（tokio 异步，root 可选，带超时）。
async fn wsl_run(distro: &str, script: &str, root: bool, timeout_secs: u64) -> Result<String, RuntimeFailure> {
    use tokio::process::Command;
    let mut args = vec!["-d".to_string(), distro.to_string()];
    if root {
        args.extend(["-u".to_string(), "root".to_string()]);
    }
    args.extend(["-e".to_string(), "bash".to_string(), "-c".to_string(), script.to_string()]);
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(timeout_secs),
        Command::new("wsl").args(&args).output(),
    )
    .await
    .map_err(|_| wsl_failure(format!("wsl 超时（{timeout_secs}s）")))?
    .map_err(|e| wsl_failure(format!("wsl 调用失败: {e}")))?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// 探测 WSL 发行版：优先天庭专属，退回第一个已装发行版。
pub async fn wsl_detect_distro() -> Result<String, RuntimeFailure> {
    use tokio::process::Command;
    let probe = Command::new("wsl")
        .args(["-d", WSL_DISTRO, "-e", "true"])
        .output()
        .await;
    if let Ok(out) = probe {
        if out.status.success() {
            return Ok(WSL_DISTRO.to_string());
        }
    }
    let listing = Command::new("wsl")
        .args(["-l", "-q"])
        .output()
        .await
        .map_err(|e| wsl_failure(format!("wsl 调用失败: {e}")))?;
    let u16s: Vec<u16> = listing
        .stdout
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let first = String::from_utf16_lossy(&u16s)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .ok_or_else(|| wsl_failure("WSL 里没有任何发行版（先运行开通工具）"))?
        .to_string();
    Ok(first)
}

/// Windows 路径 → WSL 路径（C:\x\y → /mnt/c/x/y）。
pub fn wsl_path(win: &Path) -> String {
    let s = win.to_string_lossy().replace('\\', "/");
    let bytes = s.as_bytes();
    if s.len() >= 2 && bytes[1] == b':' {
        format!("/mnt/{}{}", (bytes[0] as char).to_ascii_lowercase(), &s[2..])
    } else {
        s
    }
}

/// profile 是 Chrome 布局（Linux 家族）→ 守护走 WSL。
pub fn profile_is_chrome_layout(profile: &Path) -> bool {
    profile.join("Default/Cookies").is_file()
}

/// WSL 侧拉起 Chrome + socat 转发：Chrome 只绑 WSL 回环，NAT 下 Windows 够
/// 不着；socat 桥绑 WSL 具体网卡 IP（bind 0.0.0.0 通配会与 Chrome 的回环绑定
/// 同端口互斥——2026-10-14 实测静默失败，桥形同虚设），Windows 侧经
/// localhostForwarding 直达。setsid 脱离会话——wsl.exe 退出后照活（真常驻）。
pub async fn wsl_spawn_chrome(distro: &str, profile_wsl: &str, port: u16) -> Result<(), RuntimeFailure> {
    if debug_alive(port).await {
        return Ok(());
    }
    let _ = wsl_run(
        distro,
        "which socat >/dev/null 2>&1 || apt-get install -y -qq socat",
        true,
        180,
    )
    .await;
    let script = format!(
        "setsid google-chrome --user-data-dir='{p}' --password-store=basic --no-first-run \
         --no-default-browser-check --no-sandbox --remote-debugging-port={port} \
         about:blank </dev/null >/dev/null 2>&1 & \
         setsid socat TCP-LISTEN:{port},bind=$(hostname -I | awk '{{print $1}}'),fork,reuseaddr \
         TCP:127.0.0.1:{port} </dev/null >/dev/null 2>&1 &",
        p = profile_wsl,
        port = port
    );
    let mut child = tokio::process::Command::new("wsl")
        .args(["-d", distro, "-u", "root", "-e", "bash", "-c", &script])
        .spawn()
        .map_err(|e| daemon_failure(format!("WSL 浏览器拉起失败: {e}")))?;
    std::mem::forget(child);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(40);
    while tokio::time::Instant::now() < deadline {
        if debug_alive(port).await {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    }
    Err(daemon_failure("WSL 浏览器调试端口就绪超时（40s）"))
}

/// WSL 侧优雅关停：CDP Browser.close（走转发）+ pkill 兜底（浏览器与转发都清）。
pub async fn wsl_stop_chrome(distro: &str, profile_wsl: &str, port: u16) -> Result<(), RuntimeFailure> {
    let _ = close_daemon(port).await;
    let _ = wsl_run(
        distro,
        &format!(
            "pkill -f 'user-data-dir={p}' ; pkill -f 'TCP-LISTEN:{port}'",
            p = profile_wsl,
            port = port
        ),
        true,
        15,
    )
    .await;
    Ok(())
}

/// 从谷歌账号页的 innerText 里提取（显示名, 邮箱）对：页面上每个邮箱行，
/// 它上面第一条非空行就是显示名。纯文本启发式，对谷歌改版有韧性。
pub fn parse_account_pairs(text: &str) -> Vec<(String, String)> {
    let email_re = regex::Regex::new(r"^[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-z]{2,}$").ok();
    let Some(email_re) = email_re else { return Vec::new() };
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let mut pairs = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if email_re.is_match(line) {
            let name = if index > 0 && !email_re.is_match(lines[index - 1]) {
                lines[index - 1].to_string()
            } else {
                String::new()
            };
            pairs.push((name, (*line).to_string()));
        }
    }
    pairs
}
