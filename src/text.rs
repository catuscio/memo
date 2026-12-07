use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub type Line = Vec<String>;

pub const TAB_WIDTH: usize = 4;

pub fn to_line(s: &str) -> Line {
    s.graphemes(true).map(String::from).collect()
}

pub fn line_str(line: &[String]) -> String {
    line.concat()
}

pub fn gw(g: &str) -> usize {
    match g.chars().next() {
        Some('\t') => TAB_WIDTH,
        Some(c) if c.is_control() => 1,
        _ => g.width(),
    }
}

pub fn push_shown(out: &mut String, g: &str) {
    match g.chars().next() {
        Some('\t') => out.push_str(&" ".repeat(TAB_WIDTH)),
        Some(c) if c.is_control() => out.push('?'),
        _ => out.push_str(g),
    }
}

pub fn str_width(s: &str) -> usize {
    s.graphemes(true).map(gw).sum()
}

pub fn truncate(s: &str, max: usize) -> String {
    let mut out = String::new();
    let fits = str_width(s) <= max;
    let limit = if fits { max } else { max.saturating_sub(1) };
    let mut w = 0;
    for g in s.graphemes(true) {
        let x = gw(g);
        if w + x > limit {
            break;
        }
        push_shown(&mut out, g);
        w += x;
    }
    if !fits && max > 0 {
        out.push('…');
    }
    out
}

pub fn wrap_starts(line: &[String], width: usize) -> Vec<usize> {
    let mut starts = vec![0];
    let mut col = 0;
    for (i, g) in line.iter().enumerate() {
        let w = gw(g);
        if col > 0 && col + w > width {
            starts.push(i);
            col = 0;
        }
        col += w;
    }
    starts
}

pub fn cursor_in_line(line: &[String], starts: &[usize], cx: usize) -> (usize, usize) {
    let r = starts.iter().rposition(|&s| s <= cx).unwrap_or(0);
    let col = line[starts[r]..cx].iter().map(|g| gw(g)).sum();
    (r, col)
}

pub fn index_at_col(line: &[String], starts: &[usize], row: usize, want: usize) -> usize {
    let start = starts[row];
    let last_row = row + 1 == starts.len();
    let end = if last_row {
        line.len()
    } else {
        starts[row + 1]
    };
    let mut col = 0;
    for (i, g) in line.iter().enumerate().take(end).skip(start) {
        let w = gw(g);
        if col + w > want {
            return i;
        }
        col += w;
    }
    if last_row {
        end
    } else {
        end.saturating_sub(1).max(start)
    }
}

pub fn is_space(g: &str) -> bool {
    g.chars().all(char::is_whitespace)
}

fn is_word(g: &str) -> bool {
    g.chars()
        .next()
        .is_some_and(|c| c.is_alphanumeric() || c == '_')
}

pub fn word_start(line: &[String], cx: usize) -> usize {
    let mut i = cx;
    while i > 0 && is_space(&line[i - 1]) {
        i -= 1;
    }
    let word = i > 0 && is_word(&line[i - 1]);
    while i > 0 && !is_space(&line[i - 1]) && is_word(&line[i - 1]) == word {
        i -= 1;
    }
    i
}

pub fn word_end(line: &[String], cx: usize) -> usize {
    let mut i = cx;
    while i < line.len() && is_space(&line[i]) {
        i += 1;
    }
    let word = i < line.len() && is_word(&line[i]);
    while i < line.len() && !is_space(&line[i]) && is_word(&line[i]) == word {
        i += 1;
    }
    i
}

const CHOSEONG: [char; 19] = [
    '\u{3131}', '\u{3132}', '\u{3134}', '\u{3137}', '\u{3138}', '\u{3139}', '\u{3141}', '\u{3142}',
    '\u{3143}', '\u{3145}', '\u{3146}', '\u{3147}', '\u{3148}', '\u{3149}', '\u{314a}', '\u{314b}',
    '\u{314c}', '\u{314d}', '\u{314e}',
];

pub fn choseong(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c as u32 {
            0xAC00..=0xD7A3 => CHOSEONG[((c as u32 - 0xAC00) / 588) as usize],
            _ => c,
        })
        .collect()
}

pub fn is_choseong_only(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| ('\u{3131}'..='\u{314e}').contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_like_a_terminal() {
        assert_eq!(wrap_starts(&to_line(""), 4), vec![0]);
        assert_eq!(wrap_starts(&to_line("abcd"), 4), vec![0]);
        assert_eq!(wrap_starts(&to_line("abcde"), 4), vec![0, 4]);
        assert_eq!(wrap_starts(&to_line("abc\u{ac00}\u{b098}"), 4), vec![0, 3]);
        assert_eq!(
            wrap_starts(&to_line("\u{ac00}\u{b098}\u{b2e4}"), 4),
            vec![0, 2]
        );
        assert_eq!(wrap_starts(&to_line("\tab"), 5), vec![0, 2]);
    }

    #[test]
    fn cursor_and_column_round_trip() {
        let line = to_line("\u{ac00}\u{b098}\u{b2e4}\u{b77c}\u{b9c8}");
        let starts = wrap_starts(&line, 6);
        assert_eq!(starts, vec![0, 3]);
        assert_eq!(cursor_in_line(&line, &starts, 4), (1, 2));
        assert_eq!(index_at_col(&line, &starts, 0, 2), 1);
        assert_eq!(index_at_col(&line, &starts, 0, 99), 2);
        assert_eq!(index_at_col(&line, &starts, 1, 99), 5);
    }

    #[test]
    fn emoji_sequences_are_one_cell() {
        let line = to_line("a👨‍👩‍👧b");
        assert_eq!(line.len(), 3);
        assert_eq!(gw(&line[1]), 2);
    }

    #[test]
    fn words() {
        let line = to_line("hello \u{c138}\u{acc4}, ok");
        assert_eq!(word_start(&line, 8), 6);
        assert_eq!(word_start(&line, 9), 8);
        assert_eq!(word_end(&line, 0), 5);
        assert_eq!(word_end(&line, 5), 8);
    }

    #[test]
    fn truncates_to_width() {
        assert_eq!(
            truncate("\u{ac00}\u{b098}\u{b2e4}", 6),
            "\u{ac00}\u{b098}\u{b2e4}"
        );
        assert_eq!(truncate("\u{ac00}\u{b098}\u{b2e4}", 5), "\u{ac00}\u{b098}…");
        assert_eq!(
            str_width(&truncate("\u{ac00}\u{b098}\u{b2e4}\u{b77c}", 4)),
            3
        );
    }

    #[test]
    fn initials() {
        assert_eq!(
            choseong("\u{c6b0}\u{c720} \u{c0ac}\u{ae30}"),
            "\u{3147}\u{3147}\u{3145}\u{3131}"
        );
        assert!(is_choseong_only("\u{3147}\u{3147}\u{3145}\u{3131}"));
        assert!(!is_choseong_only("\u{c6b0}\u{c720}"));
    }
}
