use super::*;
use vetvi_forge::Line;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

impl FileRow {
    pub fn piece(self, right: bool) -> Option<Piece> {
        match self {
            Self::Code { panes, .. } => panes[usize::from(right)],
            _ => None,
        }
    }

    pub fn preferred(self, left: bool) -> Option<(bool, Piece)> {
        [!left, left]
            .into_iter()
            .find_map(|side| Some((side, self.piece(side)?)))
    }

    pub fn containing(self, line: usize, byte: usize) -> Option<bool> {
        [true, false].into_iter().find(|&side| {
            self.piece(side).is_some_and(|p| {
                line == p.line && (p.start == byte || (p.start..p.end).contains(&byte))
            })
        })
    }
}

struct Wrapped {
    line: usize,
    end: usize,
    chunks: Vec<std::ops::Range<usize>>,
}

impl Wrapped {
    fn part(&self, index: usize) -> Option<Piece> {
        let (start, end) = if self.chunks.is_empty() && index == 0 {
            (0, self.end)
        } else {
            let range = self.chunks.get(index)?;
            (range.start, range.end)
        };
        Some(Piece {
            line: self.line,
            start,
            end,
        })
    }
}

impl Files {
    /// One scroll handle for both panes. Give the shorter side blank cells
    /// so the next change and its discussion start at the same height.
    pub(super) fn render_rows(
        rows: &mut Vec<FileRow>,
        file: usize,
        f: &File,
        (columns, tab): (usize, usize),
        split: bool,
        mut comments: impl FnMut(&mut Vec<FileRow>, &Line),
    ) {
        let wrap = |line: usize| {
            let text = &f.lines[line].text;
            Wrapped {
                line,
                end: text.len(),
                chunks: wrap::code_chunks(
                    text,
                    if split && f.lines[line].sign == '@' {
                        columns.saturating_mul(2)
                    } else {
                        columns
                    },
                    tab,
                ),
            }
        };
        let mut emit = |old: Option<usize>, new: Option<usize>| {
            let a = old.map(wrap);
            let b = if old == new { None } else { new.map(wrap) };
            let height = a
                .iter()
                .chain(&b)
                .map(|w| w.chunks.len())
                .max()
                .unwrap_or(0)
                .max(1);
            for i in 0..height {
                let left = a.as_ref().and_then(|a| a.part(i));
                let right = if old == new {
                    left
                } else {
                    b.as_ref().and_then(|b| b.part(i))
                };
                rows.push(FileRow::Code {
                    file,
                    panes: [left, right],
                });
            }
            for wrapped in a.iter().chain(&b) {
                comments(rows, &f.lines[wrapped.line]);
            }
        };
        if split {
            for (old, new) in vetvi_core::diff::align(&f.lines, |l| l.sign) {
                // Hunk markers and EOF annotations describe the whole row.
                if new.is_some_and(|i| matches!(f.lines[i].sign, '@' | '\\')) {
                    emit(None, new);
                } else {
                    emit(old, new);
                }
            }
        } else {
            for (i, l) in f.lines.iter().enumerate() {
                emit((l.sign == '-').then_some(i), (l.sign != '-').then_some(i));
            }
        }
    }
}
