# SysPulse

Monitor de procesos para Windows, escrito en Rust, que también aplica perfiles: por ejemplo, suspende programas en segundo plano cuando abro un juego y los reanuda cuando lo cierro. Funciona en la terminal y tiene una ventana sencilla para el monitor.

## Uso

```powershell
cargo build --release
.\target\release\syspulse.exe list --sort memory --limit 10
.\target\release\syspulse.exe watch --filter chrome
```

Sin subcomando, `syspulse` abre `watch`, así que también funciona con doble clic. `list` imprime una tabla y termina. `watch` la actualiza cada segundo (se cambia con `--interval`, en milisegundos, mínimo 200). Dentro de `watch`, las teclas `c`, `m`, `n` y `p` ordenan por CPU, RAM, nombre o PID, y `q` sale.

### Perfiles

Copia `config.example.toml` como `config.toml` y pon los nombres de tus programas:

```toml
[profiles.juego]
trigger = "cs2.exe"
suspend = ["OneDrive.exe", "Discord.exe"]
```

```powershell
.\target\release\syspulse.exe plan --profile juego
```

`plan` comprueba si `cs2.exe` está abierto e imprime qué procesos suspendería, cerraría o abriría. Para vigilar los procesos y activar cada perfil cuando toque:

```powershell
.\target\release\syspulse.exe run            # solo muestra lo que haría
.\target\release\syspulse.exe run --apply    # lo hace
```

Al cerrar el juego, o al salir de SysPulse con Ctrl+C o cerrando la ventana, los procesos suspendidos se reanudan. Si SysPulse termina de golpe, `syspulse restore` los reanuda. También lo hace el siguiente `run --apply` al empezar.

`close` pide a las ventanas que se cierren, igual que el botón X. SysPulse nunca termina un proceso a la fuerza.

Cada activación queda guardada en una base de datos SQLite, en `%LOCALAPPDATA%\SysPulse`. `syspulse history` muestra la duración, la CPU media y la RAM máxima de cada una.

### Ventana

`syspulse-gui.exe` muestra la misma lista de procesos, con filtro y orden por columnas. No aplica perfiles.

## Seguridad

- Solo se actúa sobre nombres escritos en el perfil. Si `suspend` o `close` incluyen un proceso de Windows como `explorer.exe` o `lsass.exe`, el archivo entero se rechaza.
- Antes de actuar se abre el proceso y se comprueba que el nombre y la hora de inicio son los esperados. También se rechaza cualquier proceso que Windows marque como crítico.
- No se suspende la terminal ni el programa desde el que se ejecuta SysPulse, porque después no podría reanudar nada.
- Lo que ya estaba suspendido no se toca.

## Decisiones

- El núcleo (`syspulse-core`) y la terminal (`syspulse-cli`) son crates separados. El núcleo no depende de `clap` ni de `ratatui`, y por eso la ventana (`syspulse-gui`) lo usa sin cambios.
- Un hilo toma las muestras y las envía por un canal con capacidad para una. Si la interfaz se atrasa, la muestra nueva se descarta y no se acumula memoria.
- No uso `tokio`: leer los procesos es bloqueante y solo hay una tarea periódica.
- Cada proceso se identifica por PID y hora de inicio, porque Windows reutiliza los PID.

- La lista de procesos protegidos está en el código y no se puede cambiar desde `config.toml`.
- Calcular el plan y ejecutarlo son pasos distintos. La simulación usa el mismo motor que la ejecución, con un control que no hace nada.
- Cada proceso se anota en SQLite antes de suspenderlo. Así hay constancia aunque SysPulse muera justo después.
- Suspendo con `NtSuspendProcess`, que Microsoft no documenta. La alternativa documentada va hilo por hilo y se le pueden escapar los hilos que el proceso cree mientras tanto.

## La lectura de CPU

La primera versión de `list` mostraba 0 % en un proceso que ocupaba un núcleo entero. `sysinfo` 0.40 no guarda los contadores en la primera lectura de un proceso en Windows, así que la segunda devuelve el promedio desde que arrancó el equipo. Ahora hago dos lecturas antes de tomar la primera muestra, y una prueba con un hilo ocupado cubre el caso. Por eso `list` tarda unos 750 ms en mi equipo.

## Consumo

Medido durante 30 segundos en un i5-9400F con Windows 11, 125 procesos y un juego abierto:

| Programa | Working set | Memoria privada | CPU de un núcleo |
|---|---|---|---|
| `syspulse watch` | 13,5 MiB | 6,8 MiB | 0,57 % |
| `syspulse run` esperando | 13,7 MiB | 6,5 MiB | 0,26 % |
| `syspulse-gui` | 79 MiB | 151 MiB | 1,25 % |

La ventana usa bastante más, sobre todo por OpenGL. En otra medición llegó a 135 MiB de working set. Por eso mi uso normal es la terminal.

## Limitaciones

- Un programa suspendido no libera su memoria. Deja de usar CPU, y Windows puede pasar su RAM a disco si la necesita.
- Un programa suspendido no responde. Si estaba en una llamada o descargando algo, se corta.
- Si dos perfiles activos incluyen el mismo programa, lo suspende el primero y se reanuda cuando ese termina, aunque el otro siga activo.
- Los perfiles se aplican una vez, al abrirse el programa que los activa. Lo que se abra después no se suspende.
- Sin permisos de administrador no se puede leer la CPU de los procesos protegidos, que sale como 0, ni suspender programas abiertos como administrador.
- Un proceso que se abre con `watch` en marcha muestra 0 % en sus dos primeras muestras y el valor correcto a la tercera. Es el mismo motivo de la sección sobre la CPU.
- La RAM es el working set, que cuenta la memoria compartida. No tiene por qué coincidir con el Administrador de tareas.
- Solo lo he probado en Windows 11, con Rust 1.95 (el mínimo que declaro) y 1.100.

## Licencia

MIT. Ver `LICENSE`.
