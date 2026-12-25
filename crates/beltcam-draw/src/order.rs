//! Path order for the G-code.
//!
//! - [`gordix_order`] reproduces `generateGcode` (draw.html:2452-2502): greedy nearest neighbour
//!   from X0 Y0 on coordinates rounded to 0.001 mm. Closed paths are entered at their first
//!   point; open paths at whichever end is nearer. Ties go to the earlier path, and to its start.
//! - [`optimized_order`] is the vpype-style option: open paths whose ends touch are merged, then
//!   greedy nearest neighbour where open paths may be reversed and closed paths may start at any
//!   vertex.
//!
//! Both use a uniform grid so large hatch jobs stay fast; the grid search returns exactly the
//! candidate a full scan would.

use beltcam_core::{Bounds, Point};

use crate::util::js_fixed3;

/// One path to draw, in G-code coordinates (mm).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    pub points: Vec<Point>,
    /// Laser power per segment (`powers[i]` for `points[i]`→`points[i+1]`), for hatch lines.
    pub powers: Option<Vec<u8>>,
    pub closed: bool,
}

impl Item {
    fn start(&self) -> Point {
        self.points[0]
    }
    fn end(&self) -> Point {
        if self.closed { self.points[0] } else { self.points[self.points.len() - 1] }
    }
    fn reverse(&mut self) {
        self.points.reverse();
        if let Some(p) = &mut self.powers {
            p.reverse();
        }
    }
    fn rotate_to(&mut self, vertex: usize) {
        if self.closed && vertex > 0 && vertex < self.points.len() {
            self.points.rotate_left(vertex);
        }
    }
}

/// A point a path can be entered at.
#[derive(Clone, Copy)]
struct Cand {
    p: Point,
    item: u32,
    /// 0 = start, 1 = end (reverse) for open paths; the vertex index for closed paths.
    tag: u32,
}

struct Grid {
    min: Point,
    cell: f64,
    nx: usize,
    ny: usize,
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn new(cands: &[Cand]) -> Grid {
        let b = Bounds::from_points(cands.iter().map(|c| &c.p));
        let (w, h) = (b.width().max(1e-6), b.height().max(1e-6));
        let n = cands.len().max(1) as f64;
        let cell = ((w * h / n).sqrt() * 1.5).max(w.max(h) / 2048.0).max(1e-6);
        // `cell >= max(w, h) / 2048`, so at most 2049 cells per side and every candidate lies
        // inside its cell (the search's distance bound relies on that).
        let nx = (w / cell).floor() as usize + 1;
        let ny = (h / cell).floor() as usize + 1;
        let mut g = Grid {
            min: if b.is_empty() { Point::ZERO } else { b.min },
            cell,
            nx,
            ny,
            cells: vec![Vec::new(); nx * ny],
        };
        for (i, c) in cands.iter().enumerate() {
            let (cx, cy) = g.cell_of(c.p);
            g.cells[cy * nx + cx].push(i as u32);
        }
        g
    }
    fn cell_of(&self, p: Point) -> (usize, usize) {
        let fx = ((p.x - self.min.x) / self.cell).floor();
        let fy = ((p.y - self.min.y) / self.cell).floor();
        let cx = if fx.is_finite() { fx.clamp(0.0, (self.nx - 1) as f64) as usize } else { 0 };
        let cy = if fy.is_finite() { fy.clamp(0.0, (self.ny - 1) as f64) as usize } else { 0 };
        (cx, cy)
    }

    /// The live candidate with the smallest `(distance², item, tag)`, the same choice as a full scan.
    fn nearest(&mut self, q: Point, cands: &[Cand], alive: &[bool]) -> Option<usize> {
        let (qx, qy) = self.cell_of(q);
        let max_r = qx.max(self.nx - 1 - qx).max(qy).max(self.ny - 1 - qy);
        let mut best: Option<(f64, u32, u32, usize)> = None;
        for r in 0..=max_r {
            let (x0, x1) = (qx as isize - r as isize, qx + r);
            let (y0, y1) = (qy as isize - r as isize, qy + r);
            let (cx_lo, cx_hi) = (x0.max(0) as usize, x1.min(self.nx - 1));
            for cy in y0.max(0) as usize..=y1.min(self.ny - 1) {
                let edge_row = cy as isize == y0 || cy == y1;
                let mut scan = |cx: usize| {
                    let list = &mut self.cells[cy * self.nx + cx];
                    list.retain(|&c| alive[cands[c as usize].item as usize]);
                    for &c in list.iter() {
                        let cand = &cands[c as usize];
                        let (dx, dy) = (cand.p.x - q.x, cand.p.y - q.y);
                        let d = dx * dx + dy * dy;
                        if best.is_none_or(|b| (d, cand.item, cand.tag) < (b.0, b.1, b.2)) {
                            best = Some((d, cand.item, cand.tag, c as usize));
                        }
                    }
                };
                if edge_row {
                    (cx_lo..=cx_hi).for_each(&mut scan);
                } else {
                    // Interior cells of this row were scanned in earlier rings.
                    if x0 >= 0 {
                        scan(x0 as usize);
                    }
                    if x1 < self.nx && x1 as isize != x0 {
                        scan(x1);
                    }
                }
            }
            if let Some(b) = best {
                // Everything not yet scanned lies outside the square of rings 0..=r.
                let sq_x0 = self.min.x + x0 as f64 * self.cell;
                let sq_x1 = self.min.x + (x1 + 1) as f64 * self.cell;
                let sq_y0 = self.min.y + y0 as f64 * self.cell;
                let sq_y1 = self.min.y + (y1 + 1) as f64 * self.cell;
                let inside = q.x >= sq_x0 && q.x <= sq_x1 && q.y >= sq_y0 && q.y <= sq_y1;
                if inside {
                    let bound = (q.x - sq_x0).min(sq_x1 - q.x).min(q.y - sq_y0).min(sq_y1 - q.y);
                    if b.0 < bound * bound {
                        return Some(b.3);
                    }
                }
            }
        }
        best.map(|b| b.3)
    }
}

