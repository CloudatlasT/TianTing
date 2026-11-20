//! hosting 域·登录窗：把账号浏览器的一个标签页"种"进面板取景框。
//!
//! 通道（单向为主的双向 WebSocket）：
//!   天庭 → 面板：{type:"frame", data:"<jpeg base64>", w, h}（screencast 帧）
//!                {type:"error", message} / {type:"ping", n}
//!   面板 → 天庭：{type:"mouse"/"key"/"wheel", params:{...}}（原样注入 CDP）
//! 帧由 CDP `Page.startScreencast` 推送（变化才发帧）+ 双截图泵兜底
//! （Xvfb 软渲染下注入小变化零 screencast 帧，两条独立连接并发截图 ≈30fps）；
//! 键鼠走 `Input.dispatchMouseEvent/dispatchKeyEvent`，即发不等回包。
//! 这扇窗只在"人在场"时存在：真登录、以及将来开机器的 reCAPTCHA。
//!
//! 生命周期：POST session 已把浏览器拉起；GET screen 升级 ws，打开登录
//! 入口页开始推帧；连接断开自动停 screencast（浏览器照活——账号不退场）。

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::app::{Admin, AppState};

// 谷歌登录常青路径（SignInOptions 已下线返回 404，实测的坑）；
// continue 直指 colab——登录完成落回内容页
const LOGIN_URL: &str =
    "https://accounts.google.com/ServiceLogin?continue=https%3A%2F%2Fcolab.research.google.com%2F";
/// 已登录账号的内容页（登录 continue 的落点）——接屏进内容，不是又见登录页。
const CONTENT_URL: &str = "https://colab.research.google.com/";

/// CDP 长连的流类型（browser 级，TCP 直连调试口）。
type CdpStream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// 升级入口（正式账号）：GET /api/hosting/accounts/{id}/screen。
/// 门槛在本签名上（Admin 提取器随 WS 握手跑）：
/// 这扇窗=远程接管登录中的浏览器，比 cookie 罐敏感得多，绝不能裸奔。
pub async fn account_screen_socket(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<u32>,
    upgrade: WebSocketUpgrade,
) -> Response {
    upgrade.on_upgrade(move |socket| account_session(state, id, socket))
}

/// 升级入口（临时登录会话）：GET /api/hosting/sessions/{id}/screen。
pub async fn temp_screen_socket(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<u32>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let port = state
        .hosting
        .temp_sessions
        .lock()
        .expect("temp lock")
        .get(&id)
        .map(|s| s.port);
    match port {
        // 临时会话必然未登录：开登录页
        Some(port) => upgrade.on_upgrade(move |socket| session_at(port, LOGIN_URL, socket)),
        None => axum::http::StatusCode::NOT_FOUND.into_response(),
    }
}

async fn account_session(state: AppState, id: u32, mut socket: WebSocket) {
    let port = super::handlers::session_port(id);
    // 点条目 = 要看画面。浏览器没跑就顺手拉起（前端台账状态可能是脏的缓存，
    // 不能指望它先 POST）；真拉不起来才把一句人话发给名称牌
    if !super::browser::BrowserRuntime::alive(port).await {
        if let Err(error) = super::handlers::ensure_browser(&state, id).await {
            tracing::warn!(account = id, message = %error.message, "接屏前拉起浏览器失败");
            let _ = socket
                .send(Message::text(
                    json!({ "type": "error", "message": error.message }).to_string(),
                ))
                .await;
            return;
        }
    }
    // 开屏页按「活的登录态」分流，不看文件存在性。jar 存在只证明曾经收割过，
    // 证明不了会话还活着——踩过的坑：罐齐、profile 在，会话早被 Google 判死，
    // 点开却开内容页，用户对着空白发呆且没有任何提示。这里实时问 CDP 要
    // SID + SAPISID，活着才开内容页，否则直接给登录页（该重登就重登）。
    // 账号接屏一律先给内容页：profile 有登录态就是登录态，没登录态时
    // colab 自己会跳登录页。不再用 has_live_session 二选一——那个探活
    // 依赖 CDP 时序，刚拉起/渲染忙时误判会直接给登录页（明明登录着）。
    let url = CONTENT_URL;
    // 登录落罐守望：人在画面前完成登录后往往直接切走/断网，收场那一次收割
    // 可能赶不上（WS 已断、浏览器还活着但没人再收）。接屏期间每 15s 看一次，
    // 三段齐且与旧罐不同就立刻落盘——下次 spawn 注回的就是新会话。
    let watcher = {
        let store = state.hosting.store.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                let Ok(Some(jar)) = harvest_cookies(port).await else {
                    continue;
                };
                let same = store
                    .read_jar(id)
                    .ok()
                    .flatten()
                    .is_some_and(|old| {
                        old.secure_1psid == jar.secure_1psid && old.sapisid == jar.sapisid
                    });
                if same {
                    continue;
                }
                if store.write_jar(id, &jar).is_ok() {
                    tracing::info!(
                        account = id,
                        extra = jar.extra.len(),
                        "登录落罐（接屏期间）"
                    );
                    // 罐只是线索，profile 才是灾备：落罐同时打一份快照。
                    // 放阻塞线程跑，几十 MB 的 tar 不能挡住帧转发
                    let store_for_snapshot = store.clone();
                    tokio::spawn(async move {
                        let outcome = tokio::task::spawn_blocking(move || {
                            store_for_snapshot.snapshot_profile(id)
                        })
                        .await;
                        match outcome {
                            Ok(Ok(bytes)) => {
                                tracing::info!(account = id, bytes, "profile 快照完成")
                            }
                            Ok(Err(error)) => {
                                tracing::warn!(account = id, %error, "profile 快照失败")
                            }
                            Err(error) => {
                                tracing::warn!(account = id, %error, "profile 快照任务异常")
                            }
                        }
                    });
                }
            }
        })
    };
    session_at(port, url, socket).await;
    watcher.abort();
    // 接屏收场后再收一次：补上守望间隔内刚完成的登录。浏览器活着才收；
    // 失败不致命（下次接屏再收）
    if super::browser::BrowserRuntime::alive(port).await {
        match harvest_cookies(port).await {
            Ok(Some(jar)) => {
                // 只在会话真的变了时才落盘 + 快照：守望那段可能刚写过，
                // 每次接屏结束都重打几十 MB 的 tar 没有必要
                let changed = state
                    .hosting
                    .store
                    .read_jar(id)
                    .ok()
                    .flatten()
                    .map(|old| {
                        old.secure_1psid != jar.secure_1psid || old.sapisid != jar.sapisid
                    })
                    .unwrap_or(true);
                if changed {
                    let _ = state.hosting.store.write_jar(id, &jar);
                    tracing::info!(account = id, "接屏收场落罐");
                    let store = state.hosting.store.clone();
                    let _ = tokio::task::spawn_blocking(move || store.snapshot_profile(id)).await;
                }
            }
            Ok(None) => {}
            Err(error) => tracing::warn!(account = id, %error, "收罐失败"),
        }
    }
}

