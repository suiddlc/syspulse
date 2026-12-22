use std::collections::HashSet;

use crate::config::launch_name;
use crate::{ProcessId, ProcessInfo, Profile};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Suspend { id: ProcessId, name: String },
    Close { id: ProcessId, name: String },
    Launch { target: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// Reanudarlo al salir del perfil desharía algo que no hizo SysPulse.
    AlreadySuspended,
    /// SysPulse se ejecuta dentro de él: suspenderlo impediría reanudar nada.
    RunsSysPulse,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub skipped: Vec<(String, SkipReason)>,
    /// Nombres de `suspend` o `close` sin ningún proceso abierto.
    pub not_running: Vec<String>,
}

/// Calcula qué haría un perfil, sin tocar el sistema. Devuelve `None` si el
/// proceso que lo activa no está abierto.
pub fn plan(profile: &Profile, processes: &[ProcessInfo], own_pid: u32) -> Option<Plan> {
    if find(processes, &profile.trigger).is_empty() {
        return None;
    }

    let own_family = with_ancestors(processes, own_pid);
    let mut plan = Plan::default();
    for name in &profile.suspend {
        plan.add(processes, &own_family, name, |id, name| Step::Suspend {
            id,
            name,
        });
    }
    for name in &profile.close {
        plan.add(processes, &own_family, name, |id, name| Step::Close {
            id,
            name,
        });
    }
    for target in &profile.launch {
        if find(processes, launch_name(target)).is_empty() {
            plan.steps.push(Step::Launch {
                target: target.clone(),
            });
        }
    }
    Some(plan)
}

impl Plan {
    fn add(
        &mut self,
        processes: &[ProcessInfo],
        own_family: &HashSet<u32>,
        name: &str,
        step: impl Fn(ProcessId, String) -> Step,
    ) {
        let found = find(processes, name);
        if found.is_empty() {
            self.not_running.push(name.to_owned());
        }
        for process in found {
            let reason = if own_family.contains(&process.id.pid) {
                SkipReason::RunsSysPulse
            } else if process.suspended {
                SkipReason::AlreadySuspended
            } else {
                self.steps.push(step(process.id, process.name.clone()));
                continue;
            };
            self.skipped.push((process.name.clone(), reason));
        }
    }
}

/// Nombre completo y sin distinguir mayúsculas, igual que la lista de protegidos.
fn find<'a>(processes: &'a [ProcessInfo], name: &str) -> Vec<&'a ProcessInfo> {
    let name = name.to_lowercase();
    let mut found: Vec<_> = processes
        .iter()
        .filter(|p| p.name.to_lowercase() == name)
        .collect();
    found.sort_unstable_by_key(|p| p.id.pid);
    found
}

/// El PID del padre puede ser de un proceso ya cerrado y estar reutilizado. En
/// ese caso se protege uno de más, que es el error aceptable.
fn with_ancestors(processes: &[ProcessInfo], pid: u32) -> HashSet<u32> {
    let mut family = HashSet::new();
    let mut next = Some(pid);
    // insert devuelve false si ya estaba, y eso corta un posible ciclo.
    while let Some(pid) = next
        && family.insert(pid)
    {
        next = processes
            .iter()
            .find(|p| p.id.pid == pid)
            .and_then(|p| p.parent);
    }
    family
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    const OWN_PID: u32 = 1000;
    const CONFIG: &str = r#"
        [profiles.juego]
        trigger = "cs2.exe"
        suspend = ["Discord.exe", "OneDrive.exe"]
        close = ["Updater.exe"]
        launch = ["obs64.exe", 'C:\Tools\Notas.exe']
    "#;

    fn id(pid: u32) -> ProcessId {
        ProcessId { pid, start_time: 1 }
    }

    fn process(pid: u32, name: &str) -> ProcessInfo {
        ProcessInfo {
            id: id(pid),
            name: name.into(),
            cpu_percent: 0.0,
            memory_bytes: 0,
            suspended: false,
            parent: None,
        }
    }

    fn plan_for(processes: &[ProcessInfo]) -> Option<Plan> {
        let config = Config::parse(CONFIG).unwrap();
        plan(config.profile("juego").unwrap(), processes, OWN_PID)
    }

    #[test]
    fn does_nothing_without_the_trigger() {
        assert_eq!(plan_for(&[process(1, "Discord.exe")]), None);
    }

    #[test]
    fn suspends_first_in_config_order_and_ignores_the_rest() {
        let processes = [
            process(90, "updater.exe"),
            process(50, "onedrive.exe"),
            process(40, "discord.exe"),
            process(7, "discord.exe"),
            process(3, "chrome.exe"),
            process(2, "DiscordHelper.exe"),
            process(1, "CS2.exe"),
        ];
        let plan = plan_for(&processes).unwrap();
        let suspend = |pid, name: &str| Step::Suspend {
            id: id(pid),
            name: name.into(),
        };
        let launch = |target: &str| Step::Launch {
            target: target.into(),
        };
        assert_eq!(
            plan.steps,
            [
                suspend(7, "discord.exe"),
                suspend(40, "discord.exe"),
                suspend(50, "onedrive.exe"),
                Step::Close {
                    id: id(90),
                    name: "updater.exe".into()
                },
                launch("obs64.exe"),
                launch(r"C:\Tools\Notas.exe"),
            ]
        );
        assert!(plan.not_running.is_empty());
    }

    #[test]
    fn reports_missing_names_and_does_not_open_twice() {
        let processes = [
            process(1, "cs2.exe"),
            process(2, "OBS64.exe"),
            process(3, "notas.exe"),
        ];
        let plan = plan_for(&processes).unwrap();
        assert!(plan.steps.is_empty());
        assert_eq!(
            plan.not_running,
            ["Discord.exe", "OneDrive.exe", "Updater.exe"]
        );
    }

    #[test]
    fn skips_suspended_processes_and_its_own_ancestors() {
        let mut own = process(OWN_PID, "syspulse.exe");
        own.parent = Some(20);
        // Ciclo entre 20 y 21: no debe colgarse.
        let mut shell = process(20, "Updater.exe");
        shell.parent = Some(21);
        let mut terminal = process(21, "OneDrive.exe");
        terminal.parent = Some(20);
        let mut frozen = process(30, "Discord.exe");
        frozen.suspended = true;

        let trigger = process(1, "cs2.exe");
        let plan = plan_for(&[own, shell, terminal, frozen, trigger]).unwrap();
        assert!(plan.steps.iter().all(|s| matches!(s, Step::Launch { .. })));
        assert_eq!(
            plan.skipped,
            [
                ("Discord.exe".into(), SkipReason::AlreadySuspended),
                ("OneDrive.exe".into(), SkipReason::RunsSysPulse),
                ("Updater.exe".into(), SkipReason::RunsSysPulse),
            ]
        );
    }
}
