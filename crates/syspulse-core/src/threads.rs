use std::collections::HashMap;

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::STATUS_INFO_LENGTH_MISMATCH;
use windows::Win32::System::WindowsProgramming::{
    SYSTEM_PROCESS_INFORMATION, SYSTEM_THREAD_INFORMATION,
};

use crate::Result;

// Valores de KTHREAD_STATE y KWAIT_REASON.
const STATE_WAITING: u32 = 5;
const REASON_SUSPENDED: u32 = 5;

#[derive(Debug, Clone, Copy, Default)]
pub struct Details {
    pub suspended: bool,
    pub memory_bytes: u64,
}

/// Memoria que se reutiliza entre consultas. Es de `u64` porque las
/// estructuras de Windows necesitan alineación de 8 bytes.
#[derive(Default)]
pub struct Buffer(Vec<u64>);

impl Buffer {
    /// Una sola llamada describe todos los procesos y sus hilos sin abrirlos,
    /// así que incluye los protegidos.
    pub fn query(&mut self) -> Result<HashMap<u32, Details>> {
        loop {
            let size = u32::try_from(self.0.len() * 8).unwrap_or(u32::MAX);
            let mut needed = 0;
            // SAFETY: el puntero y el tamaño describen el mismo Vec.
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    self.0.as_mut_ptr().cast(),
                    size,
                    &mut needed,
                )
            };
            if status != STATUS_INFO_LENGTH_MISMATCH {
                status.ok()?;
                break;
            }
            // Margen para los hilos que aparezcan antes del siguiente intento.
            self.0.resize(needed as usize / 8 + 8 * 1024, 0);
        }
        Ok(self.parse())
    }

    fn parse(&self) -> HashMap<u32, Details> {
        let mut result = HashMap::new();
        let mut entry = self.0.as_ptr().cast::<SYSTEM_PROCESS_INFORMATION>();
        loop {
            // SAFETY: Windows acaba de escribir aquí una lista de procesos. A
            // cada uno le siguen sus hilos, y NextEntryOffset lleva al siguiente.
            let (process, threads) = unsafe {
                let process = &*entry;
                let first = entry.add(1).cast::<SYSTEM_THREAD_INFORMATION>();
                let count = process.NumberOfThreads as usize;
                (process, std::slice::from_raw_parts(first, count))
            };
            let suspended = !threads.is_empty()
                && threads
                    .iter()
                    .all(|t| t.ThreadState == STATE_WAITING && t.WaitReason == REASON_SUSPENDED);
            result.insert(
                process.UniqueProcessId.0 as usize as u32,
                Details {
                    suspended,
                    memory_bytes: process.WorkingSetSize as u64,
                },
            );
            if process.NextEntryOffset == 0 {
                return result;
            }
            // SAFETY: el desplazamiento lo da Windows y queda dentro del buffer.
            entry = unsafe { entry.byte_add(process.NextEntryOffset as usize) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_the_current_process_and_the_protected_ones() {
        let details = Buffer::default().query().unwrap();
        let own = details[&std::process::id()];
        assert!(!own.suspended);
        assert!(own.memory_bytes > 0);
        // El PID 4 es siempre System, que no se puede abrir.
        assert!(details[&4].memory_bytes > 0);
    }
}
