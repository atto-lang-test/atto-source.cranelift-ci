//! Host storage for the shared Atto counter. The caller owns the reservation
//! and worker slots. Guest handle admission and import lowering are separate.
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

#[repr(align(128))]
struct Cell(AtomicU64);

pub struct Counter<T> {
    // Active width in low 16 bits, retained extent in high 16 bits.
    layout: AtomicU32,
    cells: Box<[Cell]>,
    kind: std::marker::PhantomData<T>,
}

impl<T> Counter<T> {
    /// Reserve all cells before publication, initially using just slot zero.
    pub fn new(capacity: usize) -> Option<Self> {
        if !(1..=4096).contains(&capacity) {
            return None;
        }
        let mut cells = Vec::new();
        cells.try_reserve_exact(capacity).ok()?;
        cells.resize_with(capacity, || Cell(AtomicU64::new(0)));
        Some(Self {
            layout: AtomicU32::new((1 << 16) | 1),
            cells: cells.into_boxed_slice(),
            kind: std::marker::PhantomData,
        })
    }

    #[must_use]
    pub fn set_parallelism(&self, width: i64) -> bool {
        if !(1..=self.cells.len() as i64).contains(&width) {
            return false;
        }
        let width = width as u32;
        // Resizing only changes routing. No cell is replaced or deallocated.
        self.layout
            .try_update(Relaxed, Relaxed, |old| {
                Some(((old >> 16).max(width) << 16) | width)
            })
            .is_ok()
    }

    pub fn retained_shards(&self) -> usize {
        (self.layout.load(Relaxed) >> 16) as usize
    }

    fn local(&self, worker: usize) -> &AtomicU64 {
        let active = (self.layout.load(Relaxed) & 0xffff) as usize;
        &self.cells[worker % active].0
    }

    fn sample(&self, index: usize) -> Option<u64> {
        (index < self.retained_shards()).then(|| self.cells[index].0.load(Relaxed))
    }
}

impl Counter<i64> {
    // Signed and unsigned inputs share the same modulo-2^64 representation.
    pub fn add(&self, worker: usize, delta: i64) {
        self.local(worker).fetch_add(delta as u64, Relaxed);
    }

    pub fn load_shard(&self, index: usize) -> Option<i64> {
        self.sample(index).map(|word| word as i64)
    }
}

impl Counter<f64> {
    pub fn add(&self, worker: usize, delta: f64) {
        let cell = self.local(worker);
        let mut old = cell.load(Relaxed);
        loop {
            let new = (f64::from_bits(old) + delta).to_bits();
            match cell.compare_exchange_weak(old, new, Relaxed, Relaxed) {
                Ok(_) => return,
                Err(actual) => old = actual,
            }
        }
    }

    pub fn load_shard(&self, index: usize) -> Option<f64> {
        self.sample(index).map(f64::from_bits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_widths_and_retired_cells() {
        assert!(Counter::<i64>::new(0).is_none());
        assert!(Counter::<i64>::new(4097).is_none());
        let c = Counter::<i64>::new(4).unwrap();
        assert_eq!(c.load_shard(1), None);
        assert!(c.set_parallelism(4));
        c.add(3, i64::MAX);
        c.add(3, 1);
        assert!(c.set_parallelism(1));
        for width in [-1, 0, 5, 1 << 32] {
            assert!(!c.set_parallelism(width));
        }
        c.add(3, -1);
        assert_eq!(c.load_shard(0), Some(-1));
        assert_eq!(c.load_shard(3), Some(i64::MIN));
        assert_eq!(c.load_shard(4), None);
    }

    #[test]
    fn concurrent_writers_readers_and_resizers() {
        let c = Counter::<i64>::new(8).unwrap();
        let f = Counter::<f64>::new(8).unwrap();
        let start = std::sync::Barrier::new(10);
        let sum = || {
            (0..c.retained_shards())
                .map(|i| c.load_shard(i).unwrap())
                .sum::<i64>()
        };
        std::thread::scope(|scope| {
            for slot in 0..8 {
                let (c, f, start) = (&c, &f, &start);
                scope.spawn(move || {
                    start.wait();
                    for _ in 0..10000 {
                        c.add(slot, 1);
                        f.add(slot, 0.25);
                    }
                });
            }
            for width in [4, 8] {
                let (c, f, start) = (&c, &f, &start);
                scope.spawn(move || {
                    start.wait();
                    for _ in 0..2000 {
                        assert!(c.set_parallelism(width) && f.set_parallelism(width));
                        assert!((0..=80000).contains(&sum()));
                        assert!(c.set_parallelism(1) && f.set_parallelism(1));
                    }
                });
            }
        });
        assert_eq!(c.retained_shards(), 8);
        assert_eq!(sum(), 80000);
        assert_eq!(
            (0..8).map(|i| f.load_shard(i).unwrap()).sum::<f64>(),
            20000.0
        );
    }
}
