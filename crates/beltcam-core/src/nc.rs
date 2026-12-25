//! G-code writer used by every beltcam generator.
//!
//! It guarantees the output never contains NaN/inf numbers, an `F` word that is zero or
//! negative, or a laser power outside 0..=255. Any such value is recorded and returned as an
//! error from [`Writer::finish`] instead of being written. (GORDIX Studio could emit `FNaN` and
//! `XNaN`; this makes that impossible.)
//!
//! Numbers are written with a fixed number of decimals (3 by default, as GORDIX Studio does) and
//! `-0.000` is written as `0.000`.

use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommentStyle {
    /// `; text`
    Semicolon,
    /// `(text)`
    Paren,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WriterOptions {
    pub decimals: usize,
    pub comment_style: CommentStyle,
    /// Write `F` only when it changes (modal), as GORDIX Studio's Cut Converter does.
    pub modal_feed: bool,
}

impl Default for WriterOptions {
    fn default() -> Self {
        Self { decimals: 3, comment_style: CommentStyle::Semicolon, modal_feed: true }
    }
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum NcError {
    #[error("line {line}: {word} value is not a finite number")]
    NonFinite { line: usize, word: char },
    #[error("line {line}: feed rate {value} must be greater than zero")]
    BadFeed { line: usize, value: f64 },
    #[error("line {line}: laser power S{value} is outside 0..=255")]
    BadPower { line: usize, value: f64 },
}

/// Current tool position as far as the writer knows (None until an axis is first set).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub z: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Writer {
    opts: WriterOptions,
    out: String,
    lines: usize,
    pos: Position,
    feed: Option<f64>,
    error: Option<NcError>,
}

impl Default for Writer {
    fn default() -> Self {
        Self::new(WriterOptions::default())
    }
}

impl Writer {
    pub fn new(opts: WriterOptions) -> Self {
        Self { opts, out: String::new(), lines: 0, pos: Position::default(), feed: None, error: None }
    }

    pub fn options(&self) -> &WriterOptions {
        &self.opts
    }
    pub fn position(&self) -> Position {
        self.pos
    }
    pub fn current_feed(&self) -> Option<f64> {
        self.feed
    }
    pub fn line_count(&self) -> usize {
        self.lines
    }

    /// Formats a number with the configured decimals; `-0` becomes `0`.
    pub fn num(&self, v: f64) -> String {
        fmt_num(v, self.opts.decimals)
    }

    /// A full-line comment. Parentheses inside a `(...)` comment are replaced with brackets.
    pub fn comment(&mut self, text: &str) -> &mut Self {
        let line = match self.opts.comment_style {
            CommentStyle::Semicolon => format!("; {text}"),
            CommentStyle::Paren => format!("({})", text.replace('(', "[").replace(')', "]")),
        };
        self.push(&line)
    }

    /// A raw line such as `G21`, `G90` or `M05`. The caller is responsible for its content.
    pub fn raw(&mut self, line: &str) -> &mut Self {
        self.push(line)
    }

    pub fn blank(&mut self) -> &mut Self {
        self.push("")
    }

    /// `G0` to the given axes. Axes that are `None` are not written.
    pub fn rapid(&mut self, x: Option<f64>, y: Option<f64>, z: Option<f64>) -> &mut Self {
        self.motion("G0", x, y, z, None, None)
    }

    pub fn rapid_xy(&mut self, x: f64, y: f64) -> &mut Self {
        self.rapid(Some(x), Some(y), None)
    }

    pub fn rapid_z(&mut self, z: f64) -> &mut Self {
        self.rapid(None, None, Some(z))
    }

    /// `G1` to the given axes at feed `f` (mm/min). With modal feed on, `F` is written only
    /// when it differs from the current feed.
    pub fn linear(&mut self, x: Option<f64>, y: Option<f64>, z: Option<f64>, f: Option<f64>) -> &mut Self {
        self.motion("G1", x, y, z, f, None)
    }

    pub fn linear_xy(&mut self, x: f64, y: f64, f: Option<f64>) -> &mut Self {
        self.linear(Some(x), Some(y), None, f)
    }

    pub fn linear_z(&mut self, z: f64, f: Option<f64>) -> &mut Self {
        self.linear(None, None, Some(z), f)
    }

    /// `G1` with a per-move laser power `S` (used for grayscale engraving).
    pub fn linear_power(&mut self, x: f64, y: f64, f: Option<f64>, s: f64) -> &mut Self {
        self.motion("G1", Some(x), Some(y), None, f, Some(s))
    }

    /// `M03 S<power>`; power 0..=255.
    pub fn laser_on(&mut self, power: f64) -> &mut Self {
        if !self.check_power(power) {
            return self;
        }
        let line = format!("M03 S{}", fmt_power(power));
        self.push(&line)
    }

    /// `M05`.
    pub fn laser_off(&mut self) -> &mut Self {
        self.push("M05")
    }

    /// Sets the modal feed without moving (`G1 F...`), as Draw Converter's header does.
    pub fn set_feed(&mut self, f: f64) -> &mut Self {
        if !self.check_feed(f) {
            return self;
        }
        self.feed = Some(f);
        let line = format!("G1 F{}", fmt_feed(f));
        self.push(&line)
    }

    /// The finished program, or the first invalid value that was rejected.
    pub fn finish(self) -> Result<String, NcError> {
        match self.error {
            Some(e) => Err(e),
            None => Ok(self.out),
        }
    }

    fn motion(
        &mut self,
        code: &str,
        x: Option<f64>,
        y: Option<f64>,
        z: Option<f64>,
        f: Option<f64>,
        s: Option<f64>,
    ) -> &mut Self {
        let line_no = self.lines + 1;
        for (word, v) in [('X', x), ('Y', y), ('Z', z)] {
            if let Some(v) = v
                && !v.is_finite()
            {
                self.fail(NcError::NonFinite { line: line_no, word });
                return self;
            }
        }
        if let Some(f) = f
            && !self.check_feed(f)
        {
            return self;
        }
        if let Some(s) = s
            && !self.check_power(s)
        {
            return self;
        }
        let mut line = String::from(code);
        let d = self.opts.decimals;
        if let Some(v) = x {
            let _ = write!(line, " X{}", fmt_num(v, d));
            self.pos.x = Some(v);
        }
        if let Some(v) = y {
            let _ = write!(line, " Y{}", fmt_num(v, d));
            self.pos.y = Some(v);
        }
        if let Some(v) = z {
            let _ = write!(line, " Z{}", fmt_num(v, d));
            self.pos.z = Some(v);
        }
        if let Some(f) = f
            && (!self.opts.modal_feed || self.feed != Some(f))
        {
            let _ = write!(line, " F{}", fmt_feed(f));
            self.feed = Some(f);
        }
        if let Some(s) = s {
            let _ = write!(line, " S{}", fmt_power(s));
        }
        self.push(&line)
    }

    fn check_feed(&mut self, f: f64) -> bool {
        let line = self.lines + 1;
        if !f.is_finite() {
            self.fail(NcError::NonFinite { line, word: 'F' });
            false
        } else if f <= 0.0 {
            self.fail(NcError::BadFeed { line, value: f });
            false
        } else {
            true
        }
    }

    fn check_power(&mut self, s: f64) -> bool {
        let line = self.lines + 1;
        if !s.is_finite() {
            self.fail(NcError::NonFinite { line, word: 'S' });
            false
        } else if !(0.0..=255.0).contains(&s) {
            self.fail(NcError::BadPower { line, value: s });
            false
        } else {
            true
        }
    }

    fn fail(&mut self, e: NcError) {
        if self.error.is_none() {
            self.error = Some(e);
        }
    }

    fn push(&mut self, line: &str) -> &mut Self {
        self.out.push_str(line);
        self.out.push('\n');
        self.lines += 1;
        self
    }
}

/// Fixed-decimal number with `-0` normalised to `0`.
pub fn fmt_num(v: f64, decimals: usize) -> String {
    let s = format!("{v:.decimals$}");
    if s.starts_with('-') && s[1..].chars().all(|c| c == '0' || c == '.') { s[1..].to_string() } else { s }
}

/// Feeds are written without decimals when whole (`F1000`), else with up to 1 decimal.
pub fn fmt_feed(f: f64) -> String {
    if (f - f.round()).abs() < 1e-9 { format!("{}", f.round() as i64) } else { format!("{f:.1}") }
}

/// Laser power is written as an integer 0..=255.
pub fn fmt_power(s: f64) -> String {
    format!("{}", s.round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_formats() {
        let mut w = Writer::default();
        w.comment("test").raw("G21").raw("G90").rapid(Some(0.0), Some(0.0), None);
        w.linear(Some(1.0), Some(-0.0001), None, Some(1000.0));
        w.linear(Some(2.0), Some(2.0), None, Some(1000.0));
        w.linear_z(-1.0, Some(300.0));
        w.laser_on(255.0).laser_off();
        let out = w.finish().unwrap();
        assert_eq!(
            out,
            "; test\nG21\nG90\nG0 X0.000 Y0.000\nG1 X1.000 Y0.000 F1000\nG1 X2.000 Y2.000\nG1 Z-1.000 F300\nM03 S255\nM05\n"
        );
    }

    #[test]
    fn rejects_nan_and_bad_feed() {
        let mut w = Writer::default();
        w.linear(Some(f64::NAN), Some(0.0), None, Some(100.0));
        assert!(matches!(w.finish(), Err(NcError::NonFinite { word: 'X', line: 1 })));

        let mut w = Writer::default();
        w.linear_xy(1.0, 1.0, Some(f64::NAN));
        assert!(matches!(w.finish(), Err(NcError::NonFinite { word: 'F', .. })));

        let mut w = Writer::default();
        w.linear_xy(1.0, 1.0, Some(0.0));
        assert!(matches!(w.finish(), Err(NcError::BadFeed { .. })));

        let mut w = Writer::default();
        w.laser_on(300.0);
        assert!(matches!(w.finish(), Err(NcError::BadPower { .. })));
    }

    #[test]
    fn paren_comments_are_escaped() {
        let mut w = Writer::new(WriterOptions { comment_style: CommentStyle::Paren, ..Default::default() });
        w.comment("Tool: pen (0.5)");
        assert_eq!(w.finish().unwrap(), "(Tool: pen [0.5])\n");
    }

    #[test]
    fn negative_zero() {
        assert_eq!(fmt_num(-0.0004, 3), "0.000");
        assert_eq!(fmt_num(-0.0005, 3), "-0.001");
        assert_eq!(fmt_feed(1200.0), "1200");
        assert_eq!(fmt_feed(1200.25), "1200.2");
    }
}
