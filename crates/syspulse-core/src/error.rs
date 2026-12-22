use std::path::PathBuf;
use std::time::Duration;

// Los nombres del archivo se muestran con {:?} para escapar caracteres de control.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no se pudo leer la información del sistema")]
    System(#[from] sysinfo::Error),

    #[error("Windows rechazó la operación")]
    Windows(#[from] windows::core::Error),

    #[error("Windows no permite actuar sobre {name}")]
    Denied {
        name: String,
        #[source]
        source: windows::core::Error,
    },

    #[error("{name} ya no está abierto")]
    ProcessGone { name: String },

    #[error("{name} es un proceso crítico de Windows")]
    CriticalProcess { name: String },

    #[error("{name} no tiene ninguna ventana que cerrar")]
    NoWindow { name: String },

    #[error("no se pudo abrir {target}")]
    Launch {
        target: String,
        #[source]
        source: std::io::Error,
    },

    #[error("falló la base de datos")]
    Database(#[from] rusqlite::Error),

    #[error("no se pudo usar la carpeta {}", .path.display())]
    DataDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("ya hay otro SysPulse aplicando perfiles")]
    AlreadyRunning,

    #[error("el sistema no devolvió ningún proceso")]
    NoProcesses,

    #[error("el intervalo mínimo es de {} ms", .min.as_millis())]
    IntervalTooShort { min: Duration },

    #[error("no se pudo crear el hilo de muestreo")]
    ThreadSpawn(#[source] std::io::Error),

    #[error("el hilo de muestreo terminó antes de tiempo")]
    SamplerStopped,

    #[error("no se pudo leer {}", .path.display())]
    ConfigRead {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("la configuración no es válida")]
    ConfigSyntax(#[from] toml::de::Error),

    #[error("perfil {profile:?}: {name:?} es un proceso protegido")]
    ProtectedProcess { profile: String, name: String },

    #[error("perfil {profile:?}: {name:?} no es un nombre de ejecutable (ejemplo: cs2.exe)")]
    InvalidName { profile: String, name: String },

    #[error("perfil {profile:?}: {name:?} aparece más de una vez")]
    DuplicateName { profile: String, name: String },

    #[error("la configuración no define ningún perfil")]
    NoProfiles,

    #[error("el perfil {name:?} está repetido (las mayúsculas no cuentan)")]
    DuplicateProfile { name: String },

    #[error("no existe el perfil {name:?}; hay: {available}")]
    UnknownProfile { name: String, available: String },
}

pub type Result<T> = std::result::Result<T, Error>;
