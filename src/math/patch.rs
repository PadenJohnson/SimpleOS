//! Filling a hole in a picture from the rest of it, built up from small patches that fit
//! (Wexler, Shechtman and Irani, "Space-Time Completion of Video", 2007), each patch's best
//! match found by PatchMatch (Barnes, Shechtman, Finkelstein and Goldman, 2009): what
//! Photoshop's Content-Aware Fill did before it had AI.
//!
//! Every 7 by 7 patch that touches the hole looks for the patch elsewhere that's most like
//! it. Looking everywhere would be far too slow; PatchMatch starts from random guesses and
//! lets good ones spread, since a neighbour's match moved one cell is likely a good match
//! too, and tries places at random round the best so far, nearer and nearer. Then each cell
//! of the hole takes the average of what the patches over it say (the closer matches
//! counting for more), and round again. All this first on a copy halved and halved again,
//! where the hole is small (filled smoothly to start, `poisson::Fill`), then on each bigger
//! copy, starting from the smaller one's matches: so the big shapes are settled first, and
//! the fine detail last.
//!
//! Last, the edge: in a smooth sky the patches can come out a shade lighter or darker than
//! the sky round the hole, which shows as a block. So the patches also say what the ring
//! of cells just round the hole would be; the difference from what it is, spread smoothly
//! over the hole (a membrane, `poisson::Fill`), is added: the same blending that covers a
//! spot from one place (`retouch::heal`), with the patches as the cover. (Rebuilding the
//! hole from its patches' Laplacians, as "Image Melding" does, was tried: it spread what
//! was left of the thing round the hole into coloured glows.)

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use super::f4;
use super::poisson::{Cell, Fill};

/// A patch reaches this far either side of its middle (7 by 7).
const R: i32 = 3;

/// What the last fill did, for the curious: for each size (the biggest first), its width,
/// height, patches filled, patches that could be copied, and hole cells the last vote made.
pub static LAST: [[AtomicU32; 5]; 8] = [const { [const { AtomicU32::new(0) }; 5] }; 8];

struct Level {
    w: usize,
    h: usize,
    img: Vec<Cell>,
    hole: Vec<bool>,
}

impl Level {
    /// Half the size: a cell is hole if any of its four is (so what's known there is only
    /// what was known), else the average of its four.
    fn half(&self) -> Level {
        let (w, h) = (self.w.div_ceil(2), self.h.div_ceil(2));
        let mut img = vec![[0.0f32; 4]; w * h];
        let mut hole = vec![false; w * h];
        for j in 0..h {
            for i in 0..w {
                let (mut sum, mut n, mut any) = ([0.0f32; 4], 0.0f32, false);
                for (a, b) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (x, y) = (2 * i + a, 2 * j + b);
                    if x < self.w && y < self.h {
                        let k = y * self.w + x;
                        if self.hole[k] {
                            any = true;
                        } else {
                            for c in 0..3 {
                                sum[c] += self.img[k][c];
                            }
                            n += 1.0;
                        }
                    }
                }
                hole[j * w + i] = any || n == 0.0;
                if n > 0.0 {
                    img[j * w + i] = [sum[0] / n, sum[1] / n, sum[2] / n, 0.0];
                }
            }
        }
        Level { w, h, img, hole }
    }

    /// The hole's box's longer side.
    fn hole_size(&self) -> usize {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for (k, _) in self.hole.iter().enumerate().filter(|(_, &h)| h) {
            let (x, y) = (k % self.w, k / self.w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        if x1 < x0 {
            0
        } else {
            (x1 - x0).max(y1 - y0) + 1
        }
    }
}

/// The matches of one size: for each patch touching the hole, the middle of its match
/// (x and y in 16 bits each) and how unlike it is (the f32's bits).
struct Matches {
    to: Vec<AtomicU32>,
    unlike: Vec<AtomicU32>,
}

const NONE: u32 = u32::MAX;

#[inline]
fn pack(x: usize, y: usize) -> u32 {
    (y as u32) << 16 | x as u32
}

#[inline]
fn unpack(v: u32) -> (usize, usize) {
    ((v & 0xFFFF) as usize, (v >> 16) as usize)
}

/// One size's work: which patches are filled, which may be copied, and the matches.
struct Work<'a> {
    l: &'a Level,
    /// Patch middles whose patch touches the hole.
    targets: Vec<u32>,
    /// Patch middles whose patch lies wholly in the picture and wholly outside the hole.
    ok: Vec<bool>,
    sources: Vec<u32>,
    /// Compare only what's known (the smallest copy's first round).
    known_only: bool,
}

