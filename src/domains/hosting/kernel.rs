//! hosting 域·内核层：在 Colab 运行时里执行代码。
//!
//! 两件事共用这一个能力：
//! - **保活**：Colab 按内核活动判空闲（约 90 分钟回收），定期 exec 一次即活；
//! - **装机**：ComfyUI 的安装/启动脚本就是一段 Python，经这里跑。
//!
//! 认证形态（2026-11-18 实测）：运行时端口代理只认
//! `?colab-runtime-proxy-token=<JWT>` 查询参数，裸 cookie 一律 404。
//!
//! 出口必须与账号浏览器同一条 IP：调用方传槽位 mihomo 的 mixed 端口。
//! WS 走 HTTP CONNECT 隧道 + rustls TLS（tokio-tungstenite 的 connect_async
//! 不会用代理，这里手写，保证和 HTTP 请求走同一个出口）。

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

type WsStream = tokio_tungstenite::WebSocketStream<
    tokio_rustls::client::TlsStream<TcpStream>,
>;

/// RFC 3986 百分号编码（JWT 里的 `+`/`/`/`=` 必须编码，否则查询参数解析错）。
fn urlencode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// 一次执行的产出：stdout 文本（含 execute_result 的值）。
#[derive(Debug, Clone, Default)]
pub struct ExecOutput {
    pub stdout: String,
    pub error: Option<String>,
}

/// 内核客户端：一个 HTTP 客户端（走槽位代理）+ WS 连接能力。
pub struct KernelClient {
    http: reqwest::Client,
    /// 槽位内核 mixed 端口（`127.0.0.1:292xx`）；None = 直连（仅测试）
    proxy: Option<String>,
}

impl KernelClient {
    pub fn new(proxy: Option<&str>) -> Result<Self, String> {
        // rustls 0.23 要求显式选加密后端（tokio-rustls 默认 aws-lc-rs）。
        // 不装的话第一次 TLS 握手会 panic：CryptoProvider 未确定。
        let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider()
            .install_default();
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .no_proxy()
            // 这两个端点只认 HTTP/1.1：reqwest 默认协商 h2，会拿到
            // Google 的 404 错误页（实测 2026-11-18）
            .http1_only();
        if let Some(url) = proxy {
            let parsed = reqwest::Proxy::all(format!("http://{url}"))
                .map_err(|e| format!("代理配置无效（{url}）：{e}"))?;
            builder = builder.proxy(parsed);
        }
        let http = builder.build().map_err(|e| e.to_string())?;
        Ok(Self {
            http,
            proxy: proxy.map(str::to_string),
        })
    }

