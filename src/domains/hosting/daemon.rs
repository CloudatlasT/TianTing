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

/// 本机直连客户端（CDP 调试口）：全站共享一个，不再每调用现建。
/// 构建失败返回 None——调用点按"调试口不可达"处理，不 panic。
pub(crate) fn local_client() -> Option<&'static reqwest::Client> {
    static CLIENT: std::sync::OnceLock<Option<reqwest::Client>> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(3))
                .build()
                .ok()
        })
        .as_ref()
}

/// 浏览器定位：hosting.json 的 browser 最优先——服务器写本机 chrome 路径
/// （或不写，走缺省探测），开发机写 "wsl:<发行版>"（见 spawn_daemon）。
pub fn detect_browser(configured: Option<&str>) -> Option<String> {
    if let Some(path) = configured {
        if path.starts_with("wsl:") || Path::new(path).is_file() {
            return Some(path.to_string());
        }
    }
    let candidates = [
        "/usr/bin/google-chrome",
        "/usr/bin/google-chrome-stable",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
    ];
    candidates
        .into_iter()
        .find(|path| Path::new(path).is_file())
        .map(str::to_string)
}

/// 调试端口是否有浏览器在听（GET /json/version，直连不走代理）。
pub async fn debug_alive(port: u16) -> bool {
    let Some(client) = local_client() else {
        return false;
    };
    let url = format!("http://127.0.0.1:{port}/json/version");
    matches!(client.get(&url).send().await, Ok(response) if response.status().is_success())
}

/// 拉起常驻浏览器（detached：本进程退出它照活），等调试端口就绪。
/// 单一路径，一个世界：browser 是本机浏览器可执行文件（Linux 服务器 =
/// google-chrome），或开发机的 "wsl:<发行版>"——经 WSL 拉起同构的 Linux
/// Chrome（Linux 加密 profile 只有 Linux Chrome 解得开；Windows 本机浏览器
/// 对这些 profile 是文盲，开发也不假手它）。
/// headless=true 用于无人值守场景——零可见窗口；有头模式留给"人到场"。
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
    if let Some(distro) = browser_exe.strip_prefix("wsl:") {
        return spawn_wsl_chrome(distro, profile_dir, port, headless).await;
    }
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    let mut command = Command::new(browser_exe);
    command
        .arg(format!("--user-data-dir={}", profile_dir.display()))
        .arg(format!("--remote-debugging-port={port}"))
        .arg("--password-store=basic") // 不绑系统钥匙串：服务器无头环境无钥匙环可绑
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
    wait_debug_ready(port, 40).await
}

/// 等调试端口就绪（冷启动首建 profile 时磁盘忙可能拖很久）。
async fn wait_debug_ready(port: u16, secs: u64) -> Result<(), RuntimeFailure> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(secs);
    while tokio::time::Instant::now() < deadline {
        if debug_alive(port).await {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    }
    Err(daemon_failure(format!("浏览器调试端口就绪超时（{secs}s，端口 {port}）")))
}