impl<'a> Work<'a> {
    fn new(l: &'a Level) -> Work<'a> {
        let (w, h) = (l.w, l.h);
        // The hole's cells added up from the corner, to count those in any patch at once.
        let mut sums = vec![0u32; (w + 1) * (h + 1)];
        for j in 0..h {
            let mut row = 0u32;
            for i in 0..w {
                row += l.hole[j * w + i] as u32;
                sums[(j + 1) * (w + 1) + i + 1] = sums[j * (w + 1) + i + 1] + row;
            }
        }
        let count = |x0: i32, y0: i32, x1: i32, y1: i32| -> u32 {
            let (x0, y0) = (x0.max(0) as usize, y0.max(0) as usize);
            let (x1, y1) = ((x1.min(w as i32 - 1) + 1) as usize, (y1.min(h as i32 - 1) + 1) as usize);
            sums[y1 * (w + 1) + x1] + sums[y0 * (w + 1) + x0] - sums[y0 * (w + 1) + x1] - sums[y1 * (w + 1) + x0]
        };
        let mut ok = vec![false; w * h];
        let (mut targets, mut sources) = (Vec::new(), Vec::new());
        for j in 0..h as i32 {
            for i in 0..w as i32 {
                let n = count(i - R, j - R, i + R, j + R);
                if n > 0 {
                    targets.push(pack(i as usize, j as usize));
                } else if i >= R && j >= R && i + R < w as i32 && j + R < h as i32 {
                    ok[j as usize * w + i as usize] = true;
                    sources.push(pack(i as usize, j as usize));
                }
            }
        }
        Work { l, targets, ok, sources, known_only: false }
    }

    /// How unlike the patch at `t` (in the picture as it now is) is the patch at `s`
    /// (squared differences of red, green and blue added up, as if over the whole patch),
    /// stopping once past `stop`. `known_only`: the hole's cells left out (before there's
    /// anything there worth comparing).
    #[inline]
    fn unlike(&self, cur: &[Cell], t: (usize, usize), s: (usize, usize), stop: f32) -> f32 {
        if self.known_only {
            return self.unlike_known(cur, t, s);
        }
        let (w, h) = (self.l.w as i32, self.l.h as i32);
        let flat = flat(cur);
        let mut sum = 0.0f32;
        for dy in -R..=R {
            let (ty, sy) = (t.1 as i32 + dy, s.1 as i32 + dy);
            if ty < 0 || ty >= h {
                continue;
            }
            let mut acc = f4::splat(0.0);
            for dx in -R..=R {
                let tx = t.0 as i32 + dx;
                if tx < 0 || tx >= w {
                    continue;
                }
                let sx = s.0 as i32 + dx;
                let d = f4::sub(f4::load(flat, ((ty * w + tx) * 4) as usize), f4::load(flat, ((sy * w + sx) * 4) as usize));
                acc = f4::madd(acc, d, d);
            }
            let a = f4::store(acc);
            sum += a[0] + a[1] + a[2];
            if sum > stop {
                return sum;
            }
        }
        sum
    }

    /// `unlike` with the hole's cells (only a smooth guess yet) counting for a quarter,
    /// scaled up to a whole patch. (Not at all, and a patch wholly in the hole would match
    /// anything: a lump of field in the sky.)
    fn unlike_known(&self, cur: &[Cell], t: (usize, usize), s: (usize, usize)) -> f32 {
        let (w, h) = (self.l.w as i32, self.l.h as i32);
        let (mut sum, mut n) = (0.0f32, 0.0f32);
        for dy in -R..=R {
            for dx in -R..=R {
                let (tx, ty) = (t.0 as i32 + dx, t.1 as i32 + dy);
                if tx < 0 || ty < 0 || tx >= w || ty >= h {
                    continue;
                }
                let wt = if self.l.hole[(ty * w + tx) as usize] { 0.25 } else { 1.0 };
                let (a, b) = (cur[(ty * w + tx) as usize], cur[((s.1 as i32 + dy) * w + s.0 as i32 + dx) as usize]);
                sum += wt * ((a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1]) + (a[2] - b[2]) * (a[2] - b[2]));
                n += wt;
            }
        }
        if n == 0.0 {
            0.0
        } else {
            sum * ((2 * R + 1) * (2 * R + 1)) as f32 / n
        }
    }

