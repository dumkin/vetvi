//! Keep the current path across changes to the comparison. A row index is
//! local to one request and the old patch must never follow a moved ref.
use super::*;

pub(super) struct Selection {
    path: Vec<u8>,
    moved_from: Option<Vec<u8>>,
    kind_filter: bool,
    reader: bool,
    continuous: bool,
    focus: Focus,
}

impl Selection {
    pub(super) fn capture(t: &Tab, swap: bool) -> Option<Self> {
        let file = t.comparison.as_ref()?.files.get(t.file)?;
        let reverse_move = swap && file.status == 'R';
        Some(Self {
            path: if reverse_move {
                file.old_path().to_vec()
            } else {
                file.raw_path.clone()
            },
            moved_from: reverse_move.then(|| file.raw_path.clone()),
            kind_filter: matches!(t.progress.filter, progress::Filter::Kind(_)),
            reader: t.viewing,
            continuous: t.reader.continuous.is_some(),
            focus: t.focus,
        })
    }

    fn matches(&self, file: &read::Change) -> bool {
        file.raw_path == self.path
            && self
                .moved_from
                .as_ref()
                .is_none_or(|from| file.raw_original_path.as_ref() == Some(from))
    }

    pub(super) fn follow(self, s: &mut Vetvi, w: &mut Window, cx: &mut Context<Vetvi>) {
        if s.t.viewing || s.t.working {
            return;
        }
        let Some(i) =
            s.t.comparison
                .as_ref()
                .and_then(|c| c.files.iter().position(|f| self.matches(f)))
        else {
            if self.reader {
                s.t.focus = Focus::Files;
                s.message = "This file is outside the new comparison.".into();
            }
            return;
        };
        s.t.file = i;
        if self.kind_filter {
            // A deletion becomes an addition when switching endpoints.
            s.t.progress.filter =
                progress::Filter::Kind(explorer::Change::from_status(s.t.files[i].status));
            s.t.build_files(s.tree);
        }
        s.t.show_file(s.tree);
        if self.continuous {
            s.start_list(w, cx);
        } else if self.reader {
            s.load_file(i, self.focus == Focus::Diff, w, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Selection, Tab, read};
    use crate::{Focus, Review};
    use std::sync::Arc;

    #[test]
    fn swapped_moves_match_both_raw_paths_and_never_the_previous_index() {
        let change = |from: &[u8], to: &[u8]| read::Change {
            path: String::from_utf8_lossy(to).into_owned(),
            original_path: Some(String::from_utf8_lossy(from).into_owned()),
            raw_path: to.to_owned(),
            raw_original_path: Some(from.to_owned()),
            status: 'R',
            old_oid: "1".repeat(40),
            new_oid: "1".repeat(40),
            old_mode: "100644".into(),
            new_mode: "100644".into(),
        };
        let t = Tab {
            focus: Focus::Diff,
            viewing: true,
            comparison: Some(Arc::new(read::Comparison {
                request: Review::Trees {
                    from: "a".into(),
                    to: "b".into(),
                },
                files: vec![change(b"gone-\xff", b"moved")],
                from: None,
                to: None,
                base_tip: None,
                commits: vec![],
                incoming: vec![],
                bases: vec![],
                notice: None,
                push_state: None,
                commits_truncated: false,
                incoming_truncated: false,
                filters_disabled: false,
            })),
            ..Tab::default()
        };
        let swapped = Selection::capture(&t, true).unwrap();
        assert!(swapped.reader);
        assert!(swapped.matches(&change(b"moved", b"gone-\xff")));
        assert!(!swapped.matches(&change(b"moved", b"gone-\xfe")));
        assert!(!swapped.matches(&change(b"unrelated", b"gone-\xff")));
        let same = Selection::capture(&t, false).unwrap();
        assert!(same.matches(&change(b"gone-\xff", b"moved")));
    }
}
