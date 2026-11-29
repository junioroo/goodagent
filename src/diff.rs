//! Line diffs for showing file changes, git style.

/// Above this many lines × lines in the changed middle, the diff falls back to replace-all.
const MAX_CELLS: usize = 4_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Same,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    pub text: String,
}

/// One block of changes with up to `context` unchanged lines around it.
#[derive(Debug, PartialEq, Eq)]
pub struct Hunk {
    /// 1-based first line in the old and new file.
    pub old_start: usize,
    pub new_start: usize,
    pub lines: Vec<Line>,
}

/// Every line of both texts, marked same, added or removed.
pub fn lines(old: &str, new: &str) -> Vec<Line> {
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut out = same(&old[..prefix]);
    out.extend(middle(
        &old[prefix..old.len() - suffix],
        &new[prefix..new.len() - suffix],
    ));
    out.extend(same(&old[old.len() - suffix..]));
    out
}

/// (lines added, lines removed).
pub fn counts(lines: &[Line]) -> (usize, usize) {
    let count = |kind| lines.iter().filter(|l| l.kind == kind).count();
    (count(Kind::Added), count(Kind::Removed))
}

/// Groups changes into hunks with `context` unchanged lines on each side.
pub fn hunks(lines: &[Line], context: usize) -> Vec<Hunk> {
    let changed: Vec<usize> = (0..lines.len())
        .filter(|&i| lines[i].kind != Kind::Same)
        .collect();
    let mut hunks = Vec::new();
    let mut i = 0;
    while i < changed.len() {
        let start = changed[i].saturating_sub(context);
        let mut end = changed[i];
        while i < changed.len() && changed[i] <= end + 2 * context + 1 {
            end = changed[i];
            i += 1;
        }
        let end = (end + context + 1).min(lines.len());
        hunks.push(hunk(lines, start, end));
    }
    hunks
}

impl Hunk {
    /// Each line's (old, new) line number; removed lines have no new number and added no old.
    pub fn numbers(&self) -> Vec<(Option<usize>, Option<usize>)> {
        let (mut old, mut new) = (self.old_start, self.new_start);
        self.lines
            .iter()
            .map(|line| {
                let pair = match line.kind {
                    Kind::Same => (Some(old), Some(new)),
                    Kind::Removed => (Some(old), None),
                    Kind::Added => (None, Some(new)),
                };
                old += usize::from(line.kind != Kind::Added);
                new += usize::from(line.kind != Kind::Removed);
                pair
            })
            .collect()
    }
}

fn hunk(lines: &[Line], start: usize, end: usize) -> Hunk {
    let before = &lines[..start];
    let old_start = before.iter().filter(|l| l.kind != Kind::Added).count() + 1;
    let new_start = before.iter().filter(|l| l.kind != Kind::Removed).count() + 1;
    Hunk {
        old_start,
        new_start,
        lines: lines[start..end].to_vec(),
    }
}

fn same(texts: &[&str]) -> Vec<Line> {
    texts.iter().map(|t| line(Kind::Same, t)).collect()
}

fn line(kind: Kind, text: &str) -> Line {
    Line {
        kind,
        text: text.to_string(),
    }
}

/// Longest-common-subsequence diff of the changed middle part.
fn middle(old: &[&str], new: &[&str]) -> Vec<Line> {
    if old.len().saturating_mul(new.len()) > MAX_CELLS {
        let mut out: Vec<Line> = old.iter().map(|t| line(Kind::Removed, t)).collect();
        out.extend(new.iter().map(|t| line(Kind::Added, t)));
        return out;
    }
    let table = lcs_table(old, new);
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            out.push(line(Kind::Same, old[i]));
            (i, j) = (i + 1, j + 1);
        } else if i < old.len() && (j == new.len() || table[i + 1][j] >= table[i][j + 1]) {
            out.push(line(Kind::Removed, old[i]));
            i += 1;
        } else {
            out.push(line(Kind::Added, new[j]));
            j += 1;
        }
    }
    out
}

/// `table[i][j]` is the LCS length of `old[i..]` and `new[j..]`.
fn lcs_table(old: &[&str], new: &[&str]) -> Vec<Vec<usize>> {
    let mut table = vec![vec![0; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            table[i][j] = if old[i] == new[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(lines: &[Line]) -> String {
        lines
            .iter()
            .map(|l| {
                let mark = match l.kind {
                    Kind::Same => ' ',
                    Kind::Added => '+',
                    Kind::Removed => '-',
                };
                format!("{mark}{}", l.text)
            })
            .collect::<Vec<_>>()
            .join("|")
    }

    #[test]
    fn marks_added_and_removed_lines() {
        let diff = lines("a\nb\nc\nd", "a\nB\nc\nd\ne");
        assert_eq!(marks(&diff), " a|-b|+B| c| d|+e");
        assert_eq!(counts(&diff), (2, 1));
    }

    #[test]
    fn new_and_deleted_files() {
        assert_eq!(marks(&lines("", "x\ny")), "+x|+y");
        assert_eq!(marks(&lines("x", "")), "-x");
        assert!(lines("same", "same").iter().all(|l| l.kind == Kind::Same));
    }

    #[test]
    fn hunks_keep_context_and_line_numbers() {
        let old: String = (1..=20).map(|n| format!("l{n}\n")).collect();
        let new = old.replace("l3\n", "three\n").replace("l18\n", "");
        let found = hunks(&lines(&old, &new), 2);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].old_start, found[0].new_start), (1, 1));
        assert_eq!(marks(&found[0].lines), " l1| l2|-l3|+three| l4| l5");
        assert_eq!((found[1].old_start, found[1].new_start), (16, 16));
        assert_eq!(marks(&found[1].lines), " l16| l17|-l18| l19| l20");
        let numbers = found[0].numbers();
        assert_eq!(numbers[2], (Some(3), None));
        assert_eq!(numbers[3], (None, Some(3)));
        assert_eq!(numbers[4], (Some(4), Some(4)));
    }
}
