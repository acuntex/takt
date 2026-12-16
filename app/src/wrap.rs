//! Fitting text into a column: word wrap, breaking of long words and CJK, ellipsis, and the
//! shrinking title. The font enters only as a measuring closure, so none of this needs SDL.

/// Greedy wrap at spaces. A word wider than a line is broken by character, which is also how CJK
/// text (no spaces) and emoji end up wrapping.
pub fn wrap_lines(text: &str, max_w: i32, width: &dyn Fn(&str) -> i32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let joined = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if width(&joined) <= max_w {
            line = joined;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        if width(word) <= max_w {
            line = word.to_owned();
            continue;
        }
        for ch in word.chars() {
            let mut longer = line.clone();
            longer.push(ch);
            if line.is_empty() || width(&longer) <= max_w {
                line = longer;
            } else {
                lines.push(std::mem::replace(&mut line, ch.to_string()));
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The longest start of `text` that fits with a trailing `…`.
pub fn ellipsize(text: &str, max_w: i32, width: &dyn Fn(&str) -> i32) -> String {
    if width(text) <= max_w {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let with_dots = |n: usize| chars[..n].iter().collect::<String>().trim_end().to_owned() + "…";
    let (mut low, mut high) = (0, chars.len());
    while low < high {
        let mid = (low + high).div_ceil(2);
        if width(&with_dots(mid)) <= max_w {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    with_dots(low)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fixed-width stand-in for a font: half the size per character.
    fn width(size: i32, text: &str) -> i32 {
        text.chars().count() as i32 * size / 2
    }

    #[test]
    fn a_word_longer_than_the_line_is_broken() {
        let lines = wrap_lines(&"x".repeat(80), 400, &|s| width(100, s));
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| width(100, l) <= 400));
        assert_eq!(lines.concat(), "x".repeat(80));
    }

    #[test]
    fn cjk_and_emoji_wrap_by_character() {
        let text = "你好世界🎵".repeat(40);
        let lines = wrap_lines(&text, 400, &|s| width(100, s));
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| width(100, l) <= 400));
        assert_eq!(lines.concat(), text);
    }

    #[test]
    fn ellipsize_cuts_to_the_width() {
        let w = |s: &str| width(46, s);
        assert_eq!(ellipsize("short", 954, &w), "short");
        let cut = ellipsize(&"a".repeat(200), 954, &w);
        assert!(cut.ends_with('…') && w(&cut) <= 954);
    }

    #[test]
    fn nothing_to_wrap_is_no_lines() {
        assert!(wrap_lines("", 400, &|s| width(100, s)).is_empty());
        assert!(wrap_lines("   ", 400, &|s| width(100, s)).is_empty());
    }

    /// Ten per character, so a width of 30 holds three.
    fn ten(text: &str) -> i32 {
        text.chars().count() as i32 * 10
    }

    #[test]
    fn a_long_word_is_cut_at_exactly_the_line_width() {
        assert_eq!(wrap_lines("abcdefgh", 30, &ten), ["abc", "def", "gh"]);
        assert_eq!(wrap_lines("abcdef", 30, &ten), ["abc", "def"]);
        assert_eq!(
            wrap_lines("xx abcdefg", 30, &ten),
            ["xx", "abc", "def", "g"]
        );
    }

    #[test]
    fn a_character_wider_than_the_line_still_gets_a_line_of_its_own() {
        assert_eq!(wrap_lines("ab", 5, &ten), ["a", "b"]);
    }

    #[test]
    fn ellipsize_keeps_the_longest_start_that_fits_with_the_dots() {
        // "abcd…" is five characters wide: 50.
        assert_eq!(ellipsize("abcdefghij", 50, &ten), "abcd…");
        assert_eq!(ellipsize("abcdefghij", 60, &ten), "abcde…");
        assert_eq!(
            ellipsize("abcdefghij", 100, &ten),
            "abcdefghij",
            "it fits whole"
        );
        assert_eq!(ellipsize("abcdefghij", 10, &ten), "…");
        assert_eq!(
            ellipsize("abcd efgh", 60, &ten),
            "abcd…",
            "no space before the dots"
        );
    }
}
