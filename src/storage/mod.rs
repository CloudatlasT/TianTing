mod fortune_store;
mod identity_store;
mod docs_store;

pub use fortune_store::{FortuneInitError, FortuneStore};
pub use identity_store::{EMAIL_CODE_TTL, IdentityStore, StoreError};
pub use docs_store::{ADMIN_USERNAME, DocsInitError, DocsStore};
