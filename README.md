# Aurelio 🐈

Aurelio es un emulador de terminal hecho en Rust que junta en una sola app lo que normalmente se reparte en varias:
la terminal, el cliente de base de datos, los túneles SSH y las peticiones tipo Postman.

## ¿Por qué "Aurelio"?

Se llama así por mi gato, Aurelio: siempre está cerca mientras programo, se sienta encima del teclado
cuando menos conviene y, aun así, es la mejor compañía para las desveladas de soporte. Esta terminal busca
lo mismo: estar siempre a la mano y no estorbar.

## Qué hace

- **Pestañas y paneles divididos**, con colores, renombrado y navegación con teclado.
- **Temas estilo Kitty** (`themes/`), transparencia y fuentes Nerd Font.
- **Copiar y pegar como Windows Terminal**: arrastrar con el mouse selecciona y copia, el clic derecho pega,
  pegar no ejecuta el comando solo (bracketed paste), y arrastrar archivos a la ventana escribe su ruta.
- **Sesiones persistentes**: al reabrir, restaura pestañas, paneles y conexiones.
- **Bases de datos PostgreSQL** con [rainfrog](https://github.com/achristmascarl/rainfrog) — `Alt+B`.
- **Conexiones y túneles SSH** guardados en la config — `Alt+E`.
- **Peticiones tipo Postman** con [newman](https://github.com/postmanlabs/newman): usa las mismas colecciones
  `.json` que exporta Postman, con sus scripts de pre-request, tests y variables — `Alt+P`.
- **Grabación y exportación** de la salida de un panel a `logs_exportados/`.
- **Secretos cifrados**: las contraseñas viven en el Administrador de credenciales / Llavero, nunca en la config.

## Atajos principales

| Atajo | Acción |
|---|---|
| `Alt+T` | Nueva pestaña |
| `Alt+Shift+T` | Duplicar pestaña (misma carpeta y mismo comando de BD/SSH) |
| `Alt+N` / `Alt+Shift+N` | Ventana nueva / pasar la pestaña a su propia ventana (el shell se reinicia allá, misma carpeta y comando) |
| `Ctrl+Shift+H` | Menú con todos los atajos, incluidos tus `map` |
| `Ctrl+Shift+B` | Sincronizar entrada: lo que escribes va a todos los paneles de la pestaña (bordes en rojo) |
| `F11` | Pantalla completa |
| `F12` (global) | Ventana desplegable: oculta / trae al frente Aurelio desde cualquier app, sin cerrar nada |
| `Ctrl+clic` | Abrir el enlace http(s) bajo el cursor |
| `Alt+D` / `Alt+S` | Dividir panel vertical / horizontal |
| `Alt+W` | Cerrar panel |
| `Alt+G` | Balancear paneles |
| `Alt+R` (o doble clic) | Renombrar pestaña |
| `Alt+H/J/K/L` o flechas | Moverse entre paneles |
| `Alt+B` / `Alt+E` / `Alt+P` | Menú de bases de datos / SSH / peticiones |
| `Alt+O` | Notas: lista, nota nueva, cada una en su pestaña y se guardan solas cada segundo (editor `micro`) |
| Arrastrar con el mouse | Seleccionar y copiar |
| Clic derecho / `Ctrl+Shift+V` | Pegar (en Windows también `Ctrl+V` y el historial `Win+V`) |
| `Ctrl+Shift+F` | Buscar en el historial |
| `Ctrl+Shift+R` | Grabar la salida del panel |
| `Ctrl+Shift+E` | Exportar la pantalla a un archivo |
| `Ctrl+Shift+↑/↓` | Subir / bajar opacidad |
| `Ctrl++` / `Ctrl+-` / `Ctrl+rueda` | Zoom de fuente (solo la sesión; el tamaño fijo va en `font_size`) |
| `Ctrl+Shift+F2` / `Ctrl+Shift+F5` | Abrir / recargar la config |
| `Ctrl+Shift+T` | Selector de temas con vista previa en vivo (Enter aplica y guarda, Esc regresa al anterior) |
| `Ctrl+Shift+N` | Selector de Nerd Fonts con vista previa en vivo; si no la tienes, Enter la descarga e instala (curl + tar) |

## Más funciones

- **Macros**: en `aurelio.conf`, `map <atajo> send_text <texto>` escribe el texto en el panel activo. Escapes:
  `\r` (Enter), `\n`, `\t`, `\e` (Esc). Ejemplo: `map ctrl+shift+f3 send_text git pull && cargo build\r`. Para tareas
  programadas usa el programador del sistema (Programador de tareas, `cron`, `launchd`): Aurelio no corre en segundo plano.
- **Ventana desplegable**: `dropdown_hotkey F12` en `aurelio.conf` (por defecto). Cámbialo si F12 choca con otra app
  (p. ej. las DevTools del navegador): `dropdown_hotkey ctrl+Backquote`, o `none` para desactivarlo. No funciona en
  Wayland (sí en X11, Windows y macOS); solo lo registra la ventana principal.
- **Grabar y registrar**: `Ctrl+Shift+R` graba todo lo que sale del panel a un archivo de texto (otra vez para parar);
  `Ctrl+Shift+E` exporta el historial completo del panel.
- **Buscar**: `Ctrl+Shift+F` busca en la salida (historial incluido). Para comandos pasados usa la búsqueda de tu shell:
  `Ctrl+R` (PSReadLine, bash y zsh).
- **Procesos que sobreviven a cerrar la ventana**: Aurelio no es un multiplexor. Usa `tmux` en Linux/macOS o en el
  servidor remoto; en `ssh_connection` agrega `-t "tmux new -A -s main"` y al reconectar vuelves a la misma sesión.
- **Emoji y otros idiomas**: chino, japonés, coreano y símbolos usan fuentes del sistema como respaldo, leídas del
  disco solo cuando aparece un carácter que tu fuente no trae. Los emoji se ven en monocromo. En Linux instala
  `fonts-noto-cjk` y `fonts-symbola` si no los ves.

## Instalación

Requisitos: [Rust](https://rustup.rs) en cualquier sistema.

**Windows, todo en uno**: `powershell -ExecutionPolicy Bypass -File .\install.ps1` instala con winget Fastfetch
(banner con info del sistema en cada pestaña) y Oh My Posh (prompt con iconos), la fuente CaskaydiaCove Nerd Font,
compila Aurelio y agrega un bloque `# >>> aurelio >>>` a tus perfiles de PowerShell (5.1 y 7). Si tu perfil ya carga
fastfetch/oh-my-posh/starship no lo toca; con `-Force` lo reemplaza y deja una copia `.bak`. Para cambiar el logo de
fastfetch edita `~/.config/fastfetch/config.jsonc`; tras cambiar de tema de oh-my-posh borra
`%LOCALAPPDATA%\aurelio\omp-init.ps1` (es la caché que acelera el arranque).

**macOS / Linux, todo en uno**: `./install.sh` hace lo mismo con brew/apt/dnf/pacman/zypper y agrega el bloque a
`~/.zshrc` y/o `~/.bashrc` (`--force` para reemplazar líneas existentes, con copia `.bak`). La caché de oh-my-posh
queda en `~/.cache/aurelio/omp-init.<shell>`.

**Instaladores (sin Rust en la máquina destino)**: traen Aurelio ya compilado, los temas y el acceso en el menú.
La primera vez que abre, Aurelio copia la config de ejemplo y los temas a `~/.config/aurelio` si no existen.
No instalan fastfetch, oh-my-posh ni la fuente: para eso corre después `install.ps1` / `install.sh`.

- **Windows** (`setup.exe`, sin admin): `cargo build --release` y luego
  `& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" packaging\aurelio.iss` (Inno Setup: `winget install JRSoftware.InnoSetup`).
  Sale en `target\instalador\`. Si Aurelio está abierto bloquea el `.exe`: compila con `--target-dir target\pkg` y agrega
  `/DExeDir=target\pkg\release` a ISCC.
- **Debian/Ubuntu** (`.deb`, instala `micro` como dependencia): `cargo install cargo-deb` y luego `cargo deb`. Sale en
  `target/debian/`; se instala con `sudo apt install ./target/debian/aurelio_*.deb`.

**Aviso de comando terminado**: si un comando tarda 10 s o más y termina en una pestaña que no estás viendo,
la pestaña se marca con `●` y la barra de tareas parpadea (también si la ventana está en segundo plano). Usa el
mismo hook de los instaladores que la carpeta por pestaña: sin él no hay aviso.

**PC con poca RAM**: Aurelio en sí ocupa ~12 MB. Lo que pesa es el shell de cada pestaña (~85 MB por
`powershell.exe` + `conhost`). Para ahorrar: menos pestañas/splits abiertos, `scrollback_lines 1000` en
`aurelio.conf`, y un perfil de PowerShell ligero (fastfetch solo se ejecuta al abrir y luego termina).

**Retomar donde lo dejaste**: al reabrir (o tras reiniciar la PC) cada pestaña vuelve a su carpeta y arriba, en
el historial, ves las últimas 1000 líneas que tenía, separadas con `──── sesión anterior ────`. Las pestañas de
conexión (BD/SSH/API) vuelven a ejecutar su comando pero no guardan su pantalla, porque trae datos de servidores.
Las pantallas se guardan en `~/.config/aurelio/buffers/` (solo tu usuario puede leerla): si ahí aparecieron
contraseñas, quedan en ese archivo hasta que la pestaña genere salida nueva o la cierres. Los programas que estaban
corriendo (vim, un build) no se pueden revivir.

**Carpeta por pestaña**: ambos instaladores agregan un hook que, en cada prompt, avisa a Aurelio la carpeta actual
(secuencia OSC 7). Aurelio la guarda por panel en `~/.config/aurelio/session_state.txt` y, al reabrir (o tras
reiniciar la PC), cada pestaña y split vuelve a su carpeta. Si la carpeta ya no existe, abre en tu home. El hook se
agrega aunque tu perfil ya tenga starship u oh-my-posh: va al final y envuelve su prompt sin tocar el código de salida.
Sin instalador también funciona: en PowerShell Aurelio agrega ese hook al abrir cada pestaña y en Linux lee la carpeta
del shell en `/proc`. En macOS hace falta el hook de `install.sh` (o un shell que ya emita OSC 7, como fish).

- **macOS**: `xcode-select --install`
- **Linux**: solo un compilador de C, que Debian/Ubuntu de escritorio ya traen. Si falta `gcc`: `sudo apt install build-essential`. No hacen falta permisos de root para compilar.

```sh
git clone <este-repo> aurelio
cd aurelio
mkdir -p ~/.config/aurelio && cp -n aurelio.conf.example ~/.config/aurelio/aurelio.conf && cp -rn themes ~/.config/aurelio/
cargo build --release
```

El ejecutable queda en `target/release/aurelio` (`aurelio.exe` en Windows). Lee `aurelio.conf` junto al
ejecutable o en `~/.config/aurelio/aurelio.conf` (`%USERPROFILE%\.config\aurelio\` en Windows). **Nunca** desde la
carpeta actual: abrir Aurelio dentro de un repo ajeno no debe cargar su config (ella decide qué `shell` corre).
Los instaladores copian ahí la config y los temas sin sobrescribir lo que ya tengas.

Herramientas opcionales según lo que uses:

- `rainfrog` para las bases de datos (`cargo install rainfrog`)
- `newman` para las peticiones (`npm install -g newman`, requiere Node.js)
- `ssh` (ya viene en macOS, Linux y Windows 10+)
- [CaskaydiaCove Nerd Font](https://www.nerdfonts.com/font-downloads); si falta, usa Consolas, Menlo o DejaVu Sans Mono

## Configuración

Copia `aurelio.conf.example` a `~/.config/aurelio/aurelio.conf` (los instaladores lo hacen). Ese archivo **no se sube al repo** porque tiene tus hosts,
usuarios y rutas.

```conf
db_connection  miapp     postgres://usuario:${MIAPP_DB_PASS}@localhost:5432/mibase
ssh_connection mi_tunel  -i ~/.ssh/llave.pem usuario@10.0.0.10 -L 5432:base.interna:5432
api_collection  postman/mi_api.postman_collection.json
api_environment postman/uat.postman_environment.json
```

### Temas

La carpeta `themes/` trae 169 temas en formato Kitty (Dracula, OneDark, Monokai Pro, Solarized, gruvbox, ayu, Tomorrow Night, JetBrains Darcula…).

Para cambiar de tema usa `Ctrl+Shift+T`: al moverte con las flechas ves cada tema aplicado en vivo; Enter lo guarda en tu config y Esc regresa al que tenías. También puedes editar a mano la línea `include` y recargar con `Ctrl+Shift+F5`:

```conf
include themes/Dracula.conf
```

También sirve cualquier tema `.conf` de Kitty: cópialo a `themes/` y ponlo en el `include`.

### Secretos

Las contraseñas nunca van en `aurelio.conf`. Se guardan cifradas con tu cuenta en el almacén del sistema:
el **Administrador de credenciales** en Windows y el **Llavero** en macOS.

Para agregar o cambiar uno, escríbelo en `~/.config/aurelio/secrets.conf`
(en Windows `%USERPROFILE%\.config\aurelio\secrets.conf`):

```conf
MIAPP_DB_PASS=mi-contraseña
TOKEN=mi-token
```

Al abrir Aurelio se mueven al almacén cifrado y el archivo se borra solo (únicamente si todos se guardaron bien).
En Windows también puedes usar `cmdkey /generic:aurelio:NOMBRE /user:aurelio /pass` (te pide el valor sin mostrarlo).
En Linux se quedan en `secrets.conf`; protégelo con `chmod 600`.

- En `db_connection` y `ssh_connection` se usan como `${NOMBRE}`. La contraseña de la base de datos le llega a
  rainfrog por `PGPASSWORD`, así que no aparece en la lista de procesos, el historial ni la sesión guardada.
- Cada panel recibe solo los secretos que usa su propio comando; los demás paneles no los ven.
- En Postman, declara la variable **vacía en tu environment** (`api_environment`) y úsala como `{{NOMBRE}}`.
  Solo esas se entregan a newman: una colección ajena no puede pedir otras contraseñas.

### Seguridad

- Los temas de `themes/` solo pueden cambiar colores; cualquier otra línea en ellos se ignora.
- Lo que copias en Aurelio no se guarda en el historial del portapapeles (Win+V) ni en la nube.
- Los túneles SSH deben escuchar en `127.0.0.1` (`-L 127.0.0.1:puerto:host:puerto`) para que nadie de tu red los use.
- Usa llaves SSH con passphrase (`ssh-keygen -p -f llave.pem`) y el disco cifrado (BitLocker / FileVault / LUKS).
- `logs_exportados/` guarda en texto plano lo que salió en pantalla: bórralo cuando ya no lo necesites.

## Notas por sistema

- **macOS**: la tecla Alt es Option, y Option+letra escribe símbolos (Option+B = `∫`), así que los atajos con
  Alt pueden no responder. Activa "Usar Option como Meta" o remapea los atajos con `map` en la config.
- **Linux**: funciona en X11 y Wayland.
