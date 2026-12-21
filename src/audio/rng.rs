//! The seeded generator of .NET's `System.Random` (Knuth's subtractive method).
//! Built-in sounds were designed with it, so keeping it makes them sound exactly as before.

pub struct Rng {
    seeds: [i32; 56],
    next: usize,
    nextp: usize,
}

impl Rng {
    pub fn new(seed: i32) -> Self {
        let mut seeds = [0i32; 56];
        let mut mj = 161_803_398 - seed.saturating_abs();
        seeds[55] = mj;
        let mut mk = 1i32;
        let mut ii = 0usize;
        for _ in 1..55 {
            ii += 21;
            if ii >= 55 {
                ii -= 55;
            }
            seeds[ii] = mk;
            mk = wrap(mj.wrapping_sub(mk));
            mj = seeds[ii];
        }
        for _ in 1..5 {
            for i in 1..56 {
                let mut n = i + 30;
                if n >= 55 {
                    n -= 55;
                }
                seeds[i] = wrap(seeds[i].wrapping_sub(seeds[1 + n]));
            }
        }
        Self { seeds, next: 0, nextp: 21 }
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        self.next = if self.next + 1 >= 56 { 1 } else { self.next + 1 };
        self.nextp = if self.nextp + 1 >= 56 { 1 } else { self.nextp + 1 };
        let mut value = self.seeds[self.next].wrapping_sub(self.seeds[self.nextp]);
        if value == i32::MAX {
            value -= 1;
        }
        let value = wrap(value);
        self.seeds[self.next] = value;
        value as f64 * (1.0 / i32::MAX as f64)
    }

    /// Uniform in [-1, 1).
    pub fn noise(&mut self) -> f64 {
        self.unit() * 2.0 - 1.0
    }
}

fn wrap(value: i32) -> i32 {
    if value < 0 {
        value.wrapping_add(i32::MAX)
    } else {
        value
    }
}
