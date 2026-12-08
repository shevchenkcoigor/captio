//! The tokens in the OS keychain. Not compiled into test builds (the `e2e` feature).

use keyring::Entry;

use crate::core::x::{StoreError, TokenStore};

const SERVICE: &str = "captio";
const ACCOUNT: &str = "x";

pub struct Keychain;

fn entry() -> Result<Entry, StoreError> {
    Entry::new(SERVICE, ACCOUNT).map_err(failed)
}

fn failed(error: keyring::Error) -> StoreError {
    StoreError(error.to_string())
}

// Bytes, not a password string: Windows stores a string as UTF-16, which would halve its 2560 byte limit.
impl TokenStore for Keychain {
    fn load(&self) -> Result<Option<Vec<u8>>, StoreError> {
        match entry()?.get_secret() {
            Ok(blob) => Ok(Some(blob)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(failed(error)),
        }
    }

    fn save(&self, blob: &[u8]) -> Result<(), StoreError> {
        entry()?.set_secret(blob).map_err(failed)
    }

    fn delete(&self) -> Result<(), StoreError> {
        match entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(failed(error)),
        }
    }
}
