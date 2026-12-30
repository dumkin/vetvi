use super::{RefKind, Reference, command, display, os, process};
use anyhow::{Context, Result, ensure};
use std::path::Path;

#[derive(Debug)]
pub struct TagDetails {
    /// Creation time for an annotated tag, target time for a lightweight tag.
    pub date: String,
    pub tagger: Option<String>,
    pub message: String,
    pub truncated: bool,
}

/// Only read the selected tag. Asking the initial ref scan for every message
/// or date forces Git to open every target, including lightweight tags.
pub fn tag_details(root: &Path, tag: &Reference) -> Result<TagDetails> {
    ensure!(
        tag.kind == RefKind::Tag && tag.raw_name.starts_with(b"refs/tags/"),
        "Select a tag"
    );
    let annotated = tag.object_oid != tag.oid;
    let mut cmd = command(root)?;
    cmd.args(["for-each-ref", "--count=1", if annotated {
        "--format=%(refname)%00%(objectname)%00%(creatordate:iso8601)%00%(taggername)%00%(contents:subject)%00%(contents:body)"
    } else {
        "--format=%(refname)%00%(objectname)%00%(creatordate:iso8601)%00%00%00"
    }, "--"]).arg(os(&tag.raw_name)?);
    let out = process::capture(&mut cmd, None, 64 * 1024, &[0])?;
    let mut fields = out.bytes.splitn(6, |c| *c == 0);
    ensure!(
        fields.next() == Some(tag.raw_name.as_slice())
            && fields.next() == Some(tag.object_oid.as_bytes()),
        "The tag changed. Refresh and select it again."
    );
    let date = display(fields.next().context("Missing tag date")?);
    let tagger = fields.next().filter(|s| !s.is_empty()).map(display);
    let subject = display(fields.next().context("Missing tag message")?);
    let mut message = subject;
    if let Some(body) = fields.next() {
        let body = body
            .split(|b| *b == b'\n')
            .map(display)
            .collect::<Vec<_>>()
            .join("\n");
        if !body.trim().is_empty() {
            if !message.is_empty() {
                message.push_str("\n\n");
            }
            message.push_str(body.trim_end());
        }
    }
    Ok(TagDetails {
        date,
        tagger,
        message,
        truncated: out.truncated,
    })
}
