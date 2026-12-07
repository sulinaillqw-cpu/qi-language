#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;

fn main() -> eframe::Result {
    let mut arguments = std::env::args_os().skip(1);
    let mut directory = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Qi")
        .join("Inspection");
    while let Some(argument) = arguments.next() {
        if argument == "--data-dir" {
            if let Some(path) = arguments.next() {
                directory = path.into();
            }
        }
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1080.0, 740.0])
            .with_min_inner_size([820.0, 580.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Qi 巡检记录",
        options,
        Box::new(move |context| Ok(Box::new(ui::InspectionApp::new(context, directory)))),
    )
}
