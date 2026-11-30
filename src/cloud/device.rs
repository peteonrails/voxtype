//! The app-specific device ID Voxtype Cloud keys the free tier on.
//!
//! It is HMAC-SHA256 of this machine's ID (`/etc/machine-id`) under a fixed
//! voxtype key, the same idea as systemd's
//! `sd_id128_get_machine_app_specific`. It is stable on one machine and
//! cannot be turned back into the machine ID. It is not a secret: the key is
//! public and `/etc/machine-id` is readable by every local user, so anything
//! on this machine can compute it, and machines cloned from one image share
//! it until their machine ID is reset. It holds no hostname, user name or
//! hardware serial. The raw machine ID never leaves this machine.

use sha2::{Digest, Sha256};
use std::path::Path;

/// The fixed voxtype key. Changing it gives every machine a new device ID,
/// and with it a new trial, so it never changes.
const APP_KEY: &[u8; 16] = b"voxtype-cloud-v1";

/// Where the machine ID lives, in the order read. The D-Bus copy covers
/// systems without systemd.
pub const MACHINE_ID_PATHS: [&str; 2] = ["/etc/machine-id", "/var/lib/dbus/machine-id"];

/// What the user is told about the device ID before a trial starts, and
/// what `voxtype doctor` and `voxtype cloud status` repeat.
pub const DEVICE_ID_DISCLOSURE: &str =
    "Voxtype Cloud's free tier is tied to this computer by a device ID. \
It is a one-way hash of this machine's ID (/etc/machine-id) made only for voxtype: \
it contains no hostname, user name or hardware serial number and cannot be turned back \
into the machine ID. It is sent only to Voxtype Cloud, when the free tier starts and \
when voxtype renews its access.";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeviceIdError {
    #[error("Cannot read a machine ID from {paths}. Voxtype Cloud's free tier needs one; run `systemd-machine-id-setup` (as root) to create it.")]
    Unreadable { paths: String },
    #[error("The machine ID in {path} is not 32 hexadecimal characters. Run `systemd-machine-id-setup` (as root) to repair it.")]
    Malformed { path: String },
}

/// This machine's device ID: 64 lowercase hex characters.
pub fn device_id() -> Result<String, DeviceIdError> {
    device_id_from(&MACHINE_ID_PATHS.map(Path::new))
}

/// [`device_id`] reading the first of `paths` that exists.
pub fn device_id_from(paths: &[&Path]) -> Result<String, DeviceIdError> {
    for path in paths {
        let Ok(contents) = std::fs::read_to_string(path) else {
            continue;
        };
        return derive(&contents).ok_or_else(|| DeviceIdError::Malformed {
            path: path.display().to_string(),
        });
    }
    Err(DeviceIdError::Unreadable {
        paths: paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(" or "),
    })
}

/// The device ID for one machine-id file's contents, or `None` when they are
/// not a usable machine ID (systemd writes "uninitialized" early in boot).
pub fn derive(machine_id: &str) -> Option<String> {
    let machine_id = machine_id.trim();
    if machine_id.len() != 32 {
        return None;
    }
    let mut raw = [0u8; 16];
    for (i, byte) in raw.iter_mut().enumerate() {
        *byte = u8::from_str_radix(machine_id.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    if raw.iter().all(|&b| b == 0) {
        return None;
    }
    Some(hex(&hmac_sha256(APP_KEY, &raw)))
}

/// A short form for display: enough to tell two machines apart in a
/// conversation, not enough to stand in for the ID.
pub fn short(device_id: &str) -> &str {
    device_id.get(..8).unwrap_or(device_id)
}

pub(crate) fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block_key = [0u8; BLOCK];
    if key.len() > BLOCK {
        block_key[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block_key.map(|k| k ^ byte);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2.
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // Test case 6: a key longer than the block.
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn the_id_is_64_lowercase_hex_and_stable() {
        let id = derive("0123456789abcdef0123456789abcdef\n").unwrap();
        assert_eq!(id.len(), 64);
        assert!(id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        assert_eq!(derive("0123456789ABCDEF0123456789ABCDEF").unwrap(), id);
        // Pinned: a change here gives every user a new device and trial.
        assert_eq!(
            id,
            hex(&hmac_sha256(
                APP_KEY,
                &[
                    0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89,
                    0xab, 0xcd, 0xef
                ]
            ))
        );
    }

    #[test]
    fn the_id_reveals_nothing_of_the_machine_id() {
        let machine = "0123456789abcdef0123456789abcdef";
        let id = derive(machine).unwrap();
        assert!(!id.contains(machine));
        assert!(!id.contains(&machine[..8]));
        assert_ne!(
            id,
            hex(&Sha256::digest(machine.as_bytes())),
            "keyed, not a plain hash"
        );
        assert_ne!(derive("0123456789abcdef0123456789abcdee").unwrap(), id);
    }

    #[test]
    fn unusable_machine_ids_are_refused() {
        for bad in [
            "",
            "uninitialized",
            "0123",
            "00000000000000000000000000000000",
            "zz23456789abcdef0123456789abcdef",
        ] {
            assert_eq!(derive(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn reads_the_first_file_that_exists() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let present = dir.path().join("machine-id");
        std::fs::write(&present, "0123456789abcdef0123456789abcdef\n").unwrap();
        assert_eq!(
            device_id_from(&[&missing, &present]).unwrap(),
            derive("0123456789abcdef0123456789abcdef").unwrap()
        );
        assert!(matches!(
            device_id_from(&[&missing]),
            Err(DeviceIdError::Unreadable { .. })
        ));
        std::fs::write(&present, "uninitialized\n").unwrap();
        assert!(matches!(
            device_id_from(&[&present]),
            Err(DeviceIdError::Malformed { .. })
        ));
    }

    #[test]
    fn the_disclosure_names_what_is_and_is_not_sent() {
        for needle in [
            "machine ID",
            "no hostname",
            "user name",
            "serial",
            "Voxtype Cloud",
        ] {
            assert!(DEVICE_ID_DISCLOSURE.contains(needle), "{needle}");
        }
        // Anything that can read /etc/machine-id can compute it, so the
        // disclosure must not promise it cannot be matched.
        assert!(!DEVICE_ID_DISCLOSURE.contains("cannot be matched"));
    }
}
