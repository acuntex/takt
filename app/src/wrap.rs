//! Fitting text into a column: word wrap, breaking of long words and CJK, ellipsis, and the
//! shrinking title. The font enters only as a measuring closure, so none of this needs SDL.

pub struct Fitted {
    pub size: i32,
    pub lines: Vec<String>,
}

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

/// The first of `sizes` (largest first) at which `text` fits `max_h` tall at `line_height`; if
/// none does, the smallest size with as many lines as fit and an ellipsis on the last.
pub fn fit(
    text: &str,
    sizes: &[i32],
    max_w: i32,
    max_h: i32,
    line_height: f32,
    width: &dyn Fn(i32, &str) -> i32,
) -> Fitted {
    let tall = |size: i32, lines: usize| (lines as f32 * size as f32 * line_height) as i32;
    let mut smallest = Fitted {
        size: *sizes.last().expect("at least one size"),
        lines: Vec::new(),
    };
    for &size in sizes {
        let lines = wrap_lines(text, max_w, &|s| width(size, s));
        if tall(size, lines.len()) <= max_h {
            return Fitted { size, lines };
        }
        smallest = Fitted { size, lines };
    }
    let size = smallest.size;
    let keep = ((max_h as f32 / (size as f32 * line_height)) as usize).max(1);
    let mut lines = smallest.lines;
    if lines.len() > keep {
        let rest = lines.split_off(keep - 1).join(" ");
        lines.push(ellipsize(&rest, max_w, &|s| width(size, s)));
    }
    Fitted { size, lines }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fixed-width stand-in for a font: half the size per character.
    fn width(size: i32, text: &str) -> i32 {
        text.chars().count() as i32 * size / 2
    }
    const SIZES: [i32; 11] = [124, 120, 116, 112, 108, 104, 100, 96, 92, 88, 84];

    fn fit_title(text: &str) -> Fitted {
        fit(text, &SIZES, 954, 330, 1.02, &width)
    }

    #[test]
    fn a_short_title_keeps_the_full_size_on_one_line() {
        let fitted = fit_title("Neon Harbour");
        assert_eq!(
            (fitted.size, fitted.lines),
            (124, vec!["Neon Harbour".to_owned()])
        );
    }

    #[test]
    fn a_long_title_shrinks_then_wraps_then_ends_in_an_ellipsis() {
        let medium = fit_title("The Long Way Home Through Every Single Station");
        assert!(medium.size < 124 && medium.lines.len() > 1);
        let long = "word ".repeat(60);
        let fitted = fit_title(&long);
        assert_eq!(fitted.size, 84);
        assert!(fitted.lines.len() <= 3);
        assert!(fitted.lines.last().unwrap().ends_with('…'));
        for line in &fitted.lines {
            assert!(width(fitted.size, line) <= 954, "{line}");
        }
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
}
