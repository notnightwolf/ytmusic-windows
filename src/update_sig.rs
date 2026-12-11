//! Signatures of update packages (Ed25519).
//!
//! Velopack only checks the SHA256 that the release feed itself lists, so whoever can
//! change the feed (e.g. with a stolen GitHub account) could ship anything. Each full
//! package is therefore signed with a private key that never leaves the developer
//! machine/CI secret (`sign-release`, see scripts/package.ps1), and the app checks the
//! signature against `PUBLIC_KEY_HEX` *before* Velopack downloads anything. Velopack's
//! own SHA256 check then ties the downloaded file to the signed hash.
//!
//! Shared by the app (`updater.rs`) and the `sign-release` tool; each uses only a part.
#![allow(dead_code)]

use aws_lc_rs::signature::{UnparsedPublicKey, ED25519};

/// Public half of the update signing key (`sign-release keygen`).
pub const PUBLIC_KEY_HEX: &str = "93505fe0489d27e90756134ccdb3269538feec708a372dcbec8ba40e4e1fbe2f";

/// The exact bytes that are signed for one full package.
pub fn message(package_id: &str, version: &str, file_name: &str, sha256: &str) -> Vec<u8> {
    format!(
        "ytmw-update-v1\n{package_id}\n{version}\n{file_name}\n{}",
        sha256.to_ascii_lowercase()
    )
    .into_bytes()
}

/// Checks a hex signature (contents of a `.sig` file) against `public_key_hex`.
pub fn verify(public_key_hex: &str, message: &[u8], signature_hex: &str) -> bool {
    let (Some(key), Some(sig)) = (from_hex(public_key_hex.trim()), from_hex(signature_hex.trim())) else {
        return false;
    };
    key.len() == 32 && UnparsedPublicKey::new(&ED25519, key).verify(message, &sig).is_ok()
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::{
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };

    #[test]
    fn sign_and_verify() {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let public = to_hex(pair.public_key().as_ref());
        let msg = message("App", "1.2.3", "App-1.2.3-full.nupkg", "ABCDEF");
        let sig = to_hex(pair.sign(&msg).as_ref());

        assert!(verify(&public, &msg, &sig));
        // Hash case does not matter, everything else does.
        assert!(verify(
            &public,
            &message("App", "1.2.3", "App-1.2.3-full.nupkg", "abcdef"),
            &sig
        ));
        assert!(!verify(
            &public,
            &message("App", "1.2.4", "App-1.2.3-full.nupkg", "abcdef"),
            &sig
        ));
        assert!(!verify(
            &public,
            &message("App", "1.2.3", "App-1.2.3-full.nupkg", "abcdee"),
            &sig
        ));
        // Broken input is simply invalid.
        assert!(!verify(&public, &msg, "zz"));
        assert!(!verify("", &msg, &sig));
    }

    #[test]
    fn hex_roundtrip() {
        assert_eq!(from_hex(&to_hex(&[0, 1, 0xab, 0xff])).unwrap(), vec![0, 1, 0xab, 0xff]);
        assert_eq!(from_hex("abc"), None);
    }
}