/// 接屏核心：连指定调试口的浏览器，开页推帧（正式账号与临时会话共用）。
/// 页优先复用浏览器里现成的（切回来接着看，状态不丢）；没有才按 url 新开。
async fn session_at(port: u16, url: &'static str, mut socket: WebSocket) {
    // 连 browser 调试口的长连（与一问一答的 CDP 调用不同：这条要持续收帧）
    let ws_url = match browser_ws_url(port).await {
        Ok(url) => url,
        Err(error) => {
            let _ = socket
                .send(Message::text(
                    json!({ "type": "error", "message": error }).to_string(),
                ))
                .await;
            return;
        }
    };
    let (browser, _) = match tokio_tungstenite::connect_async(&ws_url).await {
        Ok(pair) => pair,
        Err(error) => {
            let _ = socket
                .send(Message::text(
                    json!({ "type": "error", "message": format!("CDP 连接失败: {error}") })
                        .to_string(),
                ))
                .await;
            return;
        }
    };
    let (mut sink, mut stream) = browser.split();

    // 复用现成页，只有浏览器里**一个 page 都没有**时才开新页。
    // 内容页优先（切回来接着看，页面状态原样）；初始空白页则复用并导航过去。
    let reuse = find_reusable_page(&mut sink, &mut stream, port).await;
    let (target_id, needs_navigate) = match reuse {
        Some(page) => (page.target_id, page.needs_navigate),
        None => {
            let opened = rpc(
                &mut sink,
                &mut stream,
                None,
                "Target.createTarget",
                json!({ "url": url }),
            )
            .await;
            let Some(target_id) = opened
                .get("result")
                .and_then(|r| r["targetId"].as_str())
                .map(str::to_string)
            else {
                let _ = socket
                    .send(Message::text(
                        json!({ "type": "error", "message": "接屏页创建失败" }).to_string(),
                    ))
                    .await;
                return;
            };
            (target_id, false)
        }
    };
    let attached = rpc(
        &mut sink,
        &mut stream,
        None,
        "Target.attachToTarget",
        json!({
            "targetId": target_id, "flatten": true,
        }),
    )
    .await;
    let session_id = attached
        .get("result")
        .and_then(|r| r["sessionId"].as_str())
        .map(str::to_string)
        .unwrap_or_default();

    // 手机 UA 必须显式给（设备模拟不带 UA 替换）：桌面 UA 下谷歌登录页给
    // 450px 宽的桌面卡片布局，393 视口装不下 → 页面横向溢出 → 聚焦输入框
    // 时浏览器自动横滚 → 卡片左缘被裁出画面（用户实测的裁切根因）
    let _ = rpc(
        &mut sink,
        &mut stream,
        Some(&session_id),
        "Emulation.setDeviceMetricsOverride",
        json!({
            "width": 393, "height": 917, "deviceScaleFactor": 2, "mobile": true,
            "screenOrientation": { "type": "portraitPrimary", "angle": 0 },
        }),
    )
    .await;
    let _ = rpc(
        &mut sink,
        &mut stream,
        Some(&session_id),
        "Network.setUserAgentOverride",
        json!({
            "userAgent": "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36",
            "platform": "Android",
        }),
    )
    .await;
    // 会话内启动 screencast：帧尺寸跟模拟视口走（DPR 2 的物理像素）
    let _ = rpc(
        &mut sink,
        &mut stream,
        Some(&session_id),
        "Page.enable",
        json!({}),
    )
    .await;
    // 只有复用 spawn 的初始空白页才导航；复用的是内容页（用户正在输入账号名、
    // 正在用 colab）则**绝不导航**——原样保留，这正是"切走再切回不归零"的关键。
    if needs_navigate {
        let _ = rpc(
            &mut sink,
            &mut stream,
            Some(&session_id),
            "Page.navigate",
            json!({ "url": url }),
        )
        .await;
    }
    // scale:2 把帧输出翻到物理分辨率（786x1834）——默认帧只有 CSS 尺寸
    // （393x917），取景框一放大就糊（实测 DPR 不影响 screencast 输出尺寸）
    let _ = rpc(
        &mut sink,
        &mut stream,
        Some(&session_id),
        "Page.startScreencast",
        json!({ "format": "jpeg", "quality": 75, "maxWidth": 786, "maxHeight": 1834, "everyNthFrame": 1, "scale": 2 }),
    )
    .await;

    let (mut out, mut inbound) = socket.split();
    // 帧转发通道（容量 2，满则丢旧）：面板消化慢时绝不能背压回主循环——
    // 主循环一卡，帧停止 ack（Chrome 停推）+ 注入没人收，整条链同时死掉
    //（实测"打几个字就静止无法动"就是这个堵法）。转发专职专职，
    // 主循环只做收帧/ack/注入，永不被面板的接收速度拖住
    let (frame_tx, mut frame_rx) = tokio::sync::mpsc::channel::<String>(2);
    // 控制消息（focusable 判定、心跳）走独立通道：跟帧挤一个容量 2 的队列
    // 必被 30fps 帧挤掉——焦点判定一丢，点输入框软键盘就不弹，人在登录页
    // 打了半天字全进不去（实测账号 7 登录失败的根因之一）
    let (event_tx, mut event_rx) = tokio::sync::mpsc::channel::<String>(16);
    let forward = tokio::spawn(async move {
        loop {
            tokio::select! {
                Some(payload) = frame_rx.recv() => {
                    if out.send(Message::text(payload)).await.is_err() {
                        break; // 面板侧断开
                    }
                }
                Some(payload) = event_rx.recv() => {
                    if out.send(Message::text(payload)).await.is_err() {
                        break;
                    }
                }
                else => break,
            }
        }
    });
    // 截图泵：独立 page-target 连接兜底帧流（screencast 对注入小变化不产帧）
    let shot_pumps = spawn_shot_pumps(port, &target_id, frame_tx.clone(), 2);
    let mut tick = 0u64;
    let mut frames_seen: u64 = 0;
    let mut frames_forwarded: u64 = 0;
    let mut frames_dropped: u64 = 0;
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
                            // 立即 ack：即发不等回包——Chrome 收到 ack 才推下一帧，
                            // ack 请求自己的响应会被后续读帧当作普通消息跳过
                            let ack = json!({
                                "id": next_id(),
                                "method": "Page.screencastFrameAck",
                                "params": { "sessionId": params["sessionId"].as_i64().unwrap_or(0) },
                            });
                            let _ = sink.send(WsMessage::text(ack.to_string())).await;
                            let metadata = &params["metadata"];
                            let payload = json!({
                                "type": "frame",
                                "data": params["data"].as_str().unwrap_or_default(),
                                "w": metadata["deviceWidth"].as_i64().unwrap_or(0),
                                "h": metadata["deviceHeight"].as_i64().unwrap_or(0),
                                "t": now_ms(),
                            });
                            // 满了丢旧（try_send 失败）：宁可跳帧也不堵链
                            frames_seen += 1;
                            let payload_text = payload.to_string();
                            match frame_tx.try_send(payload_text.clone()) {
                                Ok(_) => frames_forwarded += 1,
                                Err(_) => frames_dropped += 1,
                            }
                            // 逐帧日志只在 debug 层：接屏 ≈30fps，info 层一天
                            // 能写几十万行。需要定位"画面静止"断在哪一环时用
                            // RUST_LOG=tianting::domains::hosting::screen=debug 开
                            tracing::debug!(
                                port, seen = frames_seen, forwarded = frames_forwarded,
                                dropped = frames_dropped, bytes = payload_text.len(),
                                "screencast 帧"
                            );
                        } else if frame["method"].as_str() == Some("Page.frameNavigated") {
                            // 会话失效可见化：Google 判 cookie 不一致会跳
                            // CookieMismatch，画面就剩一张错误页，用户看不出
                            // 发生了什么（今天排查就卡在这）。嗅到就发一条
                            // state 消息，面板可在名称牌上提示「登录态失效」。
                            let nav_url = frame["params"]["frame"]["url"]
                                .as_str()
                                .unwrap_or_default();
                            if nav_url.contains("CookieMismatch") {
                                let _ = event_tx.try_send(
                                    json!({
                                        "type": "state",
                                        "session": "invalid",
                                        "reason": "cookie_mismatch",
                                        "url": nav_url,
                                    })
                                    .to_string(),
                                );
                            }
                        } else if frame.get("id").is_some_and(|id| id.is_i64())
                            && frame["result"]["result"]["value"].as_str().is_some()
                        {
                            // 可输入性查询的回包（点击后 elementFromPoint 的判定）：
                            // 告诉面板被点处是不是输入框——前端据此弹/收软键盘
                            let ok = frame["result"]["result"]["value"].as_str() == Some("true");
                            let _ = event_tx.try_send(json!({ "type": "focusable", "ok": ok }).to_string());
                        } else if frame.get("id").is_some_and(|id| id.is_i64()) {
                            // 其余注入请求的回包（有 id 无判定值）——忽略
                        }
                    }
                    Some(Ok(WsMessage::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
            // 面板 → CDP：键鼠事件原样注入
            message = inbound.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        let Ok(event) = serde_json::from_str::<Value>(&text) else { continue };
                        let kind = event["type"].as_str().unwrap_or_default();
                        let method = match kind {
                            "mouse" => "Input.dispatchMouseEvent",
                            "touch" => "Input.dispatchTouchEvent",
                            "key" => "Input.dispatchKeyEvent",
                            "text" => "Input.insertText", // 软键盘/IME 整串文本
                            "wheel" => "Input.dispatchMouseEvent",
                            _ => continue,
                        };
                        let mut params = event.get("params").cloned().unwrap_or(json!({}));
                        if kind == "wheel" {
                            params["type"] = json!("mouseWheel");
                        }
                        // 注入即发不等回包：框选/拖动时 mousemove 一串高频事件，
                        // 串行等每个 CDP 往返（10-30ms）会把主循环泡住——兜底
                        // ticker 轮不到、screencast 帧积压，画面跟着手脱节。回包
                        // 由 screencast 分支当普通消息跳过；注入失败不致命：
                        // 下一帧会给出真实状态
                        let mut request = json!({ "id": next_id(), "method": method, "params": params });
                        request["sessionId"] = json!(&session_id);
                        let _ = sink.send(WsMessage::text(request.to_string())).await;
                        // 点击完成后查被点元素是否可输入（即发，回包走 screencast
                        // 分支转 focusable 给面板）——软键盘只为输入框弹起，点
                        // 按钮/空白不弹（手机实测"点哪都弹"的修正）
                        let click_type = params["type"].as_str().unwrap_or_default();
                        if (kind == "mouse" && click_type == "mouseReleased")
                            || (kind == "touch" && click_type == "touchEnd")
                        {
                            let (px, py) = if kind == "touch" {
                                (
                                    params["touchPoints"][0]["x"].as_f64().unwrap_or(0.0),
                                    params["touchPoints"][0]["y"].as_f64().unwrap_or(0.0),
                                )
                            } else {
                                (params["x"].as_f64().unwrap_or(0.0), params["y"].as_f64().unwrap_or(0.0))
                            };
                            let probe = json!({
                                "id": next_id(),
                                "method": "Runtime.evaluate",
                                "params": {
                                    "expression": format!(
                                        "(() => {{ const el = document.elementFromPoint({px}, {py}); \
                                         if (!el) return 'false'; \
                                         const editable = el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' \
                                           || el.isContentEditable \
                                           || (el.closest && el.closest('input, textarea, [contenteditable=\"true\"]')); \
                                         return editable ? 'true' : 'false'; }})()"
                                    ),
                                    "returnByValue": true,
                                },
                                "sessionId": &session_id,
                            });
                            let _ = sink.send(WsMessage::text(probe.to_string())).await;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
            // 保活 ping：画面兜底已由截图泵（spawn_shot_pumps）自治，主循环
            // 只剩 screencast 帧/注入/ping。每 10s 一发，探活面板连接
            _ = tokio::time::sleep(std::time::Duration::from_secs(10)) => {
                tick += 1;
                let _ = event_tx.try_send(json!({ "type": "ping", "n": tick }).to_string());
            }
        }
    }
    // **必须先 abort 截图泵**再 drop 发送端：泵各自持有一份 frame_tx 克隆，
    // 不 abort 的话接收端（frame_rx）永远不关闭 → forward 任务的 select
    // 等不到 else 分支 → `forward.await` 永久挂住，本连接不收场、任务泄漏。
    // （2026-11-18 逐行审出来的死锁：旧代码先 drop 再 await，泵还在跑。）
    for handle in shot_pumps {
        handle.abort();
    }
    drop(frame_tx); // 排空转发队列后转发任务自然退出
    drop(event_tx);
    let _ = forward.await;

    // 收尾：只停 screencast，**任何页面都不关**。
    // 浏览器照活、页面照留——切走只断流，回来还是那一页（用户钦定的实例/页面
    // 隔离：正在输入账号名、等手机确认时切去别的条目，回来必须原样）。
    // 页面只在两种情况下消失：用户点 X 真关会话，或浏览器进程退出。
    let _ = rpc(
        &mut sink,
        &mut stream,
        Some(&session_id),
        "Page.stopScreencast",
        json!({}),
    )
    .await;
    let _ = sink.close().await;
    tracing::info!(port, "登录窗收场（screencast 停，页面保留）");
}

