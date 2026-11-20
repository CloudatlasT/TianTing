//! docs 域·书馆端点：书架聚合读 + 书架 CRUD/重排/归档解档 + 书换架。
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

/// 书馆聚合读（公开可读）：书架连书一次拉全，走廊与书脊墙零额外请求。
/// 附带当前用户是否为管理员的权限指示
pub async fn docs_get_library(State(state): State<AppState>, user: Option<CurrentUser>) -> Response {
    let docs = state.docs.store.clone();
    let library = tokio::task::spawn_blocking(move || docs.list_library()).await;
    let library = match library {
        Ok(Ok(library)) => library,
        Ok(Err(error)) => return storage_error(error).into_response(),
        Err(_) => return crate::kernel::http::errors::internal_error().into_response(),
    };

    let shelves: Vec<serde_json::Value> = library
        .into_iter()
        .map(|shelf| {
            serde_json::json!({
                "id": shelf.shelf.id,
                "name": shelf.shelf.name,
                "photo": shelf.shelf.photo,
                "books": shelf
                    .books
                    .into_iter()
                    .map(|book| {
                        serde_json::json!({
                            "id": book.id,
                            "title": book.title,
                            "subtitle": book.subtitle,
                            "updated_at": book.updated_at,
                        })
                    })
                    .collect::<Vec<_>>(),
            })
        })
        .collect();

    Json(serde_json::json!({
        "shelves": shelves,
        "can_edit": user.as_ref().is_some_and(|user| user.0.is_admin),
    }))
    .into_response()
}

/// 新建/更新书架（仅管理员）：带 id 更新已有书架，不带 id 新建并返回真实 id。
/// 名字即标志牌文字，photo 是图床图片名（空 = 只挂牌不挂相片）
pub async fn docs_save_shelf(State(state): State<AppState>, _admin: Admin, request: Request) -> Response {
    let site = match request.extensions().get::<Site>().cloned() {
        Some(site) => site,
        None => return crate::kernel::http::errors::internal_error().into_response(),
    };
    let payload = match json_payload_with_limit(request, &site.origin, 16 * 1024).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };

    let Some(name) = payload.get("name").and_then(|v| v.as_str()) else {
        return ApiError::new("缺少 name 字段", 400, "invalid_fields").into_response();
    };
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 100 {
        return ApiError::new("书架名不能为空且不超过 100 字", 400, "invalid_fields").into_response();
    }
    let photo = payload
        .get("photo")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if photo.chars().count() > 200 {
        return ApiError::new("相片名过长", 400, "invalid_fields").into_response();
    }
    let shelf_id = payload
        .get("id")
        .and_then(|v| v.as_str())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    if shelf_id.as_ref().is_some_and(|id| id.chars().count() > 100) {
        return ApiError::new("书架 id 非法", 400, "invalid_fields").into_response();
    }

    let docs = state.docs.store.clone();
    // 双层 Result：外层存储故障走 500 契约，内层 shelf_missing 是业务 404
    let save_res =
        tokio::task::spawn_blocking(
            move || -> Result<Result<String, &'static str>, rusqlite::Error> {
                if let Some(id) = shelf_id {
                    if !docs.update_shelf(&id, &name, &photo)? {
                        return Ok(Err("shelf_missing"));
                    }
                    return Ok(Ok(id));
                }
                Ok(Ok(docs.create_shelf(&name, &photo, None)?))
            },
        )
        .await;

    match save_res {
        Ok(Ok(Ok(id))) => Json(serde_json::json!({ "ok": true, "id": id })).into_response(),
        Ok(Ok(Err("shelf_missing"))) => {
            ApiError::new("书架不存在", 404, "not_found").into_response()
        }
        Ok(Ok(Err(_))) | Ok(Err(_)) => {
            crate::kernel::http::errors::internal_error().into_response()
        }
        Err(_) => crate::kernel::http::errors::internal_error().into_response(),
    }
}

/// 重排书架（仅管理员）：按给定 id 顺序落 position
pub async fn docs_reorder_shelves(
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
    let reorder_res = tokio::task::spawn_blocking(move || docs.reorder_shelves(&ids)).await;

    match reorder_res {
        Ok(Ok(())) => Json(serde_json::json!({ "ok": true })).into_response(),
        Ok(Err(error)) => storage_error(error).into_response(),
        Err(_) => crate::kernel::http::errors::internal_error().into_response(),
    }
}

