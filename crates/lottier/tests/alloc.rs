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
/// What `f` allocates. Its result is dropped after counting stops.
fn count<T>(f: impl FnOnce() -> T) -> usize {
    COUNT.with(|n| n.set(0));
    COUNTING.with(|on| on.set(true));
    let result = f();
    COUNTING.with(|on| on.set(false));
    drop(result);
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

#[test]
fn a_second_pass_of_an_animation_allocates_nothing() {
    // Animated properties of every kind (planning.md M5.1): eased, per-axis, hold and spatial
    // keyframes, auto-orient, a path morph whose vertex count changes, gradient stops, a dash
    // offset, colours, opacities and a polystar's point count. After playing once, playing
    // again allocates nothing.
    let ease = r#""o":{"x":[0.333],"y":[0]},"i":{"x":[0.667],"y":[1]}"#;
    let shape = |v: &str, n: usize| {
        let z = vec!["[0,0]"; n].join(",");
        format!(r#"[{{"c":true,"v":{v},"i":[{z}],"o":[{z}]}}]"#)
    };
    let square = shape("[[10,10],[40,10],[40,40],[10,40]]", 4);
    let five = shape("[[25,5],[45,20],[38,45],[12,45],[5,20]]", 5);
    let shapes = format!(
        r#"
      {{"ty":"gr","it":[
        {{"ty":"sh","ks":{{"a":1,"k":[{{"t":0,"s":{square},{ease}}},{{"t":10,"s":{five},{ease}}},{{"t":20,"s":{square}}}]}}}},
        {{"ty":"st","c":{{"a":1,"k":[{{"t":0,"s":[0,0,1,1],{ease}}},{{"t":20,"s":[1,0,0,1]}}]}},"o":{{"k":100}},
         "w":{{"a":1,"k":[{{"t":0,"s":[1],"h":1}},{{"t":10,"s":[4],{ease}}},{{"t":20,"s":[2]}}]}},"lc":2,"lj":1,"ml":4,
         "d":[{{"n":"d","v":{{"k":4}}}},{{"n":"g","v":{{"k":2}}}},{{"n":"o","v":{{"a":1,"k":[{{"t":0,"s":[0],{ease}}},{{"t":20,"s":[12]}}]}}}}]}},
        {{"ty":"fl","c":{{"k":[1,0,0,1]}},"o":{{"a":1,"k":[{{"t":0,"s":[100],{ease}}},{{"t":20,"s":[30]}}]}},"r":1}},
        {{"ty":"tr","o":{{"k":60}},"r":{{"a":1,"k":[{{"t":0,"s":[0],{ease}}},{{"t":20,"s":[90]}}]}}}}]}},
      {{"ty":"sr","sy":1,"p":{{"k":[20,50]}},"or":{{"k":12}},"os":{{"k":0}},"ir":{{"k":5}},"is":{{"k":0}},"r":{{"k":0}},
       "pt":{{"a":1,"k":[{{"t":0,"s":[3],{ease}}},{{"t":20,"s":[9]}}]}}}},
      {{"ty":"gf","o":{{"k":100}},"r":1,"t":2,"s":{{"k":[32,24]}},"e":{{"k":[50,24]}},"h":{{"k":0}},"a":{{"k":0}},
       "g":{{"p":2,"k":{{"a":1,"k":[{{"t":0,"s":[0,1,0,0,1,0,0,1],{ease}}},{{"t":20,"s":[0.3,0,1,0,0.7,1,1,0]}}]}}}}}}
    "#
    );
    let position = r#"{"a":1,"k":[
        {"t":0,"s":[10,40],"o":{"x":0.333,"y":0},"i":{"x":0.667,"y":1},"to":[0,-30],"ti":[-20,0]},
        {"t":12,"s":[50,10],"o":{"x":[0.2,0.5],"y":[0,0]},"i":{"x":[0.8,0.5],"y":[1,1]}},
        {"t":20,"s":[30,30]}]}"#;
    let json = format!(
        r##"{{"v":"5.7.4","fr":30,"ip":0,"op":21,"w":64,"h":48,"layers":[
          {{"ty":4,"ip":0,"op":21,"st":0,"ao":1,"ks":{{"p":{position}}},"shapes":[{shapes}]}},
          {{"ty":1,"ip":0,"op":21,"st":0,"ks":{{"o":{{"a":1,"k":[{{"t":0,"s":[20],{ease}}},{{"t":20,"s":[80]}}]}}}},
           "sc":"#20a040","sw":64,"sh":48}}
        ]}}"##
    );
    let comp = Composition::from_slice(json.as_bytes()).unwrap();
    let mut player = Player::new(comp);
    let mut px = vec![0_u8; 96 * 96 * 4];
    let mut surface = Surface::new(&mut px, 96, 96, 96 * 4, PixelFormat::Rgba8Premul).unwrap();
    // Quarter frames, so every segment is sampled inside as well as on its keyframes.
    let frames: Vec<f32> = (0..=84).map(|i| i as f32 * 0.25).collect();
    let mut first = Vec::new();
    for &f in &frames {
        player.render(f, &mut surface).unwrap();
        first.push(surface.data().to_vec());
    }
    for (i, &f) in frames.iter().enumerate() {
        let n = count(|| player.render(f, &mut surface).unwrap());
        assert_eq!(n, 0, "allocations rendering frame {f} again");
        assert_eq!(
            surface.data(),
            &first[i][..],
            "frame {f} renders the same pixels"
        );
    }
    // It moves: the first and last frames differ.
    assert_ne!(first[0], first[frames.len() - 1]);
}