/// **单页面固化**（用户 2026-11-18 明确要求，反复强调过）：
/// 一个浏览器实例 = 一个页面，同一时间只允许一个页面存在。
///
/// 旧实现是"一实例多 tab"：spawn 的初始 about:blank + 登录页 + 用户点出来的
/// 新 tab 并存，接屏时还要"挑最新内容页"——挑错就归零、页多就串状态。
/// 新规则：接屏那一刻把**多余页面全部关掉**，只留一个；留下的若是空白页，
/// 由调用方导航到目标 URL。这样：
/// - 页面状态永远唯一、可预期，不存在"切回来看到别的页"；
/// - 接屏不需要任何选择逻辑，attach 的就是用户那一页；
/// - 每个实例的会话互不影响（多条目并行登录时各开各的实例，互不串台）。
///
/// 保留优先级：内容页（用户真正在用的）> 最新开的 > 空白页。
/// 探活只记日志，不参与取舍——渲染忙不等于页面该死。
struct PageReuse {
    target_id: String,
    /// true = 留下的是空白初始页，attach 后需要导航到目标 URL
    needs_navigate: bool,
}

async fn find_reusable_page(
    sink: &mut futures_util::stream::SplitSink<CdpStream, WsMessage>,
    stream: &mut futures_util::stream::SplitStream<CdpStream>,
    port: u16,
) -> Option<PageReuse> {
    let reply = rpc(sink, stream, None, "Target.getTargets", json!({})).await;
    let infos = reply.get("result")?["targetInfos"].as_array()?;
    // 收集全部页面：内容页（最新优先）在前，空白页殿后
    let mut content: Vec<(String, String)> = Vec::new(); // (id, url)
    let mut blanks: Vec<String> = Vec::new();
    for target in infos.iter().rev() {
        if target["type"].as_str() != Some("page") {
            continue;
        }
        let Some(target_id) = target["targetId"].as_str() else {
            continue;
        };
        let url = target["url"].as_str().unwrap_or_default().to_string();
        if url.starts_with("chrome://") || url.starts_with("devtools://") {
            continue; // 浏览器内部面不碰
        }
        if url.starts_with("about:") {
            blanks.push(target_id.to_string());
        } else {
            content.push((target_id.to_string(), url));
        }
    }
    // 选留下的那一个
    let (keep, needs_navigate) = if let Some((id, _)) = content.first() {
        (id.clone(), false)
    } else if let Some(id) = blanks.first() {
        (id.clone(), true)
    } else {
        return None; // 真一个页面都没有：调用方开唯一的一个
    };
    // **关掉其余所有页面**——单页面固化
    let mut closed = 0usize;
    for (id, _) in &content {
        if id != &keep {
            let _ = rpc(
                sink,
                stream,
                None,
                "Target.closeTarget",
                json!({ "targetId": id }),
            )
            .await;
            closed += 1;
        }
    }
    for id in &blanks {
        if id != &keep {
            let _ = rpc(
                sink,
                stream,
                None,
                "Target.closeTarget",
                json!({ "targetId": id }),
            )
            .await;
            closed += 1;
        }
    }
    if closed > 0 {
        tracing::info!(port, closed, keep = %keep, "单页面固化：关掉多余页面");
    }
    if !target_alive(port, &keep).await {
        tracing::warn!(%keep, "留下的页面 CDP 暂未回包（渲染忙），仍复用它");
    }
    Some(PageReuse {
        target_id: keep,
        needs_navigate,
    })
}

