use super::*;
use std::cmp::Ordering;

/// A tag name can be reused. An annotated tag can even be replaced without
/// changing the commit it peels to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Key {
    raw: Vec<u8>,
    object: String,
}

impl Key {
    pub fn of(r: &Reference) -> Self {
        Self {
            raw: r.raw_name.clone(),
            object: r.object_oid.clone(),
        }
    }

    pub fn matches(&self, r: &Reference) -> bool {
        r.kind == RefKind::Tag && self.raw == r.raw_name && self.object == r.object_oid
    }
}

pub struct Annotation {
    pub key: Key,
    pub details: read::TagDetails,
}

impl Annotation {
    pub fn caption(&self, date: &str) -> String {
        let who = self.details.tagger.as_deref().unwrap_or("Target");
        if date.is_empty() {
            who.into()
        } else {
            format!("{who}  ·  {date}")
        }
    }

    fn report(&self, tag: &Reference) -> String {
        let d = &self.details;
        let mut report = if tag.object_oid == tag.oid {
            "Lightweight tag".to_owned()
        } else {
            format!("Annotated tag  ·  {}", tag.object_oid)
        };
        report.push_str(&format!(
            "\n{}  ·  {}\n{}",
            tag.object_type,
            tag.oid,
            self.caption(&d.date)
        ));
        if !d.message.is_empty() {
            report.push_str("\n\n");
            report.push_str(&d.message);
        }
        if d.truncated {
            report.push_str("\n\nThe rest of this annotation exceeds the preview limit.");
        }
        report
    }
}

impl Vetvi {
    pub fn pick_tag_destination(
        &mut self,
        key: Option<Key>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.t.remotes.is_empty() {
            self.message = "Add a remote before pushing a tag.".into();
            return;
        }
        if let Some(key) = key {
            match self.t.tag_destinations(&key) {
                Ok(rows) => self.list("Push tag to remote", rows, w, cx),
                Err(e) => self.message = e.to_string(),
            }
            return;
        }
        let mut tags: Vec<_> = self
            .t
            .refs
            .iter()
            .filter(|r| r.kind == RefKind::Tag && r.symbolic.is_none())
            .collect();
        if tags.is_empty() {
            self.message = "Create a tag before pushing one.".into();
            return;
        }
        tags.sort_by(|a, b| by_version(&a.name, &b.name));
        self.list(
            "Choose a tag to push",
            tags.into_iter()
                .map(|r| {
                    (
                        format!("{}    {}", r.name, short(&r.oid)),
                        Action::TagRemote(Key::of(r)),
                    )
                })
                .collect(),
            w,
            cx,
        );
    }

    pub fn inspect_selected_tag(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.t.selected().filter(|r| r.kind == RefKind::Tag) {
            self.info_visible = true;
            self.tag_details(Key::of(r), false, w, cx);
        }
    }

    pub fn tag_details(&mut self, key: Key, dialog: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tag) = self.t.refs.iter().find(|r| key.matches(r)).cloned() else {
            self.message = "The tag changed. Select it again.".into();
            return;
        };
        if dialog {
            let title = format!("Tag · {}", tag.name);
            let cached = self.t.tag.as_deref().filter(|a| a.key == key);
            let ready = cached.is_some();
            let text = cached
                .map(|a| a.report(&tag))
                .unwrap_or_else(|| "Reading tag…".into());
            self.dialog(Menu::Notice(title, text), w, cx);
            if ready {
                return;
            }
        }
        let ui = self.ui_seq;
        let path = self.t.path.clone();
        self.read_worker(
            &self.reads.review,
            w,
            cx,
            move || read::tag_details(&path, &tag),
            move |s, result, _, _| {
                let data = result.map(|details| Annotation {
                    key: key.clone(),
                    details,
                });
                if dialog {
                    if ui == s.ui_seq
                        && let Some(Menu::Notice(_, text)) = &mut s.menu
                    {
                        *text = match (s.t.refs.iter().find(|r| key.matches(r)), data) {
                            (Some(tag), Ok(a)) => a.report(tag),
                            (_, Err(e)) => e.to_string(),
                            _ => "The tag changed. Select it again.".into(),
                        };
                    }
                } else if s.t.selected().is_some_and(|r| key.matches(r)) {
                    match data {
                        Ok(a) => s.t.tag = Some(Box::new(a)),
                        Err(e) => s.message = e.to_string(),
                    }
                }
            },
        );
    }
}

