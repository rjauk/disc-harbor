//! Lining up a disc's tracks with an album's by their lengths, for naming
//! a disc recorded without titles. Discs often don't match an album one
//! to one: a song split in two by an extra track mark, two songs run
//! together, a track that isn't on the album, or the album's first songs
//! missing. The best guess finds the cheapest way to explain the disc.

/// What a disc track is, on the album.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    /// Album track `j`.
    Whole(usize),
    /// Part `k` (from 0) of `of` of album track `j`: a song cut by an
    /// extra track mark.
    Part { j: usize, k: usize, of: usize },
    /// Album tracks `from..=to` run together on one disc track.
    Joined { from: usize, to: usize },
    /// Not on the album, as far as the lengths tell.
    Unknown,
}

/// One disc track's place on the album, and whether the lengths agree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub pick: Pick,
    pub fits: bool,
}

/// A disc track and an album track are the same song when their lengths
/// are this close (a few seconds, more for long tracks).
pub fn same_length(disc: f64, album: f64) -> bool {
    album > 0.0 && (disc - album).abs() <= 3.0_f64.max(album * 0.02)
}

/// Songs split or joined: the total of `pieces` lengths agrees. Closer
/// than for a single track, as sums agree by chance more easily.
fn same_total(a: f64, b: f64, pieces: usize) -> bool {
    a > 0.0 && b > 0.0 && (a - b).abs() <= 1.5 + 0.5 * pieces as f64
}

/// Disc track `i` is album track `offset + i`.
pub fn in_order(disc: &[f64], album: &[f64], offset: usize) -> Vec<Placed> {
    disc.iter()
        .enumerate()
        .map(|(i, d)| match album.get(offset + i) {
            Some(a) => Placed { pick: Pick::Whole(offset + i), fits: same_length(*d, *a) },
            None => Placed { pick: Pick::Unknown, fits: false },
        })
        .collect()
}

/// Where in-order fits best: (which album track is disc track 1, how many
/// lengths agree).
pub fn best_offset(disc: &[f64], album: &[f64]) -> (usize, usize) {
    let last = album.len().saturating_sub(disc.len().min(album.len()));
    (0..=last).map(|o| (o, fits(&in_order(disc, album, o)))).fold((0, 0), |best, x| if x.1 > best.1 { x } else { best })
}

/// How many disc tracks' lengths agree with the album.
pub fn fits(p: &[Placed]) -> usize {
    p.iter().filter(|p| p.fits).count()
}

// What each way of explaining a disc track costs (lower is likelier).
const DIFFERENT_LENGTH: f64 = 1.5;
const NOT_ON_ALBUM: f64 = 1.6;
const SKIPPED_SONG: f64 = 1.0;
/// Album songs before the disc's first track or after its last.
const SKIPPED_AT_ENDS: f64 = 0.1;
/// Each extra piece of a split or joined song.
const PIECE: f64 = 0.3;
const MOST_PIECES: usize = 3;

