//! How wide the columns of a list are: as the user dragged them, or as fits their content.
//!
//! All numbers are at the default size of the text.

use std::collections::BTreeMap;

const COUNT: usize = 8;
/// What the name keeps, whatever the others want.
pub const NAME_MIN: f32 = 110.;
/// What the name has before the others get their first width, until the user chose one.
const NAME_FAIR: f32 = 170.;
/// With this much for the name, the rest goes to the columns that are often cut.
const NAME_GOOD: f32 = 220.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Image,
    Port,
    Cpu,
    Memory,
    Since,
    Status,
    UsedBy,
    Size,
}

impl Column {
    /// In `state.toml`.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Port => "port",
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Since => "since",
            Self::Status => "status",
            Self::UsedBy => "used_by",
            Self::Size => "size",
        }
    }

    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::Image => "Image",
            Self::Port => "Port",
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Since => "Since",
            Self::Status => "Status",
            Self::UsedBy => "Used by",
            Self::Size => "Size",
        }
    }

    /// The least, what it has at first, and up to where it grows when there is space.
    fn sizes(self) -> (f32, f32, f32) {
        match self {
            Self::Image => (80., 220., 460.),
            Self::Port => (52., 84., 84.),
            Self::Cpu => (44., 52., 52.),
            Self::Memory => (52., 60., 60.),
            Self::Since => (44., 68., 68.),
            Self::Status => (60., 88., 88.),
            Self::UsedBy => (90., 190., 320.),
            Self::Size => (48., 60., 60.),
        }
    }

    #[must_use]
    pub fn least(self) -> f32 {
        self.sizes().0
    }
}

/// The widths that the user chose, by [`Column::key`].
pub type Chosen = BTreeMap<String, f32>;

/// The columns of a list that are shown, with their widths.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Widths {
    shown: &'static [Column],
    all: [f32; COUNT],
    /// What is left for the name.
    pub name: f32,
}

impl Widths {
    /// `room` is for the name and these columns.
    #[must_use]
    pub fn fit(shown: &'static [Column], chosen: &Chosen, room: f32) -> Self {
        let own = |column: Column| {
            let own = chosen.get(column.key()).copied();
            own.filter(|width| width.is_finite())
                .map(|width| width.max(column.least()))
        };
        let mut all = [0.; COUNT];
        for column in shown {
            all[*column as usize] = own(*column).unwrap_or(column.sizes().1);
        }
        let spare = room - NAME_GOOD - sum(shown, &all);
        for column in shown {
            let (_, first, most) = column.sizes();
            if spare > 0. && own(*column).is_none() {
                all[*column as usize] += (spare * 0.6).min(most - first);
            }
        }
        // A smaller window takes from each what it can miss. A chosen width goes before a fair name.
        let untouched = shown.iter().all(|column| own(*column).is_none());
        let least = if untouched { NAME_FAIR } else { NAME_MIN };
        let over = sum(shown, &all) + least - room;
        let can_miss: f32 = shown
            .iter()
            .map(|column| all[*column as usize] - column.least())
            .sum();
        if over > 0. && can_miss > 0. {
            let part = (over / can_miss).min(1.);
            for column in shown {
                let width = &mut all[*column as usize];
                *width -= (*width - column.least()) * part;
            }
        }
        let name = (room - sum(shown, &all)).max(0.);
        Self { shown, all, name }
    }

    #[must_use]
    pub fn of(&self, column: Column) -> f32 {
        self.all[column as usize]
    }

    #[must_use]
    pub fn shows(&self, column: Column) -> bool {
        self.shown.contains(&column)
    }

    #[must_use]
    pub fn shown(&self) -> &'static [Column] {
        self.shown
    }

    /// The column at the left of this one. `None` is the name.
    #[must_use]
    pub fn before(&self, column: Column) -> Option<Column> {
        let index = self.shown.iter().position(|one| *one == column)?;
        self.shown.get(index.checked_sub(1)?).copied()
    }

    /// Moves the left edge of a column by this much. What one side gains the other one loses, so
    /// that the edge stays under the pointer.
    pub fn drag(&self, column: Column, by: f32, chosen: &mut Chosen) {
        let before = self.before(column);
        let (left, least) = match before {
            Some(before) => (self.of(before), before.least()),
            None => (self.name, NAME_MIN),
        };
        let right = self.of(column);
        let by = by.min(right - column.least()).max((least - left).min(0.));
        // The others stay as they are too, also where they had made room for the name.
        for column in self.shown {
            chosen.insert(column.key().to_owned(), self.of(*column));
        }
        chosen.insert(column.key().to_owned(), right - by);
        if let Some(before) = before {
            chosen.insert(before.key().to_owned(), left + by);
        }
    }

    /// Back to the widths that the content asks for.
    pub fn reset(&self, chosen: &mut Chosen) {
        for column in self.shown {
            chosen.remove(column.key());
        }
    }
}

fn sum(shown: &[Column], all: &[f32; COUNT]) -> f32 {
    shown.iter().map(|column| all[*column as usize]).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &[Column] = &[Column::Image, Column::Port, Column::Since];

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn the_image_grows_when_there_is_space_and_keeps_a_chosen_width() {
        let mut chosen = Chosen::new();
        let small = Widths::fit(ALL, &chosen, 592.);
        assert!(near(small.of(Column::Image), 220.) && near(small.name, 220.));
        let large = Widths::fit(ALL, &chosen, 1400.);
        assert!(near(large.of(Column::Image), 460.));
        chosen.insert("image".into(), 100.);
        assert!(near(
            Widths::fit(ALL, &chosen, 1400.).of(Column::Image),
            100.
        ));
        chosen.insert("image".into(), f32::NAN);
        assert_eq!(Widths::fit(ALL, &chosen, 1400.), large);
    }

    #[test]
    fn an_edge_moves_with_the_pointer_up_to_the_limits() {
        let mut chosen = Chosen::new();
        let first = Widths::fit(ALL, &chosen, 700.);
        first.drag(Column::Port, 30., &mut chosen);
        let after = Widths::fit(ALL, &chosen, 700.);
        assert!(near(after.of(Column::Port), 54.));
        assert!(near(after.of(Column::Image), first.of(Column::Image) + 30.));
        assert!(near(after.name, first.name));
        first.drag(Column::Port, 500., &mut chosen);
        assert!(near(chosen["port"], 52.));
        let now = Widths::fit(ALL, &chosen, 700.);
        now.drag(Column::Image, -900., &mut chosen);
        assert!(near(Widths::fit(ALL, &chosen, 700.).name, NAME_MIN));
        first.reset(&mut chosen);
        assert!(chosen.is_empty());
        // Also when all of them were made smaller.
        let tight = Widths::fit(ALL, &chosen, 450.);
        tight.drag(Column::Since, -5., &mut chosen);
        let after = Widths::fit(ALL, &chosen, 450.);
        assert!(near(after.of(Column::Image), tight.of(Column::Image)));
        assert!(near(after.of(Column::Since), tight.of(Column::Since) + 5.));
    }

    #[test]
    fn a_small_window_leaves_room_for_the_name() {
        let chosen = Chosen::from([("image".into(), 900.)]);
        let small = Widths::fit(ALL, &chosen, 500.);
        assert!(near(small.name, NAME_MIN));
        assert!(small.of(Column::Image) > Column::Image.least());
        let tiny = Widths::fit(ALL, &chosen, 100.);
        assert!(near(tiny.of(Column::Image), Column::Image.least()));
        assert!(near(tiny.name, 0.));
    }
}
