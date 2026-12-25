//! Port of GORDIX Studio's "VC 2.0" medial-axis engine (`vc2MedialAxisStrokes`,
//! `vc.html:2585-3322`).
//!
//! The outline (outer loop plus holes) is sampled every `h` mm, the samples are triangulated
//! (Delaunay, here with `spade` instead of the page's own Bowyer-Watson), and the circumcentres
//! of triangles inside the shape are the Voronoi vertices, i.e. points of the medial axis. Voronoi
//! edges between them whose "opening angle" to the boundary is large enough form the medial-axis
//! graph, which is cleaned (nearby nodes merged, short leaf branches pruned), turned into chains,
//! extended into sharp corners, smoothed, given a depth from the distance to the outline, and
//! joined into long strokes that go straight on at junctions.
//!
//! Because the Delaunay triangulation of points in general position is unique (the page adds a
//! fixed 1e-6 mm jitter to make sure of that, and so do we), the medial-axis geometry is the
//! same as the page's. Only the numbering of triangles differs, which can change how chains are
//! joined into strokes and in which direction they are cut.

use std::collections::{BTreeMap, BTreeSet};

use beltcam_core::Point;
use spade::{DelaunayTriangulation, HasPosition, Point2, Triangulation};

use crate::VCarveError;
use crate::plan::Sp;

/// Settings of the engine (`computeNestedVCarve2`, `vc.html:3298-3307`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct MedialOpts {
    /// Sampling step along the outline (mm).
    pub h: f64,
    /// Voronoi edges whose opening angle to the boundary is below this are noise (radians).
    pub theta: f64,
    /// Leaf branches shorter than this are pruned (mm).
    pub prune_len: f64,
    /// Number of outline fairing iterations (0 = none).
    pub fair: usize,
    /// Outline turns of at least this angle are always sharp corners (radians).
    pub corner_turn: f64,
    /// Largest arc height still treated as a smooth curve when fairing (mm).
    pub sagitta: f64,
    /// 3D Douglas-Peucker tolerance for the strokes (mm).
    pub simplify_tol: f64,
}

/// Opening angle below which a medial-axis point is treated as sampling noise (24°).
pub(crate) const CORNER_ANGLE: f64 = 24.0 * std::f64::consts::PI / 180.0;
/// Outline turn that is always a sharp corner (70°).
pub(crate) const CORNER_TURN: f64 = 70.0 * std::f64::consts::PI / 180.0;

#[inline]
fn turn_angle(a: Point, b: Point, c: Point) -> f64 {
    let (v1x, v1y, v2x, v2y) = (b.x - a.x, b.y - a.y, c.x - b.x, c.y - b.y);
    (v1x * v2y - v1y * v2x).atan2(v1x * v2x + v1y * v2y).abs()
}

/// Point-to-segment distance without allocating (`vc2DistPtSeg`).
#[inline]
fn dist_pt_seg(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let (dx, dy) = (bx - ax, by - ay);
    let l2 = dx * dx + dy * dy;
    let mut t = if l2 > 0.0 { ((px - ax) * dx + (py - ay) * dy) / l2 } else { 0.0 };
    t = t.clamp(0.0, 1.0);
    let (qx, qy) = (ax + t * dx - px, ay + t * dy - py);
    (qx * qx + qy * qy).sqrt()
}

