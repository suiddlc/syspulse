use std::time::SystemTime;

/// Windows reutiliza los PID. La hora de inicio distingue un proceso de otro
/// que haya recibido el mismo número más tarde.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProcessId {
    pub pid: u32,
    /// Segundos desde la época Unix.
    pub start_time: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessInfo {
    pub id: ProcessId,
    pub name: String,
    /// De 0 a 100 sobre el total de la máquina, no sobre un núcleo.
    pub cpu_percent: f32,
    /// Working set: incluye páginas compartidas con otros procesos.
    pub memory_bytes: u64,
    /// Todos sus hilos están suspendidos.
    pub suspended: bool,
    pub parent: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub taken_at: SystemTime,
    pub cpu_percent: f32,
    pub used_memory_bytes: u64,
    pub total_memory_bytes: u64,
    pub processes: Vec<ProcessInfo>,
}
