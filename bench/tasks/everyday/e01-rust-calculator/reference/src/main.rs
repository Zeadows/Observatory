#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use eframe::egui;

#[derive(Default)]
struct Calculator {
    expression: String,
    error: String,
}

impl eframe::App for Calculator {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Calculator");
            let response = ui.text_edit_singleline(&mut self.expression);
            if response.changed() {
                self.error.clear();
            }
            let mut evaluate =
                response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            egui::Grid::new("keys").show(ui, |ui| {
                for row in [
                    ["7", "8", "9", "/"],
                    ["4", "5", "6", "*"],
                    ["1", "2", "3", "-"],
                    ["0", ".", "=", "+"],
                    ["(", ")", "Clear", ""],
                ] {
                    for key in row.into_iter().filter(|key| !key.is_empty()) {
                        if ui.button(key).clicked() {
                            match key {
                                "=" => evaluate = true,
                                "Clear" => {
                                    self.expression.clear();
                                    self.error.clear();
                                }
                                _ => {
                                    self.expression.push_str(key);
                                    self.error.clear();
                                }
                            }
                        }
                    }
                    ui.end_row();
                }
            });
            if evaluate {
                match calculator::evaluate(&self.expression) {
                    Ok(value) => {
                        self.expression = value.to_string();
                        self.error.clear();
                    }
                    Err(error) => self.error = error,
                }
            }
            ui.label(&self.error);
        });
    }
}

fn main() -> eframe::Result<()> {
    eframe::run_native(
        "Calculator",
        eframe::NativeOptions::default(),
        Box::new(|_| Ok(Box::<Calculator>::default())),
    )
}
