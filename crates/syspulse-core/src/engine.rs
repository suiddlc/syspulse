use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use crate::{Config, Control, Error, ProcessId, Result, SkipReason, Snapshot, Step, Store, plan};

const METRICS_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub enum Event {
    Activated {
        profile: String,
    },
    Deactivated {
        profile: String,
    },
    Done(Step),
    Skipped {
        name: String,
        reason: SkipReason,
    },
    Resumed {
        id: ProcessId,
        name: String,
    },
    /// Una acción que falló. El resto del perfil continúa.
    Failed(Error),
}

/// Aplica los perfiles cuando se abre su `trigger` y los deshace al cerrarse.
///
/// Cada proceso se anota en la base de datos antes de suspenderlo. Si SysPulse
/// muere, [`Engine::recover`] encuentra la nota y lo reanuda.
pub struct Engine<C: Control> {
    control: C,
    store: Store,
    active: BTreeMap<String, Session>,
}

struct Session {
    id: i64,
    suspended: Vec<(ProcessId, String)>,
    last_metrics: Option<SystemTime>,
}

impl<C: Control> Engine<C> {
    pub fn new(control: C, store: Store) -> Self {
        Self {
            control,
            store,
            active: BTreeMap::new(),
        }
    }

    /// Reanuda lo que dejó suspendido una ejecución anterior.
    pub fn recover(&mut self) -> Result<Vec<Event>> {
        let mut events = Vec::new();
        for (id, name) in self.store.suspended()? {
            self.resume(id, name, &mut events)?;
        }
        Ok(events)
    }

    /// Los eventos se añaden a `events` para no perderlos si algo falla a mitad.
    pub fn update(
        &mut self,
        config: &Config,
        snapshot: &Snapshot,
        own_pid: u32,
        events: &mut Vec<Event>,
    ) -> Result<()> {
        let active_before = self.active.len();
        let mut starting = Vec::new();
        for (name, profile) in config.profiles() {
            match plan(profile, &snapshot.processes, own_pid) {
                None => self.deactivate(name, snapshot.taken_at, events)?,
                Some(plan) if !self.active.contains_key(name) => starting.push((name, plan)),
                Some(_) => {}
            }
        }

        // Lo que se acaba de reanudar todavía figura como suspendido en esta
        // muestra. Los perfiles nuevos esperan a la siguiente.
        if self.active.len() < active_before {
            return Ok(());
        }

        for (profile, plan) in starting {
            let id = self.store.begin_session(profile, snapshot.taken_at)?;
            self.active.insert(
                profile.to_owned(),
                Session {
                    id,
                    suspended: Vec::new(),
                    last_metrics: None,
                },
            );
            events.push(Event::Activated {
                profile: profile.to_owned(),
            });
            for (name, reason) in plan.skipped {
                events.push(Event::Skipped { name, reason });
            }
            self.apply(profile, plan.steps, events)?;
        }

        for session in self.active.values_mut() {
            let due = session.last_metrics.is_none_or(|last| {
                // Si el reloj se atrasó, duration_since falla y se anota igual.
                snapshot
                    .taken_at
                    .duration_since(last)
                    .map_or(true, |elapsed| elapsed >= METRICS_INTERVAL)
            });
            if due {
                self.store.add_metrics(session.id, snapshot)?;
                session.last_metrics = Some(snapshot.taken_at);
            }
        }
        Ok(())
    }

    /// Termina todos los perfiles y reanuda lo suspendido.
    pub fn finish(&mut self, events: &mut Vec<Event>) -> Result<()> {
        let mut result = Ok(());
        while let Some(profile) = self.active.keys().next().cloned() {
            // Un fallo con un perfil no debe dejar suspendidos los de otro.
            let outcome = self.deactivate(&profile, SystemTime::now(), events);
            result = result.and(outcome);
        }
        result
    }

