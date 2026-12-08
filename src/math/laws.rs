//! The laws anything that moves must keep, as sums to watch: whatever simulates moving
//! things can be checked against them without knowing how it works, and a mistake in it
//! shows as a law broken, usually at once.
//!
//! - **Momentum** (mass times velocity, added up) changes only by what pushes from
//!   outside: nothing pushing, it stays; under gravity it grows by weight times time.
//! - **Turning's momentum** (about any fixed point) likewise.
//! - **Energy** (of going, of turning, of height) is kept by things that only bounce
//!   perfectly, and otherwise only goes down: rubbing, bouncing less than perfectly and
//!   coming to rest take it out, and nothing that merely touches puts it in. A pile that
//!   gains energy is wrong, whatever the reason; this is the check that would have caught
//!   every fault found while the solid bodies were written.
//!
//! Each law goes with a sameness (Noether): the same wherever the scene stands
//! (momentum), whichever way it faces (turning), whenever it starts (energy). So the
//! other half of the checks is to run a scene again moved, turned, mirrored, in other
//! units or with its bodies in another order, and see the same thing happen
//! (`tools/mathtest` does both for `rigid3`).
//!
//! `Tally` is the sums; `Watch` follows them over a run and remembers the worst; `ease`
//! is the brake an engine may keep for the day something still goes wrong (energy the
//! laws don't allow is taken out of the motion within a group, its momentum untouched).

pub type V3 = [f64; 3];

/// One moving thing, as the laws see it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Part {
    pub mass: f64,
    pub pos: V3,
    pub vel: V3,
    /// Its turning's momentum about its own middle (inertia times spin), and its turning's
    /// energy (half the spin times that).
    pub turning: V3,
    pub turning_energy: f64,
}

/// The sums over all the parts.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tally {
    pub mass: f64,
    /// Mass times place, added up (divide by `mass` for the middle).
    pub moment: V3,
    pub momentum: V3,
    /// Turning's momentum about the origin.
    pub turning: V3,
    /// Energy of going and turning; and of height (against `gravity`).
    pub moving: f64,
    pub height: f64,
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn size(a: V3) -> f64 {
    libm::sqrt(dot(a, a))
}

pub fn tally(parts: impl IntoIterator<Item = Part>, gravity: V3) -> Tally {
    let mut t = Tally::default();
    for p in parts {
        t.mass += p.mass;
        let l = cross(p.pos, p.vel);
        for k in 0..3 {
            t.moment[k] += p.mass * p.pos[k];
            t.momentum[k] += p.mass * p.vel[k];
            t.turning[k] += p.mass * l[k] + p.turning[k];
        }
        t.moving += 0.5 * p.mass * dot(p.vel, p.vel) + p.turning_energy;
        t.height -= p.mass * dot(gravity, p.pos);
    }
    t
}

impl Tally {
    pub fn energy(&self) -> f64 {
        self.moving + self.height
    }

    /// The middle of the mass.
    pub fn centre(&self) -> V3 {
        if self.mass > 0.0 {
            [self.moment[0] / self.mass, self.moment[1] / self.mass, self.moment[2] / self.mass]
        } else {
            [0.0; 3]
        }
    }

    /// The energy of the motion within the whole (what's left when its going as one is
    /// taken away): what touching can turn into heat.
    pub fn inner(&self) -> f64 {
        if self.mass > 0.0 {
            self.moving - 0.5 * dot(self.momentum, self.momentum) / self.mass
        } else {
            0.0
        }
    }
}

/// The sums followed over a run.
#[derive(Clone, Copy, Debug, Default)]
pub struct Watch {
    first: Option<Tally>,
    last: Option<Tally>,
    /// The most the energy rose in one step, as a share of the most energy there has been
    /// (0: it never rose).
    pub worst_gain: f64,
    /// The most there has been.
    pub most: f64,
    pub steps: u32,
}

impl Watch {
    pub fn new() -> Watch {
        Watch::default()
    }

    /// The sums after another step.
    pub fn see(&mut self, t: Tally) {
        if self.first.is_none() {
            self.first = Some(t);
        }
        // (Against the energy of motion and the height lost so far: what there is to gain
        // from.)
        let scale = t.moving.abs().max(self.most).max(1e-300);
        if let Some(l) = self.last {
            let gain = t.energy() - l.energy();
            self.most = self.most.max(l.moving.abs()).max((l.height - t.height).abs());
            let scale = scale.max(self.most);
            if gain > 0.0 {
                self.worst_gain = self.worst_gain.max(gain / scale);
            }
        }
        self.most = self.most.max(t.moving.abs());
        self.last = Some(t);
        self.steps += 1;
    }

    /// How far the momentum has moved from where it began, as a share of `scale` (a
    /// momentum that's typical of the scene: a mass times a speed).
    pub fn momentum_drift(&self, scale: f64) -> f64 {
        match (self.first, self.last) {
            (Some(a), Some(b)) => size([b.momentum[0] - a.momentum[0], b.momentum[1] - a.momentum[1], b.momentum[2] - a.momentum[2]]) / scale.max(1e-300),
            _ => 0.0,
        }
    }

    /// The same for turning's momentum (about the origin).
    pub fn turning_drift(&self, scale: f64) -> f64 {
        match (self.first, self.last) {
            (Some(a), Some(b)) => size([b.turning[0] - a.turning[0], b.turning[1] - a.turning[1], b.turning[2] - a.turning[2]]) / scale.max(1e-300),
            _ => 0.0,
        }
    }

    /// The energy now as a share of the energy at the start.
    pub fn energy_kept(&self) -> f64 {
        match (self.first, self.last) {
            (Some(a), Some(b)) if a.energy().abs() > 1e-300 => b.energy() / a.energy(),
            _ => 1.0,
        }
    }
}

/// The brake. A group of things that touch only each other and what doesn't move had
/// `before` (energy of motion and of height) and now has `now`; `inner` of its energy of
/// motion is motion within the group. If it has more energy than it had (more than
/// `slack` of it), returns what to multiply every velocity within the group by (each
/// thing's velocity less the group's, and its spin) to give the extra back: the group's
/// momentum is untouched. None when the law is kept.
pub fn ease(before: f64, now: f64, inner: f64, slack: f64) -> Option<f64> {
    let extra = now - before;
    if extra <= slack || inner <= 0.0 {
        return None;
    }
    Some(libm::sqrt(((inner - extra) / inner).max(0.0)))
}