/// The best guess: each disc track's place on the album, allowing split
/// and joined songs, tracks not on the album, and songs not on the disc.
pub fn best_guess(disc: &[f64], album: &[f64]) -> Vec<Placed> {
    let (n, m) = (disc.len(), album.len());
    // cost[i][j]: the cheapest way to explain disc[..i] with album[..j].
    let mut cost = vec![vec![f64::INFINITY; m + 1]; n + 1];
    // How each cell was reached: (from i, from j, what the disc tracks were).
    let mut how: Vec<Vec<Option<(usize, usize, Step)>>> = vec![vec![None; m + 1]; n + 1];
    cost[0][0] = 0.0;
    let reach = |cost: &mut Vec<Vec<f64>>, how: &mut Vec<Vec<Option<(usize, usize, Step)>>>, from: (usize, usize), to: (usize, usize), c: f64, s: Step| {
        let total = cost[from.0][from.1] + c;
        // Ties go to the plainer explanation, tried first.
        if total < cost[to.0][to.1] - 1e-9 {
            cost[to.0][to.1] = total;
            how[to.0][to.1] = Some((from.0, from.1, s));
        }
    };
    for i in 0..=n {
        for j in 0..=m {
            if !cost[i][j].is_finite() {
                continue;
            }
            if i < n && j < m {
                let c = if same_length(disc[i], album[j]) { 0.0 } else { DIFFERENT_LENGTH };
                reach(&mut cost, &mut how, (i, j), (i + 1, j + 1), c, Step::Whole);
            }
            // A song split over k disc tracks.
            if j < m {
                let mut sum = 0.0;
                for k in 1..=MOST_PIECES.min(n - i) {
                    sum += disc[i + k - 1];
                    if k >= 2 && same_total(sum, album[j], k) {
                        reach(&mut cost, &mut how, (i, j), (i + k, j + 1), PIECE * (k - 1) as f64, Step::Split(k));
                    }
                }
            }
            // Songs run together on one disc track.
            if i < n {
                let mut sum = 0.0;
                for k in 1..=MOST_PIECES.min(m - j) {
                    sum += album[j + k - 1];
                    if k >= 2 && same_total(disc[i], sum, k) {
                        reach(&mut cost, &mut how, (i, j), (i + 1, j + k), PIECE * (k - 1) as f64, Step::Join(k));
                    }
                }
                reach(&mut cost, &mut how, (i, j), (i + 1, j), NOT_ON_ALBUM, Step::Extra);
            }
            if j < m {
                let c = if i == 0 || i == n { SKIPPED_AT_ENDS } else { SKIPPED_SONG };
                reach(&mut cost, &mut how, (i, j), (i, j + 1), c, Step::Skip);
            }
        }
    }
    // Back from the end: every disc track explained, every album song passed.
    let mut out = vec![Placed { pick: Pick::Unknown, fits: false }; n];
    let (mut i, mut j) = (n, m);
    while let Some((pi, pj, s)) = how[i][j] {
        match s {
            Step::Whole => out[pi] = Placed { pick: Pick::Whole(pj), fits: same_length(disc[pi], album[pj]) },
            Step::Split(k) => {
                for p in 0..k {
                    out[pi + p] = Placed { pick: Pick::Part { j: pj, k: p, of: k }, fits: true };
                }
            }
            Step::Join(k) => out[pi] = Placed { pick: Pick::Joined { from: pj, to: pj + k - 1 }, fits: true },
            Step::Extra => out[pi] = Placed { pick: Pick::Unknown, fits: false },
            Step::Skip => {}
        }
        (i, j) = (pi, pj);
    }
    out
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Whole,
    Split(usize),
    Join(usize),
    Extra,
    Skip,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(v: &[(u32, u32)]) -> Vec<f64> {
        v.iter().map(|(m, s)| (m * 60 + s) as f64).collect()
    }

    #[test]
    fn a_song_split_by_an_extra_track_mark_is_found() {
        // The person's disc: the first song (3:40) cut into 2:21 + 1:19,
        // so every later track is one along.
        let album = secs(&[(3, 40), (3, 11), (3, 7), (5, 2), (3, 53), (3, 37), (2, 11), (4, 25), (4, 0), (2, 29), (3, 30), (4, 10)]);
        let disc = secs(&[(2, 21), (1, 19), (3, 11), (3, 7), (5, 2), (3, 53), (3, 37), (2, 11), (4, 25), (3, 59), (2, 29), (3, 31), (4, 10)]);
        assert!(fits(&in_order(&disc, &album, 0)) <= 2);
        let g = best_guess(&disc, &album);
        assert_eq!(fits(&g), 13);
        assert_eq!(g[0].pick, Pick::Part { j: 0, k: 0, of: 2 });
        assert_eq!(g[1].pick, Pick::Part { j: 0, k: 1, of: 2 });
        assert_eq!(g[2].pick, Pick::Whole(1));
        assert_eq!(g[12].pick, Pick::Whole(11));
    }

    #[test]
    fn joined_songs_extra_tracks_and_missing_songs() {
        let album = [200.0, 180.0, 240.0, 150.0, 300.0, 210.0];
        // Starts at the album's 2nd song; songs 3+4 run together; a 95 s
        // track that isn't on the album; song 6 missing.
        let disc = [180.0, 390.0, 95.0, 300.0];
        let g = best_guess(&disc, &album);
        assert_eq!(g.iter().map(|p| p.pick).collect::<Vec<_>>(), [Pick::Whole(1), Pick::Joined { from: 2, to: 3 }, Pick::Unknown, Pick::Whole(4)]);
        assert_eq!(fits(&g), 3);
    }

    #[test]
    fn a_disc_that_matches_stays_one_to_one() {
        let album = [337.0, 237.0, 235.0, 198.0, 170.0, 322.0];
        let disc: Vec<f64> = album.iter().map(|s| s + 1.5).collect();
        let g = best_guess(&disc, &album);
        assert_eq!(g, in_order(&disc, &album, 0));
        assert_eq!(fits(&g), 6);
        assert_eq!(best_offset(&disc[3..], &album), (3, 3));
        assert!(same_length(300.0, 305.0));
        assert!(!same_length(200.0, 205.0));
        assert!(!same_length(200.0, 0.0));
    }

    #[test]
    fn nothing_alike_is_still_lined_up_in_order() {
        // A different album: the guess doesn't invent splits, it pairs them
        // up and says the lengths don't agree.
        let g = best_guess(&[100.0, 400.0, 120.0], &[250.0, 260.0, 270.0]);
        assert_eq!(fits(&g), 0);
        assert_eq!(g.iter().map(|p| p.pick).collect::<Vec<_>>(), [Pick::Whole(0), Pick::Whole(1), Pick::Whole(2)]);
    }
}
