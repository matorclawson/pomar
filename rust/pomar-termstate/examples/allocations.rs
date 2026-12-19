//! Run single-threaded. Only this example uses an instrumented allocator.
use pomar_termstate::grid::Grid;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
static CALLS: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
struct Count;
#[global_allocator]
static ALLOC: Count = Count;
// SAFETY: unchanged pointers and layouts are delegated to System. Counters
// are atomic and neither log nor allocate in the allocator.
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            CALLS.fetch_add(1, Relaxed);
            LIVE.fetch_add(layout.size(), Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(p, layout) }
    }
}
fn main() {
    let start = LIVE.load(Relaxed);
    let mut g = Grid::new(200, 50, 6).unwrap();
    let storage = LIVE.load(Relaxed) - start;
    g.feed(b"\x1b[?1049h");
    let both = LIVE.load(Relaxed) - start;
    g.feed(b"\x1b[?1049l");
    let mut line = b"\x1b[38;2;255;128;64;48;2;31;63;127m".to_vec();
    line.extend([b'A'; 200]);
    line.extend(b"\r\n");
    for _ in 0..100 {
        g.feed(&line);
    }
    let before = CALLS.load(Relaxed);
    for _ in 0..10000 {
        g.feed(&line)
    }
    let calls = CALLS.load(Relaxed) - before;
    std::hint::black_box(&g);
    println!("200x50 initial grid requested heap bytes={storage}, both screens={both}, warmed 10000 RGB lines, 2000000 glyphs, allocation calls={calls}");
    assert_eq!(calls, 0);
}
