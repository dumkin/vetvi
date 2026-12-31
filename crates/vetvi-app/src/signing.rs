//! The graph only inspects headers. Verifier processes run on a deliberate
//! user action, and results never cross a selection or repository change.
use super::*;

#[derive(Default)]
pub enum Evidence {
    #[default]
    Reading,
    Unavailable,
    Present(read::Signature),
    Checking,
    Checked(read::Signature, ops::Verification),
}

impl Evidence {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Reading => "Reading signature…",
            Self::Unavailable => "Signature unavailable",
            Self::Checking => "Verifying signature…",
            Self::Present(kind) => kind.label(),
            Self::Checked(_, result) => result.verdict.label(),
        }
    }

    fn details(&self, id: &str) -> Option<String> {
        let Self::Checked(kind, result) = self else {
            return None;
        };
        let mut text = format!("{}\n{} · {}\n", id, kind.label(), result.verdict.label());
        for (title, value) in [
            ("Signer", &result.signer),
            ("Key", &result.key),
            ("Fingerprint", &result.fingerprint),
            ("Primary key", &result.primary),
            ("Git trust", &result.trust),
        ] {
            if !value.is_empty() {
                text.push_str(&format!("\n{title}   {value}"));
            }
        }
        text.push_str("\n\nVerification uses your local Git configuration. A signature identifies the signing key. The author may be a different person.");
        if !matches!(result.verdict, ops::Verdict::Trusted) {
            text.push_str(match kind {
                read::Signature::Ssh => "\nCheck the key fingerprint and the principals in gpg.ssh.allowedSignersFile.",
                _ => "\nCheck the fingerprint against a trusted source and review your local keyring.",
            });
        }
        Some(text)
    }
}

impl Vetvi {
    pub fn read_signature(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.t.signature = Evidence::Reading;
        let Some(detail) = self.t.detail.as_ref() else {
            return;
        };
        if self.preview {
            self.t.signature = Evidence::Unavailable;
            return;
        }
        let key = self.t.key.clone();
        let root = self.t.path.clone();
        let id = detail.commit.oid.clone();
        let serial = self.review_seq;
        self.read_worker(
            &self.reads.review.background(),
            w,
            cx,
            move || {
                profile::verified(&root, &key)?;
                read::signature(&root, &id)
            },
            move |s, r, _, cx| {
                if serial == s.review_seq {
                    s.t.signature = r.map(Evidence::Present).unwrap_or(Evidence::Unavailable);
                    cx.notify();
                }
            },
        );
    }

    pub fn verify_selected(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = self.t.detail.as_ref() else {
            return;
        };
        if self.preview || self.t.working {
            return;
        }
        if matches!(self.t.signature, Evidence::Unavailable) {
            self.read_signature(w, cx);
            return;
        }
        let (Evidence::Present(kind) | Evidence::Checked(kind, _)) = self.t.signature else {
            return;
        };
        if kind == read::Signature::Unsigned {
            self.message = "This commit has no signature.".into();
            return;
        }
        let id = detail.commit.oid.clone();
        if matches!(&self.menu,Some(Menu::Notice(name,_)) if name == "Commit signature") {
            self.dismiss(w, cx);
        }
        let key = self.t.key.clone();
        let root = self.t.path.clone();
        let serial = self.review_seq;
        let ui = self.ui_seq;
        self.t.signature = Evidence::Checking;
        self.read_worker(
            &self.reads.review,
            w,
            cx,
            move || {
                profile::verified(&root, &key)?;
                ops::verify_signature(&root, &id)
            },
            move |s, r, w, cx| {
                if serial != s.review_seq || s.t.working {
                    return;
                }
                match r {
                    Ok(result) => {
                        s.t.signature = Evidence::Checked(kind, result);
                        if ui == s.ui_seq && s.menu.is_none() {
                            s.signature_details(w, cx);
                        }
                    }
                    Err(e) => {
                        s.t.signature = Evidence::Present(kind);
                        s.message = format!("Signature check failed · {e}");
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn signature_details(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = &self.t.detail
            && let Some(text) = self.t.signature.details(&d.commit.oid)
        {
            self.dialog(Menu::Notice("Commit signature".into(), text), w, cx);
        }
    }
}