/// page target 探活：独立短连接 + 1.5s 内 Runtime.evaluate 回包才算活
async fn target_alive(port: u16, target_id: &str) -> bool {
    let url = format!("ws://127.0.0.1:{port}/devtools/page/{target_id}");
    let Ok((ws, _)) = tokio_tungstenite::connect_async(&url).await else {
        return false;
    };
    let (mut sink, mut stream) = ws.split();
    let request = json!({
        "id": 1,
        "method": "Runtime.evaluate",
        "params": { "expression": "1+1", "returnByValue": true },
    });
    if sink.send(WsMessage::text(request.to_string())).await.is_err() {
        return false;
    }
    matches!(
        tokio::time::timeout(std::time::Duration::from_millis(1500), stream.next()).await,
        Ok(Some(Ok(WsMessage::Text(_))))
    )
}

/// CDP 长连上的单发一收（带 sessionId 路由；连接不关）。
/// 等回包途中撞见 screencast 帧必须就地 ack——帧不 ack，Chrome 就停推下一帧，
/// 取景框画面冻结（帧从这条 stream 被"偷"走后主循环永远见不到，实测的坑）。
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
                Ok(Some(Err(_))) | Ok(None) | Err(_) => {
                    return json!({ "error": "CDP 通道断开/超时" })
                }
            }
        }
    }
}