/// 3D Douglas-Peucker keeping the end points (`vc2Simplify3D`).
pub(crate) fn simplify_3d(pts: &[Sp], tol: f64) -> Vec<Sp> {
    let n = pts.len();
    if n <= 2 {
        return pts.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let tol2 = tol * tol;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((lo, hi)) = stack.pop() {
        if hi - lo < 2 {
            continue;
        }
        let (a, b) = (pts[lo], pts[hi]);
        let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
        let l2 = dx * dx + dy * dy + dz * dz;
        let mut max_d = 0.0;
        let mut idx = None;
        for (i, p) in pts.iter().enumerate().take(hi).skip(lo + 1) {
            let mut t = if l2 > 0.0 { ((p.x - a.x) * dx + (p.y - a.y) * dy + (p.z - a.z) * dz) / l2 } else { 0.0 };
            t = t.clamp(0.0, 1.0);
            let (ex, ey, ez) = (a.x + t * dx - p.x, a.y + t * dy - p.y, a.z + t * dz - p.z);
            let d = ex * ex + ey * ey + ez * ez;
            if d > max_d {
                max_d = d;
                idx = Some(i);
            }
        }
        if let Some(i) = idx
            && max_d > tol2
        {
            keep[i] = true;
            stack.push((lo, i));
            stack.push((i, hi));
        }
    }
    pts.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// Drops vertices closer than `min_dist` to the previous kept one unless they are sharp
/// (`vc2Decimate`).
fn decimate(pts: &[Point], min_dist: f64, hard_turn: f64) -> Vec<Point> {
    let n = pts.len();
    if n < 8 {
        return pts.to_vec();
    }
    let mut out = vec![pts[0]];
    for i in 1..n {
        let (q, p) = (out[out.len() - 1], pts[i]);
        if (p.x - q.x).hypot(p.y - q.y) >= min_dist {
            out.push(p);
            continue;
        }
        if turn_angle(pts[i - 1], p, pts[(i + 1) % n]) >= hard_turn {
            out.push(p);
        }
    }
    if out.len() >= 3 { out } else { pts.to_vec() }
}

/// Outline fairing: subdivides smooth parts with the 4-point interpolating scheme and leaves
/// sharp corners alone (`vc2FairLoop`).
fn fair_loop(pts: &[Point], hard_turn: f64, sagitta: f64, iterations: usize, min_split: f64) -> Vec<Point> {
    let mut cur = pts.to_vec();
    let mut corner: Option<Vec<bool>> = None;
    for _ in 0..iterations {
        let m = cur.len();
        if m < 4 {
            break;
        }
        let cn = corner.take().unwrap_or_else(|| {
            (0..m)
                .map(|i| {
                    let (a, b, c) = (cur[(i + m - 1) % m], cur[i], cur[(i + 1) % m]);
                    let turn = turn_angle(a, b, c);
                    let lmin = (b.x - a.x).hypot(b.y - a.y).min((c.x - b.x).hypot(c.y - b.y));
                    turn >= hard_turn || (lmin * turn / 8.0 > sagitta)
                })
                .collect()
        });
        let mut next = Vec::with_capacity(m * 2);
        let mut next_corner = Vec::with_capacity(m * 2);
        for i in 0..m {
            let (i0, i1, i2, i3) = ((i + m - 1) % m, i, (i + 1) % m, (i + 2) % m);
            let (p1, p2) = (cur[i1], cur[i2]);
            next.push(p1);
            next_corner.push(cn[i1]);
            if (p2.x - p1.x).hypot(p2.y - p1.y) < min_split {
                continue;
            }
            let mid = if cn[i1] || cn[i2] {
                Point::new((p1.x + p2.x) / 2.0, (p1.y + p2.y) / 2.0)
            } else {
                let p0 = if cn[i0] { Point::new(2.0 * p1.x - p2.x, 2.0 * p1.y - p2.y) } else { cur[i0] };
                let p3 = if cn[i3] { Point::new(2.0 * p2.x - p1.x, 2.0 * p2.y - p1.y) } else { cur[i3] };
                Point::new(
                    (-p0.x + 9.0 * p1.x + 9.0 * p2.x - p3.x) / 16.0,
                    (-p0.y + 9.0 * p1.y + 9.0 * p2.y - p3.y) / 16.0,
                )
            };
            next.push(mid);
            next_corner.push(false);
        }
        cur = next;
        corner = Some(next_corner);
    }
    cur
}

/// The page's deterministic jitter in -0.5..0.5 (`jit`, `vc.html:2961-2965`), with JavaScript's
/// 32-bit integer semantics.
fn jitter(s: usize, k: u32) -> f64 {
    let mut v: u32 = (s as u32).wrapping_add(1).wrapping_mul(2654435761) ^ k.wrapping_add(7).wrapping_mul(40503);
    v ^= v >> 13;
    v = v.wrapping_mul(1274126177);
    v ^= v >> 16;
    f64::from(v % 100000) / 100000.0 - 0.5
}

struct Vtx {
    pos: Point2<f64>,
    idx: usize,
}

impl HasPosition for Vtx {
    type Scalar = f64;
    fn position(&self) -> Point2<f64> {
        self.pos
    }
}

/// Triangles as flat arrays like the page's: `tv[3t+i]` vertex `i` (sample index), `tn[3t+i]` the
/// neighbour across the edge opposite vertex `i` (`None` at the hull).
struct Tris {
    tv: Vec<usize>,
    tn: Vec<Option<usize>>,
    count: usize,
}

fn delaunay(px: &[f64], py: &[f64]) -> Result<Tris, VCarveError> {
    // spade rejects magnitudes below ~1e-43; such values are 0 for our purposes.
    let snap = |v: f64| if v.abs() < 1e-30 { 0.0 } else { v };
    let verts: Vec<Vtx> =
        px.iter().zip(py).enumerate().map(|(idx, (&x, &y))| Vtx { pos: Point2::new(snap(x), snap(y)), idx }).collect();
    let tri: DelaunayTriangulation<Vtx> =
        DelaunayTriangulation::bulk_load(verts).map_err(|e| VCarveError::Triangulation(format!("{e:?}")))?;
    let mut faces: Vec<_> = tri.inner_faces().collect();
    faces.sort_by_key(|f| f.fix().index());
    // dense numbering of inner faces
    let mut id_of = vec![usize::MAX; tri.num_all_faces()];
    for (k, f) in faces.iter().enumerate() {
        if let Some(slot) = id_of.get_mut(f.fix().index()) {
            *slot = k;
        }
    }
    let count = faces.len();
    let mut tv = vec![0usize; count * 3];
    let mut tn = vec![None; count * 3];
    for (k, f) in faces.iter().enumerate() {
        let vs = f.vertices();
        for i in 0..3 {
            tv[3 * k + i] = vs[i].data().idx;
        }
        for e in f.adjacent_edges() {
            let (a, b) = (e.from().data().idx, e.to().data().idx);
            let Some(i) = (0..3).find(|&i| tv[3 * k + i] != a && tv[3 * k + i] != b) else { continue };
            let nb = e.rev().face().as_inner().map(|g| g.fix().index());
            tn[3 * k + i] = nb.and_then(|g| id_of.get(g).copied()).filter(|&g| g != usize::MAX);
        }
    }
    Ok(Tris { tv, tn, count })
}

/// Exact distance from a point to the sampled outline (`distToBoundary`, `vc.html:3032-3075`).
///
/// The page searches a uniform grid ring by ring, which takes very long for points far from
/// the outline in large drawings; an R-tree gives the same minimum in O(log n). The distance is
/// computed with the page's point-to-segment formula, so the values are the same.
struct Boundary {
    tree: rstar::RTree<Seg>,
}

struct Seg {
    a: [f64; 2],
    b: [f64; 2],
}

impl rstar::RTreeObject for Seg {
    type Envelope = rstar::AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        rstar::AABB::from_corners(self.a, self.b)
    }
}

impl rstar::PointDistance for Seg {
    fn distance_2(&self, p: &[f64; 2]) -> f64 {
        let d = dist_pt_seg(p[0], p[1], self.a[0], self.a[1], self.b[0], self.b[1]);
        d * d
    }
}

impl Boundary {
    fn new(sx: &[f64], sy: &[f64], next: &[usize]) -> Self {
        let segs = (0..sx.len()).map(|s| Seg { a: [sx[s], sy[s]], b: [sx[next[s]], sy[next[s]]] }).collect();
        Boundary { tree: rstar::RTree::bulk_load(segs) }
    }

    fn dist(&self, x: f64, y: f64) -> f64 {
        match self.tree.nearest_neighbor([x, y]) {
            Some(s) => dist_pt_seg(x, y, s.a[0], s.a[1], s.b[0], s.b[1]),
            None => f64::INFINITY,
        }
    }
}

struct Chain {
    nodes: Vec<usize>,
    eids: Vec<usize>,
    len: f64,
}

fn extract_chains(v: usize, eu: &[usize], ev: &[usize], elen: &[f64], active: &[bool]) -> (Vec<Chain>, Vec<usize>) {
    let e_count = eu.len();
    let mut deg = vec![0usize; v];
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); v];
    for e in 0..e_count {
        if !active[e] {
            continue;
        }
        deg[eu[e]] += 1;
        deg[ev[e]] += 1;
        adj[eu[e]].push(e);
        adj[ev[e]].push(e);
    }
    let mut used = vec![false; e_count];
    let mut chains = Vec::new();
    let follow = |start: usize, e0: usize, used: &mut Vec<bool>| -> Chain {
        let mut nodes = vec![start];
        let mut eids = vec![e0];
        let (mut cur, mut e, mut len) = (start, e0, 0.0);
        loop {
            used[e] = true;
            len += elen[e];
            let o = if eu[e] == cur { ev[e] } else { eu[e] };
            nodes.push(o);
            cur = o;
            if deg[cur] != 2 {
                break;
            }
            let a = &adj[cur];
            let ne = if a[0] == e { a[1] } else { a[0] };
            if used[ne] {
                break;
            }
            e = ne;
            eids.push(e);
        }
        Chain { nodes, eids, len }
    };
    for node in 0..v {
        if deg[node] == 1 || deg[node] >= 3 {
            for &e in &adj[node] {
                if !used[e] {
                    let c = follow(node, e, &mut used);
                    chains.push(c);
                }
            }
        }
    }
    for e in 0..e_count {
        if active[e] && !used[e] {
            let c = follow(eu[e], e, &mut used);
            chains.push(c);
        }
    }
    (chains, deg)
}

