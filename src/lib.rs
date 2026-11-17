//! TianTing：个人站。组装根在 app.rs，域在 domains/，横切基座在 kernel/。
//!
//! 纪律（详见 docs/项目手册.md）：
//! - 依赖单向：domains → kernel；kernel 永不反向引用域。
//! - 域间协作只走 trait 端口（SessionAuthority、Mailer），禁止摸他域 store。
//! - 每域自有 SQLite 库与迁移链（kernel::sqlite 登记表），建表权归域自己。
//! - main.rs 与 app.rs 只做装配，不承载领域规则。

pub mod app;
pub mod domains;
pub mod kernel;
pub mod pages;

// 常用类型直出（tests 与 bin 的便捷入口；域内部代码请走完整路径）
pub use domains::identity::StoreError;
pub use domains::identity::{AuthSuccess, IdentityFailure, IdentityInitError, PublicUser};
pub use domains::mail::{MailDeliveryError, Mailer, UnavailableMailer};
pub use kernel::limiter::{AuthRateLimiter, RateLimitError};
