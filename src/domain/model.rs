//! 对外可见的领域模型，JSON 形状与 avum 的 Python 版一致。

use serde_json::json;

#[derive(Debug)]
pub struct PublicUser {
    pub id: String,
    pub username: String,
    pub created_at: String,
}

impl PublicUser {
    pub fn to_json(&self) -> serde_json::Value {
        json!({
            "id": self.id,
            "username": self.username,
            "createdAt": self.created_at,
        })
    }
}

#[derive(Debug)]
pub struct AuthSuccess {
    pub user: serde_json::Value,
    pub token: String,
}
