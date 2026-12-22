//! Where the signed-in user's refresh token is kept between sessions: the
//! operating system's credential store when there is one, otherwise a file
//! that only the user can read (the same arrangement as the Immich key).
//!
//! The file exists only while the credential store does not hold the latest
//! login, so when both have one, the file is the newer. That matters because
//! the server rotates the refresh token: an older one is dead.

use super::keyring;
use super::oauth::StoredLogin;
use std::path::Path;

pub struct Loaded {
    pub login: StoredLogin,
    pub in_credential_store: bool,
}

/// Keep `login`. Returns whether it went into the credential store.
pub fn save(file: &Path, login: &StoredLogin) -> Result<bool, String> {
    let text = serde_json::to_string(login).map_err(|e| e.to_string())?;
    if keyring::save(&text) {
        match std::fs::remove_file(file) {
            Ok(()) => return Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(true),
            // A stale file would win over the entry just written.
            Err(e) => log::warn!("Could not remove the old Commons login file: {e}"),
        }
    }
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    write_private(file, &text).map_err(|e| e.to_string())?;
    Ok(false)
}

pub fn load(file: &Path) -> Option<Loaded> {
    let parse = |text: String| {
        serde_json::from_str::<StoredLogin>(&text)
            .ok()
            .filter(|login| !login.refresh_token.is_empty())
    };
    if let Some(login) = std::fs::read_to_string(file).ok().and_then(parse) {
        return Some(Loaded {
            login,
            in_credential_store: false,
        });
    }
    keyring::load().and_then(parse).map(|login| Loaded {
        login,
        in_credential_store: true,
    })
}

pub fn clear(file: &Path) {
    keyring::clear();
    let _ = std::fs::remove_file(file);
}

/// Write through a temporary file that is private from the start.
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let temporary = file.with_extension("tmp");
    let _ = std::fs::remove_file(&temporary);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(&temporary)?.write_all(text.as_bytes())?;
    std::fs::rename(&temporary, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests use the stand-in `keyring::fake`, never the real credential store.
    #[test]
    fn file_fallback_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("commons-login");
        assert!(load(&file).is_none());
        let login = StoredLogin {
            refresh_token: "r1".into(),
            username: "Harald Krichel".into(),
        };
        std::fs::write(&file, serde_json::to_string(&login).unwrap()).unwrap();
        let loaded = load(&file).unwrap();
        assert_eq!(loaded.login, login);
        assert!(!loaded.in_credential_store);

        clear(&file);
        assert!(!file.exists());
    }

    #[test]
    fn the_file_wins_over_an_older_credential_store_entry() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("commons-login");
        let login = |token: &str| StoredLogin {
            refresh_token: token.into(),
            username: "Harald Krichel".into(),
        };
        keyring::fake::set_refusing(false);
        assert!(save(&file, &login("r1")).unwrap());
        assert_eq!(load(&file).unwrap().login.refresh_token, "r1");

        // The store refuses the rotated token: the old entry stays behind.
        keyring::fake::set_refusing(true);
        assert!(!save(&file, &login("r2")).unwrap());
        assert_eq!(load(&file).unwrap().login.refresh_token, "r2");

        // It works again: back into the store, the file is gone.
        keyring::fake::set_refusing(false);
        assert!(save(&file, &login("r3")).unwrap());
        assert!(!file.exists());
        assert_eq!(load(&file).unwrap().login.refresh_token, "r3");
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("commons-login");
        write_private(&file, "x").unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_login_without_refresh_token_is_no_login() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("commons-login");
        std::fs::write(&file, r#"{"username":"x"}"#).unwrap();
        assert!(load(&file).is_none());
        std::fs::write(&file, "garbage").unwrap();
        assert!(load(&file).is_none());
    }
}
