//! Splits one line of G-code into words and comments.
//!
//! Accepts what CAM programs and GORDIX Studio write: upper or lower case, spaces between a
//! letter and its number (`X 10`), several words per line, `;` and `( )` comments, `N` line
//! numbers, `*` checksums, a leading `/` (block delete) and `%` program markers. Anything else
//! is reported as an [`Issue`]; the lexer never fails and runs in time linear in the line length.

/// One letter-number pair such as `X-10.5`, with its byte span in the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Word {
    /// Upper-case ASCII letter.
    pub letter: u8,
    pub value: f64,
    /// Byte range of the whole word (letter to last digit) in the line.
    pub start: usize,
    pub end: usize,
}

impl Word {
    /// `G` and `M` codes times ten, so `G90.1` is 901 and `G1` is 10. None if not a whole tenth.
    pub fn code10(&self) -> Option<i64> {
        let v = self.value * 10.0;
        let r = v.round();
        if (v - r).abs() < 1e-6 && r.abs() < 1e9 { Some(r as i64) } else { None }
    }
}

/// Something in a line that is not G-code.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Issue {
    /// A letter with no number after it, or a number that is not finite.
    BadNumber { letter: char },
    /// A character that is not part of any word or comment.
    Stray { ch: char },
    /// `(` without a closing `)`; the rest of the line was treated as a comment.
    UnclosedComment,
}

/// The pieces of one line.
#[derive(Clone, Debug, Default)]
pub(crate) struct Lexed {
    pub words: Vec<Word>,
    /// Byte ranges of comments including their delimiters (`;...` or `(...)`).
    pub comments: Vec<(usize, usize)>,
    pub issues: Vec<Issue>,
}

impl Lexed {
    pub fn clear(&mut self) {
        self.words.clear();
        self.comments.clear();
        self.issues.clear();
    }
    /// True when the line has no words (blank, or comments only).
    pub fn is_wordless(&self) -> bool {
        self.words.is_empty()
    }
}

/// Lexes `line` into `out` (cleared first), reusing its buffers.
pub(crate) fn lex_into(line: &str, out: &mut Lexed) {
    out.clear();
    let b = line.as_bytes();
    let n = b.len();
    let mut i = 0;
    // Leading block-delete slash and program markers are ignored.
    while i < n && (b[i] == b' ' || b[i] == b'\t') {
        i += 1;
    }
    if i < n && (b[i] == b'/' || b[i] == b'%') {
        i += 1;
    }
    while i < n {
        let c = b[i];
        match c {
            b' ' | b'\t' | b'\r' | b'\x0c' | b'\x0b' => i += 1,
            b';' => {
                out.comments.push((i, n));
                return;
            }
            b'(' => match b[i + 1..].iter().position(|&x| x == b')') {
                Some(p) => {
                    let end = i + 1 + p + 1;
                    out.comments.push((i, end));
                    i = end;
                }
                None => {
                    out.comments.push((i, n));
                    out.issues.push(Issue::UnclosedComment);
                    return;
                }
            },
            b'*' => {
                // Checksum: `*` and the digits after it.
                i += 1;
                while i < n && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            c if c.is_ascii_alphabetic() => {
                let start = i;
                let letter = c.to_ascii_uppercase();
                let mut j = i + 1;
                while j < n && (b[j] == b' ' || b[j] == b'\t') {
                    j += 1;
                }
                let num_start = j;
                if j < n && (b[j] == b'+' || b[j] == b'-') {
                    j += 1;
                }
                let mut digits = 0;
                while j < n && b[j].is_ascii_digit() {
                    j += 1;
                    digits += 1;
                }
                if j < n && b[j] == b'.' {
                    j += 1;
                    while j < n && b[j].is_ascii_digit() {
                        j += 1;
                        digits += 1;
                    }
                }
                if digits == 0 {
                    out.issues.push(Issue::BadNumber { letter: letter as char });
                    i += 1;
                    continue;
                }
                // The slice is ASCII sign/digits/dot only, so it is valid UTF-8 on char bounds.
                let value = line.get(num_start..j).and_then(|s| s.parse::<f64>().ok());
                match value {
                    Some(v) if v.is_finite() => out.words.push(Word { letter, value: v, start, end: j }),
                    _ => out.issues.push(Issue::BadNumber { letter: letter as char }),
                }
                i = j;
            }
            _ => {
                let ch = line.get(i..).and_then(|s| s.chars().next()).unwrap_or('?');
                out.issues.push(Issue::Stray { ch });
                i += ch.len_utf8().max(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex(s: &str) -> Lexed {
        let mut l = Lexed::default();
        lex_into(s, &mut l);
        l
    }

    #[test]
    fn words_comments_and_case() {
        let l = lex("n10 g1 x 10.5 Y-.5 (move) f1200 ; done");
        let w: Vec<(char, f64)> = l.words.iter().map(|w| (w.letter as char, w.value)).collect();
        assert_eq!(w, vec![('N', 10.0), ('G', 1.0), ('X', 10.5), ('Y', -0.5), ('F', 1200.0)]);
        assert_eq!(l.comments.len(), 2);
        assert!(l.issues.is_empty());
    }

    #[test]
    fn checksum_block_delete_percent() {
        let l = lex("/G0 X1*57");
        assert_eq!(l.words.len(), 2);
        assert!(l.issues.is_empty());
        assert!(lex("%").words.is_empty());
        assert!(lex("%").issues.is_empty());
    }

    #[test]
    fn issues_do_not_panic() {
        let l = lex("hello world");
        assert!(!l.issues.is_empty());
        let l = lex("G1 X (unclosed");
        assert!(l.issues.contains(&Issue::UnclosedComment));
        assert!(l.issues.contains(&Issue::BadNumber { letter: 'X' }));
        let l = lex("G1 X1é ü 5.");
        assert!(l.issues.iter().any(|i| matches!(i, Issue::Stray { ch: 'é' })));
        let l = lex(&format!("X{}", "9".repeat(400)));
        assert!(l.words.is_empty());
        assert_eq!(lex("G1 X5.").words[1].value, 5.0);
    }

    #[test]
    fn code10() {
        let l = lex("G90.1 G1 M30");
        assert_eq!(l.words[0].code10(), Some(901));
        assert_eq!(l.words[1].code10(), Some(10));
        assert_eq!(l.words[2].code10(), Some(300));
    }
}
