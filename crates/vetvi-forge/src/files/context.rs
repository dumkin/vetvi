//! Local-only note relocation. Never infer identity from display paths, line
//! numbers, or similarity. Hash the original signed lines within one hunk.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NoteContext {
    path: String,
    len: usize,
    first: [u8; 32],
    digest: [u8; 32],
}

fn hash(sign: char, text: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update([sign as u8]);
    h.update(text.as_bytes());
    h.finalize().into()
}

impl NoteContext {
    /// A missing neighbor ends the hunk. A lossy row invalidates the
    /// context instead of masquerading as a hunk boundary.
    pub fn capture<'a>(
        path: &str,
        start: usize,
        len: usize,
        line: impl Fn(usize) -> Option<(char, &'a str, bool)>,
    ) -> Option<Self> {
        if !valid_path(path) || !(1..=101).contains(&len) {
            return None;
        }
        let (sign, text, _) = line(start)?;
        let end = start.checked_add(len)?;
        let mut h = Sha256::new();
        let mut add = |at, (sign, text, original): (char, &str, bool)| {
            if !original || !matches!(sign, ' ' | '-' | '+') {
                return None;
            }
            h.update([at]);
            h.update(hash(sign, text));
            Some(())
        };
        for i in 0..len {
            add(i as u8, line(start + i)?)?;
        }
        for d in 0..2 {
            let Some(before) = start.checked_sub(d + 1).and_then(&line) else {
                break;
            };
            add(120 + d as u8, before)?;
        }
        for d in 0..2 {
            let Some(after) = line(end.checked_add(d)?) else {
                break;
            };
            add(130 + d as u8, after)?;
        }
        Some(Self {
            path: path.into(),
            len,
            first: hash(sign, text),
            digest: h.finalize().into(),
        })
    }

    /// Only a single match in a complete file is usable. Callers must also
    /// check the request, account, revision and completeness of the file list.
    pub fn resolve(&self, files: &[std::sync::Arc<File>]) -> Option<Anchor> {
        let mut candidates = files.iter().filter(|file| {
            file.new_path == self.path
                || (file.change == Change::Renamed && file.old_path == self.path)
        });
        let file = candidates.next()?;
        if candidates.next().is_some()
            || file.notice.is_some()
            || file.change == Change::Deleted
            || !(1..=101).contains(&self.len)
        {
            return None;
        }
        let mut found = None;
        for (i, l) in file.lines.iter().enumerate() {
            if !l.original || hash(l.sign, &l.text) != self.first {
                continue;
            }
            if file.context_at(&self.path, i, self.len).as_ref() == Some(self) {
                let anchor = file.range_anchor(i..i + self.len)?;
                if found.replace(anchor).is_some() {
                    return None;
                }
            }
        }
        found
    }
}

impl File {
    fn context_at(&self, path: &str, i: usize, len: usize) -> Option<NoteContext> {
        NoteContext::capture(path, i, len, |j| {
            let l = self.lines.get(j)?;
            (l.old.is_some() || l.new.is_some()).then_some((l.sign, l.text.as_str(), l.original))
        })
    }

    pub fn note_context(&self, anchor: &Anchor) -> Option<NoteContext> {
        if self.notice.is_some() {
            return None;
        }
        let rows = self.rows_for(anchor)?;
        self.context_at(&self.new_path, rows.start, rows.len())
    }
}