#[test]
fn a_second_pass_of_nested_precompositions_allocates_nothing() {
    // Precompositions (planning.md M5.3): one asset drawn twice, one of them turned (a clip of
    // its own) and time-remapped, the other stretched and offset, each holding another
    // precomposition, and opacity over two drawings (a layer).
    let ease = r#""o":{"x":[0.333],"y":[0]},"i":{"x":[0.667],"y":[1]}"#;
    let moving = format!(
        r##"{{"ty":1,"ip":0,"op":40,"st":0,"sc":"#3366cc","sw":20,"sh":14,
           "ks":{{"p":{{"a":1,"k":[{{"t":0,"s":[0,0],{ease}}},{{"t":40,"s":[30,20]}}]}}}}}}"##
    );
    let inner = format!(
        r##"{moving},{{"ty":1,"ip":10,"op":30,"st":0,"sc":"#cc3366","sw":10,"sh":10,"ks":{{"p":{{"k":[5,5]}}}}}}"##
    );
    let outer = r##"{"ty":0,"refId":"inner","w":40,"h":30,"ip":0,"op":40,"st":2,"ks":{"r":{"k":15},"o":{"k":70}}},
        {"ty":1,"ip":0,"op":40,"st":0,"sc":"#22aa44","sw":8,"sh":8,"ks":{"p":{"k":[30,2]}}}"##;
    let json = format!(
        r##"{{"v":"5.7.4","fr":30,"ip":0,"op":21,"w":64,"h":48,
          "assets":[{{"id":"outer","layers":[{outer}]}},{{"id":"inner","layers":[{inner}]}}],
          "layers":[
            {{"ty":0,"refId":"outer","w":50,"h":40,"ip":0,"op":21,"st":0,
              "tm":{{"a":1,"k":[{{"t":0,"s":[1],{ease}}},{{"t":20,"s":[0]}}]}},
              "ks":{{"p":{{"k":[8,4]}},"r":{{"k":-20}}}}}},
            {{"ty":0,"refId":"outer","w":64,"h":48,"ip":0,"op":21,"st":-5,"sr":0.5,"ks":{{}}}}
          ]}}"##
    );
    let comp = Composition::from_slice(json.as_bytes()).unwrap();
    let mut player = Player::new(comp);
    let mut px = vec![0_u8; 96 * 96 * 4];
    let mut surface = Surface::new(&mut px, 96, 96, 96 * 4, PixelFormat::Rgba8Premul).unwrap();
    let frames: Vec<f32> = (0..=80).map(|i| i as f32 * 0.25).collect();
    let mut first = Vec::new();
    for &f in &frames {
        player.render(f, &mut surface).unwrap();
        first.push(surface.data().to_vec());
    }
    for (i, &f) in frames.iter().enumerate() {
        let n = count(|| player.render(f, &mut surface).unwrap());
        assert_eq!(n, 0, "allocations rendering frame {f} again");
        assert_eq!(
            surface.data(),
            &first[i][..],
            "frame {f} renders the same pixels"
        );
    }
    assert_ne!(first[0], first[frames.len() - 1]);
}