impl Tab {
    pub fn tag_destinations(&self, key: &Key) -> Result<Vec<(String, Action)>> {
        let r = self
            .refs
            .iter()
            .find(|r| key.matches(r))
            .context("The tag changed. Select it again.")?;
        anyhow::ensure!(
            r.symbolic.is_none() && r.raw_name == format!("refs/tags/{}", r.name).as_bytes(),
            "This tag needs to be pushed from the command line."
        );
        Ok(self
            .remotes
            .iter()
            .map(|remote| {
                (
                    format!("{remote}    ←    {}    {}", r.name, short(&r.object_oid)),
                    Action::Plan(Op::PushTag {
                        remote: remote.clone(),
                        tag: r.name.clone(),
                        expected: r.object_oid.clone(),
                    }),
                )
            })
            .collect())
    }
}

// Keep tag folders contiguous. Sort digit runs by magnitude, never by integer
// conversion (build IDs can be arbitrarily long). A release precedes its RCs.
pub fn by_version(left: &str, right: &str) -> Ordering {
    for (l, r) in left.split('/').zip(right.split('/')) {
        if l != r {
            let mut a = l.as_bytes();
            let mut b = r.as_bytes();
            while let (Some(&x), Some(&y)) = (a.first(), b.first()) {
                if x.is_ascii_digit() && y.is_ascii_digit() {
                    let (u, v) = (digits(a), digits(b));
                    let order = magnitude(v)
                        .cmp(&magnitude(u))
                        .then_with(|| u.len().cmp(&v.len()));
                    if !order.is_eq() {
                        return order;
                    }
                    a = &a[u.len()..];
                    b = &b[v.len()..];
                } else {
                    if x != y {
                        return component_rank(Some(x)).cmp(&component_rank(Some(y)));
                    }
                    a = &a[1..];
                    b = &b[1..];
                }
            }
            if l.as_bytes()[..l.len() - a.len()]
                .last()
                .is_some_and(u8::is_ascii_digit)
            {
                return component_rank(a.first().copied()).cmp(&component_rank(b.first().copied()));
            }
            return a.cmp(b);
        }
    }
    left.cmp(right)
}

fn digits(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes
        .iter()
        .position(|c| !c.is_ascii_digit())
        .unwrap_or(bytes.len())]
}

fn magnitude(bytes: &[u8]) -> (usize, &[u8]) {
    let zeros = bytes.iter().take_while(|c| **c == b'0').count();
    (bytes.len() - zeros, &bytes[zeros..])
}

// Sort dotted continuations before the shorter version but suffixes after it.
fn component_rank(c: Option<u8>) -> u16 {
    match c {
        Some(b'.') => 0,
        None => 1,
        Some(x) => u16::from(x) + 2,
    }
}

#[cfg(test)]
mod tests {
    use super::by_version;

    #[test]
    fn tags_keep_namespaces_and_newest_versions_first() {
        let mut names = [
            "v2.9",
            "v2.11-rc.1",
            "lib/v1.1",
            "v10.0",
            "lib.v2",
            "lib/v1.10",
            "v2.11",
            "v2",
            "v2.09",
        ];
        names.sort_by(|a, b| by_version(a, b));
        assert_eq!(
            names,
            [
                "lib/v1.10",
                "lib/v1.1",
                "lib.v2",
                "v10.0",
                "v2.11",
                "v2.11-rc.1",
                "v2.9",
                "v2.09",
                "v2"
            ]
        );
    }
}
