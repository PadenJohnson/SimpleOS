//! Finding a point's neighbours quickly: the points sorted into square cells as wide as the
//! distance asked about (counted, then placed: a counting sort), so a point's neighbours are
//! in its own cell and the eight round it. What the liquid's thousands of drops need, each
//! looking at the few dozen near it many times a step.

use alloc::vec;
use alloc::vec::Vec;

pub struct Grid {
    cell: f32,
    nx: usize,
    ny: usize,
    /// Where each cell's points start in `order` (one more at the end).
    start: Vec<u32>,
    order: Vec<u32>,
}

impl Grid {
    pub fn new() -> Grid {
        Grid { cell: 1.0, nx: 1, ny: 1, start: vec![0; 2], order: Vec::new() }
    }

    fn cell_of(&self, x: f32, y: f32) -> (usize, usize) {
        let cx = ((x / self.cell) as i32).clamp(0, self.nx as i32 - 1) as usize;
        let cy = ((y / self.cell) as i32).clamp(0, self.ny as i32 - 1) as usize;
        (cx, cy)
    }

    /// Sort `pts` (in 0..w by 0..h; outside, they go in the nearest cell) into cells `cell`
    /// wide.
    pub fn build(&mut self, pts: &[[f32; 2]], w: f32, h: f32, cell: f32) {
        self.cell = cell.max(1e-6);
        self.nx = ((w / self.cell) as usize + 1).max(1);
        self.ny = ((h / self.cell) as usize + 1).max(1);
        let n = self.nx * self.ny;
        self.start.clear();
        self.start.resize(n + 1, 0);
        for p in pts {
            let (cx, cy) = self.cell_of(p[0], p[1]);
            self.start[cy * self.nx + cx + 1] += 1;
        }
        for k in 0..n {
            self.start[k + 1] += self.start[k];
        }
        let mut fill = self.start.clone();
        self.order.clear();
        self.order.resize(pts.len(), 0);
        for (i, p) in pts.iter().enumerate() {
            let (cx, cy) = self.cell_of(p[0], p[1]);
            let k = cy * self.nx + cx;
            self.order[fill[k] as usize] = i as u32;
            fill[k] += 1;
        }
    }

    /// `f(j)` for every point in the cell of (x, y) and the eight round it (those within a
    /// cell's width are among them; the caller checks the distance).
    #[inline]
    pub fn near(&self, x: f32, y: f32, mut f: impl FnMut(usize)) {
        let (cx, cy) = self.cell_of(x, y);
        for gy in cy.saturating_sub(1)..=(cy + 1).min(self.ny - 1) {
            let row = gy * self.nx;
            let (a, b) = (row + cx.saturating_sub(1), row + (cx + 1).min(self.nx - 1));
            for &j in &self.order[self.start[a] as usize..self.start[b + 1] as usize] {
                f(j as usize);
            }
        }
    }
}

impl Default for Grid {
    fn default() -> Self {
        Self::new()
    }
}
