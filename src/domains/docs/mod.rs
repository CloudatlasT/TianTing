//! docs 域：中枢台栏目 + 图片 + 书架三个切面（同库 data/docs.db、同 URL 空间
//! /api/docs/*，不假分离）。图片本体不在本站——转传图床，站内只发短链；
//! 书架是栏目的分组标签，书馆主页（走廊→书架→书）按它组织导航。

pub mod handlers;
pub mod image_handlers;
pub mod images;
pub mod picgo;
pub mod shelf;
pub mod shelf_handlers;
pub mod store;

use std::sync::Arc;

use axum::routing::{delete, get, post};
use axum::Router;

use crate::app::AppState;
use crate::kernel::http::method_not_allowed;

pub use picgo::PicgoConfig;
pub use store::{DocsInitError, DocsSection, DocsStore};

/// docs 域运行状态：存储 + 图床转传配置（None = 未配置，上传端点 503）。
/// 测试里直接构造后赋值注入 mock。
pub struct DocsState {
    pub store: Arc<DocsStore>,
    pub picgo: Option<Arc<PicgoConfig>>,
}

impl DocsState {
    pub fn new(store: Arc<DocsStore>, picgo: Option<Arc<PicgoConfig>>) -> Self {
        Self { store, picgo }
    }
}

/// 存储错误统一出口：docs 域不向外泄漏 rusqlite 细节，一律 500 契约。
pub fn storage_error(error: rusqlite::Error) -> crate::kernel::http::errors::ApiError {
    tracing::error!(error = %error, "docs storage failure; responding 500");
    crate::kernel::http::errors::ApiError::new(
        "服务暂时不可用，请稍后重试。",
        500,
        "internal_error",
    )
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/docs/library",
            get(shelf_handlers::docs_get_library).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/shelf",
            post(shelf_handlers::docs_save_shelf)
                .delete(shelf_handlers::docs_delete_shelf)
                .fallback(method_not_allowed),
        )
        .route(
            "/api/docs/shelf/restore",
            post(shelf_handlers::docs_restore_shelf).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/shelves/reorder",
            post(shelf_handlers::docs_reorder_shelves).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/section/move",
            post(shelf_handlers::docs_move_section).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/imgs",
            get(shelf_handlers::docs_list_images).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/content",
            get(handlers::docs_get_content)
                .post(handlers::docs_save_content)
                .fallback(method_not_allowed),
        )
        .route(
            "/api/docs/reorder",
            post(handlers::docs_reorder_sections).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/section",
            delete(handlers::docs_delete_section).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/section/restore",
            post(handlers::docs_restore_section).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/img",
            post(image_handlers::docs_upload_image).fallback(method_not_allowed),
        )
        .route(
            "/i/{name}",
            get(image_handlers::docs_image_redirect).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/img/meta/{name}",
            get(image_handlers::docs_image_meta).fallback(method_not_allowed),
        )
}
