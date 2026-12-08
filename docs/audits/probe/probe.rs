use observatory::{app::ObservatoryApp, navigation::Route, telemetry::{Sampler, Snapshot}};
use eframe::egui;
use std::time::{Duration, Instant};

fn texts(app: &mut ObservatoryApp, ctx: &egui::Context, snap: &Snapshot) -> String {
    let mut all = String::new();
    for _ in 0..2 { // two passes so layout settles
        let out = ctx.run(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), ..Default::default() }, |c| app.show(c, snap));
        all.clear();
        for cs in &out.shapes { if let egui::epaint::Shape::Text(t) = &cs.shape { all.push_str(&t.galley.job.text); all.push('|'); } }
    }
    all
}

#[test]
fn probe_1_show_ignores_snapshot_argument() {
    let ctx = egui::Context::default();
    let mut app = ObservatoryApp::new(&ctx);
    let snap = Snapshot { cpu_percent: Some(42.5), memory_used_bytes: Some(17_179_869_184), memory_total_bytes: Some(68_719_476_736), sampled_at: Some(Instant::now()) };
    for (name, r) in [("Mission Control", Route{section:0,page:0}), ("Hardware", Route{section:1,page:0})] {
        app.navigate(r);
        let t = texts(&mut app, &ctx, &snap);
        println!("--- {name} rendered text ---\n{t}");
        println!("contains '42' = {}, contains 'GiB' = {}, contains 'Updated' = {}", t.contains("42"), t.contains("GiB"), t.contains("Updated"));
    }
}

#[test]
fn probe_2_main_lifecycle_freezes_sampler() {
    // Replicates main.rs: start sampler, move it into an FnOnce app creator, call it once, drop the closure.
    let telemetry = Sampler::start();
    let creator: Box<dyn FnOnce(&egui::Context) -> ObservatoryApp> = Box::new(move |ctx| ObservatoryApp::new_live(ctx, &telemetry));
    let ctx = egui::Context::default();
    let app = creator(&ctx); // closure consumed; captured `telemetry` dropped here
    std::thread::sleep(Duration::from_millis(3500));
    let s = app.telemetry.snapshot();
    match s.sampled_at { Some(at) => println!("age of newest sample after 3.5s = {:?}", at.elapsed()), None => println!("no sample at all (sampled_at = None)") }
}

#[test]
fn probe_3_dropping_any_clone_stops_shared_worker() {
    let a = Sampler::start();
    std::thread::sleep(Duration::from_millis(1500));
    let b = a.clone();
    let t = Instant::now(); drop(a); println!("drop took {:?} (no join)", t.elapsed());
    std::thread::sleep(Duration::from_millis(2500));
    println!("surviving clone sample age = {:?}", b.snapshot().sampled_at.map(|x| x.elapsed()));
}

#[test]
fn probe_4_offline_constructor_spawns_thread() {
    let ctx = egui::Context::default();
    let app = ObservatoryApp::new(&ctx);
    std::thread::sleep(Duration::from_millis(1500));
    println!("ObservatoryApp::new snapshot after 1.5s: {:?}", app.telemetry.snapshot());
}
