//! API keys in the operating system credential vault, through `keyring`, and
//! metadata-only listing of them in the same store.
//!
//! On Windows an entry is named `dfcompanion:<start of provider ID>`, short enough
//! to read in Credential Manager, and its user name is `<provider name>:<provider
//! ID>`. The full ID there decides whose key it is; the name is only a label, which
//! tells what an orphaned key was for. Elsewhere, keyring finds entries by user
//! name, so that has to stay the same and holds no provider name.

use keyring::{Entry, Error};

use super::{CredentialVault, SavedKey};

const SERVICE: &str = "DFCompanion";
#[cfg(windows)]
const TARGET_PREFIX: &str = "dfcompanion:";
#[cfg(windows)]
const TARGET_ID_CHARS: usize = 8;
#[cfg(not(windows))]
const USER_PREFIX: &str = "ai-configuration-";

const UNAVAILABLE: &str = "The operating system credential vault is unavailable.";

/// Name shown for the key of provider `id` in the credential vault.
#[cfg(windows)]
pub(super) fn entry_identifier(id: &str) -> String {
    format!("{TARGET_PREFIX}{}", id_start(id))
}

/// Name shown for the key of provider `id` in the credential vault.
#[cfg(not(windows))]
pub(super) fn entry_identifier(id: &str) -> String {
    format!("{SERVICE} / {USER_PREFIX}{id}")
}

/// Whether two providers would need the same vault entry.
pub(super) fn share_entry(a: &str, b: &str) -> bool {
    entry_identifier(a).eq_ignore_ascii_case(&entry_identifier(b))
}

#[cfg(windows)]
fn id_start(id: &str) -> String {
    id.chars().take(TARGET_ID_CHARS).collect()
}

fn is_provider_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

#[cfg(windows)]
fn user_name(provider_name: &str, id: &str) -> String {
    // A NUL would end the text before the ID.
    let name: String = provider_name.chars().filter(|c| !c.is_control()).collect();
    format!("{name}:{id}")
}

/// Provider names can contain colons, but IDs cannot.
#[cfg(windows)]
fn parse_user_name(user: &str) -> Option<SavedKey> {
    let (name, id) = user.rsplit_once(':')?;
    is_provider_id(id).then(|| SavedKey {
        id: id.to_owned(),
        provider_name: (!name.is_empty()).then(|| name.to_owned()),
    })
}

#[cfg(windows)]
fn entry(id: &str, provider_name: &str) -> Result<Entry, String> {
    Entry::new_with_target(
        &entry_identifier(id),
        SERVICE,
        &user_name(provider_name, id),
    )
    .map_err(|_| "Could not access the operating system credential vault.".to_owned())
}

#[cfg(not(windows))]
fn entry(id: &str, _provider_name: &str) -> Result<Entry, String> {
    Entry::new(SERVICE, &format!("{USER_PREFIX}{id}"))
        .map_err(|_| "Could not access the operating system credential vault.".to_owned())
}

/// Returns whether the entry exists, or an error if it is not for provider `id`:
/// its name holds only the start of the ID.
#[cfg(windows)]
fn exists(entry: &Entry, id: &str) -> Result<bool, String> {
    let attributes = match entry.get_attributes() {
        Ok(attributes) => attributes,
        Err(Error::NoEntry) => return Ok(false),
        Err(_) => return Err(UNAVAILABLE.to_owned()),
    };
    let owner = attributes
        .get("username")
        .and_then(|user| parse_user_name(user));
    if owner.is_some_and(|owner| owner.id == id) {
        return Ok(true);
    }
    Err(format!(
        "The entry {} in the operating system credential vault does not belong to this provider, so it was left alone. Delete it there, then save the API key again.",
        entry_identifier(id)
    ))
}

#[cfg(not(windows))]
fn exists(_entry: &Entry, _id: &str) -> Result<bool, String> {
    Ok(true)
}

#[cfg_attr(test, allow(dead_code))]
pub(super) struct OsCredentialVault;

impl CredentialVault for OsCredentialVault {
    fn list(&self) -> Result<Vec<SavedKey>, String> {
        list()
    }

    fn get(&self, id: &str) -> Result<Option<String>, String> {
        let entry = entry(id, "")?;
        if !exists(&entry, id)? {
            return Ok(None);
        }
        match entry.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(Error::NoEntry) => Ok(None),
            Err(_) => Err(UNAVAILABLE.to_owned()),
        }
    }

    fn save(&self, id: &str, provider_name: &str, key: &str) -> Result<(), String> {
        let entry = entry(id, provider_name)?;
        exists(&entry, id)?;
        entry.set_password(key).map_err(|_| {
            "Could not save the API key to the operating system credential vault.".to_owned()
        })
    }

    #[cfg(windows)]
    fn rename(&self, id: &str, provider_name: &str) -> Result<(), String> {
        let entry = entry(id, provider_name)?;
        if !exists(&entry, id)? {
            return Ok(());
        }
        let user = user_name(provider_name, id);
        entry
            .update_attributes(&std::collections::HashMap::from([(
                "username",
                user.as_str(),
            )]))
            .map_err(|_| UNAVAILABLE.to_owned())
    }

    #[cfg(not(windows))]
    fn rename(&self, _id: &str, _provider_name: &str) -> Result<(), String> {
        Ok(())
    }

    fn forget(&self, id: &str) -> Result<(), String> {
        let entry = entry(id, "")?;
        if !exists(&entry, id)? {
            return Ok(());
        }
        match entry.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(_) => Err(
                "Could not remove the API key from the operating system credential vault."
                    .to_owned(),
            ),
        }
    }
}

