//! hosting 域·登录窗：把守护浏览器的一个标签页"种"进面板大窗。
//!
//! 通道（双向 WebSocket）：
//!   面板 → 天庭：{type:"mouse", ...} {type:"key", ...} {type:"resize"...}
//!   天庭 → 面板：{type:"frame", data:"<jpeg base64>", w, h} （screencast 帧）
//! 帧由 CDP `Page.startScreencast` 推送——画面静止零流量（用户血泪三训：
//! 卡/模糊/窜稀——screencast 只在变化时发帧，事件级注入不还原像素）。
//! 键鼠走 `Input.dispatchMouseEvent/dispatchKeyEvent` 原样注入，坐标按
//! 画布缩放比反算。日常操作不走这条窗（纯协议层），它只在"人在场"时存在：
//! 真登录、以及将来开机器的 reCAPTCHA。
//!
//! 生命周期：POST /daemon 已把浏览器拉起；GET /screen/{账号} 升级 ws，
//! 打开 colab 登录入口页开始推帧；连接断开自动停 screencast（浏览器照活）。

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use super::daemon;
use super::error::RuntimeFailure;
use super::handlers::hosting;
use crate::app::{Admin, AppState};

const LOGIN_URL: &str = "https://accounts.google.com/SignInOptions?continue=https%3A%2F%2Fcolab.research.google.com%2F";

/// CDP 长连的流类型（browser 级，TCP 直连调试口）。
type CdpStream = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// 升级入口：GET /api/hosting/accounts/{name}/screen。
/// 门槛在本签名上（Admin 提取器随 WS 握手跑 FromRequestParts，cookie 会带上来）：
/// 这扇窗=远程接管登录中的浏览器，比 cookie 罐敏感得多，绝不能裸奔。
pub async fn screen_socket(
    State(state): State<AppState>,
    _admin: Admin,
    Path(name): Path<String>,
    upgrade: WebSocketUpgrade,
) -> axum::response::Response {
    upgrade.on_upgrade(move |socket| session(state, name, socket))
}

