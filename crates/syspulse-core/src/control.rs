use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use windows::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, FILETIME, HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, HWND, LPARAM,
    NTSTATUS, STILL_ACTIVE, SetHandleInformation, WPARAM,
};
use windows::Win32::System::Threading::{
    CREATE_NEW_CONSOLE, GetExitCodeProcess, GetProcessTimes, IsProcessCritical, OpenProcess,
    PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SUSPEND_RESUME, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};
use windows::core::{BOOL, PWSTR};

use crate::{Error, ProcessId, Result};

/// Acciones sobre procesos. Es un trait para simular con [`DryRun`] y para
/// probar el motor sin suspender nada.
pub trait Control {
    fn suspend(&mut self, id: ProcessId, name: &str) -> Result<()>;
    fn resume(&mut self, id: ProcessId, name: &str) -> Result<()>;
    /// Pide a sus ventanas que se cierren, como al pulsar la X.
    fn close(&mut self, id: ProcessId, name: &str) -> Result<()>;
    fn launch(&mut self, target: &str) -> Result<()>;
}

pub struct DryRun;

impl Control for DryRun {
    fn suspend(&mut self, _: ProcessId, _: &str) -> Result<()> {
        Ok(())
    }
    fn resume(&mut self, _: ProcessId, _: &str) -> Result<()> {
        Ok(())
    }
    fn close(&mut self, _: ProcessId, _: &str) -> Result<()> {
        Ok(())
    }
    fn launch(&mut self, _: &str) -> Result<()> {
        Ok(())
    }
}

pub struct WindowsControl;

// Win32 solo permite suspender hilo a hilo, y un proceso puede crear hilos
// mientras se recorren. Estas funciones de ntdll actúan sobre el proceso
// entero, pero Microsoft no las documenta.
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> NTSTATUS;
    fn NtResumeProcess(process: HANDLE) -> NTSTATUS;
}

impl Control for WindowsControl {
    fn suspend(&mut self, id: ProcessId, name: &str) -> Result<()> {
        let process = Process::open(id, name)?;
        process.refuse_critical()?;
        let handle = process.reopen(PROCESS_SUSPEND_RESUME)?;
        // SAFETY: el handle está abierto y tiene el permiso necesario.
        unsafe { NtSuspendProcess(raw(&handle)) }
            .ok()
            .map_err(|e| denied(name, e))
    }

    fn resume(&mut self, id: ProcessId, name: &str) -> Result<()> {
        let process = Process::open(id, name)?;
        let handle = process.reopen(PROCESS_SUSPEND_RESUME)?;
        // SAFETY: igual que en suspend.
        unsafe { NtResumeProcess(raw(&handle)) }
            .ok()
            .map_err(|e| denied(name, e))
    }

    fn close(&mut self, id: ProcessId, name: &str) -> Result<()> {
        // El handle sigue abierto hasta el final para que el PID no cambie de dueño.
        let process = Process::open(id, name)?;
        process.refuse_critical()?;
        let windows = visible_windows(id.pid)?;
        if windows.is_empty() {
            return Err(Error::NoWindow { name: name.into() });
        }
        for window in windows {
            // SAFETY: si la ventana ya no existe, la llamada devuelve un error.
            unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }
                .map_err(|e| denied(name, e))?;
        }
        Ok(())
    }

    fn launch(&mut self, target: &str) -> Result<()> {
        keep_output_private();
        // Consola propia: así un programa de terminal no escribe en la de
        // SysPulse ni recibe su Ctrl+C.
        Command::new(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NEW_CONSOLE.0)
            .spawn()
            .map(drop)
            .map_err(|source| Error::Launch {
                target: target.into(),
                source,
            })
    }
}