/// Greedy nearest neighbour over `items` from `from`.
/// `page_position`: after a closed path, continue from its last listed vertex rather than from
/// the start the closing move returns to, as draw.html:2498-2499 does.
fn greedy(
    items: Vec<Item>,
    from: Point,
    rotate_closed: bool,
    page_position: bool,
    key: impl Fn(Point) -> Point,
) -> Vec<Item> {
    let mut cands = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let i = i as u32;
        if it.closed && rotate_closed {
            for (v, p) in it.points.iter().enumerate() {
                cands.push(Cand { p: key(*p), item: i, tag: v as u32 });
            }
        } else {
            cands.push(Cand { p: key(it.start()), item: i, tag: 0 });
            if !it.closed {
                cands.push(Cand { p: key(it.end()), item: i, tag: 1 });
            }
        }
    }
    let mut grid = Grid::new(&cands);
    let mut alive = vec![true; items.len()];
    let mut slots: Vec<Option<Item>> = items.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(slots.len());
    let mut pos = from;
    while let Some(c) = grid.nearest(pos, &cands, &alive) {
        let cand = cands[c];
        let idx = cand.item as usize;
        alive[idx] = false;
        let Some(mut it) = slots[idx].take() else { break };
        if it.closed {
            if rotate_closed {
                it.rotate_to(cand.tag as usize);
            }
        } else if cand.tag == 1 {
            it.reverse();
        }
        pos = key(if page_position { it.points[it.points.len() - 1] } else { it.end() });
        out.push(it);
    }
    out
}

/// GORDIX Studio's order (draw.html:2452-2502).
pub(crate) fn gordix_order(items: Vec<Item>) -> Vec<Item> {
    greedy(items, Point::ZERO, false, true, |p| Point::new(js_fixed3(p.x), js_fixed3(p.y)))
}

/// vpype-style order: merge touching open paths (within `merge_tol` mm), then nearest neighbour
/// with reversal of open paths and a free start point on closed ones. Returns the paths and how
/// many merges were made.
pub(crate) fn optimized_order(items: Vec<Item>, merge_tol: f64) -> (Vec<Item>, usize) {
    let (items, merges) = merge_open(items, merge_tol);
    (greedy(items, Point::ZERO, true, false, |p| p), merges)
}

/// Total pen-up travel from X0 Y0 through `items` and back to X0 Y0.
pub(crate) fn travel(items: &[Item]) -> f64 {
    let mut pos = Point::ZERO;
    let mut total = 0.0;
    for it in items {
        total += pos.distance(it.start());
        pos = it.end();
    }
    total + pos.distance(Point::ZERO)
}

