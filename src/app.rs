use eframe::egui;
use crate::{navigation::{Route, SECTIONS}, pages};

pub struct ObservatoryApp { route: Route }
impl ObservatoryApp {
    pub fn new(ctx: &egui::Context) -> Self {
        ctx.set_visuals(egui::Visuals::dark());
        Self { route: Route::default() }
    }
    pub fn route(&self) -> Route { self.route }
    pub fn navigate(&mut self, route: Route) -> bool {
        if route.resolve().is_none() { return false; }
        self.route = route; true
    }
    pub fn show(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header").show(ctx, |ui| {
            ui.heading("Observatory | Draft scaffold");
        });
        egui::SidePanel::left("navigation").default_width(210.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (s, section) in SECTIONS.iter().enumerate() {
                    ui.heading(section.title);
                    for (p, page) in section.pages.iter().enumerate() {
                        let route = Route {section: s, page: p};
                        if ui.selectable_label(self.route() == route, page.title).clicked() { self.navigate(route); }
                    }
                }
            });
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| pages::render(ui, self.route()));
        });
    }
}
impl eframe::App for ObservatoryApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) { self.show(ctx); }
}
