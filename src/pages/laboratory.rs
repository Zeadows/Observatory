use crate::navigation::Page;
use eframe::egui;

/// Main show function for Laboratory module
pub fn show(ui: &mut egui::Ui, page: &Page) {
    ui.heading(page.title);
    if !page.description.is_empty() {
        ui.label(page.description);
    }
    ui.add_space(10.0);

    match page.title {
        "Experiments" => {
            // Experiments: design/queue/results sections
            ui.horizontal(|ui| {
                ui.label("Experiment Designer");
                for tool in page.tools.iter() {
                    if ui.button(*tool).clicked() {}
                }
            });

            ui.add_space(15.0);

            // Trial queue section
            ui.horizontal(|ui| {
                ui.label("Trial Queue");
                if ui.button("Add to Queue").clicked() {}
            });

            ui.add_space(15.0);

            // Results section
            ui.horizontal(|ui| {
                ui.label("Results Comparison");
                for tool in page.tools.iter().skip(3) {
                    if ui.button(*tool).clicked() {}
                }
            });
        }
        "Inference Lab" |
        "Model Lab" |
        "Agent Lab" |
        "Harness Lab" |
        "Prompt Lab" |
        "Creative Lab" |
        "Software Lab" => {
            // Generic lab layout: inputs, trial and result areas
            ui.horizontal(|ui| {
                ui.label("Inputs");
                for tool in page.tools.iter() {
                    if ui.add_enabled(false, egui::Button::new(*tool)).clicked() {}
                }
            });

            ui.add_space(15.0);

            ui.horizontal(|ui| {
                ui.label("Trial Configuration");
                for tool in page.tools.iter() {
                    if ui.add_enabled(false, egui::Button::new(*tool)).clicked() {}
                }
            });

            ui.add_space(15.0);

            ui.horizontal(|ui| {
                ui.label("Results");
                for tool in page.tools.iter() {
                    if ui.add_enabled(false, egui::Button::new(*tool)).clicked() {}
                }
            });
        }
        "Evolution Lab" => {
            // Evolution Lab: candidate/validation areas
            ui.horizontal(|ui| {
                ui.label("Candidate Lineage");
                for tool in page.tools.iter() {
                    if ui.add_enabled(false, egui::Button::new(*tool)).clicked() {}
                }
            });

            ui.add_space(15.0);

            ui.horizontal(|ui| {
                ui.label("Objectives");
                for tool in page.tools.iter() {
                    if ui.add_enabled(false, egui::Button::new(*tool)).clicked() {}
                }
            });

            ui.add_space(15.0);

            ui.horizontal(|ui| {
                ui.label("Validation Gate");
                for tool in page.tools.iter() {
                    if ui.add_enabled(false, egui::Button::new(*tool)).clicked() {}
                }
            });
        }
        _ => {
            // Fallback for other Laboratory pages: use placeholder pattern
            super::placeholder(ui, page);
        }
    }
}
