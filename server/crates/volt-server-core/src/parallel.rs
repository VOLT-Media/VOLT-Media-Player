//! Doing several slow things at once on plain threads, with a bound on how many.

use std::sync::atomic::{AtomicUsize, Ordering};

use parking_lot::{Condvar, Mutex};

/// Runs `work` on every item, at most `workers` at a time. Results keep the order of
/// `items`.
pub fn map_concurrently<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let workers = workers.min(items.len());
    if workers <= 1 {
        return items.iter().map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let take_items = || {
        let mut done = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(index) else {
                return done;
            };
            done.push((index, work(item)));
        }
    };
    let mut results = std::thread::scope(|scope| {
        let threads = (0..workers)
            .map(|_| scope.spawn(take_items))
            .collect::<Vec<_>>();
        threads
            .into_iter()
            .flat_map(|thread| {
                thread
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect::<Vec<_>>()
    });
    results.sort_unstable_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

/// Lets a fixed number of threads through at a time.
#[derive(Debug)]
pub struct Gate {
    free: Mutex<usize>,
    left: Condvar,
}

/// A place inside a [`Gate`], given back when dropped.
#[derive(Debug)]
pub struct GatePass<'a>(&'a Gate);

impl Gate {
    pub fn new(places: usize) -> Self {
        Self {
            free: Mutex::new(places.max(1)),
            left: Condvar::new(),
        }
    }

    /// Waits for a free place.
    pub fn enter(&self) -> GatePass<'_> {
        let mut free = self.free.lock();
        self.left.wait_while(&mut free, |free| *free == 0);
        *free -= 1;
        GatePass(self)
    }
}

impl Drop for GatePass<'_> {
    fn drop(&mut self) {
        *self.0.free.lock() += 1;
        self.0.left.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn results_keep_their_order_and_the_bounds_hold() {
        let gate = Gate::new(2);
        let (working, inside) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let (most_working, most_inside) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let enter = |now: &AtomicUsize, most: &AtomicUsize| {
            most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(5));
        };
        let items = (0..40).collect::<Vec<_>>();
        let doubled = map_concurrently(&items, 5, |item| {
            enter(&working, &most_working);
            {
                let _pass = gate.enter();
                enter(&inside, &most_inside);
                inside.fetch_sub(1, Ordering::SeqCst);
            }
            working.fetch_sub(1, Ordering::SeqCst);
            item * 2
        });
        assert_eq!(doubled, (0..40).map(|item| item * 2).collect::<Vec<_>>());
        assert!((2..=5).contains(&most_working.into_inner()));
        assert_eq!(most_inside.into_inner(), 2);
        assert!(map_concurrently(&[] as &[u8], 5, |item| *item).is_empty());
    }
}
