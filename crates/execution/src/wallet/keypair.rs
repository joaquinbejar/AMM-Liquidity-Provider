//! Wallet implementation for transaction signing.

use anyhow::{Context, Result, bail};
use solana_sdk::pubkey::Pubkey;
use solana_sdk::signature::{Keypair, Signer};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use tracing::info;
use zeroize::Zeroizing;

/// Wallet abstraction for signing transactions.
pub struct Wallet {
    /// The keypair.
    keypair: Keypair,
    /// Wallet label.
    label: String,
}

impl Wallet {
    /// Creates a wallet from a keypair.
    pub fn from_keypair(keypair: Keypair, label: impl Into<String>) -> Self {
        Self {
            keypair,
            label: label.into(),
        }
    }

    /// Loads a wallet from a JSON file.
    ///
    /// # Arguments
    /// * `path` - Path to the keypair JSON file
    /// * `label` - Human-readable label for the wallet
    ///
    /// # Errors
    /// Returns an error if the file cannot be read or parsed, or if other users
    /// can access it (on Unix it must be `0600` or stricter).
    pub fn from_file(path: impl AsRef<Path>, label: impl Into<String>) -> Result<Self> {
        let path = path.as_ref();
        let label = label.into();

        info!(path = %path.display(), label = %label, "Loading wallet from file");

        let mut file = File::open(path).context("Failed to open keypair file")?;
        ensure_private(&file)?;

        let mut contents = Zeroizing::new(String::new());
        file.read_to_string(&mut contents)
            .context("Failed to read keypair file")?;

        let keypair = parse_json_keypair(&contents)?;

        Ok(Self { keypair, label })
    }

    /// Loads a wallet from an environment variable.
    ///
    /// # Arguments
    /// * `var_name` - Name of the environment variable
    /// * `label` - Human-readable label for the wallet
    ///
    /// # Errors
    /// Returns an error if the variable is not set or cannot be parsed.
    pub fn from_env(var_name: &str, label: impl Into<String>) -> Result<Self> {
        let label = label.into();

        info!(var = var_name, label = %label, "Loading wallet from environment");

        let value = Zeroizing::new(
            std::env::var(var_name)
                .context(format!("Environment variable {} not set", var_name))?,
        );

        let value = value.trim();
        let keypair = if value.starts_with('[') {
            parse_json_keypair(value)?
        } else {
            parse_base58_keypair(value)?
        };

        Ok(Self { keypair, label })
    }

    /// Returns the public key.
    #[must_use]
    pub fn pubkey(&self) -> Pubkey {
        self.keypair.pubkey()
    }

    /// Returns the wallet label.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Signs a message.
    pub fn sign(&self, message: &[u8]) -> solana_sdk::signature::Signature {
        self.keypair.sign_message(message)
    }

    /// Returns a reference to the keypair for signing transactions.
    pub fn keypair(&self) -> &Keypair {
        &self.keypair
    }
}

/// Rejects key files that other users can access.
#[cfg(unix)]
fn ensure_private(file: &File) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let mode = file
        .metadata()
        .context("Failed to read keypair file permissions")?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        bail!(
            "Keypair file is accessible by other users (mode {:03o}): run chmod 600 on it",
            mode & 0o777
        );
    }
    Ok(())
}

/// File modes are not available on this platform.
#[cfg(not(unix))]
fn ensure_private(_file: &File) -> Result<()> {
    Ok(())
}

/// Parses a Solana CLI keypair (JSON array of bytes).
///
/// The parser error is dropped on purpose: it can quote part of the secret.
fn parse_json_keypair(value: &str) -> Result<Keypair> {
    let bytes = serde_json::from_str::<Vec<u8>>(value)
        .map(Zeroizing::new)
        .map_err(|_| anyhow::anyhow!("Keypair is not a JSON array of bytes"))?;
    keypair_from_bytes(&bytes)
}

/// Parses a base58 encoded keypair.
fn parse_base58_keypair(value: &str) -> Result<Keypair> {
    let bytes = bs58::decode(value)
        .into_vec()
        .map(Zeroizing::new)
        .map_err(|_| anyhow::anyhow!("Keypair is not valid base58"))?;
    keypair_from_bytes(&bytes)
}

/// Builds a keypair from a 64 byte keypair or a 32 byte secret key.
fn keypair_from_bytes(bytes: &[u8]) -> Result<Keypair> {
    match bytes.len() {
        // Also checks that the public half matches the secret
        64 => Keypair::try_from(bytes)
            .map_err(|_| anyhow::anyhow!("Keypair public and secret keys do not match")),
        32 => {
            let mut secret = Zeroizing::new([0u8; 32]);
            secret.copy_from_slice(bytes);
            Ok(Keypair::new_from_array(*secret))
        }
        len => bail!("Invalid keypair length: expected 32 or 64 bytes, got {len}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_and_base58_keypairs() {
        let keypair = Keypair::new();
        let bytes = keypair.to_bytes();
        let json = serde_json::to_string(&bytes.to_vec()).unwrap();
        let base58 = bs58::encode(&bytes).into_string();
        let secret_only = serde_json::to_string(&bytes[..32].to_vec()).unwrap();

        for parsed in [
            parse_json_keypair(&json),
            parse_base58_keypair(&base58),
            parse_json_keypair(&secret_only),
        ] {
            assert_eq!(parsed.unwrap().pubkey(), keypair.pubkey());
        }
    }

    #[test]
    fn malformed_keypairs_are_errors_not_panics() {
        assert!(parse_json_keypair("[1,2,3]").is_err());
        assert!(parse_json_keypair("[]").is_err());
        assert!(parse_json_keypair("not json").is_err());
        assert!(parse_base58_keypair("0OIl").is_err());
        assert!(parse_base58_keypair("abc").is_err());

        let mut mismatched = Keypair::new().to_bytes();
        mismatched[32..].copy_from_slice(Keypair::new().pubkey().as_ref());
        assert!(keypair_from_bytes(&mismatched).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_key_files_readable_by_others() {
        use std::fs::{self, Permissions};
        use std::os::unix::fs::PermissionsExt;

        let keypair = Keypair::new();
        let path = std::env::temp_dir().join(format!("clmm-key-{}.json", uuid::Uuid::new_v4()));
        let json = serde_json::to_string(&keypair.to_bytes().to_vec()).unwrap();
        fs::write(&path, json).unwrap();

        fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
        let open = Wallet::from_file(&path, "test");
        fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
        let private = Wallet::from_file(&path, "test");
        fs::remove_file(&path).unwrap();

        assert!(open.is_err());
        assert_eq!(private.unwrap().pubkey(), keypair.pubkey());
    }
}
