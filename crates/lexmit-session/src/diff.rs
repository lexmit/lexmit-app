//! Word-level comparison of the English a translation was accepted against and the
//! English it now has, so a reviewer sees what changed instead of rereading both.

/// How a run of words relates the old English to the new.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Same,
    Removed,
    Added,
}

// Past this many word pairs the comparison stops being useful to read, and the table
// stops being cheap, so the whole text counts as replaced.
const MAX_CELLS: usize = 40_000;

/// Runs of words in reading order. Removed words come before the words that replace them.
/// Whitespace is not compared: runs hold words, which a view joins with single spaces.
pub fn word_diff<'a>(old: &'a str, new: &'a str) -> Vec<(Change, Vec<&'a str>)> {
    let old: Vec<&str> = old.split_whitespace().collect();
    let new: Vec<&str> = new.split_whitespace().collect();
    let mut runs: Vec<(Change, Vec<&str>)> = Vec::new();
    let mut push = |change: Change, word: &'a str| match runs.last_mut() {
        Some((last, words)) if *last == change => words.push(word),
        _ => runs.push((change, vec![word])),
    };
    if (old.len() + 1).saturating_mul(new.len() + 1) > MAX_CELLS {
        old.iter().for_each(|word| push(Change::Removed, word));
        new.iter().for_each(|word| push(Change::Added, word));
        return runs;
    }
    // common[i][j] is the longest common subsequence of old[i..] and new[j..].
    let width = new.len() + 1;
    let mut common = vec![0usize; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            common[i * width + j] = if old[i] == new[j] {
                common[(i + 1) * width + j + 1] + 1
            } else {
                common[(i + 1) * width + j].max(common[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            push(Change::Same, old[i]);
            i += 1;
            j += 1;
        } else if j == new.len()
            || (i < old.len() && common[(i + 1) * width + j] >= common[i * width + j + 1])
        {
            push(Change::Removed, old[i]);
            i += 1;
        } else {
            push(Change::Added, new[j]);
            j += 1;
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    use Change::*;

    fn words(runs: &[(Change, Vec<&str>)], keep: Change) -> String {
        runs.iter()
            .filter(|(change, _)| *change == Same || *change == keep)
            .flat_map(|(_, words)| words.iter().copied())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn marks_replaced_words_and_keeps_both_texts_recoverable() {
        let old = "Start the game to create it, then check again.";
        let new = "Some games create it only when they have settings to save. Check again.";
        let runs = word_diff(old, new);
        assert_eq!(words(&runs, Removed), old);
        assert_eq!(words(&runs, Added), new);
        let same: Vec<_> = runs.iter().filter(|(change, _)| *change == Same).collect();
        assert_eq!(same, [&(Same, vec!["create"]), &(Same, vec!["again."])]);
    }

    #[test]
    fn an_inserted_word_is_the_only_change() {
        assert_eq!(
            word_diff("Mods for {game}", "Mods for {game} today"),
            vec![
                (Same, vec!["Mods", "for", "{game}"]),
                (Added, vec!["today"])
            ]
        );
    }

    #[test]
    fn removals_come_before_their_replacement() {
        assert_eq!(
            word_diff("{count} mods", "{n} mods"),
            vec![
                (Removed, vec!["{count}"]),
                (Added, vec!["{n}"]),
                (Same, vec!["mods"])
            ]
        );
    }

    #[test]
    fn whitespace_alone_is_not_a_change() {
        assert_eq!(
            word_diff("a  b\nc", "a b c"),
            vec![(Same, vec!["a", "b", "c"])]
        );
    }

    #[test]
    fn very_long_texts_count_as_replaced() {
        let old = "word ".repeat(300);
        let new = "other ".repeat(300);
        let runs = word_diff(&old, &new);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].0, Removed);
        assert_eq!(runs[1].0, Added);
    }
}
