//! Which row of the gap between two ranks each sideways line runs in.
//!
//! This is channel routing. A line comes down one column from the rank above,
//! runs sideways on a track, and goes on down other columns. Two lines may
//! cross but not run over each other, so sideways runs that overlap get
//! different tracks, and where one line starts on the column another ends on,
//! the first has to turn away above the second.

use std::collections::BTreeSet;

/// One connected line: columns at the top and columns at the bottom.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Net {
    pub starts: BTreeSet<i32>,
    pub ends: BTreeSet<i32>,
    /// Columns on which a split line goes down to its other halves.
    gives: BTreeSet<i32>,
    /// The column a half comes down on from the line it was split from.
    takes: Option<i32>,
}

impl Net {
    fn span(&self) -> (i32, i32) {
        let columns = || self.starts.iter().chain(&self.ends).chain(&self.gives).chain(&self.takes).copied();
        (columns().min().unwrap_or(0), columns().max().unwrap_or(0))
    }

    fn is_straight(&self) -> bool {
        let (low, high) = self.span();
        low == high
    }

    /// Whether this line starts where `other` ends, and so must turn first, or
    /// is the line `other` was split from.
    fn is_above(&self, other: &Net) -> bool {
        !self.starts.is_disjoint(&other.ends) || self.is_split_into(other)
    }

    fn is_split_into(&self, half: &Net) -> bool {
        half.takes.is_some_and(|column| self.gives.contains(&column))
    }
}

#[derive(Debug, Default)]
pub struct Gap {
    /// Each line with a sideways run, and its track.
    placed: Vec<(Net, i32)>,
    pub tracks: i32,
}

impl Gap {
    /// The tracks a line takes from one column to another, each with the
    /// column it is left on.
    pub fn path(&self, start: i32, end: i32) -> Vec<(i32, i32)> {
        if start == end {
            return Vec::new();
        }
        let Some((net, track)) = self.placed.iter().find(|(net, _)| net.starts.contains(&start))
        else {
            return Vec::new();
        };
        if net.ends.contains(&end) {
            return vec![(*track, end)];
        }
        // The line was split: its other half starts where this one ends.
        let rest = self
            .placed
            .iter()
            .find(|(half, _)| half.ends.contains(&end) && net.is_split_into(half));
        match rest {
            Some((half, below)) => {
                let turn = half.takes.unwrap_or(end);
                vec![(*track, turn), (*below, end)]
            }
            None => vec![(*track, end)],
        }
    }
}

/// Gives every line a track, as few as a left-to-right sweep finds.
///
/// `borders` are the columns no line may run down.
pub fn assign(nets: Vec<Net>, borders: &[i32]) -> Gap {
    let columns = nets.iter().flat_map(|net| net.starts.iter().chain(&net.ends));
    let mut taken: BTreeSet<i32> = columns.chain(borders).copied().collect();
    let mut waiting: Vec<Net> = nets.into_iter().filter(|net| !net.is_straight()).collect();
    waiting.sort_by_key(Net::span);

    let mut gap = Gap::default();
    while !waiting.is_empty() {
        let is_free = |at: usize| {
            !waiting.iter().enumerate().any(|(i, other)| i != at && other.is_above(&waiting[at]))
        };
        let free: Vec<usize> = (0..waiting.len()).filter(|&at| is_free(at)).collect();
        if free.is_empty() {
            split(&mut waiting, &mut taken);
            continue;
        }
        let mut end = None;
        let mut chosen = Vec::new();
        for at in free {
            let (low, high) = waiting[at].span();
            if end.is_none_or(|end| end + 1 < low) {
                end = Some(high);
                chosen.push(at);
            }
        }
        for at in chosen.into_iter().rev() {
            gap.placed.push((waiting.remove(at), gap.tracks));
        }
        gap.tracks += 1;
    }
    gap
}

/// Breaks a ring of lines that each have to turn above the next: one of them
/// goes part of the way, down a column of its own, and then the rest.
fn split(waiting: &mut Vec<Net>, taken: &mut BTreeSet<i32>) {
    // Every line waits for another here, so walking up them ends in a ring.
    let above = |at: usize| {
        (0..waiting.len()).find(|&i| i != at && waiting[i].is_above(&waiting[at])).unwrap_or(at)
    };
    let mut at = 0;
    for _ in 0..waiting.len() {
        at = above(at);
    }
    let blocker = above(at);
    let shared = waiting[at].ends.intersection(&waiting[blocker].starts).next().copied();
    let Some(column) = shared else { return };

    let turn = (1..)
        .flat_map(|by| [column - by, column + by])
        .find(|turn| *turn > 0 && !taken.contains(turn))
        .unwrap_or(column);
    taken.insert(turn);
    waiting[at].ends.remove(&column);
    waiting[at].gives.insert(turn);
    waiting.push(Net { ends: [column].into(), takes: Some(turn), ..Net::default() });
    waiting.sort_by_key(Net::span);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(starts: &[i32], ends: &[i32]) -> Net {
        Net { starts: starts.iter().copied().collect(), ends: ends.iter().copied().collect(), ..Net::default() }
    }

    #[test]
    fn a_straight_line_needs_no_track() {
        let gap = assign(vec![net(&[4], &[4])], &[]);
        assert_eq!(gap.tracks, 0);
        assert!(gap.path(4, 4).is_empty());
    }

    #[test]
    fn lines_apart_share_a_track_and_lines_that_overlap_do_not() {
        assert_eq!(assign(vec![net(&[1], &[4]), net(&[8], &[12])], &[]).tracks, 1);
        assert_eq!(assign(vec![net(&[1], &[9]), net(&[5], &[12])], &[]).tracks, 2);
    }

    #[test]
    fn a_line_turns_above_the_one_that_ends_on_its_column() {
        let gap = assign(vec![net(&[1], &[8]), net(&[8], &[14])], &[]);
        assert!(gap.path(8, 14)[0].0 < gap.path(1, 8)[0].0);
    }

    #[test]
    fn two_lines_that_change_places_never_run_over_each_other() {
        let gap = assign(vec![net(&[2], &[9]), net(&[9], &[2])], &[]);
        assert_eq!(gap.tracks, 3);
        let paths = [gap.path(2, 9), gap.path(9, 2)];
        assert_eq!(paths.iter().map(Vec::len).sum::<usize>(), 3);
        assert_eq!(paths[0].last().map(|step| step.1), Some(9));
        assert_eq!(paths[1].last().map(|step| step.1), Some(2));
    }
}
