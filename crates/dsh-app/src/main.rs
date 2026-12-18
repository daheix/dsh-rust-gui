//! dsh-app — eframe/egui 界面（web 同构三栏布局）。

use eframe::egui;

fn main() -> eframe::Result {
    let _ = tracing_subscriber::fmt().with_env_filter(
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
    ).try_init();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1400.0, 900.0]).with_title("dsh-rust-gui"),
        ..Default::default()
    };
    eframe::run_native("dsh-rust-gui", options, Box::new(|_cc| Ok(Box::new(DshApp::default()))))
}

struct DshApp {
    composer: String,
    status: String,
}

impl Default for DshApp {
    fn default() -> Self { Self { composer: String::new(), status: "M4 骨架：三栏布局（左会话/中对话/右状态）".into() } }
}

impl eframe::App for DshApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("dsh-rust-gui").strong());
                ui.separator();
                ui.label(&self.status);
            });
        });
        egui::SidePanel::left("sessions").resizable(true).default_width(220.0).show(ctx, |ui| {
            ui.heading("会话");
            ui.label("（M1 接入 session/list）");
        });
        egui::SidePanel::right("status").resizable(true).default_width(260.0).show(ctx, |ui| {
            ui.heading("状态");
            ui.label("GOAL：（M1 接入 goals/get）");
            ui.label("子代理：（M1 接入）");
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.label("对话流（M4 接入 follow 流式）");
        });
        egui::TopBottomPanel::bottom("composer").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(">");
                ui.add(egui::TextEdit::singleline(&mut self.composer).desired_width(f32::INFINITY));
            });
        });
    }
}
