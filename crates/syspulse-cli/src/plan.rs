use std::io::{self, Write};
use std::path::Path;

use anyhow::Result;
use syspulse_core::{Collector, Config, Plan, plan};

use crate::{events, output};

pub fn run(config: &Path, profile_name: &str) -> Result<()> {
    let config = Config::load(config)?;
    let profile = config.profile(profile_name)?;
    // Aquí la CPU da igual, así que no hace falta esperar entre lecturas.
    let snapshot = Collector::new()?.collect()?;

    match plan(profile, &snapshot.processes, std::process::id()) {
        Some(plan) => output::write(|out| print(out, profile_name, &plan)),
        None => output::write(|out| {
            writeln!(
                out,
                "{} no está abierto: el perfil {profile_name:?} no haría nada.",
                profile.trigger()
            )
        }),
    }
}

fn print(out: &mut impl Write, profile_name: &str, plan: &Plan) -> io::Result<()> {
    writeln!(
        out,
        "Simulación del perfil {profile_name:?}. No se modifica ningún proceso."
    )?;
    if plan.steps.is_empty() {
        writeln!(out, "No hay nada que hacer.")?;
    }
    for step in &plan.steps {
        writeln!(out, "  {}", events::step(step))?;
    }
    for (name, reason) in &plan.skipped {
        writeln!(out, "  {}", events::skipped(name, *reason))?;
    }
    if !plan.not_running.is_empty() {
        writeln!(out, "No están abiertos: {}", plan.not_running.join(", "))?;
    }
    Ok(())
}
