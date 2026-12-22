use std::sync::mpsc::{
    self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, TrySendError,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::{Collector, Error, MIN_INTERVAL, Result, Snapshot};

/// Toma muestras en un hilo propio. Al soltarlo, el hilo se detiene.
pub struct Sampler {
    snapshots: Receiver<Result<Snapshot>>,
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Sampler {
    pub fn spawn(interval: Duration) -> Result<Self> {
        if interval < MIN_INTERVAL {
            return Err(Error::IntervalTooShort { min: MIN_INTERVAL });
        }
        let mut collector = Collector::new()?;
        Self::spawn_with(interval, move || collector.collect())
    }

    fn spawn_with(
        interval: Duration,
        collect: impl FnMut() -> Result<Snapshot> + Send + 'static,
    ) -> Result<Self> {
        let (snapshot_tx, snapshots) = mpsc::sync_channel(1);
        let (stop, stop_rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("sampler".into())
            .spawn(move || run(interval, collect, &snapshot_tx, &stop_rx))
            .map_err(Error::ThreadSpawn)?;
        Ok(Self {
            snapshots,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    /// Devuelve la muestra pendiente, si la hay, sin bloquear.
    pub fn try_next(&self) -> Result<Option<Snapshot>> {
        match self.snapshots.try_recv() {
            Ok(result) => result.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(Error::SamplerStopped),
        }
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        // Cerrar el canal despierta al hilo aunque esté a mitad de la espera.
        // Tiene que ocurrir antes del join o se quedaría bloqueado.
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    interval: Duration,
    mut collect: impl FnMut() -> Result<Snapshot>,
    snapshots: &SyncSender<Result<Snapshot>>,
    stop: &Receiver<()>,
) {
    // La primera muestra sale en cuanto la CPU es calculable, sin esperar
    // un intervalo completo con la pantalla vacía.
    let mut wait = interval.min(MIN_INTERVAL);
    while let Err(RecvTimeoutError::Timeout) = stop.recv_timeout(wait) {
        match snapshots.try_send(collect()) {
            // Canal lleno: la interfaz va atrasada y esta muestra se descarta.
            Ok(()) | Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => return,
        }
        wait = interval;
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Instant, SystemTime};

    use super::*;

    fn empty_snapshot() -> Snapshot {
        Snapshot {
            taken_at: SystemTime::UNIX_EPOCH,
            cpu_percent: 0.0,
            used_memory_bytes: 0,
            total_memory_bytes: 0,
            processes: Vec::new(),
        }
    }

    fn wait_next(sampler: &Sampler) -> Result<Snapshot> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(snapshot) = sampler.try_next()? {
                return Ok(snapshot);
            }
            thread::sleep(Duration::from_millis(1));
        }
        panic!("no llegó ninguna muestra");
    }

    #[test]
    fn rejects_short_intervals() {
        let result = Sampler::spawn(Duration::from_millis(1));
        assert!(matches!(result, Err(Error::IntervalTooShort { .. })));
    }

    #[test]
    fn delivers_snapshots_and_errors() {
        let mut calls = 0;
        let sampler = Sampler::spawn_with(Duration::from_millis(1), move || {
            calls += 1;
            if calls == 1 {
                Ok(empty_snapshot())
            } else {
                Err(Error::NoProcesses)
            }
        })
        .unwrap();

        assert_eq!(wait_next(&sampler).unwrap(), empty_snapshot());
        assert!(matches!(wait_next(&sampler), Err(Error::NoProcesses)));
    }

    #[test]
    fn drop_interrupts_a_long_wait() {
        let sampler =
            Sampler::spawn_with(Duration::from_secs(3600), || Ok(empty_snapshot())).unwrap();
        // Tras la primera muestra, el hilo queda esperando una hora.
        wait_next(&sampler).unwrap();

        let start = Instant::now();
        drop(sampler);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn reports_a_dead_thread() {
        let sampler =
            Sampler::spawn_with(Duration::from_millis(1), || panic!("fallo provocado")).unwrap();
        assert!(matches!(wait_next(&sampler), Err(Error::SamplerStopped)));
    }
}
