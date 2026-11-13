//! hosting 域：账号托管。
//! 当前落浏览器运行时（内置 Chrome for Testing + 自包含 Xvfb）与账号存储
//! （data/hosting 目录台账）；协议层、登录窗、调度按后续顺序接入，不预埋空壳。

pub mod browser;
pub mod model;
pub mod store;
