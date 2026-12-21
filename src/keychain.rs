use anyhow::{Context, Result};
use keyring::{Entry, Error};

const SERVICE: &str = "be.nostu.native";
const ACCOUNT: &str = "nip46-session";

fn entry() -> Result<Entry> {
    Entry::new(SERVICE, ACCOUNT).context("failed to open keychain entry for NIP-46 session")
}

pub fn save_session(session_json: &str) -> Result<()> {
    entry()?
        .set_password(session_json)
        .context("failed to save NIP-46 session to keychain")
}

pub fn load_session() -> Result<Option<String>> {
    match entry()?.get_password() {
        Ok(session) => Ok(Some(session)),
        Err(Error::NoEntry) => Ok(None),
        Err(err) => Err(err).context("failed to read NIP-46 session from keychain"),
    }
}

pub fn delete_session() -> Result<()> {
    match entry()?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(err) => Err(err).context("failed to delete NIP-46 session from keychain"),
    }
}
