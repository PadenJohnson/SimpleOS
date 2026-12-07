//! Breaking a paragraph into lines the way TeX does (Knuth and Plass, "Breaking paragraphs
//! into lines", 1981): every way of breaking it is weighed at once, so a tight line early on
//! can be traded for even spacing all through, instead of filling each line as full as it
//! goes and leaving the gaps to fall where they may. Justified text then has no rivers of
//! wide spaces next to cramped lines, and a hyphen is taken only where it helps.
//!
//! The paragraph is boxes (words or their pieces), glue (spaces, which may stretch and
//! shrink) and penalties (places a break may go at a cost, such as a hyphen). Each line's
//! badness is how far its spaces are stretched or squeezed, cubed; its demerits add the
//! line's own cost and its break's, squared, and more for two hyphens running or a very loose
//! line next to a tight one. The best set of breaks is found by dynamic programming over the
//! breaks still possible ("active"), dropping any whose line would be too wide.
//!
//! Only `core` and `alloc`.

use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    /// Something that keeps its width (a word, or a piece of one).
    Box(f32),
    /// A space: its width, and how much it may stretch and shrink.
    Glue { w: f32, stretch: f32, shrink: f32 },
    /// A place a line may end, its cost (`FORCE` or less: it must; `NEVER` or more: it
    /// mustn't), and the width it adds there (a hyphen); `flagged` for hyphens.
    Penalty { w: f32, cost: f32, flagged: bool },
}

/// A penalty that forces a break, and one that forbids it.
pub const FORCE: f32 = -10_000.0;
pub const NEVER: f32 = 10_000.0;

/// What a line costs beyond its spacing, and the extra for two hyphens running and for
/// neighbouring lines of very different tightness (TeX's \linepenalty, \doublehyphendemerits,
/// \adjdemerits).
const LINE: f32 = 10.0;
const DOUBLE_HYPHEN: f32 = 3000.0;
const MISMATCH: f32 = 100.0;
/// And for a hyphen on the line before the last (TeX's \finalhyphendemerits): a word's last
/// few letters alone on the paragraph's last line.
const FINAL_HYPHEN: f32 = 5000.0;

/// A line: the item it ends at (a glue or a penalty, not drawn), and how far its spaces
/// stretch (above 0, as parts of their stretch) or shrink (below 0, of their shrink).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub end: usize,
    pub ratio: f32,
}

#[derive(Clone, Copy)]
struct Node {
    /// The item broken at (`usize::MAX`: the paragraph's start), the line number after it.
    at: usize,
    line: usize,
    /// Sums of widths, stretch and shrink up to just after the break.
    w: f32,
    y: f32,
    z: f32,
    demerits: f32,
    fitness: u8,
    /// The node before it in the best way to here.
    prev: Option<usize>,
    flagged: bool,
    ratio: f32,
}

/// The best breaks for `items` with lines `width(line number)` wide, stretching spaces up to
/// `tolerance` times their stretch (1 is TeX's usual; more allows looser lines). The items
/// should end with a forced break (the paragraph's end: glue that stretches without end,
/// then `FORCE`). None if no breaks keep within the tolerance.
pub fn breaks(items: &[Item], width: &dyn Fn(usize) -> f32, tolerance: f32) -> Option<Vec<Line>> {
    // As TeX: the tolerance asked for, then a looser one, then whatever it takes (a line too
    // wide where a word doesn't fit any other way).
    pass(items, width, tolerance, false).or_else(|| pass(items, width, tolerance.max(1.0) * 5.0, false)).or_else(|| pass(items, width, f32::INFINITY, true))
}

