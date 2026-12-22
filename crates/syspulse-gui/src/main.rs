// Sin esto, Windows abriría además una consola vacía.
#![windows_subsystem = "windows"]

use std::time::Duration;

use eframe::egui::{self, Align, Label, Layout, RichText};
use egui_extras::{Column, TableBuilder};
use syspulse_core::{ProcessInfo, Result, Sampler, Snapshot, SortKey, format_bytes, select};

const INTERVAL: Duration = Duration::from_secs(1);
/// Cada cuánto se mira si hay una muestra nueva.
const REFRESH: Duration = Duration::from_millis(500);

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([640.0, 720.0]),
        ..Default::default()
    };
    eframe::run_native(
        "SysPulse",
        options,
        Box::new(|_| Ok(Box::new(App::new(Sampler::spawn(INTERVAL))))),
    )
}

struct App {
    /// `Err` se muestra en la ventana: no hay consola donde escribirlo.
    sampler: Result<Sampler>,
    snapshot: Option<Snapshot>,
    filter: String,
    sort: SortKey,
}

impl App {
    fn new(sampler: Result<Sampler>) -> Self {
        Self {
            sampler,
            snapshot: None,
            filter: String::new(),
            sort: SortKey::Cpu,
        }
    }

    fn table(&mut self, ui: &mut egui::Ui) {
        let Some(snapshot) = &self.snapshot else {
            ui.label("Tomando la primera muestra...");
            return;
        };
        let rows = select(&snapshot.processes, Some(self.filter.trim()), self.sort);
        ui.label(format!(
            "CPU {:.1} %   RAM {} de {}   {} procesos",
            snapshot.cpu_percent,
            format_bytes(snapshot.used_memory_bytes),
            format_bytes(snapshot.total_memory_bytes),
            rows.len(),
        ));
        ui.separator();

        let sort = &mut self.sort;
        let row_height = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
        TableBuilder::new(ui)
            .striped(true)
            .auto_shrink(false)
            .column(Column::exact(60.0))
            .column(Column::exact(60.0))
            .column(Column::exact(90.0))
            .column(Column::exact(90.0))
            .column(Column::remainder())
            .header(row_height, |mut header| {
                let columns = [
                    ("PID", Some(SortKey::Pid), true),
                    ("CPU %", Some(SortKey::Cpu), true),
                    ("RAM", Some(SortKey::Memory), true),
                    ("Estado", None, false),
                    ("Nombre", Some(SortKey::Name), false),
                ];
                for (title, key, right) in columns {
                    header.col(|ui| {
                        cell(ui, right, |ui| match key {
                            Some(key) => {
                                ui.selectable_value(sort, key, RichText::new(title).strong());
                            }
                            None => {
                                ui.strong(title);
                            }
                        });
                    });
                }
            })
            // rows solo dibuja las filas visibles.
            .body(|body| {
                body.rows(row_height, rows.len(), |mut row| {
                    let texts = row_texts(rows[row.index()]);
                    for (i, text) in texts.into_iter().enumerate() {
                        row.col(|ui| {
                            cell(ui, i < 3, |ui| {
                                ui.add(Label::new(text).truncate());
                            });
                        });
                    }
                });
            });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let next = match &self.sampler {
            Ok(sampler) => sampler.try_next(),
            Err(_) => Ok(None),
        };
        match next {
            Ok(Some(snapshot)) => self.snapshot = Some(snapshot),
            Ok(None) => {}
            Err(e) => self.sampler = Err(e),
        }

        egui::CentralPanel::default().show(ui, |ui| {
            if let Err(e) = &self.sampler {
                ui.colored_label(ui.visuals().error_fg_color, format!("Error: {e}"));
                return;
            }
            ui.horizontal(|ui| {
                let label = ui.label("Filtrar:");
                ui.text_edit_singleline(&mut self.filter)
                    .labelled_by(label.id);
            });
            self.table(ui);
        });
        ui.ctx().request_repaint_after(REFRESH);
    }
}

fn cell(ui: &mut egui::Ui, right: bool, add: impl FnOnce(&mut egui::Ui)) {
    let layout = if right {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    ui.with_layout(layout, add);
}

fn row_texts(process: &ProcessInfo) -> [String; 5] {
    [
        process.id.pid.to_string(),
        format!("{:.1}", process.cpu_percent),
        format_bytes(process.memory_bytes),
        if process.suspended { "suspendido" } else { "" }.to_owned(),
        process.name.clone(),
    ]
}