/// 归档书架（仅管理员）：数据留底可解档；架内未归档书级联移回默认架。
/// 默认书架是兜底容器，不许归档
pub async fn docs_delete_shelf(State(state): State<AppState>, _admin: Admin, request: Request) -> Response {
    let site = match request.extensions().get::<Site>().cloned() {
        Some(site) => site,
        None => return crate::kernel::http::errors::internal_error().into_response(),
    };
    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };

    let Some(shelf_id) = payload
        .get("id")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string())
    else {
        return ApiError::new("缺少 id 字段", 400, "invalid_fields").into_response();
    };
    if shelf_id == super::store::DEFAULT_SHELF_ID {
        return ApiError::new("默认书架不可归档", 400, "invalid_fields").into_response();
    }

    let docs = state.docs.store.clone();
    let delete_res = tokio::task::spawn_blocking(move || docs.archive_shelf(&shelf_id)).await;

    match delete_res {
        Ok(Ok(Some(_))) => Json(serde_json::json!({ "ok": true })).into_response(),
        // id 不存在视作已删成（幂等，重复拽删不报错），与栏目删除同口径
        Ok(Ok(None)) => Json(serde_json::json!({ "ok": true })).into_response(),
        Ok(Err(error)) => storage_error(error).into_response(),
        Err(_) => crate::kernel::http::errors::internal_error().into_response(),
    }
}

/// 解档归档书架（仅管理员）：按 id 解档并放回指定位。
/// 已不在档（从未归档或再次解档）返回 ok=false 让前端走新建兜底
pub async fn docs_restore_shelf(State(state): State<AppState>, _admin: Admin, request: Request) -> Response {
    let site = match request.extensions().get::<Site>().cloned() {
        Some(site) => site,
        None => return crate::kernel::http::errors::internal_error().into_response(),
    };
    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };

    let Some(shelf_id) = payload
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
    let restore_id = shelf_id.clone();
    let restore_res =
        tokio::task::spawn_blocking(move || docs.restore_shelf(&restore_id, position)).await;

    match restore_res {
        Ok(Ok(true)) => Json(serde_json::json!({ "ok": true, "id": shelf_id })).into_response(),
        Ok(Ok(false)) => Json(serde_json::json!({ "ok": false })).into_response(),
        Ok(Err(error)) => storage_error(error).into_response(),
        Err(_) => crate::kernel::http::errors::internal_error().into_response(),
    }
}

/// 书换架（仅管理员）：栏目挂到目标书架。返回 false 表示书或架不存在
pub async fn docs_move_section(State(state): State<AppState>, _admin: Admin, request: Request) -> Response {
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
    let Some(shelf_id) = payload
        .get("shelf_id")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string())
    else {
        return ApiError::new("缺少 shelf_id 字段", 400, "invalid_fields").into_response();
    };

    let docs = state.docs.store.clone();
    let move_res =
        tokio::task::spawn_blocking(move || docs.move_section(&section_id, &shelf_id)).await;

    match move_res {
        Ok(Ok(true)) => Json(serde_json::json!({ "ok": true })).into_response(),
        Ok(Ok(false)) => {
            ApiError::new("书或书架不存在", 404, "not_found").into_response()
        }
        Ok(Err(error)) => storage_error(error).into_response(),
        Err(_) => crate::kernel::http::errors::internal_error().into_response(),
    }
}

/// 相片名单（仅管理员）：全部激活图片按创建时间倒序，书架侧板挂牌相片从
/// 这份名单里挑（前端已缓存过宽高的图直接复用 meta，不重复请求）
pub async fn docs_list_images(State(state): State<AppState>, _admin: Admin) -> Response {
    let docs = state.docs.store.clone();
    let images = tokio::task::spawn_blocking(move || docs.list_active_images()).await;
    let images = match images {
        Ok(Ok(images)) => images,
        Ok(Err(error)) => return storage_error(error).into_response(),
        Err(_) => return crate::kernel::http::errors::internal_error().into_response(),
    };

    let images: Vec<serde_json::Value> = images
        .into_iter()
        .map(|image| {
            serde_json::json!({
                "name": image.name,
                "width": image.width,
                "height": image.height,
            })
        })
        .collect();

    Json(serde_json::json!({ "images": images })).into_response()
}