    /// Better matches for every patch: from the neighbours' (moved one cell), and tried at
    /// random nearer and nearer round the best. `backward`: from the bottom right.
    fn improve(&self, m: &Matches, cur: &[Cell], backward: bool, seed: u32) {
        let (w, h) = (self.l.w, self.l.h);
        // In sixteen bands of rows, each reading only its own matches: the same answer
        // whatever the cores, and every time.
        const BANDS: usize = 16;
        let rows = h.div_ceil(BANDS).max(1);
        super::par::run(h.div_ceil(rows), &|band| {
            let mut rng = super::seq::Pcg(seed ^ (band as u32).wrapping_mul(0x9E37_79B9));
            let (r0, r1) = (band * rows, ((band + 1) * rows).min(h));
            let lo = self.targets.partition_point(|&t| unpack(t).1 < r0);
            let hi = self.targets.partition_point(|&t| unpack(t).1 < r1);
            for step in 0..hi - lo {
                let idx = if backward { hi - 1 - step } else { lo + step };
                let t = unpack(self.targets[idx]);
                let at = t.1 * w + t.0;
                let (mut best, mut bd) = (m.to[at].load(Relaxed), f32::from_bits(m.unlike[at].load(Relaxed)));
                let try_at = |s: (usize, usize), best: &mut u32, bd: &mut f32| {
                    if s.0 < w && s.1 < h && self.ok[s.1 * w + s.0] {
                        let p = pack(s.0, s.1);
                        if p != *best {
                            let d = self.unlike(cur, t, s, *bd);
                            if d < *bd {
                                *bd = d;
                                *best = p;
                            }
                        }
                    }
                };
                // The neighbours' matches, moved along by one.
                let e: i32 = if backward { 1 } else { -1 };
                for (dx, dy) in [(e, 0), (0, e)] {
                    let (nx, ny) = (t.0 as i32 + dx, t.1 as i32 + dy);
                    if nx < 0 || ny < r0 as i32 || nx >= w as i32 || ny >= r1 as i32 {
                        continue;
                    }
                    let v = m.to[ny as usize * w + nx as usize].load(Relaxed);
                    if v != NONE {
                        let (sx, sy) = unpack(v);
                        let (cx, cy) = (sx as i32 - dx, sy as i32 - dy);
                        if cx >= 0 && cy >= 0 {
                            try_at((cx as usize, cy as usize), &mut best, &mut bd);
                        }
                    }
                }
                // At random round the best, nearer and nearer.
                let mut radius = w.max(h) as i32;
                while radius >= 1 {
                    let (bx, by) = unpack(best);
                    let rx = bx as i32 + (rng.next_u32() % (2 * radius as u32 + 1)) as i32 - radius;
                    let ry = by as i32 + (rng.next_u32() % (2 * radius as u32 + 1)) as i32 - radius;
                    if rx >= 0 && ry >= 0 {
                        try_at((rx as usize, ry as usize), &mut best, &mut bd);
                    }
                    radius /= 2;
                }
                m.to[at].store(best, Relaxed);
                m.unlike[at].store(bd.to_bits(), Relaxed);
            }
        });
    }