    fn apply(&mut self, profile: &str, steps: Vec<Step>, events: &mut Vec<Event>) -> Result<()> {
        // Los programas con varios procesos suelen tener ventana solo en uno.
        let mut closed = Vec::new();
        let mut without_window = Vec::new();
        for step in steps {
            let outcome = match &step {
                Step::Suspend { id, name } => {
                    if self.is_held(*id) {
                        continue;
                    }
                    self.suspend(profile, *id, name)?
                }
                Step::Close { id, name } => {
                    let outcome = self.control.close(*id, name);
                    if outcome.is_ok() {
                        closed.push(name.to_lowercase());
                    }
                    outcome
                }
                Step::Launch { target } => self.control.launch(target),
            };
            match outcome {
                Ok(()) => events.push(Event::Done(step)),
                Err(Error::NoWindow { name }) => without_window.push(name),
                Err(e) => events.push(Event::Failed(e)),
            }
        }
        without_window.dedup_by_key(|name| name.to_lowercase());
        without_window.retain(|name| !closed.contains(&name.to_lowercase()));
        events.extend(
            without_window
                .into_iter()
                .map(|name| Event::Failed(Error::NoWindow { name })),
        );
        Ok(())
    }

    /// El `Result` exterior es un fallo de la base de datos; el interior, de Windows.
    fn suspend(&mut self, profile: &str, id: ProcessId, name: &str) -> Result<Result<()>> {
        // La nota va antes: si SysPulse muere entre las dos líneas, reanudar un
        // proceso que no llegó a suspenderse no hace nada.
        self.store.add_suspended(id, name)?;
        if let Err(e) = self.control.suspend(id, name) {
            self.store.remove_suspended(id)?;
            return Ok(Err(e));
        }
        if let Some(session) = self.active.get_mut(profile) {
            session.suspended.push((id, name.to_owned()));
        }
        Ok(Ok(()))
    }

    fn is_held(&self, id: ProcessId) -> bool {
        self.active
            .values()
            .any(|s| s.suspended.iter().any(|(held, _)| *held == id))
    }

    fn deactivate(
        &mut self,
        profile: &str,
        now: SystemTime,
        events: &mut Vec<Event>,
    ) -> Result<()> {
        let Some(session) = self.active.remove(profile) else {
            return Ok(());
        };
        let mut result = Ok(());
        for (id, name) in session.suspended {
            result = result.and(self.resume(id, name, events));
        }
        events.push(Event::Deactivated {
            profile: profile.to_owned(),
        });
        result.and(self.store.end_session(session.id, now))
    }

    fn resume(&mut self, id: ProcessId, name: String, events: &mut Vec<Event>) -> Result<()> {
        match self.control.resume(id, &name) {
            Ok(()) => events.push(Event::Resumed { id, name }),
            // Se cerró mientras estaba suspendido: no queda nada que restaurar.
            Err(Error::ProcessGone { .. }) => {}
            // La nota se conserva para poder intentarlo otra vez.
            Err(e) => {
                events.push(Event::Failed(e));
                return Ok(());
            }
        }
        self.store.remove_suspended(id)
    }
}