/// Un programa hijo recibe copia de los handles heredables aunque su salida sea
/// otra. Con `syspulse run | ...`, el lector esperaría hasta que se cerrara el
/// último programa abierto por SysPulse.
fn keep_output_private() {
    let handles = [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ];
    for handle in handles {
        // Falla si no hay salida, como en un programa sin consola. No importa:
        // entonces tampoco hay nada que heredar.
        // SAFETY: solo cambia un indicador de un handle de este proceso.
        let _ =
            unsafe { SetHandleInformation(HANDLE(handle), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) };
    }
}

/// Proceso abierto cuya identidad ya se comprobó. Mientras el handle exista,
/// Windows no asigna ese PID a otro proceso.
struct Process<'a> {
    pid: u32,
    name: &'a str,
    handle: OwnedHandle,
}

impl<'a> Process<'a> {
    fn open(id: ProcessId, name: &'a str) -> Result<Self> {
        let process = Self {
            pid: id.pid,
            name,
            handle: open(id.pid, name, PROCESS_QUERY_LIMITED_INFORMATION)?,
        };
        if process.is_running()?
            && process.start_time()? == id.start_time
            && process.image_name()?.to_lowercase() == name.to_lowercase()
        {
            Ok(process)
        } else {
            Err(Error::ProcessGone { name: name.into() })
        }
    }

    fn reopen(&self, access: PROCESS_ACCESS_RIGHTS) -> Result<OwnedHandle> {
        open(self.pid, self.name, access)
    }

    /// Un proceso terminado sigue existiendo mientras alguien tenga un handle.
    fn is_running(&self) -> Result<bool> {
        let mut code = 0;
        // SAFETY: handle abierto y puntero a una variable local.
        unsafe { GetExitCodeProcess(raw(&self.handle), &mut code) }
            .map_err(|e| denied(self.name, e))?;
        Ok(code == STILL_ACTIVE.0 as u32)
    }

    /// En segundos Unix, con el mismo redondeo que sysinfo.
    fn start_time(&self) -> Result<u64> {
        let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
        // SAFETY: handle abierto y punteros a variables locales.
        unsafe {
            GetProcessTimes(
                raw(&self.handle),
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            )
        }
        .map_err(|e| denied(self.name, e))?;
        let ticks = u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime);
        // FILETIME cuenta intervalos de 100 ns desde 1601.
        Ok((ticks / 10_000_000).saturating_sub(11_644_473_600))
    }

    fn image_name(&self) -> Result<String> {
        let mut buffer = vec![0; 32 * 1024];
        let mut len = buffer.len() as u32;
        // SAFETY: len es el tamaño del buffer; Windows lo cambia por lo escrito.
        unsafe {
            QueryFullProcessImageNameW(
                raw(&self.handle),
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut len,
            )
        }
        .map_err(|e| denied(self.name, e))?;
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        let name = Path::new(&path).file_name().unwrap_or_default();
        Ok(name.to_string_lossy().into_owned())
    }

    /// Terminar o parar un proceso crítico provoca un pantallazo azul. Es la
    /// segunda barrera, por si falta un nombre en la lista de protegidos.
    fn refuse_critical(&self) -> Result<()> {
        let mut critical = BOOL::default();
        // SAFETY: handle abierto y puntero a una variable local.
        unsafe { IsProcessCritical(raw(&self.handle), &mut critical) }
            .map_err(|e| denied(self.name, e))?;
        if critical.as_bool() {
            return Err(Error::CriticalProcess {
                name: self.name.into(),
            });
        }
        Ok(())
    }
}

