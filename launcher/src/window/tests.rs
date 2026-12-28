use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;

use super::*;
use crate::work::Settings;

fn worker() -> Worker {
    Worker::new(Settings {
        folder: "C:/Users/player/AppData/Local/MMO".into(),
        address: None,
        key: None,
        channel: "stable".into(),
        replaced: false,
    })
}

fn states() -> Vec<(&'static str, State, &'static str)> {
    let why = "The download server gave a wrong answer: status 404 for stable.release.";
    let failed = |playable| State::Failed {
        why: why.into(),
        playable,
    };
    vec![
        ("looking", State::Looking, "Play"),
        ("offer", State::Offer { bytes: 871 << 20 }, "Install"),
        ("updating", State::Updating, "Updating"),
        ("ready", State::Ready { hint: "".into() }, "Play"),
        ("failed", failed(false), "Try again"),
        ("failed-playable", failed(true), "Play"),
    ]
}

/// Every state shows its button. With `MMO_LAUNCHER_PICTURES=FOLDER` a
/// picture of each is written there, to look at the window without opening it.
#[test]
fn every_state_has_its_button() {
    let pictures = std::env::var_os("MMO_LAUNCHER_PICTURES");
    for (name, state, button) in states() {
        let worker = worker();
        worker.pretend(
            "0.3",
            "- A map of the whole country\n- Quest goals are marked on it\n- The baker greets you",
        );
        let mut window = None;
        let mut harness = Harness::builder().with_size(SIZE);
        if pictures.is_some() {
            harness = harness.wgpu();
        }
        let mut harness = harness.build_ui(|ui| {
            let window = window.get_or_insert_with(|| Window::showing(worker.clone(), ui.ctx()));
            window.draw(ui, &state);
        });
        harness.run_steps(3);
        assert!(harness.query_by_label(button).is_some(), "{name}");
        let repair = harness.query_by_label("Repair").is_some();
        let idle = matches!(state, State::Ready { .. } | State::Failed { .. });
        assert_eq!(repair, idle, "{name}");
        if let Some(folder) = &pictures {
            let file = std::path::Path::new(folder).join(format!("{name}.png"));
            harness.render().unwrap().save(file).unwrap();
        }
    }
}