fn pass(items: &[Item], width: &dyn Fn(usize) -> f32, tolerance: f32, last: bool) -> Option<Vec<Line>> {
    let mut nodes: Vec<Node> = alloc::vec![Node { at: usize::MAX, line: 0, w: 0.0, y: 0.0, z: 0.0, demerits: 0.0, fitness: 1, prev: None, flagged: false, ratio: 0.0 }];
    let mut active: Vec<usize> = alloc::vec![0];
    let (mut sw, mut sy, mut sz) = (0.0f32, 0.0f32, 0.0f32);
    for (i, item) in items.iter().enumerate() {
        let (can_break, pen, pen_w, flagged) = match *item {
            Item::Box(_) => (false, 0.0, 0.0, false),
            // A space can be broken at only after a box.
            Item::Glue { .. } => (i > 0 && matches!(items[i - 1], Item::Box(_)), 0.0, 0.0, false),
            Item::Penalty { w, cost, flagged } => (cost < NEVER, cost, w, flagged),
        };
        if can_break {
            // The best line ending here from each break still possible, by how tight it is:
            // (demerits, the node it starts from, its ratio).
            let mut best: [Option<(f32, usize, f32)>; 4] = [None; 4];
            let was = active.clone();
            active.retain(|&from| {
                let a = nodes[from];
                let line_w = width(a.line);
                let len = sw - a.w + pen_w;
                let ratio = if len < line_w {
                    let st = sy - a.y;
                    if st > 0.0 { (line_w - len) / st } else { f32::INFINITY }
                } else if len > line_w {
                    let sh = sz - a.z;
                    if sh > 0.0 { (line_w - len) / sh } else { f32::NEG_INFINITY }
                } else {
                    0.0
                };
                if (-1.0..=tolerance).contains(&ratio) {
                    let r = ratio.abs();
                    let bad = 100.0 * r * r * r;
                    let lb = (LINE + bad) * (LINE + bad);
                    let mut d = if pen >= 0.0 {
                        lb + pen * pen
                    } else if pen > FORCE {
                        lb - pen * pen
                    } else {
                        lb
                    };
                    if flagged && a.flagged {
                        d += DOUBLE_HYPHEN;
                    }
                    if pen <= FORCE && a.flagged && a.at != usize::MAX && matches!(items[a.at], Item::Penalty { flagged: true, w, .. } if w > 0.0) {
                        d += FINAL_HYPHEN;
                    }
                    let fitness: u8 = if ratio < -0.5 {
                        0
                    } else if ratio <= 0.5 {
                        1
                    } else if ratio <= 1.0 {
                        2
                    } else {
                        3
                    };
                    if fitness.abs_diff(a.fitness) > 1 {
                        d += MISMATCH;
                    }
                    let total = a.demerits + d;
                    let slot = &mut best[fitness as usize];
                    if slot.map_or(true, |(t, _, _)| total < t) {
                        *slot = Some((total, from, ratio));
                    }
                }
                // Too tight already, or a forced break: no line can start there any more.
                !(ratio < -1.0 || pen <= FORCE)
            });
            // Whatever it takes: with nothing left, a line too wide from the latest break.
            if last && active.is_empty() && best.iter().all(|b| b.is_none()) {
                if let Some(&from) = was.last() {
                    best[0] = Some((nodes[from].demerits + 1e6, from, -1.0));
                }
            }
            // The sums just after the break: the spaces and penalties that follow it up to
            // the next box are dropped at the start of the next line.
            let (mut aw, mut ay, mut az) = (sw, sy, sz);
            for (j, it) in items.iter().enumerate().skip(i) {
                match *it {
                    Item::Box(_) => break,
                    Item::Glue { w, stretch, shrink } => {
                        aw += w;
                        ay += stretch;
                        az += shrink;
                    }
                    Item::Penalty { cost, .. } if cost <= FORCE && j > i => break,
                    Item::Penalty { .. } => {}
                }
            }
            for (fitness, slot) in best.iter().enumerate() {
                if let Some((total, from, ratio)) = *slot {
                    nodes.push(Node { at: i, line: nodes[from].line + 1, w: aw, y: ay, z: az, demerits: total, fitness: fitness as u8, prev: Some(from), flagged, ratio });
                    active.push(nodes.len() - 1);
                }
            }
            if active.is_empty() {
                return None;
            }
        }
        match *item {
            Item::Glue { w, stretch, shrink } => {
                sw += w;
                sy += stretch;
                sz += shrink;
            }
            Item::Box(w) => sw += w,
            Item::Penalty { .. } => {}
        }
    }
    // The best way to the end.
    let end = items.len().checked_sub(1)?;
    let last = active.iter().copied().filter(|&n| nodes[n].at == end).min_by(|&a, &b| nodes[a].demerits.partial_cmp(&nodes[b].demerits).unwrap_or(core::cmp::Ordering::Equal))?;
    let mut out = Vec::new();
    let mut n = Some(last);
    while let Some(k) = n {
        if nodes[k].at == usize::MAX {
            break;
        }
        out.push(Line { end: nodes[k].at, ratio: nodes[k].ratio });
        n = nodes[k].prev;
    }
    out.reverse();
    Some(out)
}

/// A paragraph's words as items: `words` are (width, the width of a hyphen if it can be
/// broken after it without a space, else None) pieces, `space` follows each piece that ends
/// a word. Spaces stretch by half and shrink by a third (TeX's for a typical font); a hyphen
/// costs 50. The paragraph ends with glue that stretches without end and a forced break.
pub fn items(pieces: &[(f32, Option<f32>, bool)], space: f32) -> Vec<Item> {
    let mut out = Vec::with_capacity(pieces.len() * 2 + 2);
    for (k, &(w, hyphen, word_end)) in pieces.iter().enumerate() {
        out.push(Item::Box(w));
        let last = k + 1 == pieces.len();
        if last {
            break;
        }
        if word_end {
            out.push(Item::Glue { w: space, stretch: space / 2.0, shrink: space / 3.0 });
        } else if let Some(h) = hyphen {
            out.push(Item::Penalty { w: h, cost: 50.0, flagged: true });
        }
    }
    out.push(Item::Penalty { w: 0.0, cost: NEVER, flagged: false });
    out.push(Item::Glue { w: 0.0, stretch: 1e6, shrink: 0.0 });
    out.push(Item::Penalty { w: 0.0, cost: FORCE, flagged: false });
    out
}