fn open(pid: u32, name: &str, access: PROCESS_ACCESS_RIGHTS) -> Result<OwnedHandle> {
    // SAFETY: OpenProcess devuelve un handle nuevo que nadie más cierra.
    unsafe { OpenProcess(access, false, pid).map(|h| OwnedHandle::from_raw_handle(h.0)) }.map_err(
        |e| {
            // Es el código que da Windows cuando el PID no existe.
            if e.code() == ERROR_INVALID_PARAMETER.to_hresult() {
                Error::ProcessGone { name: name.into() }
            } else {
                denied(name, e)
            }
        },
    )
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

fn denied(name: &str, source: windows::core::Error) -> Error {
    Error::Denied {
        name: name.into(),
        source,
    }
}

fn visible_windows(pid: u32) -> Result<Vec<HWND>> {
    struct Search {
        pid: u32,
        found: Vec<HWND>,
    }

    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> BOOL {
        // SAFETY: data es el &mut Search de abajo, vivo durante EnumWindows.
        let search = unsafe { &mut *(data.0 as *mut Search) };
        let mut owner = 0;
        // SAFETY: el handle de ventana viene de Windows; owner es local.
        let visible = unsafe {
            GetWindowThreadProcessId(window, Some(&mut owner));
            IsWindowVisible(window).as_bool()
        };
        if visible && owner == search.pid {
            search.found.push(window);
        }
        true.into()
    }

    let mut search = Search {
        pid,
        found: Vec::new(),
    };
    // SAFETY: EnumWindows llama a visit antes de volver, así que search sigue vivo.
    unsafe { EnumWindows(Some(visit), LPARAM(&raw mut search as isize)) }?;
    Ok(search.found)
}

#[cfg(test)]
mod tests {
    use std::process::Child;
    use std::thread;

    use super::*;
    use crate::{Collector, MIN_INTERVAL, ProcessInfo};

    /// Proceso de prueba que se cierra aunque la prueba falle.
    struct Dummy(Child);

    impl Dummy {
        fn spawn() -> Self {
            let child = Command::new("ping.exe")
                .args(["-n", "60", "127.0.0.1"])
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            Self(child)
        }

        fn info(&self) -> ProcessInfo {
            let processes = Collector::new().unwrap().collect().unwrap().processes;
            let pid = self.0.id();
            processes.into_iter().find(|p| p.id.pid == pid).unwrap()
        }
    }

    impl Drop for Dummy {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn suspends_and_resumes_a_real_process() {
        let dummy = Dummy::spawn();
        let before = dummy.info();
        assert!(!before.suspended);

        WindowsControl.suspend(before.id, "PING.EXE").unwrap();
        assert!(dummy.info().suspended);

        WindowsControl.resume(before.id, "ping.exe").unwrap();
        thread::sleep(MIN_INTERVAL);
        assert!(!dummy.info().suspended);
    }

    #[test]
    fn refuses_a_different_process_with_the_same_pid() {
        let dummy = Dummy::spawn();
        let id = dummy.info().id;
        let older = ProcessId {
            start_time: id.start_time - 1,
            ..id
        };
        for (id, name) in [(older, "ping.exe"), (id, "otro.exe")] {
            let result = WindowsControl.suspend(id, name);
            assert!(matches!(result, Err(Error::ProcessGone { .. })));
        }
        assert!(!dummy.info().suspended);
    }

    #[test]
    fn a_finished_process_is_gone() {
        let dummy = Dummy::spawn();
        let id = dummy.info().id;
        let mut dummy = dummy;
        dummy.0.kill().unwrap();
        dummy.0.wait().unwrap();
        // Child mantiene su handle, así que el PID todavía se puede abrir.
        let result = WindowsControl.resume(id, "ping.exe");
        assert!(matches!(result, Err(Error::ProcessGone { .. })));
    }

    #[test]
    fn does_not_kill_a_process_without_windows() {
        let mut dummy = Dummy::spawn();
        let result = WindowsControl.close(dummy.info().id, "ping.exe");
        assert!(matches!(result, Err(Error::NoWindow { .. })), "{result:?}");
        assert!(dummy.0.try_wait().unwrap().is_none());
    }

    #[test]
    fn launch_reports_a_missing_program() {
        let result = WindowsControl.launch("no-existe-syspulse.exe");
        assert!(matches!(result, Err(Error::Launch { .. })));
    }
}