impl<C: Control> Drop for Engine<C> {
    fn drop(&mut self) {
        // Cubre un panic o un error que salga sin llamar a finish.
        let _ = self.finish(&mut Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::ProcessInfo;

    const CONFIG: &str = r#"
        [profiles.juego]
        trigger = "cs2.exe"
        suspend = ["a.exe", "b.exe"]
        close = ["c.exe"]

        [profiles.trabajo]
        trigger = "code.exe"
        suspend = ["b.exe"]
        launch = ["d.exe"]
    "#;

    #[derive(Default)]
    struct State {
        log: Vec<String>,
        suspended: Vec<u32>,
        fail_suspend: Option<u32>,
        fail_resume: bool,
        gone: bool,
        no_window: Vec<u32>,
    }

    #[derive(Clone, Default)]
    struct Fake(Rc<RefCell<State>>);

    fn failure(name: &str) -> Error {
        Error::CriticalProcess { name: name.into() }
    }

    impl Control for Fake {
        fn suspend(&mut self, id: ProcessId, name: &str) -> Result<()> {
            let mut state = self.0.borrow_mut();
            if state.fail_suspend == Some(id.pid) {
                return Err(failure(name));
            }
            state.suspended.push(id.pid);
            state.log.push(format!("suspend {}", id.pid));
            Ok(())
        }
        fn resume(&mut self, id: ProcessId, name: &str) -> Result<()> {
            let mut state = self.0.borrow_mut();
            if state.gone {
                return Err(Error::ProcessGone { name: name.into() });
            }
            if state.fail_resume {
                return Err(failure(name));
            }
            state.suspended.retain(|pid| *pid != id.pid);
            state.log.push(format!("resume {}", id.pid));
            Ok(())
        }
        fn close(&mut self, id: ProcessId, name: &str) -> Result<()> {
            let mut state = self.0.borrow_mut();
            if state.no_window.contains(&id.pid) {
                return Err(Error::NoWindow { name: name.into() });
            }
            state.log.push(format!("close {}", id.pid));
            Ok(())
        }
        fn launch(&mut self, target: &str) -> Result<()> {
            self.0.borrow_mut().log.push(format!("launch {target}"));
            Ok(())
        }
    }

    struct Fixture {
        fake: Fake,
        engine: Engine<Fake>,
        config: Config,
    }

    impl Fixture {
        fn new() -> Self {
            let fake = Fake::default();
            Self {
                engine: Engine::new(fake.clone(), Store::in_memory().unwrap()),
                fake,
                config: Config::parse(CONFIG).unwrap(),
            }
        }

        fn see(&mut self, names: &[(u32, &str)]) -> Vec<Event> {
            self.see_at(0, names)
        }

        fn see_at(&mut self, second: u64, names: &[(u32, &str)]) -> Vec<Event> {
            let processes = names
                .iter()
                .map(|(pid, name)| ProcessInfo {
                    id: ProcessId {
                        pid: *pid,
                        start_time: 1,
                    },
                    name: name.to_string(),
                    cpu_percent: 0.0,
                    memory_bytes: 0,
                    suspended: false,
                    parent: None,
                })
                .collect();
            let snapshot = Snapshot {
                taken_at: SystemTime::UNIX_EPOCH + Duration::from_secs(second),
                cpu_percent: 50.0,
                used_memory_bytes: 1,
                total_memory_bytes: 2,
                processes,
            };
            let mut events = Vec::new();
            self.engine
                .update(&self.config, &snapshot, 999, &mut events)
                .unwrap();
            events
        }

        fn log(&self) -> Vec<String> {
            std::mem::take(&mut self.fake.0.borrow_mut().log)
        }

        fn journal(&self) -> usize {
            self.engine.store.suspended().unwrap().len()
        }
    }

    const APPS: [(u32, &str); 3] = [(10, "a.exe"), (11, "b.exe"), (12, "c.exe")];

    fn with(extra: &[(u32, &'static str)]) -> Vec<(u32, &'static str)> {
        [&APPS[..], extra].concat()
    }

    #[test]
    fn applies_once_and_restores_when_the_trigger_closes() {
        let mut f = Fixture::new();
        assert!(f.see(&APPS).is_empty());

        f.see(&with(&[(1, "cs2.exe")]));
        assert_eq!(f.log(), ["suspend 10", "suspend 11", "close 12"]);
        assert_eq!(f.journal(), 2);
        assert!(f.see(&with(&[(1, "cs2.exe")])).is_empty());

        f.see(&APPS);
        assert_eq!(f.log(), ["resume 10", "resume 11"]);
        assert_eq!(f.journal(), 0);
        let history = f.engine.store.history(9).unwrap();
        assert!(history[0].duration.is_some());
    }

    #[test]
    fn two_profiles_do_not_suspend_the_same_process_twice() {
        let mut f = Fixture::new();
        f.see(&with(&[(1, "cs2.exe"), (2, "code.exe")]));
        assert_eq!(
            f.log(),
            ["suspend 10", "suspend 11", "close 12", "launch d.exe"]
        );
        f.see(&with(&[(1, "cs2.exe")]));
        assert!(f.log().is_empty());
        f.see(&APPS);
        assert_eq!(f.log(), ["resume 10", "resume 11"]);
    }

    #[test]
    fn a_new_profile_waits_for_a_fresh_snapshot_when_another_ends() {
        let mut f = Fixture::new();
        f.see(&with(&[(1, "cs2.exe")]));
        f.log();
        f.see(&with(&[(2, "code.exe")]));
        assert_eq!(f.log(), ["resume 10", "resume 11"]);
        f.see(&with(&[(2, "code.exe")]));
        assert_eq!(f.log(), ["suspend 11", "launch d.exe"]);
    }

    #[test]
    fn a_failed_suspend_leaves_no_note_and_the_rest_continues() {
        let mut f = Fixture::new();
        f.fake.0.borrow_mut().fail_suspend = Some(10);
        let events = f.see(&with(&[(1, "cs2.exe")]));
        assert!(events.iter().any(|e| matches!(e, Event::Failed(_))));
        assert_eq!(f.log(), ["suspend 11", "close 12"]);
        assert_eq!(f.journal(), 1);
    }

    #[test]
    fn dropping_the_engine_resumes_everything() {
        let mut f = Fixture::new();
        f.see(&with(&[(1, "cs2.exe")]));
        assert_eq!(f.fake.0.borrow().suspended, [10, 11]);
        drop(f.engine);
        assert!(f.fake.0.borrow().suspended.is_empty());
    }

    #[test]
    fn recover_resumes_what_a_crash_left_suspended() {
        let store = Store::in_memory().unwrap();
        let id = ProcessId {
            pid: 10,
            start_time: 1,
        };
        store.add_suspended(id, "a.exe").unwrap();
        let fake = Fake::default();
        let mut engine = Engine::new(fake.clone(), store);

        // Si no se puede reanudar, la nota sigue ahí para otro intento.
        fake.0.borrow_mut().fail_resume = true;
        engine.recover().unwrap();
        assert_eq!(engine.store.suspended().unwrap().len(), 1);

        fake.0.borrow_mut().fail_resume = false;
        engine.recover().unwrap();
        assert_eq!(fake.0.borrow().log, ["resume 10"]);
        assert!(engine.store.suspended().unwrap().is_empty());
    }

    #[test]
    fn a_process_that_closed_meanwhile_is_forgotten() {
        let mut f = Fixture::new();
        f.see(&with(&[(1, "cs2.exe")]));
        f.fake.0.borrow_mut().gone = true;
        let events = f.see(&APPS);
        assert!(!events.iter().any(|e| matches!(e, Event::Failed(_))));
        assert_eq!(f.journal(), 0);
    }

    #[test]
    fn missing_window_is_reported_only_if_no_process_had_one() {
        let game = [(1, "cs2.exe"), (12, "c.exe"), (13, "C.exe")];
        for (no_window, expected) in [(vec![13], 0), (vec![12, 13], 1)] {
            let mut f = Fixture::new();
            f.fake.0.borrow_mut().no_window = no_window;
            let events = f.see(&game);
            let failed = events.iter().filter(|e| matches!(e, Event::Failed(_)));
            assert_eq!(failed.count(), expected);
        }
    }

    #[test]
    fn metrics_are_spaced_out() {
        let mut f = Fixture::new();
        for second in [0, 2, 9, 10, 12, 20] {
            f.see_at(second, &with(&[(1, "cs2.exe")]));
        }
        f.see_at(30, &APPS);
        assert_eq!(f.engine.store.metrics_count(), 3);
    }
}
