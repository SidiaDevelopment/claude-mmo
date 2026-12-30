//! How long the window is held up by a map, without its picture. Not a check, but a way to
//! measure: `MMO_PACE=FOLDER cargo test --release -p editor pace -- --ignored --nocapture`,
//! where FOLDER is a copy of `data`, as it is saved there. `MMO_PACE_MAP`: another map than
//! `world`.

use std::time::Instant;

use super::*;

struct Pace {
    window: Window,
}

fn say(what: &str, mut all: Vec<f32>) {
    let first: Vec<String> = all.iter().take(4).map(|ms| format!("{ms:.1}")).collect();
    all.sort_by(f32::total_cmp);
    let at = |part: f32| all[((all.len() - 1) as f32 * part) as usize];
    println!(
        "{what:<28} half below {:>7.1} ms, 95 of 100 below {:>7.1}, slowest {:>7.1}, first {}",
        at(0.5),
        at(0.95),
        at(1.0),
        first.join(" ")
    );
}

fn since(start: Instant) -> f32 {
    start.elapsed().as_secs_f32() * 1000.0
}

impl Pace {
    /// So many frames in each of which something is done first.
    fn frames(&mut self, what: &str, count: usize, mut act: impl FnMut(&mut Window, usize)) {
        let times = (0..count).map(|i| {
            let start = Instant::now();
            act(&mut self.window, i);
            self.window.wait(1);
            let took = since(start);
            // As a window that is not faster than its screen.
            let rest = 8.0 - took;
            if rest > 0.0 {
                std::thread::sleep(std::time::Duration::from_secs_f32(rest / 1000.0));
            }
            took
        });
        let times = times.collect();
        say(what, times);
    }

    /// Frames until something is so, and how long it took in all.
    fn until(&mut self, what: &str, is_so: impl Fn(&mut Window) -> bool) {
        let start = Instant::now();
        let mut times = Vec::new();
        while !is_so(&mut self.window) {
            let frame = Instant::now();
            self.window.wait(1);
            times.push(since(frame));
            std::thread::sleep(std::time::Duration::from_millis(4));
            assert!(start.elapsed().as_secs() < 600, "{what}: never");
        }
        if !times.is_empty() {
            say(&format!("  frames: {what}"), times);
        }
        println!("{what:<28} {:.0} ms in all", since(start));
    }

    fn rests(&mut self, after: &str) {
        self.until(&format!("known after {after}"), |window| {
            let doc = window.doc();
            window.maps.stage().is_some_and(|stage| stage.is_exact(doc))
        });
        self.until(&format!("checked after {after}"), |window| {
            let now = window.maps.store.revision();
            let checked = window.maps.store.checked.as_ref();
            checked.is_some_and(|c| c.revision == now) && !window.maps.store.keep_checked()
        });
    }
}

#[test]
#[ignore = "measures a large map that is not in the repository"]
fn pace() {
    let Some(folder) = std::env::var_os("MMO_PACE").map(PathBuf::from) else {
        println!("MMO_PACE names no folder");
        return;
    };
    let key = std::env::var("MMO_PACE_MAP").unwrap_or_else(|_| "world".to_owned());
    let start = Instant::now();
    let mut maps = Maps::new(&folder, None).unwrap();
    println!("all maps read                {:.0} ms", since(start));
    assert!(maps.open_path(&folder.join(format!("maps/{key}.map"))));
    let window = Window {
        maps,
        ctx: egui::Context::default(),
        folder: Folder::new("maps-pace"),
        frames: 0,
        modifiers: Modifiers::NONE,
        waits: false,
    };
    let mut pace = Pace { window };
    pace.until("stage there", |window| window.maps.stage().is_some());
    pace.rests("opening");

    // Far from the town, where nobody walks.
    let (min, max) = (pace.window.doc().map.min, pace.window.doc().map.max);
    let place = [0, 1].map(|i| min[i] + 0.45 * (max[i] - min[i]));
    pace.window.look(place, 60.0);
    pace.frames("looking", 60, |_, _| {});

    for (what, mode, radius) in [
        ("painting", Mode::Paint, 3.0),
        ("shaping", Mode::Shape, 8.0),
    ] {
        pace.window.maps.take_brush(mode);
        pace.window.maps.brushes.paint = brush::Paint::Earth;
        if let Some(tip) = pace.window.maps.brushes.tip() {
            tip.radius = radius;
        }
        // The brush is taken a moment before it is used.
        pace.frames(&format!("{what}: brush in hand"), 60, |_, _| {});
        let from = pace.window.at(place);
        let mut at = from;
        pace.window.wait(10);
        pace.window.frame(vec![Event::PointerMoved(from)]);
        // The button goes down in the first one, and the mouse moves in all others.
        pace.frames(what, 90, |window, i| {
            let event = if i == 0 {
                window.button(from, PointerButton::Primary, true)
            } else {
                at = from + vec2(i as f32 * 3.0, 0.0);
                Event::PointerMoved(at)
            };
            window.frame(vec![event]);
        });
        pace.frames(&format!("{what}: its end"), 1, |window, _| {
            window.frame(vec![window.button(at, PointerButton::Primary, false)]);
        });
        assert!(pace.window.doc().can_undo(), "nothing was painted");
        pace.rests(what);
        pace.window.maps.brushes.mode = None;
    }

    let things = &pace.window.doc().map.things;
    let away = |t: &gamedata::map::file::Thing| (t.at[0] - place[0]).hypot(t.at[1] - place[1]);
    let near = things.iter().min_by(|a, b| away(a).total_cmp(&away(b)));
    let n = near.unwrap().n;
    pace.window.maps.doc_mut().unwrap().choose(vec![thing(n)]);
    pace.frames("one chosen", 30, |_, _| {});
    pace.window.maps.gestures += 1;
    let tag = pace.window.maps.gestures;
    pace.frames("dragging one", 60, |window, i| {
        window.maps.drag.get_or_insert(view::Drag::Orbit);
        let by = [i as f32 * 0.1, 0.0];
        window.maps.doc_mut().unwrap().since_start(tag, |map| {
            shapes::change(map, &[thing(n)], |entry| shapes::move_entry(entry, by))
        });
    });
    pace.frames("dragging one: its end", 1, |window, _| {
        window.maps.finish_change();
    });
    pace.rests("dragging one");
    let is = pace.window.component("crate");
    pace.frames("putting one down", 1, |window, _| {
        let new = acts::instance(&window.maps.store, is, place, 0.0).unwrap();
        window.maps.place(new);
    });
    pace.rests("putting one down");
    pace.frames("deleting it", 1, |window, _| window.maps.delete());
    pace.rests("deleting it");
    pace.frames("undo and redo", 8, |window, i| {
        let step = if i % 4 < 2 {
            Command::Undo
        } else {
            Command::Redo
        };
        window.maps.run(&step);
    });
    pace.rests("undo and redo");
    pace.frames("saving begins", 1, |window, _| window.maps.save_open());
    pace.until("saved", |window| window.maps.store.doing().is_none());
    println!("said: {}", pace.window.maps.note);
    pace.frames("beginning to walk", 1, |window, _| {
        window.maps.start_walk(Some(place));
    });
    pace.frames("walking", 60, |_, _| {});
}
