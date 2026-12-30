#!/usr/bin/env bash
# Instalador de Aurelio para macOS y Linux (equivalente a install.ps1 de Windows).
#   Fastfetch   -> info del sistema + logo al abrir cada pestaña
#   Oh My Posh  -> prompt con iconos (usuario | ruta | rama git | hora)
#   CaskaydiaCove Nerd Font -> los iconos del prompt
# Uso:  ./install.sh [--force]
#   --force: reemplaza las líneas de fastfetch/oh-my-posh/starship que ya tenga tu ~/.zshrc o ~/.bashrc (deja copia .bak)
#   Siempre agrega el aviso de carpeta (OSC 7) para que Aurelio restaure la carpeta de cada pestaña.
set -euo pipefail
cd "$(dirname "$0")"
FORCE=0; [ "${1:-}" = "--force" ] && FORCE=1

have() { command -v "$1" >/dev/null 2>&1; }

pkg_install() { # instala un paquete con el gestor que haya
    if have brew; then brew install "$1"
    elif have apt-get; then sudo apt-get install -y "$1"
    elif have dnf; then sudo dnf install -y "$1"
    elif have pacman; then sudo pacman -S --noconfirm "$1"
    elif have zypper; then sudo zypper install -y "$1"
    else return 1; fi
}

echo '1/4 Herramientas'
if have fastfetch; then echo '  fastfetch ya está instalado'
else pkg_install fastfetch || echo '  ⚠ no se pudo instalar fastfetch: https://github.com/fastfetch-cli/fastfetch#installation'; fi
# editor de las notas (Alt+O); se llama "micro" en brew, apt, dnf, pacman y zypper
if have micro; then echo '  micro ya está instalado'
else pkg_install micro || echo '  ⚠ no se pudo instalar micro: https://micro-editor.github.io'; fi

if have oh-my-posh; then echo '  oh-my-posh ya está instalado'
elif have brew; then brew install jandedobbeleer/oh-my-posh/oh-my-posh
else
    mkdir -p "$HOME/.local/bin"
    curl -fsSL https://ohmyposh.dev/install.sh | bash -s -- -d "$HOME/.local/bin"
    export PATH="$HOME/.local/bin:$PATH"
fi

echo '2/4 Fuente CaskaydiaCove Nerd Font'
oh-my-posh font install CascadiaCode || echo '  ⚠ no se pudo instalar la fuente; Aurelio usará Menlo / DejaVu Sans Mono'

# Chino/japonés/coreano: macOS ya los trae; en Linux hace falta la fuente (el nombre del paquete varía)
if [ "$(uname)" = Linux ] && ! fc-list :lang=ko family 2>/dev/null | grep -q .; then
    if have apt-get; then pkg_install fonts-noto-cjk
    elif have dnf; then pkg_install google-noto-sans-cjk-fonts
    elif have pacman; then pkg_install noto-fonts-cjk
    fi || echo '  ⚠ no se pudo instalar la fuente CJK (fonts-noto-cjk): el coreano/chino se verá en cuadros'
fi