async fn session(state: AppState, name: String, mut socket: WebSocket) {
    let hosting = match hosting(&state) {
        Ok(hosting) => hosting.clone(),
        Err(_) => return,
    };
    let state_hosting = hosting;
    if !state_hosting.accounts.has(&name) {
        let _ = socket.send(Message::text(json!({
            "type": "error", "message": "账号不存在"
        }).to_string())).await;
        return;
    }
    let port = state_hosting.accounts.port_for(&name);
    if !daemon::debug_alive(port).await {
        let _ = socket.send(Message::text(json!({
            "type": "error", "message": "守护浏览器没在跑（先点条目上的浏览器钮拉起）"
        }).to_string())).await;
        return;
    }

    // 连 browser 调试口的长连（与 cdp_call 的一问一答不同：这条要持续收帧）
    let ws_url = match browser_ws_url(port).await {
        Ok(url) => url,
        Err(error) => {
            let _ = socket.send(Message::text(json!({
                "type": "error", "message": error.to_string()
            }).to_string())).await;
            return;
        }
    };
    let (browser, _) = match tokio_tungstenite::connect_async(&ws_url).await {
        Ok(pair) => pair,
        Err(error) => {
            let _ = socket.send(Message::text(json!({
                "type": "error", "message": format!("CDP 连接失败: {error}")
            }).to_string())).await;
            return;
        }
    };
    let (mut sink, mut stream) = browser.split();

    // 开登录入口页并 attach（flatten 会话；页面事件与 screencast 都走这条）
    let opened = rpc(&mut sink, &mut stream, None, "Target.createTarget", json!({
        "url": LOGIN_URL,
    })).await;
    let Some(target_id) = opened.get("result").and_then(|r| r["targetId"].as_str()).map(str::to_string) else {
        let _ = socket.send(Message::text(json!({
            "type": "error", "message": "登录页创建失败"
        }).to_string())).await;
        return;
    };
    let attached = rpc(&mut sink, &mut stream, None, "Target.attachToTarget", json!({
        "targetId": target_id, "flatten": true,
    })).await;
    let session_id = attached
        .get("result")
        .and_then(|r| r["sessionId"].as_str())
        .map(str::to_string)
        .unwrap_or_default();

    // 会话内启动 screencast：帧按需推（每帧独立、maxWidth/Height 跟画布走）
    let _ = rpc(
        &mut sink,
        &mut stream,
        Some(&session_id),
        "Page.enable",
        json!({}),
    )
    .await;
    let _ = rpc(
        &mut sink,
        &mut stream,
        Some(&session_id),
        "Page.startScreencast",
        json!({ "format": "jpeg", "quality": 80, "maxWidth": 1400, "maxHeight": 900, "everyNthFrame": 1 }),
    )
    .await;

    let (mut out, mut inbound) = socket.split();
    let mut breath = 0u64;
    loop {
        tokio::select! {
            // CDP → 面板：screencast 帧转 JSON 帧
            message = stream.next() => {
                match message {
                    Some(Ok(WsMessage::Text(text))) => {
                        let frame: Value = match serde_json::from_str(&text) {
                            Ok(value) => value,
                            Err(_) => continue,
                        };
                        if frame["method"].as_str() == Some("Page.screencastFrame") {
                            let params = &frame["params"];
                            let data = params["data"].as_str().unwrap_or_default();
                            let metadata = &params["metadata"];
                            let payload = json!({
                                "type": "frame",
                                "data": data,
                                "w": metadata["deviceWidth"].as_i64().unwrap_or(0),
                                "h": metadata["deviceHeight"].as_i64().unwrap_or(0),
                            });
                            if out.send(Message::text(payload.to_string())).await.is_err() {
                                break; // 面板侧断开
                            }
                            // 每帧必须 ack，screencast 才会推下一帧
                            let _ = rpc(&mut sink, &mut stream, Some(&session_id), "Page.screencastFrameAck",
                                json!({ "sessionId": params["sessionId"].as_i64().unwrap_or(0) })).await;
                        }
                    }
                    Some(Ok(WsMessage::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
            // 面板 → CDP：键鼠事件原样注入（坐标按 deviceWidth 反算）
            message = inbound.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        let Ok(event) = serde_json::from_str::<Value>(&text) else { continue };
                        let kind = event["type"].as_str().unwrap_or_default();
                        let method = match kind {
                            "mouse" => "Input.dispatchMouseEvent",
                            "key" => "Input.dispatchKeyEvent",
                            "wheel" => "Input.dispatchMouseEvent",
                            _ => continue,
                        };
                        let mut params = event.get("params").cloned().unwrap_or(json!({}));
                        if kind == "wheel" {
                            params["type"] = json!("mouseWheel");
                        }
                        if rpc(&mut sink, &mut stream, Some(&session_id), method, params)
                            .await
                            .get("error")
                            .is_some()
                        {
                            // 注入失败不致命：下一帧会给出真实状态
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
            // 保活滴答：既防代理掐空闲连接，也驱动心跳日志（每分钟一条）
            _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {
                breath += 1;
                if out.send(Message::text(json!({ "type": "ping", "n": breath }).to_string())).await.is_err() {
                    break;
                }
            }
        }
    }

    // 收尾：停 screencast、关登录页（浏览器照活——工人退场，账号不退场）
    let _ = rpc(&mut sink, &mut stream, Some(&session_id), "Page.stopScreencast", json!({})).await;
    let _ = rpc(&mut sink, &mut stream, None, "Target.closeTarget", json!({ "targetId": target_id })).await;
    let _ = sink.close().await;
    tracing::info!(account = %name, "登录窗收场（screencast 停，登录页关）");
}

/// CDP 长连上的单发一收（带 sessionId 路由；与 cdp_call 不同：连接不关）。
/// 等回包途中撞见 screencast 帧必须就地 ack——帧不 ack，Chrome 就停推下一帧，
/// 大窗画面冻结（帧从这条 stream 被"偷"走后主循环永远见不到，实测的坑）。
fn rpc<'a>(
    sink: &'a mut futures_util::stream::SplitSink<CdpStream, WsMessage>,
    stream: &'a mut futures_util::stream::SplitStream<CdpStream>,
    session: Option<&str>,
    method: &str,
    params: Value,
) -> impl std::future::Future<Output = Value> + 'a {
    let request = {
        let mut request = json!({ "id": next_id(), "method": method, "params": params });
        if let Some(session) = session {
            request["sessionId"] = json!(session);
        }
        WsMessage::text(request.to_string())
    };
    async move {
        if sink.send(request).await.is_err() {
            return json!({ "error": "sink closed" });
        }
        loop {
            match tokio::time::timeout(std::time::Duration::from_secs(8), stream.next()).await {
                Ok(Some(Ok(WsMessage::Text(text)))) => {
                    let frame: Value = match serde_json::from_str(&text) {
                        Ok(value) => value,
                        Err(_) => continue,
                    };
                    // 只认响应（有 id 的）；screencast 帧顺手 ack 后跳过——
                    // 它们由主循环消费，这里等的是请求的回包
                    if frame.get("id").is_some_and(|id| id.is_i64()) {
                        return frame;
                    }
                    if frame["method"].as_str() == Some("Page.screencastFrame") {
                        let ack = json!({
                            "sessionId": frame["params"]["sessionId"].as_i64().unwrap_or(0)
                        });
                        let _ = sink
                            .send(WsMessage::text(
                                json!({ "id": next_id(), "method": "Page.screencastFrameAck", "params": ack })
                                    .to_string(),
                            ))
                            .await;
                    }
                }
                Ok(Some(Ok(_))) => continue,
                Ok(Some(Err(_))) | Ok(None) | Err(_) => return json!({ "error": "CDP 通道断开/超时" }),
            }
        }
    }
}

fn next_id() -> i64 {
    use std::sync::atomic::{AtomicI64, Ordering};
    static NEXT: AtomicI64 = AtomicI64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// browser 级调试口的 ws 地址（与 cdp_session_call 同源，直连不走代理）。
async fn browser_ws_url(port: u16) -> Result<String, RuntimeFailure> {
    use super::daemon::local_client;
    let client = local_client().ok_or_else(|| RuntimeFailure::Daemon("本机 HTTP 客户端构建失败".into()))?;
    let version: Value = client
        .get(format!("http://127.0.0.1:{port}/json/version"))
        .send()
        .await
        .map_err(|e| RuntimeFailure::Daemon(format!("调试端口不可达: {e}")))?
        .json()
        .await
        .map_err(|e| RuntimeFailure::Daemon(format!("调试端点响应异常: {e}")))?;
    version["webSocketDebuggerUrl"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| RuntimeFailure::Daemon("调试端点缺少 webSocketDebuggerUrl".into()))
}