    /// Each hole cell the average of what the patches over it say, closer matches counting
    /// for far more (as e to the minus how much more unlike than the closest one over it
    /// they are, over the unlikeness of the closest quarter of all): an even average of many
    /// patches would be a blur. (Measured from the closest, so a cell no patch matches well
    /// is still made something.)
    /// The unlikeness of the closest quarter of the matches (how sharply votes are weighed).
    fn usual(&self, m: &Matches) -> f32 {
        let w = self.l.w;
        let mut d: Vec<f32> = self.targets.iter().map(|&t| { let (x, y) = unpack(t); f32::from_bits(m.unlike[y * w + x].load(Relaxed)) }).collect();
        if d.is_empty() {
            return 1.0;
        }
        let q = d.len() / 4;
        d.select_nth_unstable_by(q, |a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
        d[q].max(1.0)
    }

    /// What the patches over cell (x, y) say it is (None: no patch over it). `cur` is read
    /// only at the matches' cells, which are outside the hole.
    fn vote_cell(&self, m: &Matches, cur: *const Cell, x: usize, y: usize, usual: f32) -> Option<Cell> {
        let (w, h) = (self.l.w, self.l.h);
        let (mut sum, mut total) = ([0.0f32; 3], 0.0f32);
        let mut closest = f32::MAX;
        for dy in -R..=R {
            for dx in -R..=R {
                let (px, py) = (x as i32 - dx, y as i32 - dy);
                if px >= 0 && py >= 0 && px < w as i32 && py < h as i32 {
                    let at = py as usize * w + px as usize;
                    if m.to[at].load(Relaxed) != NONE {
                        closest = closest.min(f32::from_bits(m.unlike[at].load(Relaxed)));
                    }
                }
            }
        }
        for dy in -R..=R {
            for dx in -R..=R {
                // The patch whose middle is (x, y) less this offset.
                let (px, py) = (x as i32 - dx, y as i32 - dy);
                if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
                    continue;
                }
                let at = py as usize * w + px as usize;
                let v = m.to[at].load(Relaxed);
                if v == NONE {
                    continue;
                }
                let (sx, sy) = unpack(v);
                // SAFETY: inside the picture (a match lies wholly in it).
                let src = unsafe { *cur.add((sy as i32 + dy) as usize * w + (sx as i32 + dx) as usize) };
                let wt = libm::expf(-(f32::from_bits(m.unlike[at].load(Relaxed)) - closest) / usual);
                for c in 0..3 {
                    sum[c] += wt * src[c];
                }
                total += wt;
            }
        }
        (total > 0.0).then(|| [sum[0] / total, sum[1] / total, sum[2] / total, 0.0])
    }

    fn vote(&self, m: &Matches, cur: &mut [Cell]) {
        let (w, h) = (self.l.w, self.l.h);
        if self.targets.is_empty() {
            return;
        }
        let usual = self.usual(m);
        let out = super::par::Shared(cur.as_mut_ptr());
        let hole = &self.l.hole;
        super::par::run(h.div_ceil(8), &|band| {
            let out = &out;
            for y in band * 8..((band + 1) * 8).min(h) {
                for x in 0..w {
                    if !hole[y * w + x] {
                        continue;
                    }
                    if let Some(v) = self.vote_cell(m, out.0 as *const Cell, x, y, usual) {
                        VOTED.fetch_add(1, Relaxed);
                        // SAFETY: each band writes its own rows, and only hole cells, which
                        // no vote reads.
                        unsafe { *out.0.add(y * w + x) = v };
                    }
                }
            }
        });
    }
}

static VOTED: AtomicU32 = AtomicU32::new(0);

fn flat(c: &[Cell]) -> &[f32] {
    // SAFETY: [f32; 4] is four f32s in a row.
    unsafe { core::slice::from_raw_parts(c.as_ptr() as *const f32, c.len() * 4) }
}

