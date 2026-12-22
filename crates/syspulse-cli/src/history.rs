use std::io::Write;
use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use syspulse_core::Store;

use crate::{format, output};

pub fn run(data_dir: &Path, limit: u32) -> Result<()> {
    let sessions = Store::open(data_dir)?.history(limit)?;
    output::write(|out| {
        if sessions.is_empty() {
            return writeln!(out, "Todavía no hay sesiones guardadas.");
        }
        writeln!(
            out,
            "{:<16}  {:>10}  {:>9}  {:>10}  PERFIL",
            "INICIO", "DURACIÓN", "CPU MEDIA", "RAM MÁXIMA"
        )?;
        for session in &sessions {
            writeln!(
                out,
                "{:<16}  {:>10}  {:>9}  {:>10}  {}",
                session.started_at,
                session.duration.map_or("sin cerrar".into(), duration),
                session
                    .average_cpu_percent
                    .map_or("-".into(), |cpu| format!("{cpu:.1} %")),
                session.max_memory_bytes.map_or("-".into(), format::bytes),
                session.profile,
            )?;
        }
        Ok(())
    })
}

fn duration(value: Duration) -> String {
    let seconds = value.as_secs();
    format!(
        "{}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_keeps_two_digits() {
        assert_eq!(duration(Duration::from_secs(3_725)), "1:02:05");
        assert_eq!(duration(Duration::from_secs(90_000)), "25:00:00");
    }
}
