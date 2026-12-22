use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde::Deserialize;

use crate::{Error, Result};

/// Procesos que ningún perfil puede suspender ni cerrar.
const PROTECTED: &[&str] = &[
    "audiodg.exe",
    "conhost.exe",
    "csrss.exe",
    "ctfmon.exe",
    "dllhost.exe",
    "dwm.exe",
    "explorer.exe",
    "fontdrvhost.exe",
    "lockapp.exe",
    "logonui.exe",
    "lsaiso.exe",
    "lsass.exe",
    "lsm.exe",
    "mousocoreworker.exe",
    "msmpeng.exe",
    "nissrv.exe",
    "ntoskrnl.exe",
    "nvdisplay.container.exe",
    "openconsole.exe",
    "rundll32.exe",
    "runtimebroker.exe",
    "searchhost.exe",
    "securityhealthservice.exe",
    "services.exe",
    "shellexperiencehost.exe",
    "shellhost.exe",
    "sihost.exe",
    "smss.exe",
    "spoolsv.exe",
    "startmenuexperiencehost.exe",
    "svchost.exe",
    "syspulse.exe",
    "taskhostw.exe",
    "taskmgr.exe",
    "textinputhost.exe",
    "tiworker.exe",
    "trustedinstaller.exe",
    "userinit.exe",
    "windowsterminal.exe",
    "wininit.exe",
    "winlogon.exe",
    "wmiprvse.exe",
    "wudfhost.exe",
];

/// Configuración ya validada. No implementa `Deserialize`: la única forma de
/// obtenerla pasa por las comprobaciones de [`Config::parse`].
#[derive(Debug)]
pub struct Config {
    profiles: BTreeMap<String, Profile>,
}

#[derive(Debug)]
pub struct Profile {
    pub(crate) trigger: String,
    pub(crate) suspend: Vec<String>,
    pub(crate) close: Vec<String>,
    pub(crate) launch: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    profiles: BTreeMap<String, RawProfile>,
}

// Un campo mal escrito ("suspends") debe dar error y no quedar en silencio.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfile {
    trigger: String,
    #[serde(default)]
    suspend: Vec<String>,
    #[serde(default)]
    close: Vec<String>,
    #[serde(default)]
    launch: Vec<String>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|source| Error::ConfigRead {
            path: path.to_owned(),
            source,
        })?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let raw: RawConfig = toml::from_str(text)?;
        if raw.profiles.is_empty() {
            return Err(Error::NoProfiles);
        }
        let mut seen = HashSet::new();
        if let Some(name) = raw.profiles.keys().find(|n| !seen.insert(n.to_lowercase())) {
            return Err(Error::DuplicateProfile { name: name.clone() });
        }
        let profiles = raw
            .profiles
            .into_iter()
            .map(|(name, raw)| {
                let profile = validate(&name, raw)?;
                Ok((name, profile))
            })
            .collect::<Result<_>>()?;
        Ok(Self { profiles })
    }

    pub fn profiles(&self) -> impl Iterator<Item = (&str, &Profile)> {
        self.profiles.iter().map(|(name, p)| (name.as_str(), p))
    }

    /// Descarta todos los perfiles menos uno.
    pub fn only(mut self, name: &str) -> Result<Self> {
        self.profile(name)?;
        self.profiles
            .retain(|key, _| key.to_lowercase() == name.to_lowercase());
        Ok(self)
    }

    pub fn profile(&self, name: &str) -> Result<&Profile> {
        self.profiles
            .iter()
            .find(|(key, _)| key.to_lowercase() == name.to_lowercase())
            .map(|(_, profile)| profile)
            .ok_or_else(|| Error::UnknownProfile {
                name: name.to_owned(),
                available: self
                    .profiles
                    .keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
            })
    }
}

impl Profile {
    pub fn trigger(&self) -> &str {
        &self.trigger
    }
}

fn validate(profile: &str, raw: RawProfile) -> Result<Profile> {
    // Un proceso repetido recibiría dos órdenes; en Windows, dos suspensiones
    // necesitan dos reanudaciones.
    let mut seen = HashSet::new();
    let names = std::iter::once(&raw.trigger)
        .chain(&raw.suspend)
        .chain(&raw.close)
        .map(String::as_str)
        .chain(raw.launch.iter().map(|target| launch_name(target)));
    for name in names {
        if !is_executable_name(name) {
            return Err(Error::InvalidName {
                profile: profile.to_owned(),
                name: name.to_owned(),
            });
        }
        if !seen.insert(name.to_lowercase()) {
            return Err(Error::DuplicateName {
                profile: profile.to_owned(),
                name: name.to_owned(),
            });
        }
    }

    for name in raw.suspend.iter().chain(&raw.close) {
        if PROTECTED.contains(&name.to_lowercase().as_str()) {
            return Err(Error::ProtectedProcess {
                profile: profile.to_owned(),
                name: name.clone(),
            });
        }
    }

    Ok(Profile {
        trigger: raw.trigger,
        suspend: raw.suspend,
        close: raw.close,
        launch: raw.launch,
    })
}

/// `launch` admite una ruta absoluta, porque muchos programas no están en el
/// PATH. Devuelve el nombre del ejecutable, con el que aparece en la lista de
/// procesos. Una ruta relativa se devuelve entera y la validación la rechaza.
pub(crate) fn launch_name(target: &str) -> &str {
    let path = Path::new(target);
    match path.file_name().and_then(|name| name.to_str()) {
        Some(name) if path.is_absolute() => name,
        _ => target,
    }
}