/// 截图泵：独立 page-target CDP 连接专跑 captureScreenshot，回包直接入
/// frame_tx。screencast 只推 compositor 产出的帧——Xvfb 软渲染下注入小变化
///（拖动高亮等）零帧（fromSurface/vsync flag 都喂不活），画面兜底全靠泵。
/// Chrome 对并发截图基本并行处理（实测两连接各 ~64-87ms），两条泵 ≈30fps
/// 上限、反馈延迟 ≈单发往返。连接判死自动重开（页面还在就恢复）；页面
/// 关闭/Chrome 死亡后连不上，泵最终退场
fn spawn_shot_pumps(
    port: u16,
    target_id: &str,
    frame_tx: tokio::sync::mpsc::Sender<String>,
    pumps: usize,
) -> Vec<tokio::task::JoinHandle<()>> {
    let ws_url = format!("ws://127.0.0.1:{port}/devtools/page/{target_id}");
    let mut handles = Vec::with_capacity(pumps);
    for index in 0..pumps {
        let ws_url = ws_url.clone();
        let frame_tx = frame_tx.clone();
        handles.push(tokio::spawn(async move {
            loop {
                if run_shot_pump(&ws_url, &frame_tx).await.is_none() {
                    return; // 连接建立失败：target 没了，退场
                }
                // 判死重开限流：页面崩溃/Chrome 重启时每条泵每 0.5s 重连一次，
                // 两条泵 × 两条 WS = 一次故障每秒刷 4 行 WARN。限到 5s 一发，
                // 既能看到「泵在挣扎」这个事实，又不淹没日志
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                if index == 0 {
                    tracing::warn!(port, "截图泵连接判死，重开连接");
                }
            }
        }));
    }
    handles
}