#[test]
fn a_second_pass_of_masked_layers_allocates_nothing() {
    // Masks (planning.md M5.4): an animated path, every mode, opacity, inversion, expansion
    // both ways, an open path, and a masked precomposition whose content is masked too.
    let ease = r#""o":{"x":[0.333],"y":[0]},"i":{"x":[0.667],"y":[1]}"#;
    let shape = |v: &str, c: bool| {
        let z = ["[0,0]"; 4].join(",");
        format!(r#"{{"c":{c},"v":{v},"i":[{z}],"o":[{z}]}}"#)
    };
    let small = shape("[[10,10],[30,10],[30,30],[10,30]]", true);
    let big = shape("[[2,4],[44,8],[40,40],[6,36]]", true);
    let open = shape("[[0,0],[20,0],[20,20],[0,20]]", false);
    let mask = |mode: &str, pt: &str, extra: &str| {
        format!(r#"{{"mode":"{mode}","pt":{pt},"o":{{"k":100}},"x":{{"k":0}}{extra}}}"#)
    };
    let moving =
        format!(r#"{{"a":1,"k":[{{"t":0,"s":[{small}],{ease}}},{{"t":20,"s":[{big}]}}]}}"#);
    let fixed = format!(r#"{{"k":{small}}}"#);
    let masks = [
        mask("a", &moving, r#","x":{"a":1,"k":[{"t":0,"s":[-4],"o":{"x":[0.5],"y":[0.5]},"i":{"x":[0.5],"y":[0.5]}},{"t":20,"s":[5]}]}"#),
        mask("s", &fixed, r#","inv":true,"o":{"k":40}"#),
        mask("i", &format!(r#"{{"k":{big}}}"#), r#","o":{"a":1,"k":[{"t":0,"s":[100],"o":{"x":[0.5],"y":[0.5]},"i":{"x":[0.5],"y":[0.5]}},{"t":20,"s":[30]}]}"#),
        mask("f", &format!(r#"{{"k":{open}}}"#), ""),
        mask("n", &fixed, ""),
    ]
    .join(",");
    let inner = format!(
        r##"{{"ty":1,"ip":0,"op":40,"st":0,"sc":"#cc3366","sw":40,"sh":30,"ks":{{}},
           "masksProperties":[{}]}}"##,
        mask("i", &moving, r#","x":{"k":2}"#)
    );
    let json = format!(
        r##"{{"v":"5.7.4","fr":30,"ip":0,"op":21,"w":64,"h":48,
          "assets":[{{"id":"inner","layers":[{inner}]}}],
          "layers":[
            {{"ty":4,"ip":0,"op":21,"st":0,"ks":{{"r":{{"k":10}},"o":{{"k":80}}}},"masksProperties":[{masks}],
              "shapes":[{{"ty":"rc","p":{{"k":[30,24]}},"s":{{"k":[50,40]}},"r":{{"k":0}}}},
                        {{"ty":"el","p":{{"k":[20,20]}},"s":{{"k":[30,30]}}}},
                        {{"ty":"fl","c":{{"k":[1,0,0,1]}},"o":{{"k":100}},"r":1}}]}},
            {{"ty":0,"refId":"inner","w":40,"h":30,"ip":0,"op":21,"st":0,"ks":{{"p":{{"k":[20,14]}}}},
              "masksProperties":[{}]}}
          ]}}"##,
        mask("s", &moving, r#","inv":true"#)
    );
    let comp = Composition::from_slice(json.as_bytes()).unwrap();
    let mut player = Player::new(comp);
    let mut px = vec![0_u8; 96 * 96 * 4];
    let mut surface = Surface::new(&mut px, 96, 96, 96 * 4, PixelFormat::Rgba8Premul).unwrap();
    let frames: Vec<f32> = (0..=80).map(|i| i as f32 * 0.25).collect();
    let mut first = Vec::new();
    for &f in &frames {
        player.render(f, &mut surface).unwrap();
        first.push(surface.data().to_vec());
    }
    for (i, &f) in frames.iter().enumerate() {
        let n = count(|| player.render(f, &mut surface).unwrap());
        assert_eq!(n, 0, "allocations rendering frame {f} again");
        assert_eq!(
            surface.data(),
            &first[i][..],
            "frame {f} renders the same pixels"
        );
    }
    assert_ne!(first[0], first[frames.len() - 1]);
}

#[test]
fn a_second_pass_of_track_mattes_allocates_nothing() {
    // Track mattes (planning.md M5.5): every mode, a moving source that leaves its range, a
    // source with a mask and a matte of its own, a hidden source, and a precomposition as the
    // source of a matte inside another precomposition.
    let ease = r#""o":{"x":[0.333],"y":[0]},"i":{"x":[0.667],"y":[1]}"#;
    let solid = |ind: u32, color: &str, extra: &str| {
        format!(
            r##"{{"ty":1,"ind":{ind},"ip":0,"op":40,"st":0,"sc":"{color}","sw":30,"sh":24,"ks":{{}}{extra}}}"##
        )
    };
    let moving = format!(
        r#","ks":{{"p":{{"a":1,"k":[{{"t":0,"s":[0,0],{ease}}},{{"t":20,"s":[30,20]}}]}}}}"#
    );
    let mask = r#","masksProperties":[{"mode":"a","pt":{"k":{"c":true,"v":[[0,0],[20,0],[10,20]],"i":[[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0]]}},"o":{"k":100},"x":{"k":0}}]"#;
    let inner = [
        solid(1, "#808080", &format!(r#","td":1{moving}"#)),
        solid(2, "#ff0000", r#","tt":1"#),
    ]
    .join(",");
    let layers = [
        solid(1, "#808080", &format!(r#","td":1,"op":12{moving}"#)),
        solid(2, "#ff0000", r#","tt":1"#),
        solid(3, "#20a040", &format!(r#","td":1,"tt":2{mask}"#)),
        solid(4, "#3366cc", r#","tt":3,"tp":3,"ks":{"p":{"k":[20,10]}}"#),
        solid(5, "#ffffff", r#","hd":true,"ks":{"r":{"k":30}}"#),
        solid(6, "#cc3366", r#","tt":4,"tp":5"#),
        r#"{"ty":0,"ind":7,"refId":"inner","w":40,"h":30,"ip":0,"op":40,"st":0,"td":1,"ks":{"p":{"k":[10,10]}}}"#.into(),
        solid(8, "#22aa44", r#","tt":2,"ks":{"p":{"k":[15,12]}}"#),
    ]
    .join(",");
    let json = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":21,"w":64,"h":48,
          "assets":[{{"id":"inner","layers":[{inner}]}}],"layers":[{layers}]}}"#
    );
    let comp = Composition::from_slice(json.as_bytes()).unwrap();
    let mut player = Player::new(comp);
    let mut px = vec![0_u8; 96 * 96 * 4];
    let mut surface = Surface::new(&mut px, 96, 96, 96 * 4, PixelFormat::Rgba8Premul).unwrap();
    let frames: Vec<f32> = (0..=80).map(|i| i as f32 * 0.25).collect();
    let mut first = Vec::new();
    for &f in &frames {
        player.render(f, &mut surface).unwrap();
        first.push(surface.data().to_vec());
    }
    for (i, &f) in frames.iter().enumerate() {
        let n = count(|| player.render(f, &mut surface).unwrap());
        assert_eq!(n, 0, "allocations rendering frame {f} again");
        assert_eq!(
            surface.data(),
            &first[i][..],
            "frame {f} renders the same pixels"
        );
    }
    assert_ne!(first[0], first[frames.len() - 1]);
}

#[test]
fn a_second_pass_of_trim_paths_allocates_nothing() {
    // Trim paths (planning.md M5.6): simultaneous and individual trims with animated start,
    // end and offset, wrapping on closed shapes, stacked trims over a nested group, a dashed
    // trimmed stroke, a star whose point count grows, and two layers of different sizes
    // sharing the builder's pool (one inside a precomposition).
    let ease = r#""o":{"x":[0.333],"y":[0]},"i":{"x":[0.667],"y":[1]}"#;
    let anim = |a: f32, b: f32| {
        format!(r#"{{"a":1,"k":[{{"t":0,"s":[{a}],{ease}}},{{"t":20,"s":[{b}]}}]}}"#)
    };
    let trim = |s: &str, e: &str, o: &str, m: u8| {
        format!(r#"{{"ty":"tm","s":{s},"e":{e},"o":{o},"m":{m}}}"#)
    };
    let stroke = r#"{"ty":"st","c":{"k":[0,0,1,1]},"o":{"k":100},"w":{"k":3},"lc":2,"lj":2,"ml":4,"d":[{"n":"d","nm":"Dash","v":{"k":5}},{"n":"g","nm":"Gap","v":{"k":3}}]}"#;
    let fill = r#"{"ty":"fl","c":{"k":[1,0,0,1]},"o":{"k":100},"r":1}"#;
    let ellipse = r#"{"ty":"el","p":{"k":[20,20]},"s":{"k":[24,24]}}"#;
    let rect = r#"{"ty":"rc","p":{"k":[44,20]},"s":{"k":[20,16]},"r":{"k":3}}"#;
    let star = format!(
        r#"{{"ty":"sr","sy":1,"p":{{"k":[30,36]}},"or":{{"k":10}},"ir":{{"k":4}},"os":{{"k":0}},"is":{{"k":0}},"r":{{"k":0}},"pt":{}}}"#,
        anim(3.0, 9.0)
    );
    let path = r#"{"ty":"sh","ks":{"k":{"c":false,"v":[[4,44],[20,30],[36,44],[60,30]],"i":[[0,0],[-5,0],[0,0],[0,0]],"o":[[0,0],[5,0],[0,0],[0,0]]}}}"#;
    let nested = format!(
        r#"{{"ty":"gr","it":[{rect},{},{{"ty":"tr","s":{{"k":[90,90]}}}}]}}"#,
        trim(&anim(0.0, 40.0), r#"{"k":90}"#, r#"{"k":0}"#, 1)
    );
    let big = [
        ellipse.to_string(),
        nested,
        star,
        path.into(),
        trim(&anim(10.0, 0.0), &anim(30.0, 95.0), &anim(0.0, 400.0), 2),
        trim(r#"{"k":5}"#, &anim(100.0, 60.0), &anim(-90.0, 90.0), 1),
        stroke.into(),
        fill.into(),
    ]
    .join(",");
    let small = [
        ellipse.to_string(),
        trim(r#"{"k":0}"#, &anim(20.0, 80.0), &anim(0.0, 720.0), 1),
        stroke.into(),
    ]
    .join(",");
    let layers = [
        format!(r#"{{"ty":4,"ind":1,"ip":0,"op":40,"st":0,"ks":{{}},"shapes":[{big}]}}"#),
        r#"{"ty":0,"ind":2,"refId":"small","w":64,"h":48,"ip":0,"op":40,"st":0,"ks":{}}"#.into(),
    ]
    .join(",");
    let json = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":21,"w":64,"h":48,
          "assets":[{{"id":"small","layers":[{{"ty":4,"ind":1,"ip":0,"op":40,"st":0,"ks":{{}},"shapes":[{small}]}}]}}],
          "layers":[{layers}]}}"#
    );
    let comp = Composition::from_slice(json.as_bytes()).unwrap();
    let mut player = Player::new(comp);
    let mut px = vec![0_u8; 96 * 96 * 4];
    let mut surface = Surface::new(&mut px, 96, 96, 96 * 4, PixelFormat::Rgba8Premul).unwrap();
    let frames: Vec<f32> = (0..=80).map(|i| i as f32 * 0.25).collect();
    let mut first = Vec::new();
    for &f in &frames {
        player.render(f, &mut surface).unwrap();
        first.push(surface.data().to_vec());
    }
    for (i, &f) in frames.iter().enumerate() {
        let n = count(|| player.render(f, &mut surface).unwrap());
        assert_eq!(n, 0, "allocations rendering frame {f} again");
        assert_eq!(
            surface.data(),
            &first[i][..],
            "frame {f} renders the same pixels"
        );
    }
    assert_ne!(first[0], first[frames.len() - 1]);
}

#[test]
fn a_second_pass_of_repeaters_and_round_corners_allocates_nothing() {
    // Repeaters and round corners (planning.md M5.7): an animated copy count that grows and
    // shrinks, an animated offset and opacity, a repeater inside a repeated group, a trim
    // after a repeater, and animated round corners over a star and a rectangle.
    let ease = r#""o":{"x":[0.333],"y":[0]},"i":{"x":[0.667],"y":[1]}"#;
    let anim3 = |a: f32, b: f32, c: f32| {
        format!(
            r#"{{"a":1,"k":[{{"t":0,"s":[{a}],{ease}}},{{"t":10,"s":[{b}],{ease}}},{{"t":20,"s":[{c}]}}]}}"#
        )
    };
    let fill = r#"{"ty":"fl","c":{"k":[1,0,0,1]},"o":{"k":100},"r":1}"#;
    let stroke =
        r#"{"ty":"st","c":{"k":[0,0,1,1]},"o":{"k":100},"w":{"k":2},"lc":2,"lj":2,"ml":4}"#;
    let rect = r#"{"ty":"rc","p":{"k":[6,6]},"s":{"k":[8,6]},"r":{"k":0}}"#;
    let star = r#"{"ty":"sr","sy":1,"p":{"k":[40,30]},"or":{"k":12},"ir":{"k":5},"os":{"k":0},"is":{"k":0},"r":{"k":0},"pt":{"k":5}}"#;
    let repeater = |c: &str, o: &str, p: &str| {
        format!(
            r#"{{"ty":"rp","c":{c},"o":{o},"m":1,"tr":{{"ty":"tr","p":{{"k":{p}}},"r":{{"k":15}},"s":{{"k":[95,95]}},"so":{},"eo":{{"k":40}}}}}}"#,
            anim3(100.0, 50.0, 100.0)
        )
    };
    let inner = format!(
        r#"{{"ty":"gr","it":[{rect},{},{fill},{{"ty":"tr"}}]}}"#,
        repeater(&anim3(1.0, 4.0, 2.0), r#"{"k":0}"#, "[9,0]")
    );
    let shapes = [
        inner,
        repeater(&anim3(2.0, 3.5, 1.0), &anim3(0.0, 1.5, -1.0), "[0,9]"),
        format!(
            r#"{{"ty":"tm","s":{{"k":0}},"e":{},"o":{{"k":0}},"m":2}}"#,
            anim3(20.0, 90.0, 60.0)
        ),
        stroke.into(),
        star.into(),
        format!(r#"{{"ty":"rd","r":{}}}"#, anim3(0.0, 4.0, 2.0)),
        fill.into(),
    ]
    .join(",");
    let json = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":21,"w":64,"h":48,
          "layers":[{{"ty":4,"ind":1,"ip":0,"op":40,"st":0,"ks":{{}},"shapes":[{shapes}]}}]}}"#
    );
    let comp = Composition::from_slice(json.as_bytes()).unwrap();
    let mut player = Player::new(comp);
    let mut px = vec![0_u8; 96 * 96 * 4];
    let mut surface = Surface::new(&mut px, 96, 96, 96 * 4, PixelFormat::Rgba8Premul).unwrap();
    let frames: Vec<f32> = (0..=80).map(|i| i as f32 * 0.25).collect();
    let mut first = Vec::new();
    for &f in &frames {
        player.render(f, &mut surface).unwrap();
        first.push(surface.data().to_vec());
    }
    for (i, &f) in frames.iter().enumerate() {
        let n = count(|| player.render(f, &mut surface).unwrap());
        assert_eq!(n, 0, "allocations rendering frame {f} again");
        assert_eq!(
            surface.data(),
            &first[i][..],
            "frame {f} renders the same pixels"
        );
    }
    assert_ne!(first[0], first[frames.len() - 1]);
}

#[cfg(feature = "images")]
#[test]
fn a_second_pass_of_image_layers_allocates_nothing() {
    // Image layers (planning.md M7.4): the image golden fixtures, a scaling and turning WebP
    // and a matted, masked JPEG; images are decoded when the composition is built.
    for name in ["scene-image", "scene-image-masked", "scene-image-fit"] {
        let json = std::fs::read(format!("../../tests/fixtures/{name}.json")).unwrap();
        let comp = Composition::from_slice(&json).unwrap();
        let mut player = Player::new(comp);
        let mut px = vec![0_u8; 120 * 120 * 4];
        let mut surface =
            Surface::new(&mut px, 120, 120, 120 * 4, PixelFormat::Rgba8Premul).unwrap();
        let frames: Vec<f32> = (0..=40).map(|i| i as f32 * 0.5).collect();
        for &f in &frames {
            player.render(f, &mut surface).unwrap();
        }
        for &f in &frames {
            let n = count(|| player.render(f, &mut surface).unwrap());
            assert_eq!(n, 0, "{name}: allocations rendering frame {f} again");
        }
    }
}
