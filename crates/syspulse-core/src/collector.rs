use std::thread;
use std::time::{Duration, SystemTime};

use sysinfo::{MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::{Error, ProcessId, ProcessInfo, Result, Snapshot, threads};

/// Por debajo de este tiempo entre muestras, sysinfo no recalcula la CPU.
pub const MIN_INTERVAL: Duration = sysinfo::MINIMUM_CPU_UPDATE_INTERVAL;

pub struct Collector {
    system: System,
    threads: threads::Buffer,
}

impl Collector {
    /// Bloquea durante [`MIN_INTERVAL`] y hay que esperar otro tanto antes de
    /// llamar a [`Collector::collect`].
    ///
    /// En Windows, sysinfo 0.40 no guarda los contadores de CPU en la primera
    /// lectura de un proceso. La segunda da el promedio desde el arranque del
    /// equipo y solo la tercera mide el intervalo. Aquí se hacen las dos primeras.
    pub fn new() -> Result<Self> {
        let mut collector = Self {
            system: System::new()?,
            threads: threads::Buffer::default(),
        };
        collector.refresh()?;
        thread::sleep(MIN_INTERVAL);
        collector.refresh()?;
        Ok(collector)
    }

    pub fn collect(&mut self) -> Result<Snapshot> {
        self.refresh()?;
        let details = self.threads.query()?;

        // sysinfo da la CPU por proceso relativa a un núcleo (puede pasar de 100).
        let cores = self.system.cpus().len().max(1) as f32;
        let processes = self
            .system
            .processes()
            .iter()
            .map(|(pid, process)| {
                let pid = pid.as_u32();
                let details = details.get(&pid).copied().unwrap_or_default();
                ProcessInfo {
                    id: ProcessId {
                        pid,
                        start_time: process.start_time(),
                    },
                    name: process.name().to_string_lossy().into_owned(),
                    cpu_percent: process.cpu_usage() / cores,
                    // sysinfo da 0 si no puede abrir el proceso.
                    memory_bytes: process.memory().max(details.memory_bytes),
                    suspended: details.suspended,
                    parent: process.parent().map(|pid| pid.as_u32()),
                }
            })
            .collect();

        Ok(Snapshot {
            taken_at: SystemTime::now(),
            cpu_percent: self.system.global_cpu_usage(),
            used_memory_bytes: self.system.used_memory(),
            total_memory_bytes: self.system.total_memory(),
            processes,
        })
    }

    fn refresh(&mut self) -> Result<()> {
        self.system.refresh_cpu_usage();
        self.system
            .refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        // Solo CPU y memoria: leer rutas, usuario o entorno abre más handles.
        let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
        self.system
            .refresh_processes_specifics(ProcessesToUpdate::All, true, kind);

        if self.system.processes().is_empty() {
            return Err(Error::NoProcesses);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn finds_the_current_process() {
        let mut collector = Collector::new().unwrap();
        thread::sleep(MIN_INTERVAL);
        let snapshot = collector.collect().unwrap();

        let own = snapshot
            .processes
            .iter()
            .find(|p| p.id.pid == std::process::id())
            .expect("el proceso de prueba debe estar en la lista");
        assert!(own.memory_bytes > 0);
        assert!(own.id.start_time > 0);
        assert!(snapshot.used_memory_bytes <= snapshot.total_memory_bytes);
    }

    #[test]
    fn first_sample_measures_current_cpu() {
        let running = AtomicBool::new(true);
        let (cpu, one_core) = thread::scope(|scope| {
            scope.spawn(|| {
                while running.load(Ordering::Relaxed) {
                    std::hint::spin_loop()
                }
            });
            let mut collector = Collector::new().unwrap();
            thread::sleep(MIN_INTERVAL * 2);
            let snapshot = collector.collect().unwrap();
            running.store(false, Ordering::Relaxed);

            let own = snapshot
                .processes
                .iter()
                .find(|p| p.id.pid == std::process::id())
                .unwrap();
            (
                own.cpu_percent,
                100.0 / collector.system.cpus().len() as f32,
            )
        });
        // Margen amplio y ventana de 400 ms: en CI el hilo comparte núcleo con otras tareas.
        assert!(cpu > one_core * 0.25, "{cpu} % con un hilo ocupado");
    }
}
