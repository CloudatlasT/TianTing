//! docs 域端点·图片切面：上传转传 + 中转分发 + 元数据查询。
//! 上传仅管理员（Admin 提取器）；中转/元数据登录即可，未登录一律 404
//! （短链本身是死的，网页里嵌着才活着——不向外泄露存在性）。

use super::picgo;
use super::storage_error;
use crate::app::{Admin, AppState};
use crate::kernel::crypto;
use crate::kernel::http::errors::{internal_error, ApiError};
use crate::kernel::http::site::{cookie_value, Site};
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use http_body_util::BodyExt;

/// 图片上传单图上限 8MB（登录管理员，服务端转传图床，浏览器不直连）
const IMAGE_MAX_BYTES: usize = 8 * 1024 * 1024;

/// 魔数校验：png / jpeg / gif / webp 四种，不信请求头自报的 Content-Type。
/// WebP 是 RIFF 容器：偏移 8..12 必须是 "WEBP"，不是文件末尾。
fn sniff_image_mime(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", "webp"));
    }
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(("image/png", "png")),
        [0xFF, 0xD8, 0xFF, ..] => Some(("image/jpeg", "jpg")),
        [b'G', b'I', b'F', b'8', ..] => Some(("image/gif", "gif")),
        _ => None,
    }
}

/// 名字净化：字母/数字/中文/连字符/下划线/点，1..=60 字符；空缺则自动命名
fn sanitize_image_name(raw: Option<&str>) -> String {
    let cleaned: String = raw
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(60)
        .collect();
    let trimmed = trimmed_string(&cleaned);
    if trimmed.is_empty() {
        format!("图-{}", chrono::Utc::now().format("%Y%m%d-%H%M%S"))
    } else {
        trimmed
    }
}

fn trimmed_string(cleaned: &str) -> String {
    cleaned
        .trim_matches(|c: char| matches!(c, '-' | '.' | '_'))
        .to_string()
}

/// 百分号解码（名字走 query）：%XX 还原 + '+' 视作空格，UTF-8 安全
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let hex = |byte: u8| -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    };
    let mut output: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = bytes.get(index + 1).copied().and_then(hex);
            let low = bytes.get(index + 2).copied().and_then(hex);
            if let (Some(h), Some(l)) = (high, low) {
                output.push(h * 16 + l);
                index += 3;
                continue;
            }
        }
        if bytes[index] == b'+' {
            output.push(b' ');
        } else {
            output.push(bytes[index]);
        }
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

