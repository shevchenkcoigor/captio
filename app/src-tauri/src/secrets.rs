//! The tokens in the OS keychain. Not compiled into test builds (the `e2e` feature).

use keyring::Entry;

use crate::core::auth::{StoreError, TokenStore};

const SERVICE: &str = "captio";

/// One entry of the keychain. Windows limits each to 2560 bytes.
pub struct Keychain(&'static str);

impl Keychain {
    pub const X: Self = Self("x");
    pub const PINTEREST_APP: Self = Self("pinterest-app");
    pub const PINTEREST_TOKENS: Self = Self("pinterest");
    pub const PINTEREST_ACCESS: Self = Self("pinterest-access");

    fn entry(&self) -> Result<Entry, StoreError> {
        Entry::new(SERVICE, self.0).map_err(failed)
    }
}

fn failed(error: keyring::Error) -> StoreError {
    StoreError(error.to_string())
}

// Bytes, not a password string: Windows stores a string as UTF-16, which would halve its 2560 byte limit.
impl TokenStore for Keychain {
    fn load(&self) -> Result<Option<Vec<u8>>, StoreError> {
        match self.entry()?.get_secret() {
            Ok(blob) => Ok(Some(blob)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(failed(error)),
        }
    }

    fn save(&self, blob: &[u8]) -> Result<(), StoreError> {
        self.entry()?.set_secret(blob).map_err(failed)
    }

    fn delete(&self) -> Result<(), StoreError> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(failed(error)),
        }
    }
}