    /// 建/复用 Jupyter session（内核）。返回 (kernel_id, session_id)。
    /// 已存在同名内核时 Jupyter 会新建一个——调用方应缓存并复用。
    pub async fn create_kernel(&self, runtime_url: &str, jwt: &str) -> Result<(String, String), String> {
        let token = urlencode(jwt);
        let response = self
            .http
            .post(format!("{runtime_url}/api/sessions?colab-runtime-proxy-token={token}"))
            .json(&json!({ "path": "probe.ipynb", "name": "python3", "type": "notebook" }))
            .send()
            .await
            .map_err(|e| format!("建内核请求失败: {e}"))?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!("建内核 HTTP {status}: {}", &text[..text.len().min(160)]));
        }
        let value: Value = serde_json::from_str(&text).map_err(|e| format!("内核响应解析失败: {e}"))?;
        let kernel_id = value["kernel"]["id"]
            .as_str()
            .ok_or("内核响应缺 kernel.id")?
            .to_string();
        let session_id = value["id"].as_str().ok_or("内核响应缺 id")?.to_string();
        Ok((kernel_id, session_id))
    }

    /// 列出现有内核（保活优先复用，避免每次 tick 都新建 session 累积垃圾）。
    pub async fn list_kernels(&self, runtime_url: &str, jwt: &str) -> Result<Vec<String>, String> {
        let url = format!(
            "{runtime_url}/api/kernels?colab-runtime-proxy-token={}",
            urlencode(jwt)
        );
        let response = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("列内核请求失败: {e}"))?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!("列内核 HTTP {status}: {}", &text[..text.len().min(160)]));
        }
        let value: Value = serde_json::from_str(&text).map_err(|e| format!("内核列表解析失败: {e}"))?;
        Ok(value
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item["id"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// 连内核 WS（CONNECT 隧道 + TLS + 握手）。
    async fn connect_ws(
        &self,
        host: &str,
        path: &str,
    ) -> Result<WsStream, String> {
        let port = 443u16;
        // 1) TCP：有代理就连代理，否则直连目标
        let tcp = match &self.proxy {
            Some(proxy) => {
                let mut stream = TcpStream::connect(proxy)
                    .await
                    .map_err(|e| format!("连代理失败（{proxy}）: {e}"))?;
                let connect = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n");
                stream
                    .write_all(connect.as_bytes())
                    .await
                    .map_err(|e| format!("代理 CONNECT 发送失败: {e}"))?;
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                // 读到空行结束（简单逐字节，CONNECT 响应很短）
                loop {
                    let n = stream
                        .read(&mut byte)
                        .await
                        .map_err(|e| format!("读取代理响应失败: {e}"))?;
                    if n == 0 {
                        return Err("代理在 CONNECT 响应前断开".to_string());
                    }
                    head.push(byte[0]);
                    if head.ends_with(b"\r\n\r\n") {
                        break;
                    }
                    if head.len() > 8192 {
                        return Err("代理 CONNECT 响应头过长".to_string());
                    }
                }
                let head_text = String::from_utf8_lossy(&head);
                if !head_text.contains(" 200") {
                    return Err(format!("代理拒绝 CONNECT: {}", head_text.lines().next().unwrap_or("")));
                }
                stream
            }
            None => TcpStream::connect((host, port))
                .await
                .map_err(|e| format!("连目标失败（{host}:{port}）: {e}"))?,
        };
        // 2) TLS（Colab 用公共 CA，webpki 根证书够）
        let mut roots = tokio_rustls::rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = tokio_rustls::rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let server_name = tokio_rustls::rustls::pki_types::ServerName::try_from(host.to_string())
            .map_err(|e| format!("SNI 主机名无效（{host}）: {e}"))?;
        let tls = tokio_rustls::TlsConnector::from(std::sync::Arc::new(config))
            .connect(server_name, tcp)
            .await
            .map_err(|e| format!("TLS 握手失败: {e}"))?;
        // 3) WS 握手
        let (ws, _) = tokio_tungstenite::client_async(format!("wss://{host}{path}"), tls)
            .await
            .map_err(|e| format!("WS 握手失败: {e}"))?;
        Ok(ws)
    }

    /// 在指定内核里执行一段代码，收 stdout（最多等到 idle 或超时）。
    pub async fn exec(
        &self,
        runtime_url: &str,
        jwt: &str,
        kernel_id: &str,
        session_id: &str,
        code: &str,
    ) -> Result<ExecOutput, String> {
        let host = runtime_url
            .split("//")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .ok_or("运行时地址解析失败")?
            .to_string();
        let token = urlencode(jwt);
        let path = format!(
            "/api/kernels/{kernel_id}/channels?session_id={session_id}&colab-runtime-proxy-token={token}"
        );
        let mut ws = self.connect_ws(&host, &path).await?;

        let msg_id = format!("exec-{}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0));
        let request = json!({
            "header": {
                "msg_id": msg_id, "username": "", "session": session_id,
                "msg_type": "execute_request", "version": "5.3",
            },
            "parent_header": {},
            "metadata": {},
            "content": {
                "code": code, "silent": false, "store_history": false,
                "user_expressions": {}, "allow_stdin": false, "stop_on_error": true,
            },
            "channel": "shell",
            "buffers": [],
        });
        ws.send(Message::Text(request.to_string()))
            .await
            .map_err(|e| format!("发送执行请求失败: {e}"))?;

        let mut output = ExecOutput::default();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                let _ = ws.close(None).await;
                return Err("执行超时（60s）".to_string());
            }
            let next = tokio::time::timeout(remaining, ws.next()).await;
            let Ok(Some(Ok(message))) = next else {
                // 超时或对端断开：已收到的输出仍然有价值
                break;
            };
            let Message::Text(text) = message else { continue };
            tracing::debug!(bytes = text.len(), "内核 WS 收到消息");
            let Ok(frame) = serde_json::from_str::<Value>(&text) else { continue };
            // **只认自己这次请求的消息**：同一内核上浏览器也在跑代码，
            // 它的 status busy/idle 会广播到这个连接。不校验 parent 就会
            // 被浏览器的 idle 骗停（2026-11-18 实测：输出永远为空）。
            let parent = frame["parent_header"]["msg_id"].as_str().unwrap_or_default();
            if parent != msg_id {
                continue;
            }
            let Some(kind) = frame
                .get("header")
                .and_then(|h| h["msg_type"].as_str())
                .or_else(|| frame["msg_type"].as_str())
            else {
                continue;
            };
            match kind {
                "stream" => {
                    if let Some(text) = frame["content"]["text"].as_str() {
                        output.stdout.push_str(text);
                    }
                }
                "execute_result" => {
                    if let Some(text) = frame["content"]["data"]["text/plain"].as_str() {
                        output.stdout.push_str(text);
                        output.stdout.push('\n');
                    }
                }
                "error" => {
                    let name = frame["content"]["ename"].as_str().unwrap_or("Error");
                    let value = frame["content"]["evalue"].as_str().unwrap_or("");
                    output.error = Some(format!("{name}: {value}"));
                }
                "status" => {
                    if frame["content"]["execution_state"].as_str() == Some("idle") {
                        break;
                    }
                }
                _ => {}
            }
        }
        let _ = ws.close(None).await;
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_proxy_is_rejected() {
        assert!(KernelClient::new(Some("不是 URL")).is_err());
        assert!(KernelClient::new(Some("127.0.0.1:29201")).is_ok());
    }

    #[test]
    fn runtime_host_parsing() {
        let url = "https://8080-m-s-kkb-usw1c1-101j4vndp3km1-c.us-west1-1.prod.colab.dev";
        let host = url.split("//").nth(1).and_then(|r| r.split('/').next()).unwrap();
        assert_eq!(host, "8080-m-s-kkb-usw1c1-101j4vndp3km1-c.us-west1-1.prod.colab.dev");
    }
}
