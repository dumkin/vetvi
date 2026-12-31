//! Explicit reads for the commit editor and the commit inspector.
use super::*;
use crate::read::{self, Signature};
use std::io::Read;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    Trusted,
    UnknownTrust,
    Bad,
    Expired,
    ExpiredKey,
    Revoked,
    CannotVerify,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Trusted => "Valid · trusted key",
            Self::UnknownTrust => "Valid · trust unknown",
            Self::Bad => "Invalid signature",
            Self::Expired => "Signature expired",
            Self::ExpiredKey => "Key expired",
            Self::Revoked => "Key revoked",
            Self::CannotVerify => "Could not verify",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Verification {
    pub verdict: Verdict,
    pub signer: String,
    pub fingerprint: String,
    pub key: String,
    pub primary: String,
    pub trust: String,
}

impl Verification {
    fn parse(data: &[u8]) -> Result<Self> {
        let fields: Vec<_> = data.split(|&c| c == 0).collect();
        let [result, signer, key, fingerprint, primary, trust] = fields.as_slice() else {
            bail!("Git could not report signature trust. Check the Git version.")
        };
        let trust = std::str::from_utf8(trust)?.trim().to_ascii_lowercase();
        let verdict = match *result {
            b"G" if matches!(trust.as_str(), "fully" | "ultimate") && !fingerprint.is_empty() => {
                Verdict::Trusted
            }
            b"G" | b"U" => Verdict::UnknownTrust,
            b"B" => Verdict::Bad,
            b"X" => Verdict::Expired,
            b"Y" => Verdict::ExpiredKey,
            b"R" => Verdict::Revoked,
            _ => Verdict::CannotVerify,
        };
        let clean = |v: &[u8]| {
            read::display(v)
                .chars()
                .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
                .take(512)
                .collect()
        };
        Ok(Self {
            verdict,
            signer: clean(signer),
            key: clean(key),
            fingerprint: clean(fingerprint),
            primary: clean(primary),
            trust: clean(trust.as_bytes()),
        })
    }
}

/// Uses the local Git installation and its configured verifier. A valid key
/// does not prove the author field belongs to the signer.
pub fn verify_signature(root: &Path, id: &str) -> Result<Verification> {
    let kind = read::signature(root, id)?;
    ensure!(kind != Signature::Unsigned, "This commit has no signature.");
    let git = Git::new(root)?;
    let raw = git.read(&[
        "show",
        "--no-patch",
        "--no-show-signature",
        "--no-notes",
        "--no-decorate",
        "--format=%G?%x00%GS%x00%GK%x00%GF%x00%GP%x00%GT",
        id,
        "--",
    ])?;
    Verification::parse(&raw)
}

/// Return only the editable part. Git does not strip template instructions
/// when a GUI passes the final message via --file=-.
pub fn commit_template(root: &Path) -> Result<String> {
    let git = Git::new(root)?;
    let name = git
        .optional(&["config", "--path", "--get", "commit.template"])?
        .context(
            "No commit template configured. Set commit.template to a local text file in Git.",
        )?;
    ensure!(
        !name.is_empty()
            && !name.contains(['\n', '\r'])
            && !name.starts_with("\\\\")
            && !name.starts_with("//"),
        "Choose a local commit template."
    );
    let path = git.root.join(name);
    #[cfg(windows)]
    if let Some(std::path::Component::Prefix(p)) = path.components().next() {
        ensure!(
            matches!(
                p.kind(),
                std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
            ),
            "Choose a local commit template."
        );
    }
    let mut input = Vec::new();
    const LIMIT: usize = 64 * 1024;
    safety::regular_file(&path)
        .context("Cannot open the commit template. Check commit.template.")?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut input)?;
    ensure!(
        input.len() <= LIMIT && !input.contains(&0),
        "Choose a text template up to 64 KiB."
    );
    let raw = std::str::from_utf8(&input).context("Choose a UTF-8 commit template.")?;
    let marker = git
        .optional(&["config", "--get", "core.commentString"])?
        .or(git.optional(&["config", "--get", "core.commentChar"])?)
        .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("auto"))
        .unwrap_or_else(|| "#".into());
    let body = raw
        .trim_start_matches('\u{feff}')
        .lines()
        .filter(|l| !l.starts_with(&marker))
        .collect::<Vec<_>>()
        .join("\n");
    ensure!(
        !body.trim().is_empty(),
        "The template contains only comments or blank lines."
    );
    Ok(body.trim_end().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_validity_and_trust_are_independent() {
        use Verdict::*;
        for (code, trust, expected) in [
            ("G", "fully", Trusted),
            ("G", "ultimate", Trusted),
            ("G", "marginal", UnknownTrust),
            ("G", "undefined", UnknownTrust),
            ("G", "", UnknownTrust),
            ("U", "fully", UnknownTrust),
            ("B", "fully", Bad),
            ("R", "fully", Revoked),
            ("E", "unknown", CannotVerify),
            ("N", "fully", CannotVerify),
            ("X", "fully", Expired),
            ("Y", "ultimate", ExpiredKey),
        ] {
            let data = format!("{code}\0Name\n\u{202e}Spoof\0key\0abc\0p\0{trust}\n");
            let v = Verification::parse(data.as_bytes()).unwrap();
            assert_eq!(v.verdict, expected);
            assert_eq!(v.signer, "Name\\nSpoof");
        }
        assert_ne!(
            Verification::parse(b"G\0Name\0a\0\0\0fully")
                .unwrap()
                .verdict,
            Trusted
        );
    }
}