/// Exigir ".exe" detecta el olvido de la extensión, que haría que el nombre no
/// coincidiera nunca. También deja fuera procesos como "System" o "Registry".
fn is_executable_name(name: &str) -> bool {
    name.trim() == name
        && !name.contains(char::is_control)
        && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && name
            .to_lowercase()
            .strip_suffix(".exe")
            .is_some_and(|stem| !stem.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_fields(fields: &str) -> Result<Config> {
        Config::parse(&format!(
            "[profiles.juego]\ntrigger = \"cs2.exe\"\n{fields}"
        ))
    }

    #[test]
    fn example_file_is_valid() {
        let config = Config::parse(include_str!("../../../config.example.toml")).unwrap();
        assert_eq!(config.profile("juego").unwrap().trigger(), "cs2.exe");
        assert!(config.profile("trabajo").is_ok());
    }

    #[test]
    fn rejects_every_protected_process_in_any_case() {
        for name in PROTECTED {
            for field in ["suspend", "close"] {
                for name in [name.to_string(), name.to_uppercase()] {
                    let result = with_fields(&format!("{field} = [\"{name}\"]"));
                    assert!(
                        matches!(result, Err(Error::ProtectedProcess { .. })),
                        "{field} aceptó {name}"
                    );
                }
            }
        }
    }

    // Un nombre con mayúsculas en la lista nunca coincidiría y dejaría de proteger.
    #[test]
    fn protected_list_is_lowercase() {
        for name in PROTECTED {
            assert_eq!(*name, name.to_lowercase());
        }
    }

    #[test]
    fn rejects_names_that_could_never_match() {
        for name in [
            "",
            ".exe",
            "discord",
            " a.exe",
            "a.exe ",
            "C:/x/a.exe",
            "*.exe",
            "a?.exe",
        ] {
            let result = with_fields(&format!("suspend = [\"{name}\"]"));
            assert!(
                matches!(result, Err(Error::InvalidName { .. })),
                "aceptó {name:?}"
            );
        }
        let trigger = Config::parse("[profiles.x]\ntrigger = \"cs2\"");
        assert!(matches!(trigger, Err(Error::InvalidName { .. })));
    }

    #[test]
    fn rejects_a_name_used_twice() {
        for fields in [
            "suspend = [\"a.exe\", \"A.exe\"]",
            "suspend = [\"a.exe\"]\nclose = [\"a.exe\"]",
            "suspend = [\"CS2.exe\"]",
        ] {
            let result = with_fields(fields);
            assert!(
                matches!(result, Err(Error::DuplicateName { .. })),
                "aceptó {fields}"
            );
        }
    }

    #[test]
    fn rejects_unknown_fields_and_missing_trigger() {
        for text in [
            "[profiles.x]\ntrigger = \"a.exe\"\nsuspends = []",
            "[profile.x]\ntrigger = \"a.exe\"",
            "[profiles.x]\nsuspend = []",
        ] {
            assert!(
                matches!(Config::parse(text), Err(Error::ConfigSyntax(_))),
                "aceptó {text}"
            );
        }
    }

    #[test]
    fn rejects_control_characters_and_escapes_them_in_the_error() {
        for name in ["a\\u0000.exe", "a\\tb.exe", "a\\u001b[2J.exe"] {
            let error = with_fields(&format!("suspend = [\"{name}\"]")).unwrap_err();
            assert!(matches!(error, Error::InvalidName { .. }), "aceptó {name}");
            assert!(!error.to_string().contains(char::is_control));
        }
    }

    #[test]
    fn profile_names_ignore_case() {
        let config = with_fields("").unwrap();
        assert!(config.profile("JUEGO").is_ok());

        let twice = with_fields("[profiles.Juego]\ntrigger = \"b.exe\"");
        assert!(matches!(twice, Err(Error::DuplicateProfile { .. })));
    }

    #[test]
    fn only_launch_accepts_absolute_paths() {
        assert!(with_fields("launch = ['C:/x/Code.exe']").is_ok());
        for fields in [
            "launch = ['x/Code.exe']",
            "launch = ['C:/x/Code']",
            "suspend = ['C:/x/Code.exe']",
        ] {
            assert!(
                matches!(with_fields(fields), Err(Error::InvalidName { .. })),
                "aceptó {fields}"
            );
        }
        let twice = with_fields("launch = ['C:/x/CS2.exe']");
        assert!(matches!(twice, Err(Error::DuplicateName { .. })));
    }

    #[test]
    fn only_keeps_one_profile() {
        let config = with_fields("[profiles.otro]\ntrigger = 'b.exe'").unwrap();
        let config = config.only("OTRO").unwrap();
        assert_eq!(
            config.profiles().map(|(n, _)| n).collect::<Vec<_>>(),
            ["otro"]
        );
    }

    #[test]
    fn rejects_a_file_without_profiles() {
        assert!(matches!(
            Config::parse("[profiles]"),
            Err(Error::NoProfiles)
        ));
    }

    // El Bloc de notas y PowerShell 5 pueden guardar UTF-8 con BOM.
    #[test]
    fn accepts_a_bom() {
        assert!(Config::parse("\u{feff}[profiles.x]\ntrigger = \"a.exe\"").is_ok());
    }

    #[test]
    fn unknown_profile_lists_the_available_ones() {
        let config = with_fields("").unwrap();
        let error = config.profile("otro").unwrap_err().to_string();
        assert!(error.contains("otro") && error.contains("juego"), "{error}");
    }

    #[test]
    fn missing_file_error_names_the_path() {
        let error = Config::load(Path::new("no-existe.toml")).unwrap_err();
        assert!(error.to_string().contains("no-existe.toml"));
    }
}
