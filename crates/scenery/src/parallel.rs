//! Work that is shared by all processor cores.

use std::convert::Infallible;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::ScopedJoinHandle;

/// Does something with each of them on all processor cores. The results are in their order.
pub fn side_by_side<T: Sync, R: Send, E: Send>(
    all: &[T],
    work: impl Fn(&T) -> Result<R, E> + Sync,
) -> Result<Vec<R>, E> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    let one_after_the_other = || {
        while let Some((index, one)) = {
            let index = next.fetch_add(1, Ordering::Relaxed);
            all.get(index).map(|one| (index, one))
        } {
            let result = work(one);
            let mut done = done.lock().unwrap_or_else(PoisonError::into_inner);
            done.push((index, result));
        }
    };
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads.min(all.len()) {
            scope.spawn(one_after_the_other);
        }
    });
    let mut done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    done.sort_unstable_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

/// As [`side_by_side`], for work that cannot fail.
pub fn all_side_by_side<T: Sync, R: Send>(all: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let Ok(results) = side_by_side(all, |one| Ok::<_, Infallible>(work(one)));
    results
}

/// What a thread came back with. If it panicked, the panic goes on here.
pub fn joined<T>(thread: ScopedJoinHandle<'_, T>) -> T {
    let result = thread.join();
    result.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_keep_their_order_and_the_first_error_counts() {
        let all: Vec<u32> = (0..500).collect();
        let doubled = side_by_side(&all, |n| Ok::<_, u32>(n * 2)).unwrap();
        assert!(doubled.iter().zip(&all).all(|(double, n)| *double == n * 2));
        let failed = side_by_side(&all, |n| if n % 100 == 50 { Err(*n) } else { Ok(()) });
        assert_eq!(failed, Err(50));
        assert_eq!(side_by_side(&[], |n: &u32| Ok::<_, ()>(*n)), Ok(vec![]));
    }
}
