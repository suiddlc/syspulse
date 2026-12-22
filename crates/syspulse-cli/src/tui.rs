use std::time::Duration;

use anyhow::{Context, Result};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Alignment, Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Row, Table, TableState};
use ratatui::{DefaultTerminal, Frame};
use syspulse_core::{Sampler, Snapshot, SortKey, select};

use crate::format;

/// Espera máxima por una tecla; también es el retraso máximo al pintar una muestra.
const INPUT_WAIT: Duration = Duration::from_millis(100);

pub fn run(interval: Duration, filter: Option<String>, sort: SortKey) -> Result<()> {
    // Antes de cambiar de pantalla, para que un error aquí se lea en la terminal normal.
    let sampler = Sampler::spawn(interval)?;
    let mut app = App {
        snapshot: None,
        filter,
        sort,
        table: first_row(),
    };

    let mut terminal = match ratatui::try_init() {
        Ok(terminal) => terminal,
        Err(e) => {
            // try_init puede fallar con la terminal ya en modo raw.
            let _ = ratatui::try_restore();
            return Err(e).context("no se pudo iniciar la terminal");
        }
    };
    let result = app.run(&mut terminal, &sampler);
    ratatui::restore();
    result
}

fn first_row() -> TableState {
    TableState::default().with_selected(Some(0))
}

struct App {
    snapshot: Option<Snapshot>,
    filter: Option<String>,
    sort: SortKey,
    table: TableState,
}

impl App {
    fn run(&mut self, terminal: &mut DefaultTerminal, sampler: &Sampler) -> Result<()> {
        let mut dirty = true;
        loop {
            if let Some(snapshot) = sampler.try_next()? {
                self.snapshot = Some(snapshot);
                dirty = true;
            }
            if dirty {
                terminal.draw(|frame| self.draw(frame))?;
            }
            dirty = event::poll(INPUT_WAIT)?;
            if dirty
                && let Event::Key(key) = event::read()?
                && self.on_key(key)
            {
                return Ok(());
            }
        }
    }

    /// Devuelve `true` si hay que salir.
    fn on_key(&mut self, key: KeyEvent) -> bool {
        // Windows envía un evento al pulsar y otro al soltar.
        if key.kind == KeyEventKind::Release {
            return false;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return true,
            // En modo raw, Ctrl+C llega como una tecla más.
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return true,
            KeyCode::Char('c') => self.sort_by(SortKey::Cpu),
            KeyCode::Char('m') => self.sort_by(SortKey::Memory),
            KeyCode::Char('n') => self.sort_by(SortKey::Name),
            KeyCode::Char('p') => self.sort_by(SortKey::Pid),
            KeyCode::Down => self.table.scroll_down_by(1),
            KeyCode::Up => self.table.scroll_up_by(1),
            KeyCode::PageDown => self.table.scroll_down_by(20),
            KeyCode::PageUp => self.table.scroll_up_by(20),
            KeyCode::Home => self.table.select_first(),
            _ => {}
        }
        false
    }

    fn sort_by(&mut self, key: SortKey) {
        self.sort = key;
        self.table = first_row();
    }