#[cfg(windows)]
fn list() -> Result<Vec<SavedKey>, String> {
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

    let filter: Vec<u16> = format!("{TARGET_PREFIX}*")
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
    /// # Safety
    /// `text` must be null or point to a NUL-terminated UTF-16 string.
    unsafe fn read_text(text: *const u16) -> Option<String> {
        if text.is_null() {
            return None;
        }
        let mut length = 0;
        while *text.add(length) != 0 {
            length += 1;
        }
        String::from_utf16(slice::from_raw_parts(text, length)).ok()
    }

    let allocation = Credentials(entries);
    // SAFETY: a successful call supplies count credential pointers valid until CredFree.
    let entries = unsafe { slice::from_raw_parts(allocation.0, count as usize) };
    let mut keys = Vec::new();
    for &entry in entries {
        // SAFETY: each entry points to a credential in the live API allocation.
        let entry = unsafe { entry.as_ref() }
            .ok_or("The operating system credential vault returned an invalid entry.")?;
        if entry.Type != CRED_TYPE_GENERIC {
            continue;
        }
        // SAFETY: both are NUL-terminated strings or null in the live allocation.
        let (target, user) = unsafe { (read_text(entry.TargetName), read_text(entry.UserName)) };
        // An entry whose two parts disagree is not one that we could use.
        if let Some(key) = user.as_deref().and_then(parse_user_name) {
            if target.is_some_and(|target| target.eq_ignore_ascii_case(&entry_identifier(&key.id)))
            {
                keys.push(key);
            }
        }
    }
    Ok(keys)
}

#[cfg(target_os = "linux")]
fn list() -> Result<Vec<SavedKey>, String> {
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
            .and_then(|user| user.strip_prefix(USER_PREFIX))
            .filter(|id| is_provider_id(id))
        {
            ids.push(id.to_owned());
        }
    }
    ids.sort();
    if ids.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(
            "The desktop Secret Service contains ambiguous DFCompanion credentials.".to_owned(),
        );
    }
    Ok(ids
        .into_iter()
        .map(|id| SavedKey {
            id,
            provider_name: None,
        })
        .collect())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn list() -> Result<Vec<SavedKey>, String> {
    Err("Credential discovery is not supported on this platform.".to_owned())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn should_name_entries_by_the_start_of_the_provider_id() {
        assert_eq!(entry_identifier("3fa91c02d4e5"), "dfcompanion:3fa91c02");
        assert_eq!(entry_identifier("abc"), "dfcompanion:abc");
        assert!(share_entry("3fa91c02d4e5", "3FA91C02ffff"));
        assert!(!share_entry("3fa91c02d4e5", "3fa91c03d4e5"));
    }

    #[test]
    fn should_read_the_provider_name_and_id_from_the_user_name() {
        let parse = |user: &str| parse_user_name(user).map(|key| (key.provider_name, key.id));
        assert_eq!(
            parse(&user_name("Local: GPU 1", "abc-123")),
            Some((Some("Local: GPU 1".to_owned()), "abc-123".to_owned()))
        );
        assert_eq!(parse(":abc"), Some((None, "abc".to_owned())));
        assert_eq!(user_name("A\0B", "abc"), "AB:abc");
        for user in ["abc", "Name:", "Name:../other", ""] {
            assert!(parse(user).is_none(), "{user}");
        }
    }

    /// Uses entries of its own in the real vault and removes them, also on failure.
    #[test]
    #[ignore = "writes temporary entries to the Windows credential vault"]
    fn should_keep_each_key_with_its_provider_in_the_windows_vault() {
        const ID: &str = "zztest01-dfcompanion-a";
        const OTHER: &str = "zztest01-dfcompanion-b";
        struct Cleanup;
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = OsCredentialVault.forget(ID);
                let _ = OsCredentialVault.forget(OTHER);
            }
        }
        let _cleanup = Cleanup;
        let vault = OsCredentialVault;
        let listed = || {
            vault
                .list()
                .unwrap()
                .into_iter()
                .filter(|key| key.id.starts_with("zztest01"))
                .map(|key| (key.id, key.provider_name.unwrap_or_default()))
                .collect::<Vec<_>>()
        };
        assert_eq!(vault.get(ID).unwrap(), None);
        vault.rename(ID, "Nothing saved").unwrap();
        vault.forget(ID).unwrap();
        assert!(listed().is_empty());

        vault.save(ID, "First: name", "fake-key-1").unwrap();
        assert_eq!(listed(), [(ID.to_owned(), "First: name".to_owned())]);
        vault.rename(ID, "Zweiter Näme").unwrap();
        assert_eq!(listed(), [(ID.to_owned(), "Zweiter Näme".to_owned())]);
        assert_eq!(vault.get(ID).unwrap().as_deref(), Some("fake-key-1"));
        vault.save(ID, "Third", "fake-key-2").unwrap();
        assert_eq!(listed(), [(ID.to_owned(), "Third".to_owned())]);

        // Another provider with the same entry name cannot touch the key.
        assert!(vault.get(OTHER).is_err());
        assert!(vault.save(OTHER, "Other", "fake-key-3").is_err());
        assert!(vault.rename(OTHER, "Other").is_err());
        assert!(vault.forget(OTHER).is_err());
        assert_eq!(vault.get(ID).unwrap().as_deref(), Some("fake-key-2"));

        // The longest provider name still fits.
        let long = "n".repeat(crate::ai_config::MAX_NAME_BYTES);
        vault.save(ID, &long, "fake-key-4").unwrap();
        assert_eq!(listed(), [(ID.to_owned(), long)]);

        vault.forget(ID).unwrap();
        assert!(listed().is_empty());
        assert_eq!(vault.get(ID).unwrap(), None);
    }
}
