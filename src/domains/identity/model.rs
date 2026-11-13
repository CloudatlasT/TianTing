//! 对外可见的领域模型。JSON 形状即 API 契约。

use serde_json::json;

#[derive(Debug)]
pub struct PublicUser {
    pub id: String,
    pub username: String,
    pub created_at: String,
    pub role: String,
}

impl PublicUser {
    pub fn to_json(&self) -> serde_json::Value {
        json!({
            "id": self.id,
            "username": self.username,
            "createdAt": self.created_at,
            "role": self.role,
        })
    }
}

#[derive(Debug)]
pub struct AuthSuccess {
    pub user: serde_json::Value,
    pub token: String,
}
