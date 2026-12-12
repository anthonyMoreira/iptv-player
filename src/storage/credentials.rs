use keyring::Entry;
use thiserror::Error;

const SERVICE_NAME: &str = "iptv-player-xtream";

#[derive(Debug, Error)]
pub enum CredentialError {
    #[error("Windows Credential Manager error: {0}")]
    Keyring(#[from] keyring::Error),
}

pub fn save_password(account_key: &str, password: &str) -> Result<(), CredentialError> {
    let entry = Entry::new(SERVICE_NAME, account_key)?;
    entry.set_password(password)?;
    Ok(())
}

pub fn load_password(account_key: &str) -> Result<Option<String>, CredentialError> {
    let entry = Entry::new(SERVICE_NAME, account_key)?;
    match entry.get_password() {
        Ok(pw) => Ok(Some(pw)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn delete_password(account_key: &str) -> Result<(), CredentialError> {
    let entry = Entry::new(SERVICE_NAME, account_key)?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}
