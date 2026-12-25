//! Writing the adjusted program (`generateGcode` and `compileSegmentsToGcode`,
//! `Gcodetrans.html:1759-1911, 2190-2357`).
//!
//! The source file is walked line by line. Each run of cutting moves (a contour) is replaced by
//! its regenerated moves where it starts; other motion lines are regenerated in place; every
//! other line is kept, minus words whose effect is now built into the moves (G20/G21, G90/G91,
//! G90.1/G91.1, G92 and lone G0-G3/F modal words). One `G21`/`G90` header goes before the first
//! command, and repeated identical lines are written once.

use beltcam_core::nc::NcError;
use beltcam_core::{Diagnostic, Diagnostics, Point};

use super::{ASeg, AdjustError, Kind, Settings};
use crate::fmt::format_num;
use crate::lex::{self, Lexed, Word};
use crate::parse::Segment;

#[derive(Default)]
struct State {
    last: Option<Point>,
    last_z: Option<f64>,
    active_f: Option<f64>,
}

struct Emitter<'a> {
    lines: &'a [&'a str],
    has_seg: Vec<bool>,
    extras_done: Vec<bool>,
    out: Vec<String>,
    header_done: bool,
    st: State,
    cfg: &'a Settings,
    lexed: Lexed,
    bad_feed_reported: bool,
    diags: &'a mut Diagnostics,
}

/// G codes (times ten) whose effect is folded into the regenerated moves.
fn folded_g(c: i64) -> bool {
    matches!(c, 200 | 210 | 900 | 910 | 901 | 911 | 920 | 921)
}

fn is_g(w: &Word, f: impl Fn(i64) -> bool) -> bool {
    w.letter == b'G' && w.code10().is_some_and(f)
}

fn comment_text(line: &str, lexed: &Lexed) -> String {
    lexed.comments.iter().filter_map(|&(a, b)| line.get(a..b)).map(str::trim).collect::<Vec<_>>().join(" ")
}

pub(crate) fn write_program(
    lines: &[&str],
    orig: &[Segment],
    ranges: &[(usize, usize)],
    segs: Vec<ASeg>,
    cfg: &Settings,
    relayered: bool,
    diags: &mut Diagnostics,
) -> Result<Vec<String>, AdjustError> {
    let n = lines.len();
    let mut has_seg = vec![false; n];
    for s in orig {
        if let Some(x) = s.line.checked_sub(1).and_then(|l| has_seg.get_mut(l)) {
            *x = true;
        }
    }
    let none = usize::MAX;
    let mut owner = vec![none; n];
    for (ci, r) in ranges.iter().enumerate() {
        for o in owner.iter_mut().take(r.1.saturating_add(1)).skip(r.0) {
            if *o == none {
                *o = ci;
            }
        }
    }
    let mut contour_segs: Vec<Vec<ASeg>> = vec![Vec::new(); ranges.len()];
    let mut other: Vec<ASeg> = Vec::new();
    for s in segs {
        match owner.get(s.line) {
            Some(&c) if c != none => {
                if let Some(v) = contour_segs.get_mut(c) {
                    v.push(s);
                }
            }
            _ => other.push(s),
        }
    }
    other.sort_by_key(|s| s.line);

    let mut em = Emitter {
        lines,
        has_seg,
        extras_done: vec![false; n],
        out: Vec::with_capacity(n + 4),
        header_done: false,
        st: State::default(),
        cfg,
        lexed: Lexed::default(),
        bad_feed_reported: false,
        diags,
    };
    let mut k = 0;
    for i in 0..n {
        if let Some(&c) = owner.get(i)
            && c != none
        {
            if let (Some(r), Some(cs)) = (ranges.get(c), contour_segs.get(c))
                && i == r.0
            {
                em.header();
                let mut cursor = r.0;
                em.compile(cs, Some(&mut cursor), relayered)?;
                em.flush_extras(&mut cursor, r.1.saturating_add(1).min(n), relayered);
            }
            continue;
        }
        let start = k;
        while k < other.len() && other[k].line <= i {
            k += 1;
        }
        if k > start {
            em.header();
            let chunk: Vec<ASeg> = other[start..k].to_vec();
            em.compile(&chunk, None, false)?;
            continue;
        }
        em.passthrough(i, false);
    }
    Ok(em.finish())
}

