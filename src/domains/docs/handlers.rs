//! docs 域端点：栏目读取/保存/重排/归档/解档。
//! 管理面用 Admin 提取器（登录 + 管理员判定一处收口），读接口公开。

use super::storage_error;
use crate::app::Admin;
use crate::app::AppState;
use crate::app::CurrentUser;
use crate::kernel::http::errors::ApiError;
use crate::kernel::http::extract::{json_payload, json_payload_with_limit};
use crate::kernel::http::Site;
use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use axum::Json;

/// docs 正文字段上限 100,000 字节；JSON 转义最坏会翻几倍，给 1MB 请求体。
const MAX_DOCS_BODY_BYTES: usize = 1024 * 1024;

/// 获取中枢台栏目列表（公开可读，附带当前用户是否为管理员的权限指示）。
/// 书馆翻架读法：?shelf=<id> 只取该架的书（缺省=全库，老客户端照旧）
pub async fn docs_get_content(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    request: Request,
) -> Response {
    let shelf_filter = request.uri().query().and_then(|query| {
        query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == "shelf").then(|| value.to_string())
        })
    });
    let docs = state.docs.store.clone();
    let sections = tokio::task::spawn_blocking(move || {
        if let Some(shelf_id) = shelf_filter.as_deref() {
            docs.list_sections_in_shelf(shelf_id)
        } else {
            docs.list_sections()
        }
    })
    .await;
    let sections = match sections {
        Ok(Ok(sections)) => sections,
        Ok(Err(error)) => return storage_error(error).into_response(),
        Err(_) => return crate::kernel::http::errors::internal_error().into_response(),
    };

    let sections: Vec<serde_json::Value> = sections
        .into_iter()
        .map(|section| {
            serde_json::json!({
                "id": section.id,
                "title": section.title,
                "subtitle": section.subtitle,
                "content": section.content,
            })
        })
        .collect();

    Json(serde_json::json!({
        "sections": sections,
        "can_edit": user.as_ref().is_some_and(|user| user.0.is_admin),
    }))
    .into_response()
}

/// 保存中枢台栏目（仅管理员）：带 id 更新已有栏目，不带 id（或 id 不存在）
/// 新建并返回真实 id
pub async fn docs_save_content(
    State(state): State<AppState>,
    _admin: Admin,
    request: Request,
) -> Response {
    let site = match request.extensions().get::<Site>().cloned() {
        Some(site) => site,
        None => return crate::kernel::http::errors::internal_error().into_response(),
    };
    let payload = match json_payload_with_limit(request, &site.origin, MAX_DOCS_BODY_BYTES).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };

    let Some(content) = payload.get("content").and_then(|v| v.as_str()) else {
        return ApiError::new("缺少 content 字段", 400, "invalid_fields").into_response();
    };
    let content = content.to_string();
    let title = payload
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let subtitle = payload
        .get("subtitle")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let section_id = payload
        .get("id")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string());
    // 新建栏目可带插入位（前端拖拽排序后首存落位用）
    let position = payload
        .get("position")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize);
    // 新建栏目可带挂架（书馆书脊墙"添书"落当前架）；仅新建时生效
    let shelf_id = payload
        .get("shelf_id")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string());

    if content.len() > 100_000 {
        return ApiError::new("内容超出最大长度限制", 400, "content_too_large").into_response();
    }
    if title.chars().count() > 100 || subtitle.chars().count() > 100 {
        return ApiError::new("标题或副标题过长", 400, "invalid_fields").into_response();
    }

    let docs = state.docs.store.clone();
    let save_res = tokio::task::spawn_blocking(move || {
        if let Some(id) = section_id {
            if docs.update_section(&id, &title, &subtitle, &content)? {
                return Ok(id);
            }
        }
        let id = docs.create_section(&title, &subtitle, &content, position)?;
        // 尽力挂架：架不存在/已归档时书留在默认架（宽容语义，不报错）
        if let Some(shelf) = shelf_id.as_deref() {
            docs.move_section(&id, shelf)?;
        }
        Ok(id)
    })
    .await;

    match save_res {
        Ok(Ok(id)) => Json(serde_json::json!({ "ok": true, "id": id })).into_response(),
        Ok(Err(error)) => storage_error(error).into_response(),
        Err(_) => crate::kernel::http::errors::internal_error().into_response(),
    }
}

