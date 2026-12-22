mod events;
mod format;
mod history;
mod list;
mod output;
mod plan;
mod run;
mod tui;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use clap::{Args, Parser, Subcommand, ValueEnum};
use syspulse_core::SortKey;

/// Monitor de procesos para la terminal.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Sin subcomando se ejecuta "watch" con sus valores por defecto
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Imprime los procesos una vez y termina
    List {
        #[command(flatten)]
        query: Query,
        /// Número máximo de filas
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
    },
    /// Muestra los procesos en vivo
    Watch {
        #[command(flatten)]
        query: Query,
        /// Milisegundos entre muestras
        #[arg(short, long, default_value_t = DEFAULT_INTERVAL_MS)]
        interval: u64,
    },
    /// Muestra qué haría un perfil, sin tocar ningún proceso
    Plan {
        /// Nombre del perfil
        #[arg(short, long)]
        profile: String,
        /// Archivo de configuración
        #[arg(short, long, default_value = "config.toml")]
        config: PathBuf,
    },
    /// Vigila los procesos y activa cada perfil al abrirse su programa
    Run {
        /// Actúa de verdad; sin esta opción solo muestra lo que haría
        #[arg(long)]
        apply: bool,
        /// Usa solo este perfil
        #[arg(short, long)]
        profile: Option<String>,
        /// Archivo de configuración
        #[arg(short, long, default_value = "config.toml")]
        config: PathBuf,
        #[command(flatten)]
        data: DataDir,
    },
    /// Reanuda lo que quedó suspendido si SysPulse se cerró de golpe
    Restore {
        #[command(flatten)]
        data: DataDir,
    },
    /// Muestra las sesiones guardadas
    History {
        /// Número máximo de sesiones
        #[arg(short, long, default_value_t = 20)]
        limit: u32,
        #[command(flatten)]
        data: DataDir,
    },
}

#[derive(Args)]
struct DataDir {
    /// Carpeta de la base de datos (por defecto, SysPulse en %LOCALAPPDATA%)
    #[arg(long)]
    data_dir: Option<PathBuf>,
}

impl DataDir {
    fn path(self) -> anyhow::Result<PathBuf> {
        match self.data_dir {
            Some(path) => Ok(path),
            None => std::env::var_os("LOCALAPPDATA")
                .map(|base| PathBuf::from(base).join("SysPulse"))
                .context("falta la variable LOCALAPPDATA; usa --data-dir"),
        }
    }
}

impl Command {
    fn default_watch() -> Self {
        Self::Watch {
            query: Query {
                sort: SortArg::Cpu,
                filter: None,
            },
            interval: DEFAULT_INTERVAL_MS,
        }
    }
}

const DEFAULT_INTERVAL_MS: u64 = 1000;

#[derive(Args)]
struct Query {
    /// Columna de orden
    #[arg(short, long, value_enum, default_value_t = SortArg::Cpu)]
    sort: SortArg,
    /// Muestra solo los procesos cuyo nombre contenga este texto
    #[arg(short, long)]
    filter: Option<String>,
}

// Copia de SortKey para que el núcleo no dependa de clap.
#[derive(Clone, Copy, ValueEnum)]
enum SortArg {
    Cpu,
    Memory,
    Name,
    Pid,
}

impl From<SortArg> for SortKey {
    fn from(arg: SortArg) -> Self {
        match arg {
            SortArg::Cpu => Self::Cpu,
            SortArg::Memory => Self::Memory,
            SortArg::Name => Self::Name,
            SortArg::Pid => Self::Pid,
        }
    }
}

fn main() -> anyhow::Result<()> {
    // Con doble clic no hay argumentos, y mostrar la ayuda cerraría la consola al instante.
    match Cli::parse().command.unwrap_or_else(Command::default_watch) {
        Command::List { query, limit } => {
            list::run(query.filter.as_deref(), query.sort.into(), limit)
        }
        Command::Watch { query, interval } => tui::run(
            Duration::from_millis(interval),
            query.filter,
            query.sort.into(),
        ),
        Command::Plan { profile, config } => plan::run(&config, &profile),
        Command::Run {
            apply,
            profile,
            config,
            data,
        } => {
            let data_dir = if apply { Some(data.path()?) } else { None };
            run::run(&config, profile.as_deref(), data_dir.as_deref())
        }
        Command::Restore { data } => run::restore(&data.path()?),
        Command::History { limit, data } => history::run(&data.path()?, limit),
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn no_subcommand_means_watch_with_defaults() {
        let cli = Cli::try_parse_from(["syspulse"]).unwrap();
        assert!(cli.command.is_none());
        let Command::Watch { query, interval } = Command::default_watch() else {
            panic!("el valor por defecto debe ser watch");
        };
        assert_eq!(interval, DEFAULT_INTERVAL_MS);
        assert!(query.filter.is_none());
        assert!(matches!(query.sort, SortArg::Cpu));
    }

    #[test]
    fn watch_without_options_uses_the_default_interval() {
        let cli = Cli::try_parse_from(["syspulse", "watch"]).unwrap();
        let Some(Command::Watch { interval, .. }) = cli.command else {
            panic!("debe parsear watch");
        };
        assert_eq!(interval, DEFAULT_INTERVAL_MS);
    }
}
