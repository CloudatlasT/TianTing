//! 密码学原语：scrypt 口令哈希、SHA-256、HMAC、安全随机。
//! 只提供纯函数，不接触数据库与 HTTP。

use base64::Engine;
use hmac::Mac;
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

/// 与 avum 的 identity.py 相同的 scrypt 参数：n=2^15、r=8、p=3、dklen=64。
const SCRYPT_LOG_N: u8 = 15;
const SCRYPT_R: u32 = 8;
const SCRYPT_P: u32 = 3;
const SCRYPT_DKLEN: usize = 64;
const SCRYPT_SALT_LEN: usize = 16;

static SCRYPT_PARAMS: OnceLock<scrypt::Params> = OnceLock::new();

fn scrypt_params() -> &'static scrypt::Params {
    SCRYPT_PARAMS.get_or_init(|| {
        scrypt::Params::new(SCRYPT_LOG_N, SCRYPT_R, SCRYPT_P, SCRYPT_DKLEN)
            .expect("fixed scrypt parameters must be valid")
    })
}

/// 口令哈希；salt 长度应为 [`SCRYPT_SALT_LEN`]。
pub fn password_hash(password: &[u8], salt: &[u8]) -> Vec<u8> {
    let mut output = vec![0u8; SCRYPT_DKLEN];
    scrypt::scrypt(password, salt, scrypt_params(), &mut output)
        .expect("output buffer has the declared dklen");
    output
}

pub const SCRYPT_SALT_BYTES: usize = SCRYPT_SALT_LEN;
pub const PASSWORD_HASH_BYTES: usize = SCRYPT_DKLEN;

pub fn sha256(data: &[u8]) -> Vec<u8> {
    Sha256::digest(data).to_vec()
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = <hmac::Hmac<Sha256> as hmac::Mac>::new_from_slice(key)
        .expect("hmac accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

pub fn random_bytes(length: usize) -> Vec<u8> {
    let mut buffer = vec![0u8; length];
    rand::thread_rng().fill_bytes(&mut buffer);
    buffer
}

pub fn random_urlsafe(bytes: usize) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random_bytes(bytes))
}

pub fn random_below(upper: u64) -> u64 {
    use rand::Rng;
    rand::thread_rng().gen_range(0..upper)
}