impl Emitter<'_> {
    fn header(&mut self) {
        if !self.header_done {
            self.out.push("G21".into());
            self.out.push("G90".into());
            self.header_done = true;
        }
    }

    /// Writes a line that has no moves, without the words the moves now carry.
    fn passthrough(&mut self, i: usize, drop_comments: bool) {
        let Some(&raw) = self.lines.get(i) else { return };
        let t = raw.trim();
        if t.is_empty() {
            self.out.push(String::new());
            return;
        }
        lex::lex_into(raw, &mut self.lexed);
        if self.lexed.words.is_empty() {
            if !self.lexed.comments.is_empty() && self.lexed.issues.is_empty() {
                if !drop_comments {
                    self.out.push(t.to_string());
                }
                return;
            }
            // Not G-code; kept as the original page does (a warning was given when reading).
            self.header();
            self.out.push(t.to_string());
            return;
        }
        self.header();
        let g92 = self.lexed.words.iter().any(|w| is_g(w, |c| c == 920 || c == 921));
        let kept: Vec<Word> = self
            .lexed
            .words
            .iter()
            .filter(|w| {
                !(is_g(w, folded_g)
                    || is_g(w, |c| matches!(c, 0 | 10 | 20 | 30))
                    || w.letter == b'F'
                    || (g92 && matches!(w.letter, b'X' | b'Y' | b'Z')))
            })
            .copied()
            .collect();
        let comment = comment_text(raw, &self.lexed);
        let only_numbering = kept.iter().all(|w| w.letter == b'N');
        if only_numbering {
            if !comment.is_empty() && !drop_comments {
                self.out.push(comment);
            }
            return;
        }
        if kept.len() == self.lexed.words.len() {
            self.out.push(t.to_string());
            return;
        }
        let mut s = kept.iter().filter_map(|w| raw.get(w.start..w.end)).collect::<Vec<_>>().join(" ");
        if !comment.is_empty() {
            s.push(' ');
            s.push_str(&comment);
        }
        self.out.push(s);
    }

    /// Writes the non-motion lines of a contour that come before `upto`.
    fn flush_extras(&mut self, cursor: &mut usize, upto: usize, drop_comments: bool) {
        while *cursor < upto {
            let j = *cursor;
            if !self.has_seg.get(j).copied().unwrap_or(true) {
                self.passthrough(j, drop_comments);
            }
            *cursor += 1;
        }
    }

    fn z_of(&self, seg: &ASeg) -> f64 {
        match self.cfg.retract {
            Some(h) if seg.to.z > 0.0001 => h,
            _ => seg.to.z,
        }
    }

    fn z_changed(&self, seg: &ASeg, fz: f64) -> bool {
        match self.st.last_z {
            None => seg.has_z || fz.abs() > 1e-4,
            Some(lz) => (fz - lz).abs() > 1e-4,
        }
    }

    fn compile(
        &mut self,
        segs: &[ASeg],
        mut cursor: Option<&mut usize>,
        drop_comments: bool,
    ) -> Result<(), AdjustError> {
        let res = self.cfg.resolution;
        let mut pending: Option<ASeg> = None;
        for (idx, seg) in segs.iter().enumerate() {
            let fz = self.z_of(seg);
            let to = if seg.home { Point::ZERO } else { seg.to.xy() };
            let dxy = self.st.last.map_or(f64::INFINITY, |p| p.distance(to));
            let z_changed = self.z_changed(seg, fz);
            let is_last = idx + 1 == segs.len();
            if self.st.last.is_some() && seg.kind == Kind::G1 && !seg.is_tab && dxy < res && !z_changed && !is_last {
                pending = Some(*seg);
                continue;
            }
            // Fixed: a dropped move is still written when the next move does not simply
            // continue in XY (an arc's I/J and a plunge need the exact start point).
            if let Some(p) = pending.take()
                && !(seg.kind == Kind::G1 && !z_changed)
            {
                self.emit(&p, cursor.as_deref_mut(), drop_comments)?;
            }
            self.emit(seg, cursor.as_deref_mut(), drop_comments)?;
        }
        Ok(())
    }

    fn emit(&mut self, seg: &ASeg, cursor: Option<&mut usize>, drop_comments: bool) -> Result<(), AdjustError> {
        if let Some(c) = cursor {
            self.flush_extras(c, seg.line, drop_comments);
        }
        let fz = self.z_of(seg);
        let to = if seg.home { Point::ZERO } else { seg.to.xy() };
        let from = if seg.home { Point::ZERO } else { seg.from.xy() };
        let z_changed = self.z_changed(seg, fz);
        let line_no = self.out.len() + 1;
        for (word, v) in [('X', to.x), ('Y', to.y), ('Z', fz)] {
            if !v.is_finite() {
                return Err(NcError::NonFinite { line: line_no, word }.into());
            }
        }
        let phys_xy_changed = self.st.last.is_none() || to.distance(from) > 1e-4;
        let z_only = !phys_xy_changed && z_changed;

        let mut s = String::from(seg.kind.code());
        if !z_only {
            s += &format!(" X{} Y{}", format_num(to.x, 4), format_num(to.y, 4));
        }
        if z_changed {
            s += &format!(" Z{}", format_num(fz, 4));
        }
        if seg.kind.is_arc() {
            if let Some(r) = seg.r_word {
                s += &format!(" R{}", format_num(r, 4));
            } else if let Some(c) = seg.center {
                let (i, j) = (c.x - from.x, c.y - from.y);
                if !(i.is_finite() && j.is_finite()) {
                    return Err(NcError::NonFinite { line: line_no, word: 'I' }.into());
                }
                s += &format!(" I{} J{}", format_num(i, 4), format_num(j, 4));
            }
        }
        if seg.kind != Kind::G0 {
            let mut f = seg.f;
            if let Some((fxy, fz_feed)) = self.cfg.feed {
                f = if z_only { fz_feed } else { fxy };
            }
            if f != 0.0 && self.st.active_f.is_none_or(|a| (f - a).abs() > 0.01) {
                if f.is_finite() && f > 0.0 {
                    s += &format!(" F{}", format_num(f, 2));
                    self.st.active_f = Some(f);
                } else if !self.bad_feed_reported {
                    self.bad_feed_reported = true;
                    self.diags.push(
                        Diagnostic::warning(
                            "gcode.adjust.bad_feed",
                            format!(
                                "Line {}: feed F{} is not a valid feed and was not written",
                                seg.line + 1,
                                format_num(f, 2)
                            ),
                        )
                        .line(seg.line + 1),
                    );
                }
            }
        } else if phys_xy_changed && !z_changed && self.st.active_f.is_none_or(|a| (2000.0 - a).abs() > 0.01) {
            // G0 in XY carries F2000, as GORDIX Studio writes it.
            s += " F2000";
            self.st.active_f = Some(2000.0);
        }
        if seg.piece0
            && let Some(p) = seg.s_word
        {
            s += &format!(" S{}", format_num(p, 4));
        }
        if seg.piece0 && !self.extras_done.get(seg.line).copied().unwrap_or(true) {
            if let Some(x) = self.extras_done.get_mut(seg.line) {
                *x = true;
            }
            if let Some(&raw) = self.lines.get(seg.line) {
                lex::lex_into(raw, &mut self.lexed);
                let extra: Vec<&str> = self
                    .lexed
                    .words
                    .iter()
                    .filter(|w| {
                        !(w.letter == b'G' && w.code10().is_some_and(|c| folded_g(c) || matches!(c, 0 | 10 | 20 | 30)))
                            && !matches!(w.letter, b'X' | b'Y' | b'Z' | b'I' | b'J' | b'K' | b'R' | b'F' | b'N' | b'S')
                    })
                    .filter_map(|w| raw.get(w.start..w.end))
                    .collect();
                if !extra.is_empty() {
                    self.out.push(extra.join(" "));
                }
                let comment = comment_text(raw, &self.lexed);
                if !comment.is_empty() && !drop_comments {
                    s.push(' ');
                    s += &comment;
                }
            }
        }
        self.out.push(s);
        self.st.last = Some(to);
        self.st.last_z = Some(fz);
        Ok(())
    }

    fn finish(mut self) -> Vec<String> {
        if !self.header_done {
            self.header();
        }
        let mut clean: Vec<String> = Vec::with_capacity(self.out.len());
        let mut norm_last: Option<String> = None;
        for l in self.out {
            let t = l.trim();
            if t.is_empty() {
                if !clean.is_empty() && norm_last.as_deref() == Some("") {
                    continue;
                }
                clean.push(String::new());
                norm_last = Some(String::new());
                continue;
            }
            let norm = t.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_uppercase();
            if norm_last.as_deref() == Some(norm.as_str()) {
                continue;
            }
            clean.push(l);
            norm_last = Some(norm);
        }
        while clean.last().is_some_and(|l| l.is_empty()) {
            clean.pop();
        }
        clean
    }
}
