//! Lock-screen password file parsing and verification.
//!
//! The file lives outside `/home/rusty` (`/home/.rustyos-auth` in the VM) so
//! the sandboxed desktop session can read it but cannot rewrite it. The
//! default password is `rusty` until the file is changed by the system owner.

use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// Iterated SHA-256 rounds for the default password file.
pub const DEFAULT_ITERATIONS: u32 = 4096;
/// Default password for a fresh image (documented for the preview).
pub const DEFAULT_PASSWORD: &str = "rusty";
/// Default salt stored in a fresh password file.
pub const DEFAULT_SALT: &str = "rustyos";
/// Precomputed hash for the default password, salt, and iteration count.
pub const DEFAULT_HASH: &str = "e92aa92228b75090e4f9a5951e37016007c58cdce959e5143551bc2ae191ba77";

/// Parsed lock-screen authentication record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthConfig {
    pub salt: String,
    pub iterations: u32,
    pub hash: String,
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Derive the stored hash for `password` with `salt` and `iterations`.
pub fn hash_password(password: &str, salt: &str, iterations: u32) -> String {
    let rounds = iterations.max(1);
    let mut value = sha256_hex(format!("{salt}:{password}").as_bytes());
    for _ in 1..rounds {
        value = sha256_hex(format!("{value}{salt}").as_bytes());
    }
    value
}

/// Default authentication record: password `rusty`.
pub fn default_config() -> AuthConfig {
    AuthConfig {
        salt: DEFAULT_SALT.to_string(),
        iterations: DEFAULT_ITERATIONS,
        hash: DEFAULT_HASH.to_string(),
    }
}

/// Serialize the default authentication record for `/home/.rustyos-auth`.
pub fn default_auth_contents() -> String {
    let config = default_config();
    format!(
        "version=1\nsalt={}\niterations={}\nhash={}\n",
        config.salt, config.iterations, config.hash
    )
}

/// Parse a password file. Invalid or missing fields return an error so the
/// caller can fall back to the default record.
pub fn parse_auth(text: &str) -> Result<AuthConfig, String> {
    let mut salt = None;
    let mut iterations = None;
    let mut hash = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "salt" => salt = Some(value.trim().to_string()),
            "iterations" => {
                iterations = Some(
                    value
                        .trim()
                        .parse::<u32>()
                        .map_err(|_| "bad iterations".to_string())?,
                )
            }
            "hash" => hash = Some(value.trim().to_string()),
            _ => {}
        }
    }
    let salt = salt.ok_or_else(|| "missing salt".to_string())?;
    let iterations = iterations.ok_or_else(|| "missing iterations".to_string())?;
    let hash = hash.ok_or_else(|| "missing hash".to_string())?;
    if salt.is_empty() || hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid salt or hash".to_string());
    }
    if iterations == 0 || iterations > 1_000_000 {
        return Err("iterations out of range".to_string());
    }
    Ok(AuthConfig {
        salt,
        iterations,
        hash: hash.to_ascii_lowercase(),
    })
}

/// Load the password file, falling back to the default record when absent or
/// malformed.
pub fn load_or_default(path: &Path) -> (AuthConfig, bool) {
    match fs::read_to_string(path)
        .map_err(|error| format!("read {}: {error}", path.display()))
        .and_then(|text| parse_auth(&text))
    {
        Ok(config) => (config, true),
        Err(_) => (default_config(), false),
    }
}

/// Path of the password file for a given home directory.
pub fn auth_path_for_home(home: &Path) -> PathBuf {
    if home == Path::new("/home/rusty") {
        PathBuf::from("/home/.rustyos-auth")
    } else {
        home.join(".rustyos-auth")
    }
}

impl AuthConfig {
    /// Constant-time comparison of the derived hash and the stored hash.
    pub fn verify(&self, password: &str) -> bool {
        let candidate = hash_password(password, &self.salt, self.iterations);
        let expected = self.hash.as_bytes();
        let actual = candidate.as_bytes();
        if expected.len() != actual.len() {
            return false;
        }
        let mut diff = 0u8;
        for (a, b) in expected.iter().zip(actual.iter()) {
            diff |= a ^ b;
        }
        diff == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_auth_accepts_rusty_and_rejects_other_passwords() {
        let config = default_config();
        assert!(config.verify(DEFAULT_PASSWORD));
        assert!(!config.verify("wrong"));
        assert!(!config.verify(""));
    }

    #[test]
    fn default_file_roundtrips_and_is_deterministic() {
        let text = default_auth_contents();
        let parsed = parse_auth(&text).expect("parse default");
        assert_eq!(parsed, default_config());
        assert_eq!(text, default_auth_contents());
        assert!(!text.lines().any(|line| line == DEFAULT_PASSWORD));
        assert!(text.contains(DEFAULT_HASH));
        assert_eq!(
            hash_password(DEFAULT_PASSWORD, DEFAULT_SALT, DEFAULT_ITERATIONS),
            DEFAULT_HASH
        );
    }

    #[test]
    fn parse_rejects_malformed_records() {
        assert!(parse_auth("salt=x\niterations=10\n").is_err());
        assert!(parse_auth("salt=\niterations=10\nhash=00\n").is_err());
        assert!(parse_auth("salt=x\niterations=0\nhash=00\n").is_err());
        let bad = format!("salt=x\niterations=1\nhash={}\n", "z".repeat(64));
        assert!(parse_auth(&bad).is_err());
        assert!(parse_auth("hash=00\nsalt=x\niterations=1\n").is_err());
    }

    #[test]
    fn hash_changes_with_salt_and_iterations() {
        let a = hash_password("pw", "salt-a", 10);
        let b = hash_password("pw", "salt-b", 10);
        let c = hash_password("pw", "salt-a", 11);
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn missing_file_falls_back_to_default() {
        let path = std::env::temp_dir().join(format!(
            "rustyos-auth-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let (config, loaded) = load_or_default(&path);
        assert!(!loaded);
        assert_eq!(config, default_config());
    }
}