/// Unit direction from one end of `pts` towards a point about `dist` along it (`dirFrom`).
fn dir_from(pts: &[Sp], from_end: bool, dist: f64) -> (f64, f64) {
    let n = pts.len();
    if n == 0 {
        return (1.0, 0.0);
    }
    let p0 = if from_end { pts[n - 1] } else { pts[0] };
    let mut acc = 0.0;
    let mut q = p0;
    for k in 1..n {
        let c = if from_end { pts[n - 1 - k] } else { pts[k] };
        acc += (c.x - q.x).hypot(c.y - q.y);
        q = c;
        if acc >= dist {
            break;
        }
    }
    let (dx, dy) = (q.x - p0.x, q.y - p0.y);
    let l = dx.hypot(dy);
    let l = if l == 0.0 || l.is_nan() { 1.0 } else { l };
    (dx / l, dy / l)
}

/// Medial-axis strokes of a region bounded by `loops` (outer loop and holes, any winding).
/// `z_of(r)` gives the depth for a half-width `r`. Every point carries its half-width.
pub(crate) fn medial_axis_strokes(
    loops_in: &[Vec<Point>],
    opts: &MedialOpts,
    z_of: &dyn Fn(f64) -> f64,
) -> Result<Vec<Vec<Sp>>, VCarveError> {
    let h = opts.h;
    if !(h.is_finite() && h > 0.0) {
        return Ok(Vec::new());
    }

    // ---- 1. clean up the loops ----
    let mut loops: Vec<Vec<Point>> = Vec::new();
    for l in loops_in {
        let mut pts: Vec<Point> = Vec::with_capacity(l.len());
        for &p in l {
            if pts.last().is_none_or(|q: &Point| (p.x - q.x).hypot(p.y - q.y) > 1e-9) {
                pts.push(p);
            }
        }
        if pts.len() > 2 && (pts[0].x - pts[pts.len() - 1].x).hypot(pts[0].y - pts[pts.len() - 1].y) < 1e-9 {
            pts.pop();
        }
        if pts.len() >= 3 {
            loops.push(if opts.fair > 0 {
                fair_loop(&decimate(&pts, h * 0.5, opts.corner_turn), opts.corner_turn, opts.sagitta, opts.fair, h)
            } else {
                pts
            });
        }
    }
    if loops.is_empty() {
        return Ok(Vec::new());
    }

    // ---- 2. sample the outline every h, keeping original vertices and their turn ----
    let mut sx: Vec<f64> = Vec::new();
    let mut sy: Vec<f64> = Vec::new();
    let mut s_corner: Vec<f64> = Vec::new();
    let mut s_next: Vec<usize> = Vec::new();
    for pts in &loops {
        let m = pts.len();
        let base = sx.len();
        for i in 0..m {
            let (a, b, c) = (pts[(i + m - 1) % m], pts[i], pts[(i + 1) % m]);
            sx.push(b.x);
            sy.push(b.y);
            s_corner.push(turn_angle(a, b, c));
            let len = (c.x - b.x).hypot(c.y - b.y);
            let k = (len / h).ceil().max(1.0);
            let k_n = if k.is_finite() { k as usize } else { 1 };
            for j in 1..k_n {
                sx.push(b.x + (c.x - b.x) * j as f64 / k);
                sy.push(b.y + (c.y - b.y) * j as f64 / k);
                s_corner.push(0.0);
            }
        }
        let end = sx.len();
        for s in base..end {
            s_next.push(if s + 1 < end { s + 1 } else { base });
        }
    }
    let n = sx.len();
    let px: Vec<f64> = (0..n).map(|s| sx[s] + jitter(s, 1) * 2e-6).collect();
    let py: Vec<f64> = (0..n).map(|s| sy[s] + jitter(s, 2) * 2e-6).collect();

    // ---- 3. Delaunay ----
    let tris = delaunay(&px, &py)?;
    let tri_count = tris.count;
    let (tv, tn) = (&tris.tv, &tris.tn);

    // ---- 4. inside test (even-odd, segments binned by Y) ----
    let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
    for &y in &sy {
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let bin_h = h.max((max_y - min_y) / 4096.0).max(1e-6);
    let n_bins = ((max_y - min_y) / bin_h).floor() as usize + 2;
    let bin_of = |y: f64| -> usize { (((y - min_y) / bin_h).floor().max(0.0) as usize).min(n_bins - 1) };
    let mut bin_cnt = vec![0usize; n_bins + 1];
    for s in 0..n {
        let (y1, y2) = (sy[s], sy[s_next[s]]);
        for b in bin_of(y1.min(y2))..=bin_of(y1.max(y2)) {
            bin_cnt[b + 1] += 1;
        }
    }
    for b in 0..n_bins {
        bin_cnt[b + 1] += bin_cnt[b];
    }
    let mut bin_items = vec![0usize; bin_cnt[n_bins]];
    let mut bin_fill = bin_cnt[..n_bins].to_vec();
    for s in 0..n {
        let (y1, y2) = (sy[s], sy[s_next[s]]);
        for b in bin_of(y1.min(y2))..=bin_of(y1.max(y2)) {
            bin_items[bin_fill[b]] = s;
            bin_fill[b] += 1;
        }
    }
    let inside = |x: f64, y: f64| -> bool {
        let bf = ((y - min_y) / bin_h).floor();
        if !(bf >= 0.0 && bf < n_bins as f64) {
            return false;
        }
        let b = bf as usize;
        let mut c = false;
        for &s in &bin_items[bin_cnt[b]..bin_cnt[b + 1]] {
            let t = s_next[s];
            let (ay, by) = (sy[s], sy[t]);
            if (ay > y) != (by > y) {
                let xi = sx[s] + (y - ay) * (sx[t] - sx[s]) / (by - ay);
                if x < xi {
                    c = !c;
                }
            }
        }
        c
    };

    // ---- 5. circumcentres of triangles inside the shape ----
    let mut ccx = vec![0.0; tri_count];
    let mut ccy = vec![0.0; tri_count];
    let mut ccr = vec![0.0; tri_count];
    let mut good = vec![false; tri_count];
    for t in 0..tri_count {
        let (a, b, c) = (tv[3 * t], tv[3 * t + 1], tv[3 * t + 2]);
        let (ax, ay) = (px[a], py[a]);
        let (bx, by, cx, cy) = (px[b] - ax, py[b] - ay, px[c] - ax, py[c] - ay);
        let d = 2.0 * (bx * cy - by * cx);
        if d.abs() < 1e-14 {
            continue;
        }
        let (b2, c2) = (bx * bx + by * by, cx * cx + cy * cy);
        let (ux, uy) = ((cy * b2 - by * c2) / d, (bx * c2 - cx * b2) / d);
        ccx[t] = ax + ux;
        ccy[t] = ay + uy;
        ccr[t] = (ux * ux + uy * uy).sqrt();
        if inside(ccx[t], ccy[t]) {
            good[t] = true;
        }
    }

    // ---- 5b. exact distance to the outline ----
    let boundary = Boundary::new(&sx, &sy, &s_next);
    let dist_to_boundary = |x: f64, y: f64| boundary.dist(x, y);

    // ---- 6. Voronoi edges filtered by opening angle ----
    let mut node_of = vec![usize::MAX; tri_count];
    let mut node_tri: Vec<usize> = Vec::new();
    let mut raw_edges: Vec<(usize, usize)> = Vec::new();
    let mut get_node = |t: usize, node_tri: &mut Vec<usize>| -> usize {
        if node_of[t] == usize::MAX {
            node_of[t] = node_tri.len();
            node_tri.push(t);
        }
        node_of[t]
    };
    for t in 0..tri_count {
        if !good[t] {
            continue;
        }
        for i in 0..3 {
            let Some(u) = tn[3 * t + i] else { continue };
            if u < t || !good[u] {
                continue;
            }
            let (a, b) = (tv[3 * t + (i + 1) % 3], tv[3 * t + (i + 2) % 3]);
            if s_next[a] == b || s_next[b] == a {
                continue;
            }
            let ab = (px[a] - px[b]).hypot(py[a] - py[b]);
            let ang_t = 2.0 * (ab / (2.0 * ccr[t].max(1e-12))).min(1.0).asin();
            let ang_u = 2.0 * (ab / (2.0 * ccr[u].max(1e-12))).min(1.0).asin();
            if ang_t.min(ang_u) < opts.theta {
                continue;
            }
            let nt = get_node(t, &mut node_tri);
            let nu = get_node(u, &mut node_tri);
            raw_edges.push((nt, nu));
        }
    }
    if raw_edges.is_empty() {
        return Ok(Vec::new());
    }

    // ---- 7. merge nodes that almost coincide ----
    let v0 = node_tri.len();
    let mut parent: Vec<usize> = (0..v0).collect();
    fn find(parent: &mut [usize], mut a: usize) -> usize {
        while parent[a] != a {
            parent[a] = parent[parent[a]];
            a = parent[a];
        }
        a
    }
    let merge_eps = (0.01f64).min(h * 0.1);
    for &(a, b) in &raw_edges {
        let (ta, tb) = (node_tri[a], node_tri[b]);
        if (ccx[ta] - ccx[tb]).hypot(ccy[ta] - ccy[tb]) < merge_eps {
            let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
            if ra != rb {
                parent[rb] = ra;
            }
        }
    }
    let mut root_index = vec![usize::MAX; v0];
    let mut nx: Vec<f64> = Vec::new();
    let mut ny: Vec<f64> = Vec::new();
    let mut nr: Vec<f64> = Vec::new();
    let mut ntri: Vec<usize> = Vec::new();
    let mut ncnt: Vec<f64> = Vec::new();
    for i in 0..v0 {
        let r = find(&mut parent, i);
        if root_index[r] == usize::MAX {
            root_index[r] = nx.len();
            nx.push(0.0);
            ny.push(0.0);
            nr.push(f64::INFINITY);
            ntri.push(node_tri[r]);
            ncnt.push(0.0);
        }
        let (k, t) = (root_index[r], node_tri[i]);
        nx[k] += ccx[t];
        ny[k] += ccy[t];
        ncnt[k] += 1.0;
        let er = dist_to_boundary(ccx[t], ccy[t]);
        if er < nr[k] {
            nr[k] = er;
        }
    }
    let v = nx.len();
    for k in 0..v {
        nx[k] /= ncnt[k];
        ny[k] /= ncnt[k];
    }
    let mut eu: Vec<usize> = Vec::new();
    let mut ev: Vec<usize> = Vec::new();
    let mut seen: BTreeSet<(usize, usize)> = BTreeSet::new();
    for &(a, b) in &raw_edges {
        let mut u = root_index[find(&mut parent, a)];
        let mut w = root_index[find(&mut parent, b)];
        if u == w {
            continue;
        }
        if u > w {
            std::mem::swap(&mut u, &mut w);
        }
        if seen.insert((u, w)) {
            eu.push(u);
            ev.push(w);
        }
    }
    let e_count = eu.len();
    let elen: Vec<f64> = (0..e_count).map(|e| (nx[eu[e]] - nx[ev[e]]).hypot(ny[eu[e]] - ny[ev[e]])).collect();

    // ---- 8. graph -> chains, pruning short leaf branches ----
    let mut active = vec![true; e_count];
    let (mut chains, mut deg) = extract_chains(v, &eu, &ev, &elen, &active);
    for _ in 0..10 {
        let mut removed = false;
        for ch in &chains {
            let (s, e) = (ch.nodes[0], ch.nodes[ch.nodes.len() - 1]);
            if s == e {
                continue;
            }
            let leaf_junction = (deg[s] == 1 && deg[e] >= 3) || (deg[e] == 1 && deg[s] >= 3);
            if leaf_junction && ch.len < opts.prune_len {
                for &id in &ch.eids {
                    active[id] = false;
                }
                removed = true;
            }
        }
        if !removed {
            break;
        }
        (chains, deg) = extract_chains(v, &eu, &ev, &elen, &active);
    }

    // ---- 9. chains -> polylines: extend leaves into sharp corners, smooth, depth, simplify ----
    const CORNER_MIN: f64 = 0.26; // about 15°
    struct Poly {
        a: usize,
        b: usize,
        pts: Vec<Sp>,
    }
    let mut polylines: Vec<Poly> = Vec::with_capacity(chains.len());
    for ch in &chains {
        let mut pts: Vec<Sp> = ch.nodes.iter().map(|&k| Sp::new(nx[k], ny[k], 0.0, nr[k])).collect();
        let leaf_tip = |node: usize| -> Option<Sp> {
            if deg[node] != 1 || nr[node] > 8.0 * h {
                return None;
            }
            let t = ntri[node];
            let mut best = None;
            let mut best_turn = CORNER_MIN;
            for k in 0..3 {
                let s = tv[3 * t + k];
                if s < n && s_corner[s] > best_turn {
                    best_turn = s_corner[s];
                    best = Some(s);
                }
            }
            best.map(|s| Sp::new(sx[s], sy[s], 0.0, 0.0))
        };
        if let Some(tip) = leaf_tip(ch.nodes[0]) {
            pts.insert(0, tip);
        }
        if let Some(tip) = leaf_tip(ch.nodes[ch.nodes.len() - 1]) {
            pts.push(tip);
        }
        for _ in 0..2 {
            if pts.len() < 3 {
                break;
            }
            let prev = pts.clone();
            for i in 1..pts.len() - 1 {
                pts[i].x = 0.25 * prev[i - 1].x + 0.5 * prev[i].x + 0.25 * prev[i + 1].x;
                pts[i].y = 0.25 * prev[i - 1].y + 0.5 * prev[i].y + 0.25 * prev[i + 1].y;
                pts[i].r = 0.25 * prev[i - 1].r + 0.5 * prev[i].r + 0.25 * prev[i + 1].r;
            }
        }
        for p in &mut pts {
            if p.r > 0.0 {
                p.r = p.r.min(dist_to_boundary(p.x, p.y));
            }
            p.z = z_of(p.r);
        }
        polylines.push(Poly {
            a: ch.nodes[0],
            b: ch.nodes[ch.nodes.len() - 1],
            pts: simplify_3d(&pts, opts.simplify_tol),
        });
    }

    // ---- 10. join chains into strokes, going straight on at junctions ----
    let mut incident: Vec<Vec<usize>> = vec![Vec::new(); v];
    for (ci, pl) in polylines.iter().enumerate() {
        incident[pl.a].push(ci);
        if pl.b != pl.a {
            incident[pl.b].push(ci);
        }
    }
    let mut used_chain = vec![false; polylines.len()];
    let mut start_order: Vec<usize> = (0..v).filter(|&k| !incident[k].is_empty()).collect();
    start_order.sort_by(|&p, &q| {
        let dp = if deg[p] == 1 { 0 } else { 1 };
        let dq = if deg[q] == 1 { 0 } else { 1 };
        dp.cmp(&dq).then(nr[p].partial_cmp(&nr[q]).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut trails: Vec<Vec<Sp>> = Vec::new();
    for &s in &start_order {
        loop {
            if !incident[s].iter().any(|&ci| !used_chain[ci]) {
                break;
            }
            let mut trail: Vec<Sp> = Vec::new();
            let mut cur = s;
            let mut din: Option<(f64, f64)> = None;
            loop {
                let cands: Vec<usize> = incident[cur].iter().copied().filter(|&ci| !used_chain[ci]).collect();
                let Some(&first) = cands.first() else { break };
                let mut pick = first;
                let mut pick_fwd = polylines[pick].a == cur;
                if let Some((dx, dy)) = din {
                    let mut best_dot = f64::NEG_INFINITY;
                    for &ci in &cands {
                        let pl = &polylines[ci];
                        let fwd = pl.a == cur;
                        let d = dir_from(&pl.pts, !fwd, 0.6);
                        let dot = d.0 * dx + d.1 * dy;
                        if dot > best_dot {
                            best_dot = dot;
                            pick = ci;
                            pick_fwd = fwd;
                        }
                    }
                }
                used_chain[pick] = true;
                let pl = &polylines[pick];
                let skip = usize::from(!trail.is_empty());
                if pick_fwd {
                    trail.extend(pl.pts.iter().skip(skip).copied());
                } else {
                    trail.extend(pl.pts.iter().rev().skip(skip).copied());
                }
                cur = if pick_fwd { pl.b } else { pl.a };
                let back = dir_from(&trail, true, 0.6);
                din = Some((-back.0, -back.1));
            }
            if trail.len() >= 2 {
                trails.push(trail);
            }
        }
    }

    // ---- 11. regions whose medial axis is a single point (circles, dots): plunge there ----
    let reach = 2.0 * h;
    let cell_of = |x: f64, y: f64| ((x / reach).floor() as i64, (y / reach).floor() as i64);
    let mut covered: BTreeMap<(i64, i64), Vec<(f64, f64)>> = BTreeMap::new();
    for p in trails.iter().flatten() {
        covered.entry(cell_of(p.x, p.y)).or_default().push((p.x, p.y));
    }
    for k in 0..v {
        if deg[k] != 0 || nr[k].is_nan() || nr[k] <= 0.02 {
            continue;
        }
        let (cx, cy) = cell_of(nx[k], ny[k]);
        let near = (-1..=1).any(|dx| {
            (-1..=1).any(|dy| {
                covered
                    .get(&(cx + dx, cy + dy))
                    .is_some_and(|v| v.iter().any(|&(x, y)| (x - nx[k]).hypot(y - ny[k]) < reach))
            })
        });
        if near {
            continue;
        }
        let z = z_of(nr[k]);
        let a = Sp::new(nx[k], ny[k], z, nr[k]);
        let b = Sp::new(nx[k] + 0.02, ny[k], z, nr[k]);
        trails.push(vec![a, b]);
        covered.entry((cx, cy)).or_default().push((a.x, a.y));
    }
    Ok(trails)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_matches_javascript() {
        // Values computed with the page's jit() in Node: jit(0,1), jit(1,2), jit(12345,1), jit(99999,2)
        assert_eq!(jitter(0, 1), 0.08296000000000003);
        assert_eq!(jitter(1, 2), -0.49372);
        assert_eq!(jitter(12345, 1), -0.25238);
        assert_eq!(jitter(99999, 2), 0.40315999999999996);
    }

    #[test]
    fn simplify_keeps_corners() {
        let pts: Vec<Sp> = vec![
            Sp::new(0.0, 0.0, 0.0, 0.0),
            Sp::new(1.0, 0.0, -1.0, 0.0),
            Sp::new(2.0, 0.0, -2.0, 0.0),
            Sp::new(3.0, 0.0, -2.0, 0.0),
        ];
        let s = simplify_3d(&pts, 0.01);
        assert_eq!(s.len(), 3);
    }

    fn opts(h: f64) -> MedialOpts {
        MedialOpts {
            h,
            theta: CORNER_ANGLE,
            prune_len: (3.0 * h).max(0.6),
            fair: 2,
            corner_turn: CORNER_TURN,
            sagitta: 0.15,
            simplify_tol: 0.04,
        }
    }

    #[test]
    fn square_gives_an_x() {
        let sq = vec![Point::new(-2.5, -2.5), Point::new(2.5, -2.5), Point::new(2.5, 2.5), Point::new(-2.5, 2.5)];
        let z_of = |r: f64| (-r).max(-3.0);
        let strokes = medial_axis_strokes(&[sq], &opts(0.3), &z_of).unwrap();
        let pts: Vec<Sp> = strokes.iter().flatten().copied().collect();
        let zmin = pts.iter().map(|p| p.z).fold(0.0, f64::min);
        assert!((zmin + 2.5).abs() < 0.02, "zmin {zmin}");
        // reaches all four corners
        for (cx, cy) in [(-2.5, -2.5), (2.5, -2.5), (2.5, 2.5), (-2.5, 2.5)] {
            assert!(pts.iter().any(|p| (p.x - cx).hypot(p.y - cy) < 1e-3), "corner {cx},{cy}");
        }
    }

    #[test]
    fn degenerate_loops_do_not_panic() {
        let z_of = |r: f64| -r;
        let line = vec![Point::new(0.0, 0.0), Point::new(1.0, 0.0), Point::new(2.0, 0.0)];
        assert!(medial_axis_strokes(&[line], &opts(0.3), &z_of).unwrap().is_empty());
        let same = vec![Point::new(1.0, 1.0); 5];
        assert!(medial_axis_strokes(&[same], &opts(0.3), &z_of).unwrap().is_empty());
        let tiny = vec![Point::new(0.0, 0.0), Point::new(1e-7, 0.0), Point::new(0.0, 1e-7)];
        let _ = medial_axis_strokes(&[tiny], &opts(0.15), &z_of).unwrap();
    }
}
