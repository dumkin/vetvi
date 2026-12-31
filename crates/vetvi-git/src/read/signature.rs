//! Inspect only the commit header. Calling a verifier can launch user-configured
//! programs, so the inspector leaves that to a separate, explicit action.
use super::{command, oid, process::capture};
use anyhow::{Result, ensure};
use std::path::Path;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Signature {
    Unsigned,
    Ssh,
    OpenPgp,
    X509,
    Other,
}

impl Signature {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unsigned => "Unsigned",
            Self::Ssh => "SSH signature",
            Self::OpenPgp => "OpenPGP signature",
            Self::X509 => "X.509 signature",
            Self::Other => "Signature present",
        }
    }
}

pub fn signature(root: &Path, id: &str) -> Result<Signature> {
    ensure!(oid(id), "Select a full commit ID.");
    let mut command = command(root)?;
    command.args(["cat-file", "commit", id]);
    let out = capture(&mut command, None, 256 * 1024, &[0])?;
    header(&out.bytes, out.truncated)
}

fn header(raw: &[u8], truncated: bool) -> Result<Signature> {
    for line in raw.split(|&c| c == b'\n') {
        if line.is_empty() {
            return Ok(Signature::Unsigned);
        }
        if let Some(value) = line
            .strip_prefix(b"gpgsig ")
            .or_else(|| line.strip_prefix(b"gpgsig-sha256 "))
        {
            return Ok(match value {
                b"-----BEGIN SSH SIGNATURE-----" => Signature::Ssh,
                b"-----BEGIN PGP SIGNATURE-----" => Signature::OpenPgp,
                b"-----BEGIN SIGNED MESSAGE-----" => Signature::X509,
                _ => Signature::Other,
            });
        }
    }
    ensure!(!truncated, "Signature header exceeds the preview limit.");
    Ok(Signature::Unsigned)
}

#[test]
fn header_ignores_commit_body_and_folded_mergetag() {
    use Signature::*;
    assert_eq!(
        header(
            b"tree a\nmergetag x\n gpgsig example\n\ngpgsig faked",
            false
        )
        .unwrap(),
        Unsigned
    );
    assert_eq!(
        header(
            b"tree a\ngpgsig-sha256 -----BEGIN SSH SIGNATURE-----\n xyz\n\n",
            false
        )
        .unwrap(),
        Ssh
    );
    assert_eq!(
        header(b"tree a\ngpgsig -----BEGIN PGP SIGNATURE-----\n", true).unwrap(),
        OpenPgp
    );
    assert!(header(b"tree a\nmergetag ...", true).is_err());
}