/// 上传图片（仅管理员）：收图字节 → 登记（查重定名）→ 服务端转传图床 →
/// 补链激活 → 返回最终名字与站内短链。图字节经 localhost/家宽上行，
/// 服务器公网带宽与图床直链分发互不沾边。
pub async fn docs_upload_image(
    State(state): State<AppState>,
    _admin: Admin,
    request: Request,
) -> Response {
    let Some(site) = request.extensions().get::<Site>().cloned() else {
        return internal_error().into_response();
    };
    let origin_ok = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == site.origin);
    if !origin_ok {
        return ApiError::new("请求来源不被允许", 403, "invalid_origin").into_response();
    }

    // 宽高由前端首次接触时读出（createImageBitmap），此后渲染只查库
    let query = request.uri().query().unwrap_or("");
    let mut name_raw = None;
    let mut width = 0i64;
    let mut height = 0i64;
    for pair in query.split('&') {
        let mut parts = pair.splitn(2, '=');
        let key = parts.next().unwrap_or("");
        let value = parts.next().unwrap_or("");
        match key {
            "name" => name_raw = Some(percent_decode(value)),
            "width" => width = value.parse().unwrap_or(0),
            "height" => height = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    if !(1..=20000).contains(&width) || !(1..=20000).contains(&height) {
        return ApiError::new("缺少有效的图片宽高", 400, "invalid_fields").into_response();
    }

    // 收图字节（上限 8MB，流式累计即断即拒）
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let mut buffered: Vec<u8> = Vec::new();
    let mut body = request.into_body();
    let collect = async {
        while let Some(frame) = body.frame().await {
            let bytes = frame
                .map_err(|_| ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error"))?
                .into_data()
                .map_err(|_| {
                    ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error")
                })?;
            if buffered.len() + bytes.len() > IMAGE_MAX_BYTES {
                return Err(ApiError::new("图片超出 8MB 上限", 413, "payload_too_large"));
            }
            buffered.extend_from_slice(&bytes);
        }
        Ok(buffered)
    };
    let image_bytes = match tokio::time::timeout(std::time::Duration::from_secs(30), collect).await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(error)) => return error.into_response(),
        Err(_) => return ApiError::new("上传超时", 408, "request_timeout").into_response(),
    };

    let Some((sniffed_mime, ext)) = sniff_image_mime(&image_bytes) else {
        return ApiError::new("只支持 PNG/JPEG/GIF/WebP 图片", 400, "invalid_image")
            .into_response();
    };
    if !content_type.is_empty()
        && !content_type
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case(sniffed_mime)
    {
        return ApiError::new("Content-Type 与图片实际格式不符", 400, "invalid_image")
            .into_response();
    }

    let digest = crypto::sha256(&image_bytes);
    let sha256_hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let requested_name = sanitize_image_name(name_raw.as_deref());
    let byte_len = image_bytes.len() as i64;

    // 内容指纹去重：同一张图粘 N 次只有第一次真的上传图床
    // （图床对重复上传会直接拒绝，本地复用才是根治）
    {
        let docs = state.docs.store.clone();
        let digest_hex = sha256_hex.clone();
        let reused = match tokio::task::spawn_blocking(move || {
            docs.find_active_by_sha256(&digest_hex)
        })
        .await
        {
            Ok(Ok(Some(record))) => Some(record),
            _ => None,
        };
        if let Some(record) = reused {
            return Json(serde_json::json!({
                "name": record.name,
                "url": format!("/i/{}", record.name),
                "reused": true,
            }))
            .into_response();
        }
    }

    let docs = state.docs.store.clone();
    let (record_id, final_name) = match tokio::task::spawn_blocking(move || {
        docs.register_image(
            &requested_name,
            width,
            height,
            byte_len,
            sniffed_mime,
            "picgo",
            &sha256_hex,
        )
    })
    .await
    {
        Ok(Ok(pair)) => pair,
        Ok(Err(error)) => return storage_error(error).into_response(),
        Err(_) => return internal_error().into_response(),
    };

    // 转传图床（服务端持有 key）；失败留 failed 痕，前端零插入
    let Some(config) = state.docs.picgo.clone() else {
        let docs = state.docs.store.clone();
        let _ = tokio::task::spawn_blocking(move || docs.mark_image_failed(&record_id)).await;
        return ApiError::new(
            "图床未配置（secrets/picgo.json）",
            503,
            "picgo_unconfigured",
        )
        .into_response();
    };
    let direct_url = match picgo::upload_to_picgo(
        &config,
        image_bytes,
        sniffed_mime,
        &format!("{final_name}.{ext}"),
    )
    .await
    {
        Ok(url) => url,
        Err(error) => {
            tracing::warn!(error = %error, "图片转传图床失败");
            let docs = state.docs.store.clone();
            let _ = tokio::task::spawn_blocking(move || docs.mark_image_failed(&record_id)).await;
            return ApiError::new("图床转传失败", 502, "picgo_upload_failed").into_response();
        }
    };

    let docs = state.docs.store.clone();
    let linked =
        tokio::task::spawn_blocking(move || docs.link_image(&record_id, &direct_url)).await;
    match linked {
        Ok(Ok(true)) => Json(serde_json::json!({
            "name": final_name,
            "url": format!("/i/{final_name}"),
        }))
        .into_response(),
        Ok(Ok(false)) => internal_error().into_response(), // 登记行刚建就找不到：不该发生
        Ok(Err(error)) => storage_error(error).into_response(),
        Err(_) => internal_error().into_response(),
    }
}

