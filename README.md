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
| `Alt+D` / `Alt+S` | Dividir panel vertical / horizontal |
| `Alt+W` | Cerrar panel |
| `Alt+G` | Balancear paneles |
| `Alt+R` (o doble clic) | Renombrar pestaña |
| `Alt+H/J/K/L` o flechas | Moverse entre paneles |
| `Alt+B` / `Alt+E` / `Alt+P` | Menú de bases de datos / SSH / peticiones |
| Arrastrar con el mouse | Seleccionar y copiar |
| Clic derecho / `Ctrl+Shift+V` | Pegar |
| `Ctrl+Shift+F` | Buscar en el historial |
| `Ctrl+Shift+R` | Grabar la salida del panel |
| `Ctrl+Shift+E` | Exportar la pantalla a un archivo |
| `Ctrl+Shift+↑/↓` | Subir / bajar opacidad |
| `Ctrl+Shift+F2` / `Ctrl+Shift+F5` | Abrir / recargar la config |
| `Ctrl+Shift+T` | Selector de temas con vista previa en vivo (Enter aplica y guarda, Esc regresa al anterior) |
| `Ctrl+Shift+N` | Selector de Nerd Fonts con vista previa en vivo; si no la tienes, Enter la descarga e instala (curl + tar) |

## Instalación

Requisitos: [Rust](https://rustup.rs) en cualquier sistema.

- **macOS**: `xcode-select --install`
- **Linux**: solo un compilador de C, que Debian/Ubuntu de escritorio ya traen. Si falta `gcc`: `sudo apt install build-essential`. No hacen falta permisos de root para compilar.

```sh
git clone <este-repo> aurelio
cd aurelio
cp aurelio.conf.example aurelio.conf   # y edítalo con tus conexiones
cargo build --release
```

El ejecutable queda en `target/release/aurelio` (`aurelio.exe` en Windows). Lee `aurelio.conf` desde la carpeta
actual, junto al ejecutable o en `~/.config/aurelio/aurelio.conf`.

Herramientas opcionales según lo que uses:

- `rainfrog` para las bases de datos (`cargo install rainfrog`)
- `newman` para las peticiones (`npm install -g newman`, requiere Node.js)
- `ssh` (ya viene en macOS, Linux y Windows 10+)
- [CaskaydiaCove Nerd Font](https://www.nerdfonts.com/font-downloads); si falta, usa Consolas, Menlo o DejaVu Sans Mono

## Configuración

Copia `aurelio.conf.example` a `aurelio.conf`. Ese archivo **no se sube al repo** porque tiene tus hosts,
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
