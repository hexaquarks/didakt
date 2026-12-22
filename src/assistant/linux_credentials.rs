use std::collections::HashMap;

use dbus_secret_service::{EncryptionType, Error, Item, SecretService};
use secrecy::SecretString;

use super::{AssistantError, KEYCHAIN_SERVICE};

fn missing_service(error: &dbus::Error) -> bool {
    error.name() == Some("org.freedesktop.DBus.Error.ServiceUnknown")
}

fn connection_error(error: Error) -> AssistantError {
    // A missing session bus, denied access or a timeout cannot establish service absence.
    if let Error::Dbus(error) = error
        && missing_service(&error)
    {
        return AssistantError::NoSecretService;
    }

    AssistantError::CredentialStore
}

pub(super) fn read(account: &str) -> Result<Option<SecretString>, AssistantError> {
    // keyring's search unlocks locked items. Use its backend directly for silent reads.
    let service = SecretService::connect(EncryptionType::Dh).map_err(connection_error)?;
    find(&service, account).map_err(|_| AssistantError::CredentialStore)
}

fn find(service: &SecretService, account: &str) -> Result<Option<SecretString>, Error> {
    let mut attributes = HashMap::from([
        ("service", KEYCHAIN_SERVICE),
        ("username", account),
        ("target", "default"),
    ]);
    let matches = service.search_items(attributes.clone())?;
    if !matches.locked.is_empty() {
        return Err(Error::Locked);
    }
    if !matches.unlocked.is_empty() {
        return read_unique(&matches.unlocked);
    }

    // Match keyring's default collection lookup before treating a key as absent.
    let collection = service.get_default_collection()?;
    if collection.is_locked()? {
        return Err(Error::Locked);
    }

    attributes.remove("target");
    read_unique(&collection.search_items(attributes)?)
}

fn read_unique(items: &[Item<'_>]) -> Result<Option<SecretString>, Error> {
    match items {
        [] => Ok(None),
        [item] => {
            let key = String::from_utf8(item.get_secret()?).map_err(|_| Error::Parse)?;
            Ok(Some(key.into()))
        }
        _ => Err(Error::Parse),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unknown_service_allows_consent() {
        let missing = dbus::Error::new_custom("org.freedesktop.DBus.Error.ServiceUnknown", "");
        assert_eq!(
            connection_error(Error::Dbus(missing)),
            AssistantError::NoSecretService
        );

        for name in [
            "org.freedesktop.DBus.Error.AccessDenied",
            "org.freedesktop.DBus.Error.NoReply",
            "org.freedesktop.DBus.Error.Disconnected",
            "org.freedesktop.DBus.Error.Spawn.ServiceNotFound",
        ] {
            let denied = dbus::Error::new_custom(name, "ServiceUnknown");
            assert_eq!(
                connection_error(Error::Dbus(denied)),
                AssistantError::CredentialStore
            );
        }

        for error in [
            Error::Unavailable,
            Error::Locked,
            Error::Prompt,
            Error::Parse,
            Error::NoResult,
        ] {
            assert_eq!(connection_error(error), AssistantError::CredentialStore);
        }
    }
}
