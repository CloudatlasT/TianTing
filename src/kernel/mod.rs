//! 横切基座：密码学、限流、SQLite、配置。零业务——任何域的规则都不住这里，
//! 这里只提供域们都要用的地基。依赖方向：domains → kernel，本模块永不反向。

pub mod config;
pub mod crypto;
pub mod http;
pub mod limiter;
pub mod sqlite;
