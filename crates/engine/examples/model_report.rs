//! Goes through a folder of models and prints what the import step makes of
//! each and what `inspect_model` finds. Needs no window.
//!
//! `cargo run -p engine --example model_report -- assets/models [--all]`

use std::path::PathBuf;

use engine::{
    inspect_model_sharing, load_animated_gltf, load_gltf, FindingKind, ImportStats, Pictures,
};

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().unwrap_or_else(|| "assets/models".into()));
    let all = args.any(|a| a == "--all");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", folder.display()))
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            let extension = path.extension().and_then(|e| e.to_str());
            matches!(extension, Some("gltf" | "glb"))
        })
        .collect();
    files.sort();

    let mut sum = [0usize; 5];
    let mut levels = [0usize; 4];
    let mut with_levels = 0;
    let pictures = Pictures::default();
    let mut found = [0usize; FindingKind::ALL.len()];
    let mut clean = 0;
    for path in &files {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let report = inspect_model_sharing(path, &pictures);
        clean += usize::from(report.is_clean());
        for finding in &report.findings {
            let kind = FindingKind::ALL.iter().position(|k| *k == finding.kind);
            found[kind.unwrap_or(0)] += 1;
            println!("{name}: {}", finding.text);
        }
        if all {
            println!("{name}: bounds {:?}", report.bounds);
        }
        let animated = load_animated_gltf(path)
            .ok()
            .filter(|m| m.rig.clip_names().next().is_some());
        let stats = match &animated {
            Some(model) => ImportStats::of_animated(model),
            None => match load_gltf(path) {
                Ok(mesh) => ImportStats::of(&mesh),
                Err(error) => {
                    println!("{name}: {error}");
                    continue;
                }
            },
        };
        sum[0] += stats.vertices_before;
        sum[1] += stats.vertices_after;
        sum[2] += stats.triangles;
        sum[3] += stats.vertex_runs_before;
        sum[4] += stats.vertex_runs_after;
        let mut last = stats.triangles;
        levels[0] += last;
        for i in 0..3 {
            last = stats.level_triangles.get(i).copied().unwrap_or(last);
            levels[i + 1] += last;
        }
        with_levels += usize::from(!stats.level_triangles.is_empty());
        if all || !stats.level_triangles.is_empty() {
            println!(
                "{name}: {} -> {} vertices, {} triangles, levels {:?}, errors {:.4?}{}",
                stats.vertices_before,
                stats.vertices_after,
                stats.triangles,
                stats.level_triangles,
                stats.level_errors,
                if animated.is_some() { ", animated" } else { "" },
            );
        }
    }
    println!();
    println!("{clean} of {} models have no findings", files.len());
    for (kind, count) in FindingKind::ALL.iter().zip(found) {
        println!("  {kind:?}: {count}");
    }
    println!(
        "{} models, {with_levels} with levels of detail",
        files.len()
    );
    println!("vertices: {} -> {}", sum[0], sum[1]);
    println!("triangles: {}", sum[2]);
    println!(
        "vertices worked out to draw each once, with a cache of 16: {} -> {}",
        sum[3], sum[4]
    );
    println!("triangles if every model is drawn once at level 0, 1, 2, 3: {levels:?}");
}