/// 一条泵的一次完整连接：Some(()) = 连接断开（判死/对端断，上层重开）；
/// None = 连不上 target（页面没了，最终退场）
async fn run_shot_pump(ws_url: &str, frame_tx: &tokio::sync::mpsc::Sender<String>) -> Option<()> {
    let Ok((ws, _)) = tokio_tungstenite::connect_async(ws_url).await else {
        return None;
    };
    let (mut sink, mut stream) = ws.split();
    // 连续无回包计数：3s 一计，连续 5 次（15s）才判定连接真死。
    // colab 这类重页面截图偶发 >3s（合成器忙），一次超时就退 = 画面死
    //（实测账号 7 的 colab 上 3 帧后泵全退的坑）。判死期间不重发：还在
    // 等上一张的回包，stream 继续读即可
    let mut miss = 0u32;
    loop {
        // 接屏已收场（面板断开 / 切到别的条目）：接收端已 drop，本泵必须
        // 退场。**这是 2026-11-18 审出来的真泄漏**——旧实现只在"连不上
        // target"时退出，而单页面固化会把页面留着，于是每条断开的接屏都
        // 残留 2 条泵，继续每 3 秒截一张图往没人收的队列里塞。切十次条目
        // 就是 20 条泵在后台空转截图（Xvfb 软渲染下极耗 CPU，画面越来越卡）。
        if frame_tx.is_closed() {
            return None;
        }
        if miss == 0 {
            if sink
                .send(WsMessage::text(
                    json!({
                        "id": next_id(),
                        "method": "Page.captureScreenshot",
                        "params": { "format": "jpeg", "quality": 55 },
                    })
                    .to_string(),
                ))
                .await
                .is_err()
            {
                return Some(());
            }
        }
        match tokio::time::timeout(std::time::Duration::from_secs(3), stream.next()).await {
            Ok(Some(Ok(WsMessage::Text(text)))) => {
                let frame: Value = match serde_json::from_str(&text) {
                    Ok(value) => value,
                    Err(_) => continue,
                };
                if let Some(data) = frame.get("result").and_then(|r| r["data"].as_str()) {
                    miss = 0;
                    let payload = json!({
                        "type": "frame",
                        "data": data,
                        "w": 393,
                        "h": 917,
                        "t": now_ms(),
                    });
                    if frame_tx.try_send(payload.to_string()).is_err() {
                        // 通道满 = 面板消化慢：丢帧继续，绝不退场
                        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                    }
                }
            }
            Ok(Some(Ok(_))) => {}
            _ => {
                miss += 1;
                if miss >= 5 {
                    return Some(()); // 判死：上层重开连接
                }
            }
        }
    }
}

/// 本地毫秒时间戳：帧自带的序号，前端用来挡乱序回包（旧帧后到直接丢）
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn next_id() -> i64 {
    use std::sync::atomic::{AtomicI64, Ordering};
    static NEXT: AtomicI64 = AtomicI64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// browser 级调试口的 ws 地址（直连 127.0.0.1，不走代理）。
async fn browser_ws_url(port: u16) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .map_err(|_| "本机 HTTP 客户端构建失败".to_string())?;
    let version: Value = client
        .get(format!("http://127.0.0.1:{port}/json/version"))
        .send()
        .await
        .map_err(|e| format!("调试端口不可达: {e}"))?
        .json()
        .await
        .map_err(|e| format!("调试端点响应异常: {e}"))?;
    version["webSocketDebuggerUrl"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "调试端点缺少 webSocketDebuggerUrl".to_string())
}

/// 探测浏览器里是否已有活的 Google 登录态（SID 与 SAPISID 都在且有值）。
///
/// spawn 之后立刻问 CDP：持久 profile 的账号，Chrome 自己从 SQLite 恢复的
/// 加密 cookie 才是权威，jar.json 只是某一刻的明文快照。此前不区分场景一律
/// 「清场再注入」，等于删掉 profile 里几十条合法 cookie、换回三十条裸值，
/// Google 判定状态不一致直接跳 CookieMismatch——登录态没救回来，还把原本
/// 好的那份弄丢了。所以注入前先探这个，活着就别动它。
pub async fn has_live_session(port: u16) -> bool {
    // spawn 刚返回时 profile 可能还在从库里装载，多试两次
    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        let Ok(ws_url) = browser_ws_url(port).await else {
            continue;
        };
        let Ok((browser, _)) = tokio_tungstenite::connect_async(&ws_url).await else {
            continue;
        };
        let (mut sink, mut stream) = browser.split();
        let reply = rpc(&mut sink, &mut stream, None, "Storage.getCookies", json!({})).await;
        let _ = sink.close().await;
        let Some(cookies) = reply.get("result").and_then(|r| r["cookies"].as_array()) else {
            continue;
        };
        let alive = |name: &str| {
            cookies.iter().any(|cookie| {
                cookie["name"].as_str() == Some(name)
                    && cookie["domain"]
                        .as_str()
                        .unwrap_or_default()
                        .contains("google")
                    && !cookie["value"].as_str().unwrap_or_default().is_empty()
            })
        };
        return alive("SID") && alive("SAPISID");
    }
    false
}

/// Google **正主域**判定：`.google.com` 及其子域。刻意排除
/// `.google.com.sg` 这类寄生副本——同名 cookie 值不同，混进来会让
/// SAPISIDHASH 服务端重算时取错一份，直接 401（文档坑 2/11 实证）。
fn is_google_primary(domain: &str) -> bool {
    domain == "google.com" || domain.ends_with(".google.com")
}

