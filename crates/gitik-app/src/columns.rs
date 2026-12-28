//! History preferences store requested widths. Narrowing the window or opening
//! the inspector changes the fitted widths without overwriting the preferences.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[repr(usize)]
pub enum Column {
    Refs,
    Graph,
    Subject,
    Author,
    Date,
    Sha,
}

use Column::*;
pub const ALL: [Column; 6] = [Refs, Graph, Subject, Author, Date, Sha];
const DEFAULT: u8 = 0b110111;
const ALL_BITS: u8 = 0b111111;

impl Column {
    pub fn name(self) -> &'static str {
        match self {
            Refs => "Branch / Tag",
            Graph => "Graph",
            Subject => "Commit message",
            Author => "Author",
            Date => "Date / Time",
            Sha => "SHA",
        }
    }

    fn min(self) -> f32 {
        match self {
            Refs => 82.,
            Graph => 55.,
            Subject => 94.,
            Author => 62.,
            Date => 74.,
            Sha => 60.,
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    widths: [f32; 6],
    fill: Column,
}

impl Layout {
    pub fn width(self, col: Column) -> f32 {
        self.widths[col as usize]
    }
    pub fn visible(self) -> impl DoubleEndedIterator<Item = Column> {
        ALL.into_iter().filter(move |&col| self.width(col) > 0.)
    }
    pub fn left(self, col: Column) -> f32 {
        self.widths[..col as usize].iter().sum()
    }

    /// The message column normally absorbs spare space. To its right the
    /// handle moves the left edge of the next column, keeping SHA anchored.
    pub fn target(self, left: Column, right: Column) -> (Column, f32) {
        if (left as usize) < self.fill as usize {
            (left, 1.)
        } else {
            (right, -1.)
        }
    }
}

pub struct Columns {
    mask: u8,
    compact: bool,
    requested: [f32; 6],
    pub picker: Option<usize>,
    pub origin: Option<f32>,
}

impl Default for Columns {
    fn default() -> Self {
        Self {
            mask: DEFAULT,
            compact: false,
            requested: [0.; 6],
            picker: None,
            origin: None,
        }
    }
}

impl Columns {
    pub fn load(text: &str) -> Self {
        let mut parts = text.split(',');
        let Some(mask) = parts
            .next()
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|m| (1..=ALL_BITS).contains(m))
        else {
            return Self::default();
        };
        let mut prefs = Self {
            mask,
            compact: parts.next() == Some("1"),
            ..Self::default()
        };
        for col in ALL {
            if let Some(width) = parts.next().and_then(|v| v.parse::<f32>().ok())
                && width.is_finite()
                && (col.min()..=8192.).contains(&width)
            {
                prefs.requested[col as usize] = width;
            }
        }
        prefs
    }

    pub fn encode(&self) -> String {
        let mut value = format!("{},{}", self.mask, u8::from(self.compact));
        for width in self.requested {
            value.push_str(&format!(",{width}"));
        }
        value
    }

    pub fn dismiss(&mut self) -> bool {
        self.picker.take().is_some()
    }

    pub fn reset(&mut self, compact: bool) {
        *self = Self {
            compact,
            ..Self::default()
        };
    }

    pub fn compact(&self) -> bool {
        self.compact
    }

    pub fn enabled(&self, col: Column) -> bool {
        self.mask & col.bit() != 0
    }

    pub fn toggle(&mut self, col: Column, layout: Layout) {
        // Revealing a folded column or turning a field on explicitly must
        // have a visible effect, even before the user widens the window.
        if layout.width(col) == 0. && matches!(col, Author | Date | Sha) {
            self.mask |= col.bit();
            if self.requested[col as usize] == 0. {
                self.requested[col as usize] = match col {
                    Date => 122.,
                    Author => 120.,
                    _ => 83.,
                };
            }
            return;
        }
        if self.mask != col.bit() {
            self.mask ^= col.bit();
        }
    }

    pub fn resize(&mut self, col: Column, requested: f32, layout: Layout) {
        if col == layout.fill {
            return;
        }
        let limit = layout.width(col) + layout.width(layout.fill) - layout.fill.min();
        let width = requested.clamp(col.min(), limit.max(col.min())).round();
        self.requested[col as usize] = width;
    }

    pub fn auto(&mut self, col: Column) {
        self.requested[col as usize] = 0.;
    }

    pub fn layout(&self, width: f32, editing: bool, date_format: usize) -> Layout {
        let width = width.max(1.);
        let mut active = self.mask;
        if editing {
            active |= Refs.bit();
        }
        let mut widths = [0.; 6];
        let mut minimum = [0.; 6];
        let date_width: f32 = match date_format {
            1 => 122., // 2026-12-26 12:34
            2 => 110., // 26.12.26 12:34
            _ => 99.,
        };
        let defaults = if self.compact {
            [
                118.,
                (width * 0.15).clamp(82., 190.),
                0.,
                96.,
                date_width,
                69.,
            ]
        } else {
            [
                (width * 0.18).clamp(114., 228.),
                (width * 0.16).clamp(95., 222.),
                0.,
                144.,
                date_width.max(113.),
                83.,
            ]
        };
        let mut fill = Subject;
        for col in [Subject, Graph, Refs, Author, Date, Sha] {
            if active & col.bit() != 0 {
                fill = col;
                break;
            }
        }
        for col in ALL {
            if active & col.bit() == 0 {
                continue;
            }
            let i = col as usize;
            minimum[i] = if editing && col == Refs {
                150.
            } else if col == Date && self.requested[i] == 0. {
                date_width
            } else {
                col.min()
            };
            let requested = if self.requested[i] == 0. {
                defaults[i]
            } else {
                self.requested[i]
            };
            widths[i] = if col == fill {
                minimum[i]
            } else {
                requested.max(minimum[i])
            };
        }
        // Fitting every field into its minimum leaves only four or five
        // letters of the subject at the minimum window size. Give the
        // subject some breathing room before fitting secondary details.
        // Folding is temporary and never alters the stored mask or widths.
        if fill == Subject {
            let reserve = (width * 0.42).clamp(155., 324.);
            for col in [Sha, Author, Date] {
                if widths.iter().sum::<f32>() - widths[Subject as usize] + reserve <= width {
                    break;
                }
                if self.requested[col as usize] == 0. {
                    widths[col as usize] = 0.;
                }
            }
        }
        // An explicitly resized field takes precedence over automatic widths.
        for explicit in [false, true] {
            for col in [Author, Date, Sha, Refs, Graph, Subject] {
                let i = col as usize;
                if widths[i] == 0. || (self.requested[i] > 0.) != explicit {
                    continue;
                }
                let excess = widths.iter().sum::<f32>() - width;
                if excess > 0. {
                    widths[i] = (widths[i] - excess).max(minimum[i]);
                }
            }
        }
        for col in [Date, Author, Sha] {
            if widths.iter().sum::<f32>() > width && col != fill {
                widths[col as usize] = 0.;
            }
        }
        let total = widths.iter().sum::<f32>();
        if total > width {
            for v in &mut widths {
                *v *= width / total;
            }
        } else {
            widths[fill as usize] += width - total;
        }
        Layout { widths, fill }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_visibility_combination_fits_and_keeps_an_editable_ref() {
        for mask in 1..=ALL_BITS {
            let prefs = Columns {
                mask,
                ..Columns::default()
            };
            for width in [320., 350., 420., 550., 768., 1480., 3350.] {
                for editing in [false, true] {
                    let layout = prefs.layout(width, editing, 1);
                    assert!((layout.widths.iter().sum::<f32>() - width).abs() < 0.02);
                    assert!(layout.visible().count() >= 1);
                    assert!(layout.widths.iter().all(|v| v.is_finite() && *v >= 0.));
                    if editing {
                        assert!(layout.width(Refs) >= 150.);
                    }
                }
            }
        }
    }

    #[test]
    fn widths_survive_window_resize_and_reopen() {
        let mut prefs = Columns::default();
        let old = prefs.layout(1110., false, 0);
        prefs.resize(Graph, 372., old);
        let resized = prefs.layout(1110., false, 0);
        assert_eq!(resized.width(Graph), 372.);
        assert!(resized.width(Subject) < old.width(Subject));
        assert!(prefs.layout(350., false, 0).width(Graph) < 372.);
        let saved = Columns::load(&prefs.encode());
        assert_eq!(saved.layout(1110., false, 0).widths, resized.widths);
        assert_eq!(resized.target(Graph, Subject), (Graph, 1.));
        assert_eq!(resized.target(Subject, Date), (Date, -1.));
    }

    #[test]
    fn bad_profile_values_and_last_visible_toggle_are_safe() {
        let mut prefs = Columns::load("1,0,NaN,inf,-1,2");
        prefs.toggle(Refs, prefs.layout(430., false, 0));
        assert!(prefs.enabled(Refs));
        assert_eq!(prefs.layout(430., false, 0).width(Refs), 430.);
        assert_eq!(Columns::load("0,0").mask, DEFAULT);
        prefs.reset(true);
        assert_eq!(Columns::load(&prefs.encode()).mask, DEFAULT);
        assert!(prefs.compact());
    }

    #[test]
    fn narrow_center_folds_automatic_fields_but_keeps_explicit_choices() {
        let mut prefs = Columns::default();
        let original = prefs.encode();
        let small = prefs.layout(511., false, 0);
        assert!(small.width(Subject) >= 270.);
        assert_eq!((small.width(Date), small.width(Sha)), (0., 0.));
        let middle = prefs.layout(700., false, 0);
        assert!(middle.width(Date) > 0.);
        assert_eq!(middle.width(Sha), 0.);
        assert!(prefs.layout(1110., false, 0).width(Sha) > 0.);
        assert_eq!(prefs.encode(), original);
        prefs.toggle(Sha, small);
        let shown = Columns::load(&prefs.encode()).layout(511., false, 0);
        assert_eq!(shown.width(Sha), 83.);
        prefs.toggle(Sha, shown);
        assert!(!prefs.enabled(Sha));
    }

    #[test]
    fn compact_preset_reserves_room_for_iso_date_even_during_branch_edit() {
        let mut prefs = Columns::default();
        prefs.reset(true);
        let layout = prefs.layout(651., true, 1);
        assert!(layout.width(Date) >= 122.);
        assert!(layout.width(Refs) >= 150.);
        prefs.resize(Date, 90., layout);
        assert_eq!(prefs.layout(651., false, 1).width(Date), 90.);
    }
}