echo '3/4 Aurelio'
# Config en ~/.config/aurelio (igual en Windows, Mac y Linux). Nunca sobrescribe la tuya ni tus temas.
CONF_DIR="$HOME/.config/aurelio"
mkdir -p "$CONF_DIR/themes"
for t in themes/*.conf; do [ -e "$CONF_DIR/$t" ] || cp "$t" "$CONF_DIR/themes/"; done
if [ ! -f "$CONF_DIR/aurelio.conf" ]; then
    if [ -f aurelio.conf ]; then
        cp aurelio.conf "$CONF_DIR/aurelio.conf"   # versión anterior: la config vivía en el repo
        echo "  aurelio.conf copiado a $CONF_DIR (Aurelio ya no lee el de la carpeta actual)"
    else
        cp aurelio.conf.example "$CONF_DIR/aurelio.conf"
    fi
fi
chmod 700 "$CONF_DIR"   # hosts, usuarios y (en Linux) secrets.conf: solo tu usuario
if have cargo; then cargo build --release
else echo '  ⚠ Falta Rust (https://rustup.rs): instálalo y corre "cargo build --release"'; fi
if [ "$(uname)" = Linux ]; then # acceso en el menú de aplicaciones (GNOME, KDE, XFCE...)
    DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
    APPS="$DATA/applications"
    ICONS="$DATA/icons/hicolor/64x64/apps" # GNOME no dibuja .ico: va el PNG en el tema de íconos
    mkdir -p "$APPS" "$ICONS"
    cp aurelio.png "$ICONS/aurelio.png"
    gtk-update-icon-cache -q "$DATA/icons/hicolor" 2>/dev/null || true
    cat > "$APPS/aurelio.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Aurelio
Comment=Terminal con bases de datos, SSH, peticiones y notas
Exec="$(pwd)/target/release/aurelio"
Icon=aurelio
Terminal=false
Categories=System;TerminalEmulator;
StartupWMClass=aurelio
EOF
    echo "  Aurelio agregado al menú de aplicaciones"
fi

echo '4/4 Perfil del shell'
BEGIN='# >>> aurelio >>>'
END='# <<< aurelio <<<'
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/aurelio"

for SH in zsh bash; do
    RC="$HOME/.${SH}rc"
    # solo el shell de login y los rc que ya existen (macOS usa zsh, casi todo Linux bash)
    [ -f "$RC" ] || [ "$(basename "${SHELL:-}")" = "$SH" ] || continue
    touch "$RC"
    # quitar un bloque anterior de este instalador
    OUTSIDE="$(sed "/^$BEGIN\$/,/^$END\$/d" "$RC")"
    TOOLS=1
    if printf '%s\n' "$OUTSIDE" | grep -qE 'fastfetch|oh-my-posh|starship'; then
        if [ "$FORCE" = 1 ]; then
            cp "$RC" "$RC.bak"; echo "  copia en $RC.bak"
            OUTSIDE="$(printf '%s\n' "$OUTSIDE" | grep -vE 'fastfetch|oh-my-posh|starship' || true)"
        else
            TOOLS=0
            echo "  ⚠ $RC ya carga fastfetch/oh-my-posh/starship: se respeta y solo se agrega el aviso de carpeta. --force para reemplazarlo."
        fi
    fi
    {
        # al final del archivo: el hook de carpeta va después de los prompts que definan las líneas de arriba
        printf '%s\n' "$OUTSIDE"
        echo
        echo "$BEGIN"
        echo '# Generado por install.sh de Aurelio.'
        if [ "$TOOLS" = 1 ]; then
            echo '# Las pestañas de Aurelio que abren una conexión (BD/SSH/API) no muestran el banner.'
            echo 'case $- in *i*) [ -z "$AURELIO_STARTUP_CMD" ] && command -v fastfetch >/dev/null && fastfetch ;; esac'
            echo '# El init de oh-my-posh se guarda en caché: generarlo en cada arranque cuesta cientos de ms.'
            echo "# shortcut: la caché no se invalida sola; tras actualizar oh-my-posh o cambiar de tema, borra $CACHE/omp-init.$SH"
            echo "if [ ! -f \"$CACHE/omp-init.$SH\" ] && command -v oh-my-posh >/dev/null; then"
            echo "    mkdir -p \"$CACHE\" && oh-my-posh init $SH --config paradox --print \\"
            echo "        | sed 's/^\\(export \\)\\{0,1\\}POSH_SESSION_ID=.*/export POSH_SESSION_ID=\"\$\$-\$RANDOM\"/' > \"$CACHE/omp-init.$SH\""
            echo 'fi'
            echo "[ -f \"$CACHE/omp-init.$SH\" ] && . \"$CACHE/omp-init.$SH\""
        fi
        echo '# Avisa a Aurelio la carpeta actual (OSC 7) en cada prompt: al reabrir, cada pestaña vuelve a su carpeta.'
        if [ "$SH" = zsh ]; then
            echo '__aurelio_osc7() { printf "\e]7;file://%s%s\e\\\\" "$HOST" "$PWD"; }'
            echo 'autoload -Uz add-zsh-hook && add-zsh-hook precmd __aurelio_osc7'
        else
            echo '__aurelio_osc7() { printf "\e]7;file://%s%s\e\\\\" "$HOSTNAME" "$PWD"; }'
            echo '# después de los hooks existentes, para que oh-my-posh/starship lean el $? del comando'
            echo 'case ";${PROMPT_COMMAND:-};" in *";__aurelio_osc7;"*) ;; *) PROMPT_COMMAND="${PROMPT_COMMAND:+$PROMPT_COMMAND;}__aurelio_osc7" ;; esac'
        fi
        echo "$END"
    } > "$RC.aurelio.tmp"
    cat "$RC.aurelio.tmp" > "$RC" && rm "$RC.aurelio.tmp" # cat y no mv: respeta symlinks de dotfiles
    rm -f "$CACHE/omp-init.$SH"
    echo "  $RC listo"
done

echo
echo "Listo. Ejecutable: $(pwd)/target/release/aurelio"