/// CDP 单发一收：连 browser 端 ws、发一条方法、收同 id 的首个结果。
/// `session` 传 Some 时消息带上 sessionId（flatten 会话，页面级调用用）。
async fn cdp_session_call(
    port: u16,
    session: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value, RuntimeFailure> {
    let client = local_client().ok_or_else(|| daemon_failure("本机 HTTP 客户端构建失败"))?;
    let version: Value = client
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

/// 访问一页并停留：开新标签 → 停留 dwell_ms（给页面交互/DBSC 轮换留时间）→
/// 关页。管家呼吸用——活卡保鲜的物理动作（谷歌在页面交互中下发新票）。
pub async fn page_visit(port: u16, url: &str, dwell_ms: u64) -> Result<(), RuntimeFailure> {
    let created = cdp_call(port, "Target.createTarget", json!({ "url": url })).await?;
    let target_id = created["targetId"]
        .as_str()
        .ok_or_else(|| daemon_failure("createTarget 缺 targetId"))?
        .to_string();
    tokio::time::sleep(std::time::Duration::from_millis(dwell_ms)).await;
    let _ = cdp_call(port, "Target.closeTarget", json!({ "targetId": target_id })).await;
    Ok(())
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

// ── dev 启动通道：browser 写作 "wsl:<发行版>" 时经 wsl.exe 拉起 WSL 里的
//    Linux Chrome——与服务器同构（同为 Linux Chrome，Linux 加密 profile 只有
//    它解得开）。仅开发机用；服务器上 browser 就是本机 chrome，此通道零感知。

/// Windows 路径 → WSL 路径（C:\x\y → /mnt/c/x/y）。
fn wsl_path(win: &Path) -> String {
    let s = win.to_string_lossy().replace('\\', "/");
    let bytes = s.as_bytes();
    if s.len() >= 2 && bytes[1] == b':' {
        format!("/mnt/{}{}", (bytes[0] as char).to_ascii_lowercase(), &s[2..])
    } else {
        s
    }
}

/// 跑一段 WSL bash（tokio 异步，root，带超时）。
async fn wsl_run(distro: &str, script: &str, timeout_secs: u64) -> Result<String, RuntimeFailure> {
    use tokio::process::Command;
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(timeout_secs),
        Command::new("wsl")
            .args(["-d", distro, "-u", "root", "-e", "bash", "-c", script])
            .output(),
    )
    .await
    .map_err(|_| wsl_failure(format!("wsl 超时（{timeout_secs}s）")))?
    .map_err(|e| wsl_failure(format!("wsl 调用失败: {e}")))?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// dev 通道拉起：WSL 里的 Linux Chrome + socat 转发。Chrome 只绑 WSL 回环，
/// socat 桥绑 WSL 具体网卡 IP（bind 0.0.0.0 通配会与 Chrome 的回环绑定同端口
/// 互斥——2026-10-14 实测静默失败），Windows 侧经 localhostForwarding 直达。
/// setsid 脱离会话——wsl.exe 退出后照活（真常驻）。
async fn spawn_wsl_chrome(distro: &str, profile_dir: &Path, port: u16, headless: bool) -> Result<(), RuntimeFailure> {
    let profile_wsl = wsl_path(profile_dir);
    let _ = wsl_run(
        distro,
        "which socat >/dev/null 2>&1 || apt-get install -y -qq socat",
        180,
    )
    .await;
    let script = format!(
        "setsid google-chrome --user-data-dir='{p}' --password-store=basic --no-first-run \
         --no-default-browser-check --no-sandbox {h} --remote-debugging-port={port} \
         about:blank </dev/null >/dev/null 2>&1 & \
         setsid socat TCP-LISTEN:{port},bind=$(hostname -I | awk '{{print $1}}'),fork,reuseaddr \
         TCP:127.0.0.1:{port} </dev/null >/dev/null 2>&1 & \
         for i in $(seq 1 60); do curl -s -o /dev/null --max-time 1 \
         http://127.0.0.1:{port}/json/version && break; sleep 0.5; done; true",
        p = profile_wsl,
        h = if headless { "--headless=new" } else { "" },
        port = port
    );
    let child = tokio::process::Command::new("wsl")
        .args(["-d", distro, "-u", "root", "-e", "bash", "-c", &script])
        .spawn()
        .map_err(|e| daemon_failure(format!("WSL 浏览器拉起失败: {e}")))?;
    std::mem::forget(child);
    wait_debug_ready(port, 40).await
}

/// 关停常驻浏览器：CDP 优雅关（profile 照常落盘）+ 僵死兜底（按 user-data-dir
/// 清残留；dev 通道连 socat 桥一起清）。
pub async fn stop_daemon(browser: Option<&str>, profile_dir: &Path, port: u16) -> Result<(), RuntimeFailure> {
    let _ = close_daemon(port).await;
    if !debug_alive(port).await {
        return Ok(());
    }
    match browser.and_then(|b| b.strip_prefix("wsl:").map(str::to_string)) {
        Some(distro) => {
            let profile_wsl = wsl_path(profile_dir);
            wsl_run(
                &distro,
                &format!(
                    "pkill -f 'user-data-dir={p}' ; pkill -f 'TCP-LISTEN:{port}'",
                    p = profile_wsl,
                    port = port
                ),
                15,
            )
            .await
            .map(|_| ())
        }
        None => {
            #[cfg(target_os = "linux")]
            {
                std::process::Command::new("pkill")
                    .arg("-f")
                    .arg(format!("--user-data-dir={}", profile_dir.display()))
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| daemon_failure(format!("pkill 失败: {e}")))
            }
            #[cfg(not(target_os = "linux"))]
            Ok(()) // Windows 开发机：僵死兜底手动处理，健康路径 Browser.close 已够
        }
    }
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
