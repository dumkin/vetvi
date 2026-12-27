//! Persist only review coordinates. Text and file contents are never part of a bookmark.
use super::*;
#[derive(Debug, PartialEq)]
pub struct Bookmark {
    pub req: Review,
    pub path_id: String,
    pub viewed: bool,
    pub right: bool,
    pub cursor: usize,
}
impl Bookmark {
    fn encode(&self) -> String {
        let mut fields = match &self.req {
            Review::Commit { oid, parent } => {
                vec!["commit".into(), oid.clone(), parent.to_string()]
            }
            Review::Branch {
                base,
                tip,
                merge_base,
            } => vec![
                "branch".into(),
                base.clone(),
                tip.clone(),
                merge_base.clone().unwrap_or_default(),
            ],
            Review::Trees { from, to } => vec!["trees".into(), from.clone(), to.clone()],
            Review::Push {
                destination,
                source,
            } => vec!["push".into(), destination.clone(), source.clone()],
            Review::Worktree(_) | Review::Selection { .. } => return String::new(),
        };
        fields.extend([
            self.path_id.clone(),
            self.viewed.to_string(),
            self.right.to_string(),
            self.cursor.to_string(),
        ]);
        fields.join("\0")
    }
    pub fn decode(input: &str) -> Option<Self> {
        let f = input.split('\0').collect::<Vec<_>>();
        let (args, position) = f.split_at_checked(f.len().checked_sub(4)?)?;
        let req = match args {
            ["commit", oid, parent] => Review::Commit {
                oid: oid.to_string(),
                parent: parent.parse().ok()?,
            },
            ["branch", base, tip, m] => Review::Branch {
                base: base.to_string(),
                tip: tip.to_string(),
                merge_base: (!m.is_empty()).then(|| m.to_string()),
            },
            ["trees", a, b] => Review::Trees {
                from: a.to_string(),
                to: b.to_string(),
            },
            ["push", dest, src] => Review::Push {
                destination: dest.to_string(),
                source: src.to_string(),
            },
            _ => return None,
        };
        Some(Self {
            req,
            path_id: position[0].into(),
            viewed: position[1].parse().ok()?,
            right: position[2].parse().ok()?,
            cursor: position[3].parse().ok()?,
        })
    }
}
impl Gitik {
    pub fn save_review(&mut self) {
        let Some(c) = &self.t.comparison else { return };
        if self.t.key.is_empty()
            || matches!(c.request, Review::Worktree(_) | Review::Selection { .. })
        {
            return;
        }
        let state = Bookmark {
            req: c.request.clone(),
            path_id: self.mark_id(self.t.file),
            viewed: self.t.viewing,
            right: self.t.right,
            cursor: self.t.cursor,
        };
        let value = state.encode();
        if !matches!(c.request, Review::Commit { .. }) {
            self.save(format!("last-review/{}", self.t.key), &value);
        }
        self.save(format!("resume/{}", self.t.key), value);
    }
    pub fn restore_review(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(book) = Bookmark::decode(&self.db.get(&format!("last-review/{}", self.t.key))) {
            self.t.resume = Some(book);
            self.start_resume(w, cx);
        } else {
            self.message = "No saved comparison for this repository.".into();
        }
    }
    pub fn start_resume(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.t.resume.take() else {
            return;
        };
        self.review(b.req.clone(), w, cx);
        self.t.resume = Some(b);
    }
    pub fn restore_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(book) = self.t.resume.take() else {
            return;
        };
        if self.t.request.as_ref() != Some(&book.req) || book.path_id.is_empty() {
            return;
        }
        if let Some(i) = (0..self.t.files.len()).find(|&i| self.mark_id(i) == book.path_id) {
            self.t.file = i;
            self.t.show_file(self.tree);
            if book.viewed {
                self.open_file(i, w, cx);
                self.t.right = book.right;
                self.t.restore_cursor = Some(book.cursor);
            }
        } else if book.viewed {
            self.message = "The reviewed file changed. Review its new version.".into();
        }
    }
    pub fn clear_marks(&mut self) {
        if self.t.comparison.is_some() {
            self.t.marks.clear();
            self.save(self.mark_key(), "");
            self.message = "Review marks cleared".into();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{Bookmark, Review};
    #[test]
    fn roundtrip_coordinates() {
        for req in [
            Review::Trees {
                from: "main".into(),
                to: "feat/пуск".into(),
            },
            Review::Branch {
                base: "a".into(),
                tip: "b".into(),
                merge_base: Some("c".into()),
            },
            Review::Push {
                destination: "upstream/b".into(),
                source: "x".into(),
            },
            Review::Commit {
                oid: "a".into(),
                parent: 2,
            },
        ] {
            let b = Bookmark {
                req,
                path_id: "abc".into(),
                viewed: true,
                right: false,
                cursor: 299,
            };
            assert_eq!(Bookmark::decode(&b.encode()), Some(b));
        }
        assert!(Bookmark::decode("broken").is_none());
    }
}
