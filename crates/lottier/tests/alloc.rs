//! Rendering a frame a second time allocates nothing: every buffer is kept in the `Player`
//! (planning.md §3.7). A counting allocator counts the allocations this thread makes.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use lottier::{Composition, PixelFormat, Player, Surface};

struct Counting;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static COUNT: Cell<usize> = const { Cell::new(0) };
}

fn note() {
    // `try_with`: thread-local storage may be gone while a thread shuts down.
    let _ = COUNTING.try_with(|on| {
        if on.get() {
            let _ = COUNT.try_with(|n| n.set(n.get() + 1));
        }
    });
}

// SAFETY: forwards every call to the system allocator unchanged; only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: the caller's contract is passed on unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as above.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: as above.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note();
        // SAFETY: as above.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Allocations made by `f` on this thread.
fn count(f: impl FnOnce()) -> usize {
    COUNT.with(|n| n.set(0));
    COUNTING.with(|on| on.set(true));
    f();
    COUNTING.with(|on| on.set(false));
    COUNT.with(Cell::get)
}

#[test]
fn a_second_render_allocates_nothing() {
    // Every kind of command: fills (both rules), strokes with dashes, gradients of both kinds,
    // nested groups, a group layer, a blend-mode layer, a solid layer and a letterboxed clip.
    let shapes = r#"
      {"ty":"gr","it":[
        {"ty":"rc","p":{"k":[30,30]},"s":{"k":[30,20]},"r":{"k":4}},
        {"ty":"el","p":{"k":[45,35]},"s":{"k":[20,30]}},
        {"ty":"st","c":{"k":[0,0,1,1]},"o":{"k":100},"w":{"k":3},"lc":2,"lj":1,"ml":4,
         "d":[{"n":"d","v":{"k":4}},{"n":"g","v":{"k":2}},{"n":"o","v":{"k":1}}]},
        {"ty":"fl","c":{"k":[1,0,0,1]},"o":{"k":80},"r":2},
        {"ty":"tr","o":{"k":60},"r":{"k":15}}]},
      {"ty":"sr","sy":1,"p":{"k":[20,50]},"or":{"k":12},"os":{"k":0},"ir":{"k":5},"is":{"k":0},"r":{"k":0},"pt":{"k":5}},
      {"ty":"gf","o":{"k":100},"r":1,"t":1,"s":{"k":[0,0]},"e":{"k":[64,0]},"g":{"p":2,"k":{"k":[0,1,0,0,1,0,0,1]}}},
      {"ty":"gs","o":{"k":100},"w":{"k":2},"lc":1,"lj":2,"t":2,"s":{"k":[32,32]},"e":{"k":[50,32]},"h":{"k":30},"a":{"k":10},
       "g":{"p":2,"k":{"k":[0,1,1,0,1,0,1,1,0,1,1,0.2]}}}
    "#;
    let json = format!(
        r##"{{"v":"5.7.4","fr":30,"ip":0,"op":10,"w":64,"h":48,"layers":[
          {{"ty":4,"ip":0,"op":10,"st":0,"ks":{{}},"bm":2,"shapes":[{shapes}]}},
          {{"ty":1,"ip":0,"op":10,"st":0,"ks":{{"o":{{"k":50}}}},"sc":"#20a040","sw":64,"sh":48}}
        ]}}"##
    );
    let comp = Composition::from_slice(json.as_bytes()).unwrap();
    let mut player = Player::new(comp);
    let mut px = vec![0_u8; 96 * 96 * 4];
    let mut surface = Surface::new(&mut px, 96, 96, 96 * 4, PixelFormat::Rgba8Premul).unwrap();
    player.render(0.0, &mut surface).unwrap();
    let first = surface.data().to_vec();
    let n = count(|| player.render(0.0, &mut surface).unwrap());
    assert_eq!(n, 0, "allocations in the second render");
    assert_eq!(
        surface.data(),
        &first[..],
        "the same frame renders the same pixels"
    );
    assert!(first.iter().any(|&b| b != 0));
}