/// 中转分发：站内短链 /i/{名字} → 302 到图床直链。
/// 三道门：地址栏直开（Sec-Fetch-Dest: document）404、无登录 404、
/// 记录非 active（未补链/失败）404。指路不搬字节，图片流量直连图床。
pub async fn docs_image_redirect(
    State(state): State<AppState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    request: Request,
) -> Response {
    // 浏览器 <img> 加载 = image；地址栏直接打开/下载 = document。
    // document 一律 404：链接本身是死的，网页里嵌着才活着。
    if let Some(dest) = request
        .headers()
        .get("sec-fetch-dest")
        .and_then(|value| value.to_str().ok())
    {
        if dest.eq_ignore_ascii_case("document") {
            return ApiError::new("资源不存在", 404, "not_found").into_response();
        }
    }

    let token = request
        .extensions()
        .get::<Site>()
        .and_then(|site| cookie_value(&request, site.cookie));
    match authenticated_masked(&state, token).await {
        Ok(true) => {}
        Ok(false) => return ApiError::new("资源不存在", 404, "not_found").into_response(),
        Err(error) => return error.into_response(),
    }

    let docs = state.docs.store.clone();
    let record = match tokio::task::spawn_blocking(move || docs.lookup_image(&name)).await {
        Ok(Ok(Some(record))) => record,
        Ok(Ok(None)) => return ApiError::new("资源不存在", 404, "not_found").into_response(),
        Ok(Err(error)) => return storage_error(error).into_response(),
        Err(_) => return internal_error().into_response(),
    };
    if record.status != "active" || record.direct_url.is_empty() {
        return ApiError::new("资源不存在", 404, "not_found").into_response();
    }

    let mut response = Response::new(axum::body::Body::empty());
    *response.status_mut() = StatusCode::FOUND;
    if let Ok(value) = header::HeaderValue::from_str(&record.direct_url) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

/// 图片元数据（登录即可读）：宽高给占位容器等尺寸撑住用，
/// 渲染现场只查这里，不再碰图本体
pub async fn docs_image_meta(
    State(state): State<AppState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    request: Request,
) -> Response {
    let token = request
        .extensions()
        .get::<Site>()
        .and_then(|site| cookie_value(&request, site.cookie));
    match authenticated_masked(&state, token).await {
        Ok(true) => {}
        Ok(false) => return ApiError::new("资源不存在", 404, "not_found").into_response(),
        Err(error) => return error.into_response(),
    }
    let docs = state.docs.store.clone();
    let record = match tokio::task::spawn_blocking(move || docs.lookup_image(&name)).await {
        Ok(Ok(Some(record))) => record,
        Ok(Ok(None)) => return ApiError::new("资源不存在", 404, "not_found").into_response(),
        Ok(Err(error)) => return storage_error(error).into_response(),
        Err(_) => return internal_error().into_response(),
    };
    Json(serde_json::json!({
        "name": record.name,
        "width": record.width,
        "height": record.height,
        "mime": record.mime,
        "status": record.status,
    }))
    .into_response()
}

/// 404 掩蔽版登录判定：不向外区分"没登录"与"没有这张图"。
/// token 由调用方同步抠好传入（&Request 不得跨 await）；存储故障不掩蔽
/// （那是另一类故障：500，SessionAuthority 契约）。
async fn authenticated_masked(state: &AppState, token: Option<String>) -> Result<bool, ApiError> {
    match token {
        Some(token) => state
            .sessions
            .user_by_token(&token)
            .map(|found| found.is_some()),
        None => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::sniff_image_mime;

    #[test]
    fn webp_is_detected_by_riff_header_not_file_tail() {
        let real = include_bytes!("../../../public/card/comet-day.webp");
        assert_eq!(sniff_image_mime(real), Some(("image/webp", "webp")));
        let minimal = b"RIFF\x00\x00\x00\x00WEBPVP8 ";
        assert_eq!(sniff_image_mime(minimal), Some(("image/webp", "webp")));
    }

    #[test]
    fn png_and_jpeg_still_sniff() {
        assert_eq!(
            sniff_image_mime(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A]),
            Some(("image/png", "png"))
        );
        assert_eq!(
            sniff_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(("image/jpeg", "jpg"))
        );
    }
}