/// Joins open contour paths (not hatch lines) whose ends are within `tol` of each other,
/// reversing a path when needed, like vpype's `linemerge`. A merged path whose two ends meet
/// becomes closed.
fn merge_open(items: Vec<Item>, tol: f64) -> (Vec<Item>, usize) {
    if tol.is_nan() || tol <= 0.0 {
        return (items, 0);
    }
    let mergeable = |it: &Item| !it.closed && it.powers.is_none() && it.points.len() >= 2;
    let mut slots: Vec<Option<Item>> = items.into_iter().map(Some).collect();
    // Endpoint hash grid with cells of `tol`; stale entries are skipped on lookup.
    let cell_key = |p: Point| ((p.x / tol).floor() as i64, (p.y / tol).floor() as i64);
    let mut grid: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
    for (i, it) in slots.iter().enumerate() {
        if let Some(it) = it
            && mergeable(it)
        {
            for p in [it.start(), it.end()] {
                grid.entry(cell_key(p)).or_default().push(i);
            }
        }
    }
    let mut merges = 0;
    for i in 0..slots.len() {
        let Some(mut cur) = slots[i].take() else { continue };
        if !mergeable(&cur) {
            slots[i] = Some(cur);
            continue;
        }
        // Grow at the end, then at the start (by working on the reversed path).
        let mut merged = false;
        for _side in 0..2 {
            loop {
                let end = cur.end();
                let (kx, ky) = cell_key(end);
                let mut best: Option<(f64, usize, bool)> = None;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        for &j in grid.get(&(kx + dx, ky + dy)).into_iter().flatten() {
                            let Some(other) = slots[j].as_ref() else { continue };
                            if !mergeable(other) {
                                continue;
                            }
                            for (p, rev) in [(other.start(), false), (other.end(), true)] {
                                let d = p.distance(end);
                                if d <= tol && best.is_none_or(|b| (d, j) < (b.0, b.1)) {
                                    best = Some((d, j, rev));
                                }
                            }
                        }
                    }
                }
                let Some((d, j, rev)) = best else { break };
                let Some(mut other) = slots[j].take() else { break };
                if rev {
                    other.reverse();
                }
                let skip = usize::from(d < 1e-9);
                cur.points.extend_from_slice(&other.points[skip..]);
                merges += 1;
                merged = true;
            }
            // Two reversals: the second side grows the original start, then the direction is restored.
            cur.reverse();
        }
        let (s, e) = (cur.start(), cur.end());
        if merged && cur.points.len() >= 3 && s.distance(e) <= tol {
            if s.distance(e) < 1e-9 {
                cur.points.pop();
            }
            cur.closed = true;
        }
        let (s, e) = (cur.start(), cur.end());
        if !cur.closed {
            grid.entry(cell_key(s)).or_default().push(i);
            grid.entry(cell_key(e)).or_default().push(i);
        }
        slots[i] = Some(cur);
    }
    (slots.into_iter().flatten().collect(), merges)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(pts: &[(f64, f64)]) -> Item {
        Item { points: pts.iter().map(|&(x, y)| Point::new(x, y)).collect(), powers: None, closed: false }
    }

    fn brute(items: &[Item]) -> Vec<(usize, bool)> {
        // A literal port of the draw.html loop, for comparison.
        let mut left: Vec<(usize, &Item)> = items.iter().enumerate().collect();
        let (mut cx, mut cy) = (0.0, 0.0);
        let mut out = Vec::new();
        while !left.is_empty() {
            let (mut best, mut min, mut rev) = (0, f64::INFINITY, false);
            for (k, (_, it)) in left.iter().enumerate() {
                let s = it.start();
                let d = (js_fixed3(s.x) - cx).powi(2) + (js_fixed3(s.y) - cy).powi(2);
                if d < min {
                    (min, best, rev) = (d, k, false);
                }
                if !it.closed {
                    let e = it.end();
                    let d = (js_fixed3(e.x) - cx).powi(2) + (js_fixed3(e.y) - cy).powi(2);
                    if d < min {
                        (min, best, rev) = (d, k, true);
                    }
                }
            }
            let (i, it) = left.remove(best);
            let last = if rev { it.start() } else { it.points[it.points.len() - 1] };
            cx = js_fixed3(last.x);
            cy = js_fixed3(last.y);
            out.push((i, rev));
        }
        out
    }

    #[test]
    fn grid_matches_full_scan_including_ties() {
        let mut items = Vec::new();
        // A lattice of short lines gives many exact ties.
        for y in -5..5 {
            for x in -5..5 {
                let (x, y) = (x as f64 * 3.0, y as f64 * 2.0);
                items.push(open(&[(x, y), (x + 1.0, y)]));
            }
        }
        items.push(Item {
            points: vec![Point::new(40., 40.), Point::new(41., 40.), Point::new(41., 41.)],
            powers: None,
            closed: true,
        });
        let expect = brute(&items);
        let tagged: Vec<Item> = items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let mut it = it.clone();
                it.powers = Some(vec![i as u8; it.points.len()]); // carries the index through
                it
            })
            .collect();
        let got = gordix_order(tagged);
        let got: Vec<(usize, bool)> = got
            .iter()
            .map(|it| {
                let i = it.powers.as_ref().unwrap()[0] as usize;
                (i, !it.closed && it.points[0] != items[i].points[0])
            })
            .collect();
        assert_eq!(got, expect);
    }

    #[test]
    fn optimisation_merges_and_rotates() {
        let items = vec![
            open(&[(10.0, 0.0), (20.0, 0.0)]),
            open(&[(0.0, 0.0), (10.0, 0.0)]),
            open(&[(20.0, 0.0), (20.0, 10.0)]),
            Item {
                points: vec![Point::new(50., 50.), Point::new(60., 50.), Point::new(60., 60.), Point::new(50., 60.)],
                powers: None,
                closed: true,
            },
        ];
        let before = travel(&gordix_order(items.clone()));
        let (out, merges) = optimized_order(items, 0.05);
        assert_eq!(merges, 2);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].points.len(), 4);
        // The square is entered at its corner nearest the end of the merged line (20,10).
        assert_eq!(out[1].points[0], Point::new(50., 50.));
        assert!(travel(&out) <= before);
    }

    #[test]
    fn empty() {
        assert!(gordix_order(Vec::new()).is_empty());
        assert_eq!(optimized_order(Vec::new(), 0.05).0.len(), 0);
    }
}
