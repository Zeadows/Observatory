use crate::navigation::Page;
use eframe::egui;

/// Main show function for Library module - displays planned adapters with status
pub fn show(ui: &mut egui::Ui, page: &Page) {
    ui.heading(page.title);
    if !page.description.is_empty() {
        ui.label(page.description);
    }
    ui.add_space(10.0);

    // Library page layout showing planned adapters with their status
    match page.title {
        "Library" => {
            // Define adapters - all currently show "Not connected / not implemented"
            let adapters: &[(&str, &str)] = &[
                ("Ollama", "Not connected / not implemented"),
                ("ComfyUI", "Not connected / not implemented"),
                ("OpenCode / T3", "Not connected / not implemented"),
                ("Prometheus", "Not connected / not implemented"),
            ];

            // Grid-style layout for adapter cards using horizontal layouts
            ui.horizontal(|ui| {
                let available_width = ui.available_width();
                let card_spacing: f32 = 10.0;
                let num_columns = 4;
                let column_width = (available_width - card_spacing * ((num_columns as f32) - 1.0))
                    / (num_columns as f32);

                for (idx, &(adapter_name, adapter_status)) in adapters.iter().enumerate() {
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new(adapter_name).strong());

                        if adapter_status.contains("Not") {
                            ui.label(
                                egui::RichText::new(adapter_status)
                                    .small()
                                    .italics()
                                    .color(egui::Color32::GRAY),
                            );
                        } else {
                            ui.label(egui::RichText::new(adapter_status).small());
                        }

                        if idx < adapters.len() - 1 {
                            ui.add_space(20.0); // Spacing between cards vertically
                        }
                    });

                    // Horizontal spacing between columns
                    if (idx + 1) % num_columns == 0 && idx < adapters.len() - 1 {
                        ui.add_space(column_width + card_spacing);
                    } else if (idx + 1) % num_columns != 0 {
                        ui.label(egui::RichText::new(" ").small());
                    }
                }
            });
        }
        _ => {
            // Fallback for other Library pages: use placeholder pattern
            super::placeholder(ui, page);
        }
    }
}
