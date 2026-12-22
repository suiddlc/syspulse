use std::io::{self, ErrorKind, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use syspulse_core::{
    Config, Control, DryRun, Engine, Event, InstanceLock, Sampler, Store, WindowsControl,
};
use windows::Win32::System::Console::{CTRL_CLOSE_EVENT, SetConsoleCtrlHandler};
use windows::core::BOOL;

use crate::events;

const INTERVAL: Duration = Duration::from_secs(2);
const STOP_CHECK: Duration = Duration::from_millis(100);

static STOP: AtomicBool = AtomicBool::new(false);

/// Sin `data_dir` es una simulación: el mismo motor, con un control que no hace
/// nada y una base de datos en memoria.
pub fn run(config: &Path, profile: Option<&str>, data_dir: Option<&Path>) -> Result<()> {
    let mut config = Config::load(config)?;
    if let Some(name) = profile {
        config = config.only(name)?;
    }
    // Antes de suspender nada, para que ningún Ctrl+C escape.
    // SAFETY: on_console_event es una función estática y vale en cualquier hilo.
    unsafe { SetConsoleCtrlHandler(Some(on_console_event), true) }
        .context("no se pudo preparar el cierre con Ctrl+C")?;

    let triggers: Vec<_> = config.profiles().map(|(_, p)| p.trigger()).collect();
    let waiting = format!("Esperando a {}. Ctrl+C para salir.", triggers.join(", "));
    match data_dir {
        Some(dir) => {
            let _lock = InstanceLock::acquire(dir)?;
            let mut engine = Engine::new(WindowsControl, Store::open(dir)?);
            print(&engine.recover()?)?;
            say(&waiting)?;
            watch(&config, &mut engine)
        }
        None => {
            say("Simulación: no se modifica ningún proceso. Usa --apply para actuar.")?;
            say(&waiting)?;
            watch(&config, &mut Engine::new(DryRun, Store::in_memory()?))
        }
    }
}

pub fn restore(data_dir: &Path) -> Result<()> {
    let _lock = InstanceLock::acquire(data_dir)?;
    let events = Engine::new(WindowsControl, Store::open(data_dir)?).recover()?;
    if events.is_empty() {
        say("No había nada suspendido por SysPulse.")?;
    }
    print(&events)
}

fn watch<C: Control>(config: &Config, engine: &mut Engine<C>) -> Result<()> {
    let result = watch_until_stopped(config, engine);
    // Siempre, también si lo anterior falló.
    let mut events = Vec::new();
    let finished = engine.finish(&mut events);
    let printed = print(&events);
    result.and(finished.map_err(Into::into)).and(printed)
}

fn watch_until_stopped<C: Control>(config: &Config, engine: &mut Engine<C>) -> Result<()> {
    let sampler = Sampler::spawn(INTERVAL)?;
    while !STOP.load(Ordering::Relaxed) {
        if let Some(snapshot) = sampler.try_next()? {
            let mut events = Vec::new();
            let updated = engine.update(config, &snapshot, std::process::id(), &mut events);
            print(&events)?;
            updated?;
        }
        thread::sleep(STOP_CHECK);
    }
    Ok(())
}

fn print(events: &[Event]) -> Result<()> {
    events.iter().try_for_each(|e| say(&events::event(e)))
}

/// Como println!, pero sin panic. Si nadie lee la salida se sigue trabajando:
/// los perfiles importan más que el registro.
fn say(line: &str) -> Result<()> {
    match writeln!(io::stdout(), "{line}") {
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result.context("no se pudo escribir la salida"),
    }
}

unsafe extern "system" fn on_console_event(event: u32) -> BOOL {
    STOP.store(true, Ordering::Relaxed);
    if event == CTRL_CLOSE_EVENT {
        // Al cerrar la ventana, Windows mata el programa en cuanto esta función
        // vuelve. La espera deja que el hilo principal reanude los procesos; al
        // terminar él, termina también esta espera.
        thread::sleep(Duration::from_secs(30));
    }
    true.into()
}
