//! Metadata-only discovery in the same store used by `keyring`.

const USER_PREFIX: &str = "ai-configuration-";
const SERVICE: &str = "DFCompanion";

/// Identifier the credential vault uses for the key belonging to provider `id`.
///
/// On Windows this is keyring's `user.service` target name, which Credential
/// Manager displays as the entry's "Internet or network address". Other
/// keyring backends identify entries by service and account name.
#[cfg(windows)]
pub(super) fn entry_identifier(id: &str) -> String {
    format!("{USER_PREFIX}{id}.{SERVICE}")
}

/// Identifier the credential vault uses for the key belonging to provider `id`.
#[cfg(not(windows))]
pub(super) fn entry_identifier(id: &str) -> String {
    format!("{SERVICE} / {USER_PREFIX}{id}")
}

fn provider_id(user: &str) -> Option<String> {
    let id = user.strip_prefix(USER_PREFIX)?;
    (!id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')))
    .then(|| id.to_owned())
}

#[cfg(all(windows, not(test)))]
pub(super) fn list() -> Result<Vec<String>, String> {
    use std::{ptr, slice};
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_NOT_FOUND},
        Security::Credentials::{CredEnumerateW, CredFree, CREDENTIALW, CRED_TYPE_GENERIC},
    };

    struct Credentials(*mut *mut CREDENTIALW);
    impl Drop for Credentials {
        fn drop(&mut self) {
            // SAFETY: this is the unmodified allocation returned by CredEnumerateW.
            unsafe { CredFree(self.0.cast()) };
        }
    }

    let filter: Vec<u16> = format!("{USER_PREFIX}*")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut count = 0;
    let mut entries = ptr::null_mut();
    // SAFETY: the filter is NUL terminated and both output pointers are writable.
    let success = unsafe { CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut entries) };
    if success == 0 {
        // SAFETY: read immediately after the failed Windows API call.
        return if unsafe { GetLastError() } == ERROR_NOT_FOUND {
            Ok(Vec::new())
        } else {
            Err(
                "Could not list DFCompanion keys in the operating system credential vault."
                    .to_owned(),
            )
        };
    }
    if entries.is_null() {
        return Err(
            "The operating system credential vault returned an invalid listing.".to_owned(),
        );
    }
    let allocation = Credentials(entries);
    // SAFETY: a successful call supplies count credential pointers valid until CredFree.
    let entries = unsafe { slice::from_raw_parts(allocation.0, count as usize) };
    let mut ids = Vec::new();
    for &entry in entries {
        // SAFETY: each entry points to a credential in the live API allocation.
        let entry = unsafe { entry.as_ref() }
            .ok_or("The operating system credential vault returned an invalid entry.")?;
        if entry.Type != CRED_TYPE_GENERIC || entry.TargetName.is_null() {
            continue;
        }
        let mut length = 0;
        // SAFETY: TargetName is a NUL-terminated UTF-16 string in the live allocation.
        while unsafe { *entry.TargetName.add(length) } != 0 {
            length += 1;
        }
        // SAFETY: length was measured within the API-provided string above.
        let target = String::from_utf16(unsafe { slice::from_raw_parts(entry.TargetName, length) })
            .map_err(|_| "The operating system credential vault returned an invalid name.")?;
        if let Some(id) = target
            .strip_suffix(&format!(".{SERVICE}"))
            .and_then(provider_id)
        {
            ids.push(id);
        }
    }
    ids.sort();
    Ok(ids)
}

#[cfg(all(target_os = "linux", not(test)))]
pub(super) fn list() -> Result<Vec<String>, String> {
    use secret_service::{blocking::SecretService, EncryptionType};
    use std::collections::HashMap;

    let error = |_| "Could not list DFCompanion keys in the desktop Secret Service.".to_owned();
    let service = SecretService::connect(EncryptionType::Dh).map_err(error)?;
    let items = service
        .search_items(HashMap::from([("service", SERVICE)]))
        .map_err(error)?;
    let mut ids = Vec::new();
    for item in items.unlocked.into_iter().chain(items.locked) {
        let attributes = item.get_attributes().map_err(error)?;
        // Other targets are different keyring identities, not keys our normal Entry can use.
        if attributes
            .get("target")
            .is_some_and(|target| target != "default")
        {
            continue;
        }
        if let Some(id) = attributes
            .get("username")
            .and_then(|user| provider_id(user))
        {
            ids.push(id);
        }
    }
    ids.sort();
    if ids.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(
            "The desktop Secret Service contains ambiguous DFCompanion credentials.".to_owned(),
        );
    }
    Ok(ids)
}

#[cfg(all(not(any(windows, target_os = "linux")), not(test)))]
pub(super) fn list() -> Result<Vec<String>, String> {
    Err("Credential discovery is not supported on this platform.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_identify_entries_by_their_vault_identifier() {
        #[cfg(windows)]
        assert_eq!(
            entry_identifier("abc123"),
            "ai-configuration-abc123.DFCompanion"
        );
        #[cfg(not(windows))]
        assert_eq!(
            entry_identifier("abc123"),
            "DFCompanion / ai-configuration-abc123"
        );
    }

    #[test]
    fn should_recognize_only_namespaced_provider_users() {
        assert_eq!(
            provider_id("ai-configuration-legacy-123").as_deref(),
            Some("legacy-123")
        );
        for name in [
            "other-provider",
            "ai-configuration-",
            "ai-configuration-../other",
        ] {
            assert_eq!(provider_id(name), None);
        }
    }
}