/// Fill the `hole` cells of a picture `w` by `h` (red, green, blue and a spare that stays
/// nothing) from the rest of it. `seed` picks the random guesses (another seed, another
/// fill). Returns false if there was nothing to copy from (the hole is then filled smoothly).
pub fn complete(img: &mut [Cell], w: usize, h: usize, hole: &[bool], seed: u32) -> bool {
    // The copies, halved while the hole is still more than a couple of patches across.
    let mut levels = vec![Level { w, h, img: img[..w * h].to_vec(), hole: hole[..w * h].to_vec() }];
    loop {
        let l = levels.last().unwrap();
        if l.hole_size() <= 3 * (2 * R as usize + 1) || l.w.min(l.h) < 8 * R as usize || levels.len() >= 8 {
            break;
        }
        let half = l.half();
        levels.push(half);
    }
    // The smallest: the hole filled smoothly to start.
    {
        let l = levels.last_mut().unwrap();
        if l.hole.iter().all(|&h| h) {
            return false;
        }
        let mut x = l.img.clone();
        Fill::new(l.w, l.h, &l.hole).solve(&mut x, None, 0.5, 30);
        l.img = x;
    }
    let mut copied = false;
    let mut prev: Option<(usize, usize, Vec<u32>)> = None;
    for li in (0..levels.len()).rev() {
        let (lw, lh) = (levels[li].w, levels[li].h);
        let (cur, to) = {
        let mut cur = levels[li].img.clone();
        let mut work = Work::new(&levels[li]);
        if work.sources.is_empty() || work.targets.is_empty() {
            prev = None;
            levels[li].img = cur;
            continue;
        }
        let mut rng = super::seq::Pcg(seed.wrapping_add(li as u32 * 7919));
        let m = Matches { to: (0..lw * lh).map(|_| AtomicU32::new(NONE)).collect(), unlike: (0..lw * lh).map(|_| AtomicU32::new(f32::MAX.to_bits())).collect() };
        // Start from the smaller copy's matches (twice as far, and the cell's place within
        // its four), else at random.
        let finer = prev.is_some();
        for &t in &work.targets {
            let (x, y) = unpack(t);
            let guess = prev.as_ref().and_then(|(pw, ph, to)| {
                let (cx, cy) = (x / 2, y / 2);
                if cx >= *pw || cy >= *ph {
                    return None;
                }
                let v = to[cy * pw + cx];
                (v != NONE).then(|| unpack(v)).map(|(sx, sy)| (2 * sx + x % 2, 2 * sy + y % 2)).filter(|&(sx, sy)| sx < lw && sy < lh && work.ok[sy * lw + sx])
            });
            let s = guess.unwrap_or_else(|| unpack(work.sources[rng.next_u32() as usize % work.sources.len()]));
            m.to[y * lw + x].store(pack(s.0, s.1), Relaxed);
        }
        // A bigger copy's hole starts as the smaller one's answer, cell for cell.
        if finer {
            let small = &levels[li + 1];
            for k in 0..lw * lh {
                if levels[li].hole[k] {
                    let (x, y) = (k % lw, k / lw);
                    cur[k] = small.img[(y / 2).min(small.h - 1) * small.w + (x / 2).min(small.w - 1)];
                }
            }
        }
        let rounds = if li == 0 { 3 } else if !finer { 6 } else { 4 };
        if li < 8 {
            for (k, v) in [lw, lh, work.targets.len(), work.sources.len(), 0].iter().enumerate() {
                LAST[li][k].store(*v as u32, Relaxed);
            }
        }
        for round in 0..rounds {
            // (The smallest copy's first round looks only at what's known round the hole.)
            work.known_only = !finer && round == 0;
            // How unlike each patch is now from its match (the picture changed).
            for &t in &work.targets {
                let (x, y) = unpack(t);
                let s = unpack(m.to[y * lw + x].load(Relaxed));
                m.unlike[y * lw + x].store(work.unlike(&cur, (x, y), s, f32::MAX).to_bits(), Relaxed);
            }
            if finer && round == 0 {
                // First a vote from where the smaller copy's matches point, at this size.
                work.vote(&m, &mut cur);
            }
            work.improve(&m, &cur, false, seed.wrapping_add((li * 31 + round * 2) as u32));
            work.improve(&m, &cur, true, seed.wrapping_add((li * 31 + round * 2 + 1) as u32));
            VOTED.store(0, Relaxed);
            work.vote(&m, &mut cur);
            if li < 8 {
                LAST[li][4].store(VOTED.load(Relaxed), Relaxed);
            }
            copied = true;
        }
        if li == 0 {
            // The edge blended: what the patches say the ring round the hole would be, less
            // what it is, spread smoothly over the hole and added.
            let usual = work.usual(&m);
            let hole = &levels[0].hole;
            let mut x = vec![[0.0f32; 4]; lw * lh];
            for k in 0..lw * lh {
                let (i, j) = (k % lw, k / lw);
                let next = (i > 0 && hole[k - 1]) || (i + 1 < lw && hole[k + 1]) || (j > 0 && hole[k - lw]) || (j + 1 < lh && hole[k + lw]);
                if !hole[k] && next {
                    if let Some(v) = work.vote_cell(&m, cur.as_ptr(), i, j, usual) {
                        x[k] = [cur[k][0] - v[0], cur[k][1] - v[1], cur[k][2] - v[2], 0.0];
                    }
                }
            }
            Fill::new(lw, lh, hole).solve(&mut x, None, 0.05, 30);
            for k in 0..lw * lh {
                if hole[k] {
                    for c in 0..3 {
                        cur[k][c] += x[k][c];
                    }
                }
            }
        }
        (cur, m.to.iter().map(|a| a.load(Relaxed)).collect())
        };
        prev = Some((lw, lh, to));
        levels[li].img = cur;
    }
    for k in 0..w * h {
        if hole[k] {
            img[k] = levels[0].img[k];
        }
    }
    copied
}