/// 重排中枢台栏目（仅管理员）：按给定 id 顺序落 position
pub async fn docs_reorder_sections(
    State(state): State<AppState>,
    _admin: Admin,
    request: Request,
) -> Response {
    let site = match request.extensions().get::<Site>().cloned() {
        Some(site) => site,
        None => return crate::kernel::http::errors::internal_error().into_response(),
    };
    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };

    let Some(raw_ids) = payload.get("ids").and_then(|v| v.as_array()) else {
        return ApiError::new("缺少 ids 字段", 400, "invalid_fields").into_response();
    };
    let ids: Vec<String> = raw_ids
        .iter()
        .filter_map(|v| v.as_str().map(|s| s.to_string()))
        .collect();

    let docs = state.docs.store.clone();
    let reorder_res = tokio::task::spawn_blocking(move || docs.reorder_sections(&ids)).await;

    match reorder_res {
        Ok(Ok(())) => Json(serde_json::json!({ "ok": true })).into_response(),
        Ok(Err(error)) => storage_error(error).into_response(),
        Err(_) => crate::kernel::http::errors::internal_error().into_response(),
    }
}

/// 删除中枢台栏目（仅管理员）：底层归档并非真删——数据留底（archived=1），
/// uuid 行各归各、同名栏互不覆盖；可走 restore 解档。
/// id 不存在视作已删成（幂等，重复拽删不报错）
pub async fn docs_delete_section(
    State(state): State<AppState>,
    _admin: Admin,
    request: Request,
) -> Response {
    let site = match request.extensions().get::<Site>().cloned() {
        Some(site) => site,
        None => return crate::kernel::http::errors::internal_error().into_response(),
    };
    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };

    let Some(section_id) = payload
        .get("id")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string())
    else {
        return ApiError::new("缺少 id 字段", 400, "invalid_fields").into_response();
    };

    let docs = state.docs.store.clone();
    let delete_res = tokio::task::spawn_blocking(move || docs.archive_section(&section_id)).await;

    match delete_res {
        Ok(Ok(_)) => Json(serde_json::json!({ "ok": true })).into_response(),
        Ok(Err(error)) => storage_error(error).into_response(),
        Err(_) => crate::kernel::http::errors::internal_error().into_response(),
    }
}

/// 解档归档栏目（仅管理员）：按 id 解档并放回指定位，返回该栏身份。
/// 撤回窗口内原行原样找回，不产生新 id
pub async fn docs_restore_section(
    State(state): State<AppState>,
    _admin: Admin,
    request: Request,
) -> Response {
    let site = match request.extensions().get::<Site>().cloned() {
        Some(site) => site,
        None => return crate::kernel::http::errors::internal_error().into_response(),
    };
    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };

    let Some(section_id) = payload
        .get("id")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string())
    else {
        return ApiError::new("缺少 id 字段", 400, "invalid_fields").into_response();
    };
    let position = payload
        .get("position")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;

    let docs = state.docs.store.clone();
    let restore_id = section_id.clone();
    let restore_res =
        tokio::task::spawn_blocking(move || docs.restore_section(&restore_id, position)).await;

    match restore_res {
        Ok(Ok(true)) => Json(serde_json::json!({ "ok": true, "id": section_id })).into_response(),
        Ok(Ok(false)) => {
            // 已不在档（从未归档或再次解档）：让客户端走新建兜底
            Json(serde_json::json!({ "ok": false })).into_response()
        }
        Ok(Err(error)) => storage_error(error).into_response(),
        Err(_) => crate::kernel::http::errors::internal_error().into_response(),
    }
}