/// 收割登录 cookies（browser 级 `Storage.getCookies`，一问一答短连）：
/// .google.com 域下三段主力齐全才返回 Some（= 登录成功），否则 None。
/// 转正判定就靠它——临时会话轮询到 Some 即停浏览器、迁 profile、落台账。
pub async fn harvest_cookies(port: u16) -> Result<Option<super::model::CookieJar>, String> {
    let ws_url = browser_ws_url(port).await?;
    let (browser, _) = tokio_tungstenite::connect_async(&ws_url)
        .await
        .map_err(|e| format!("CDP 连接失败: {e}"))?;
    let (mut sink, mut stream) = browser.split();
    let reply = rpc(
        &mut sink,
        &mut stream,
        None,
        "Storage.getCookies",
        json!({}),
    )
    .await;
    let _ = sink.close().await;
    let cookies = reply
        .get("result")
        .and_then(|r| r["cookies"].as_array())
        .ok_or_else(|| "cookie 响应异常".to_string())?;
    let pick = |name: &str| {
        cookies
            .iter()
            .find(|c| {
                c["name"].as_str() == Some(name)
                    && is_google_primary(c["domain"].as_str().unwrap_or_default())
            })
            .and_then(|c| c["value"].as_str())
            .map(str::to_string)
            .unwrap_or_default()
    };
    let jar = super::model::CookieJar {
        sapisid: pick("SAPISID"),
        secure_1psid: pick("__Secure-1PSID"),
        secure_3psid: pick("__Secure-3PSID"),
        // 其余 google 域段（SID/HSID/SSID/1PAPISID…）全进 extra：SSO 注回
        // 时多带一段是一段，登录态更稳
        extra: {
            let mut extra = std::collections::BTreeMap::new();
            for c in cookies.iter() {
                let name = c["name"].as_str().unwrap_or_default();
                let domain = c["domain"].as_str().unwrap_or_default();
                if !is_google_primary(domain) || name.is_empty() {
                    continue;
                }
                if matches!(name, "SAPISID" | "__Secure-1PSID" | "__Secure-3PSID") {
                    continue;
                }
                if let Some(value) = c["value"].as_str() {
                    extra.insert(name.to_string(), value.to_string());
                }
            }
            extra
        },
        saved_at: super::handlers::now_secs(),
        ..Default::default()
    };
    Ok(if jar.is_complete() { Some(jar) } else { None })
}

/// 把罐里的 Google 登录段注回 Chrome（spawn 后）——SSO 直接生效，colab 打开
/// 就是已登录态。
///
/// 两条硬规则（都是实测踩出来的）：
/// 1. **先清场再注**：旧会话残留（尤其失效 PSID）会让 Google 判「已在其他
///    标签页上退出登录」，colab 一打开就弹 reauth 卡，点登录也走不出去。
/// 2. **逐条注入、按前缀定域**：`__Host-*` 前缀必须 host-only（不能带 domain），
///    打包成 `.google.com` 会被 Chrome 整包拒绝（`-32602 Invalid cookie fields`），
///    连带三段主力和所有 extra 一起丢——罐白收，用户每次都是未登录。
pub async fn inject_jar(port: u16, jar: &super::model::CookieJar) -> Result<(), String> {
    let ws_url = browser_ws_url(port).await?;
    let (browser, _) = tokio_tungstenite::connect_async(&ws_url)
        .await
        .map_err(|e| format!("CDP 连接失败: {e}"))?;
    let (mut sink, mut stream) = browser.split();

    clear_google_cookies(&mut sink, &mut stream).await;

    let expires = super::handlers::now_secs() as i64 + 180 * 24 * 3600;
    let mut items: Vec<(String, String, bool)> = vec![
        ("SAPISID".to_string(), jar.sapisid.clone(), false),
        ("__Secure-1PSID".to_string(), jar.secure_1psid.clone(), true),
        ("__Secure-3PSID".to_string(), jar.secure_3psid.clone(), true),
    ];
    for (name, value) in &jar.extra {
        items.push((name.clone(), value.clone(), true));
    }

    let mut rejected: Vec<String> = Vec::new();
    let mut injected = 0usize;
    for (name, value, http_only) in &items {
        if value.is_empty() {
            continue;
        }
        let cookie = cookie_param(name, value, *http_only, expires);
        let reply = rpc(
            &mut sink,
            &mut stream,
            None,
            "Storage.setCookies",
            json!({ "cookies": [cookie] }),
        )
        .await;
        match reply.get("error") {
            Some(error) => rejected.push(format!("{name}: {error}")),
            None => injected += 1,
        }
    }
    let _ = sink.close().await;
    if !rejected.is_empty() {
        tracing::warn!(
            injected,
            rejected = rejected.len(),
            first = %rejected.join("; "),
            "部分 cookie 注入被拒（其余照常，profile 兜底）"
        );
    }
    if injected == 0 {
        return Err("cookie 注入全数被拒".to_string());
    }
    Ok(())
}