    fn draw(&mut self, frame: &mut Frame) {
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        frame.render_widget(
            Line::from("q salir   orden: c CPU, m RAM, n nombre, p PID   flechas mover"),
            footer,
        );
        let Some(snapshot) = &self.snapshot else {
            frame.render_widget(Line::from("Tomando la primera muestra..."), header);
            return;
        };

        let processes = select(&snapshot.processes, self.filter.as_deref(), self.sort);
        frame.render_widget(
            Line::from(format!(
                "CPU {:.1} %   RAM {} de {}   {} procesos",
                snapshot.cpu_percent,
                format::bytes(snapshot.used_memory_bytes),
                format::bytes(snapshot.total_memory_bytes),
                processes.len(),
            )),
            header,
        );

        let right = |text: String| Line::from(text).alignment(Alignment::Right);
        let title = |text: &str, key| {
            let mark = if self.sort == key { "*" } else { "" };
            format!("{text}{mark}")
        };
        let rows = processes.iter().map(|p| {
            Row::new([
                right(p.id.pid.to_string()),
                right(format!("{:.1}", p.cpu_percent)),
                right(format::bytes(p.memory_bytes)),
                Line::from(format::state(p.suspended)),
                Line::from(p.name.as_str()),
            ])
        });
        let widths = [
            Constraint::Length(7),
            Constraint::Length(6),
            Constraint::Length(10),
            Constraint::Length(10),
            Constraint::Min(10),
        ];
        let table = Table::new(rows, widths)
            .header(
                Row::new([
                    right(title("PID", SortKey::Pid)),
                    right(title("CPU %", SortKey::Cpu)),
                    right(title("RAM", SortKey::Memory)),
                    Line::from("ESTADO"),
                    Line::from(title("NOMBRE", SortKey::Name)),
                ])
                .style(Style::new().add_modifier(Modifier::BOLD)),
            )
            .column_spacing(2)
            .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        frame.render_stateful_widget(table, body, &mut self.table);
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use syspulse_core::{ProcessId, ProcessInfo};

    use super::*;

    fn process(pid: u32, name: &str, cpu_percent: f32, memory_bytes: u64) -> ProcessInfo {
        ProcessInfo {
            id: ProcessId { pid, start_time: 1 },
            name: name.into(),
            cpu_percent,
            memory_bytes,
            suspended: false,
            parent: None,
        }
    }

    fn app() -> App {
        App {
            snapshot: Some(Snapshot {
                taken_at: SystemTime::UNIX_EPOCH,
                cpu_percent: 12.5,
                used_memory_bytes: 8 << 30,
                total_memory_bytes: 16 << 30,
                processes: vec![
                    process(1, "uno.exe", 10.0, 1 << 20),
                    process(2, "dos.exe", 2.0, 5 << 20),
                ],
            }),
            filter: None,
            sort: SortKey::Cpu,
            table: first_row(),
        }
    }

    fn screen(app: &mut App) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(70, 6)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        buffer
            .content()
            .chunks(70)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect()
    }

    #[test]
    fn sort_key_changes_the_order_on_screen() {
        let mut app = app();
        let lines = screen(&mut app);
        assert!(lines[0].contains("RAM 8.0 GiB de 16.0 GiB"));
        assert!(lines[1].contains("CPU %*"));
        assert!(lines[2].contains("uno.exe"));

        assert!(!app.on_key(KeyCode::Char('m').into()));
        let lines = screen(&mut app);
        assert!(lines[1].contains("RAM*"));
        assert!(lines[2].contains("dos.exe"));
    }

    #[test]
    fn plain_c_sorts_and_ctrl_c_quits() {
        let mut app = app();
        assert!(!app.on_key(KeyCode::Char('c').into()));
        assert!(app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
    }

    #[test]
    fn key_release_is_ignored() {
        let mut key = KeyEvent::from(KeyCode::Char('q'));
        key.kind = KeyEventKind::Release;
        assert!(!app().on_key(key));
    }

    #[test]
    fn first_arrow_moves_from_the_first_row() {
        let mut app = app();
        assert_eq!(app.table.selected(), Some(0));
        app.on_key(KeyCode::Down.into());
        assert_eq!(app.table.selected(), Some(1));
        app.on_key(KeyCode::Char('m').into());
        assert_eq!(app.table.selected(), Some(0));
    }

    #[test]
    fn scrolling_past_the_end_stays_on_the_last_row() {
        let mut app = app();
        app.on_key(KeyCode::PageDown.into());
        app.on_key(KeyCode::PageDown.into());
        screen(&mut app);
        assert_eq!(app.table.selected(), Some(1));
    }
}
