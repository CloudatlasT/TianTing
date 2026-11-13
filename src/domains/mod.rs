//! 业务域：identity（身份/会话权威）、mail（发信端口）、checkin（签到/经济）、
//! docs（中枢台栏目+图片）、mihomo（订阅/内核）、hosting（账号托管）。
//! 域间协作只走 trait 端口，禁止互相摸 store。

pub mod checkin;
pub mod docs;
pub mod hosting;
pub mod identity;
pub mod mail;
pub mod mihomo;
