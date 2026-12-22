use std::error::Error;

use syspulse_core::{Event, SkipReason, Step};

pub fn step(step: &Step) -> String {
    match step {
        Step::Suspend { id, name } => format!("suspender  {name} (PID {})", id.pid),
        Step::Close { id, name } => format!("cerrar     {name} (PID {})", id.pid),
        Step::Launch { target } => format!("abrir      {target}"),
    }
}

pub fn skipped(name: &str, reason: SkipReason) -> String {
    let reason = match reason {
        SkipReason::AlreadySuspended => "ya estaba suspendido",
        SkipReason::RunsSysPulse => "SysPulse se ejecuta dentro de él",
    };
    format!("omitir     {name}: {reason}")
}

pub fn event(event: &Event) -> String {
    match event {
        Event::Activated { profile } => format!("Perfil {profile:?} activado"),
        Event::Deactivated { profile } => format!("Perfil {profile:?} terminado"),
        Event::Done(done) => format!("  {}", step(done)),
        Event::Skipped { name, reason } => format!("  {}", skipped(name, *reason)),
        Event::Resumed { id, name } => format!("  reanudar   {name} (PID {})", id.pid),
        Event::Failed(error) => {
            let mut text = format!("  fallo      {error}");
            let mut source = error.source();
            while let Some(cause) = source {
                text.push_str(&format!(": {cause}"));
                source = cause.source();
            }
            text
        }
    }
}
