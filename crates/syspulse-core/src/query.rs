use std::cmp::Reverse;

use crate::ProcessInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Cpu,
    Memory,
    Name,
    Pid,
}

/// Filtra por nombre (sin distinguir mayúsculas) y ordena: CPU y memoria de
/// mayor a menor, nombre y PID de menor a mayor.
pub fn select<'a>(
    processes: &'a [ProcessInfo],
    filter: Option<&str>,
    key: SortKey,
) -> Vec<&'a ProcessInfo> {
    let filter = filter.unwrap_or_default().to_lowercase();
    let mut rows: Vec<_> = processes
        .iter()
        .filter(|p| filter.is_empty() || p.name.to_lowercase().contains(&filter))
        .collect();

    // El PID desempata: sin él, las filas con 0 % de CPU cambiarían de sitio
    // en cada muestra, porque sysinfo entrega los procesos en un HashMap.
    match key {
        SortKey::Cpu => rows.sort_unstable_by(|a, b| {
            b.cpu_percent
                .total_cmp(&a.cpu_percent)
                .then(a.id.pid.cmp(&b.id.pid))
        }),
        SortKey::Memory => rows.sort_unstable_by_key(|p| (Reverse(p.memory_bytes), p.id.pid)),
        SortKey::Name => rows.sort_by_cached_key(|p| (p.name.to_lowercase(), p.id.pid)),
        SortKey::Pid => rows.sort_unstable_by_key(|p| p.id.pid),
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProcessId;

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

    fn sample() -> Vec<ProcessInfo> {
        vec![
            process(30, "chrome.exe", 5.0, 300),
            process(10, "Code.exe", 0.0, 900),
            process(20, "cs2.exe", 80.0, 500),
            process(5, "chrome.exe", 0.0, 300),
        ]
    }

    fn pids(filter: Option<&str>, key: SortKey) -> Vec<u32> {
        select(&sample(), filter, key)
            .iter()
            .map(|p| p.id.pid)
            .collect()
    }

    #[test]
    fn sorts_by_each_key_with_pid_as_tiebreaker() {
        assert_eq!(pids(None, SortKey::Cpu), [20, 30, 5, 10]);
        assert_eq!(pids(None, SortKey::Memory), [10, 20, 5, 30]);
        assert_eq!(pids(None, SortKey::Name), [5, 30, 10, 20]);
        assert_eq!(pids(None, SortKey::Pid), [5, 10, 20, 30]);
    }

    #[test]
    fn filter_ignores_case() {
        assert_eq!(pids(Some("CHROME"), SortKey::Pid), [5, 30]);
        assert_eq!(pids(Some("code"), SortKey::Pid), [10]);
        assert!(pids(Some("no-existe"), SortKey::Pid).is_empty());
    }
}