/// CDP `CookieParam`：`__Host-` 前缀只能 host-only（用 url 定 host、不带 domain），
/// 其余统一 `.google.com` 域。`__Secure-` 前缀要求 secure，本来就都给了 true。
fn cookie_param(name: &str, value: &str, http_only: bool, expires: i64) -> Value {
    if name.starts_with("__Host-") {
        json!({
            "name": name,
            "value": value,
            "url": "https://accounts.google.com/",
            "path": "/",
            "secure": true,
            "httpOnly": http_only,
            "expires": expires,
        })
    } else {
        json!({
            "name": name,
            "value": value,
            "domain": ".google.com",
            "path": "/",
            "secure": true,
            "httpOnly": http_only,
            "expires": expires,
        })
    }
}

/// 注入前清掉所有 Google 域旧 cookie（.google.com / accounts / colab / youtube）。
/// 只清 google 家族：这台浏览器就是拿来登 Google 的，不留别家状态才干净。
async fn clear_google_cookies(
    sink: &mut futures_util::stream::SplitSink<CdpStream, WsMessage>,
    stream: &mut futures_util::stream::SplitStream<CdpStream>,
) {
    let reply = rpc(sink, stream, None, "Storage.getCookies", json!({})).await;
    let Some(cookies) = reply.get("result").and_then(|r| r["cookies"].as_array()) else {
        return;
    };
    let victims: Vec<(String, String, String)> = cookies
        .iter()
        .filter(|cookie| {
            let domain = cookie["domain"].as_str().unwrap_or_default();
            domain.contains("google") || domain.contains("colab") || domain.contains("youtube")
        })
        .filter_map(|cookie| {
            Some((
                cookie["name"].as_str()?.to_string(),
                cookie["domain"].as_str()?.to_string(),
                cookie["path"].as_str().unwrap_or("/").to_string(),
            ))
        })
        .collect();
    for (name, domain, path) in &victims {
        let _ = rpc(
            sink,
            stream,
            None,
            "Storage.deleteCookies",
            json!({ "name": name, "domain": domain, "path": path }),
        )
        .await;
    }
    if !victims.is_empty() {
        tracing::info!(count = victims.len(), "注入前清场：旧 Google cookie 已清");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::Duration;

    /// 真实拉起浏览器（需 data/browser），验证两件 2026-11-18 修掉的事：
    /// 1. 单页面固化：多开页面后，接屏那一刻只留一个；
    /// 2. 泵退出：接屏断开（接收端 drop）后，截图泵不再空转。
    ///
    /// 跑法：cargo test --release --lib hosting::screen::tests -- --ignored --nocapture
    #[tokio::test]
    #[ignore = "需要 data/browser 里的 Chrome 与 Xvfb"]
    async fn single_page_and_pump_exit() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/browser");
        if !root.join("chrome-linux64/chrome").exists() {
            eprintln!("跳过：data/browser 里没有 Chrome");
            return;
        }
        let runtime = crate::domains::hosting::browser::BrowserRuntime::new(root);
        runtime.ensure_display().await.expect("虚拟屏");
        let profile = std::env::temp_dir().join("tianting-single-page-test");
        let _ = std::fs::remove_dir_all(&profile);
        let port = 9397u16;
        runtime
            .spawn(&profile, port, true, None)
            .await
            .expect("拉起");

        // 再开两个页面：模拟"一实例多 tab"的乱局
        let client = reqwest::Client::builder().no_proxy().build().expect("client");
        for url in ["https://example.com/", "https://example.org/"] {
            let _ = client
                .put(format!("http://127.0.0.1:{port}/json/new?{url}"))
                .send()
                .await;
        }
        tokio::time::sleep(Duration::from_millis(800)).await;

        // 接上 browser 级 WS，走真实的 find_reusable_page
        let ws_url = browser_ws_url(port).await.expect("浏览器 WS");
        let (browser, _) = tokio_tungstenite::connect_async(&ws_url)
            .await
            .expect("连接 CDP");
        let (mut sink, mut stream) = browser.split();
        let reuse = find_reusable_page(&mut sink, &mut stream, port)
            .await
            .expect("应留下一个页面");

        // 数页面：应当只剩一个（chrome:// / devtools:// 不计）
        let reply = rpc(&mut sink, &mut stream, None, "Target.getTargets", json!({})).await;
        let pages: Vec<&str> = reply["result"]["targetInfos"]
            .as_array()
            .expect("targets")
            .iter()
            .filter(|t| t["type"].as_str() == Some("page"))
            .filter(|t| {
                let url = t["url"].as_str().unwrap_or_default();
                !url.starts_with("chrome://") && !url.starts_with("devtools://")
            })
            .filter_map(|t| t["targetId"].as_str())
            .collect();
        assert_eq!(pages.len(), 1, "单页面固化后应只剩 1 个页面，实际 {pages:?}");
        assert_eq!(pages[0], reuse.target_id, "留下的应是被复用的那个");
        let _ = sink.close().await;

        // 泵退出验证：起一条泵，drop 接收端，泵应在数秒内自行退场
        let (tx, rx) = tokio::sync::mpsc::channel::<String>(2);
        let pumps = spawn_shot_pumps(port, &reuse.target_id, tx.clone(), 1);
        drop(tx);
        drop(rx); // 接收端关闭 = 接屏收场
        let handle = pumps.into_iter().next().expect("一条泵");
        let exited = tokio::time::timeout(Duration::from_secs(8), handle).await;
        assert!(exited.is_ok(), "接收端关闭后泵必须退场（旧实现会永久空转）");

        crate::domains::hosting::browser::BrowserRuntime::stop(&profile, port).await.expect("关停");
        let _ = std::fs::remove_dir_all(&profile);
    }
}
