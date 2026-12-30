use super::*;

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct KeyBinding {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: String,
}

#[derive(Clone)]
pub struct ThemeConfig {
    pub font_family: String,
    pub font_size: f32,
    pub background_opacity: f32,
    pub scrollback_lines: usize,
    pub wheel_scroll_multiplier: f32,
    pub copy_on_select: bool,
    /// Atajo global que oculta/muestra la ventana (estilo Guake). `none` lo desactiva.
    pub dropdown_hotkey: String,
    pub shell: String,
    pub background: u32,
    pub foreground: u32,
    pub cursor: u32,
    pub cursor_text_color: u32,
    pub selection_background: u32,
    pub selection_foreground: u32,
    pub active_border_color: Option<u32>,
    pub inactive_border_color: u32,
    pub palette: [u32; 16],
    pub keymaps: HashMap<KeyBinding, String>,
    pub db_connections: Vec<(String, String)>,
    pub ssh_connections: Vec<(String, String)>,
    pub api_collections: Vec<PathBuf>,
    pub api_environment: Option<PathBuf>,
    pub secrets: Vec<(String, String)>,
    /// archivo .conf que tiene la línea `include themes/...` y el valor de esa línea (para guardar el tema elegido)
    pub theme_include: Option<(PathBuf, String)>,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        let mut keymaps = HashMap::new();
        keymaps.insert(KeyBinding { ctrl: true, shift: true, alt: false, key: "0".into() }, "next_window".into());
        keymaps.insert(KeyBinding { ctrl: true, shift: true, alt: false, key: "9".into() }, "previous_window".into());

        Self {
            font_family: "CaskaydiaCove Nerd Font".into(),
            font_size: 14.0,
            background_opacity: 0.90,
            scrollback_lines: 5000,
            wheel_scroll_multiplier: 3.0,
            copy_on_select: true,
            dropdown_hotkey: "F12".into(),
            shell: if cfg!(windows) { "powershell.exe".into() } else { std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into()) },
            background: 0x1b1d1e,
            foreground: 0x6e6e6e,
            cursor: 0xfcee0b,
            cursor_text_color: 0x1b1d1e,
            selection_background: 0x4d4f4c,
            selection_foreground: 0x1b1d1e,
            active_border_color: None,
            inactive_border_color: 0x313244,
            palette: [
                0x1b1d1e, 0xe6db43, 0xc8be46, 0xf3fd21,
                0x737074, 0x737271, 0x615f5e, 0xc5c5be,
                0x505354, 0xfff68d, 0xfff27c, 0xfeed6c,
                0x909495, 0x9a999d, 0xa2a2a5, 0xdadad5,
            ],
            keymaps,
            db_connections: Vec::new(),
            ssh_connections: Vec::new(),
            api_collections: Vec::new(),
            api_environment: None,
            secrets: Vec::new(),
            theme_include: None,
        }
    }
}

pub fn parse_hex_color(s: &str) -> Option<u32> {
    let hex = s.trim().trim_start_matches('#');
    if hex.len() == 6 {
        u32::from_str_radix(hex, 16).ok()
    } else if hex.len() == 3 {
        let chars: Vec<char> = hex.chars().collect();
        let expanded = format!("{0}{0}{1}{1}{2}{2}", chars[0], chars[1], chars[2]);
        u32::from_str_radix(&expanded, 16).ok()
    } else {
        None
    }
}

pub fn parse_kitty_map(spec: &str, kitty_mod: (bool, bool, bool)) -> Option<(KeyBinding, String)> {
    let mut parts = spec.split_whitespace();
    let combo = parts.next()?;
    let action = parts.collect::<Vec<_>>().join(" ");
    if action.is_empty() { return None; }

    let tokens: Vec<&str> = combo.split('+').collect();
    let key_tok = tokens.last()?.to_lowercase();
    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;

    for &m in &tokens[..tokens.len().saturating_sub(1)] {
        match m.to_lowercase().as_str() {
            "kitty_mod" => {
                ctrl |= kitty_mod.0;
                shift |= kitty_mod.1;
                alt |= kitty_mod.2;
            }
            "ctrl" | "control" => ctrl = true,
            "shift" => shift = true,
            "alt" | "opt" | "option" => alt = true,
            _ => {}
        }
    }

    Some((KeyBinding { ctrl, shift, alt, key: key_tok }, action))
}

/// Junto al ejecutable (instalación portátil) o en ~/.config/aurelio/aurelio.conf (Windows, Mac y Linux).
/// Seguridad: nunca en la carpeta actual. Abrir Aurelio dentro de un repo ajeno cargaría su aurelio.conf,
/// que decide qué programa corre como `shell` y qué comandos lanzan los menús.
pub fn resolve_config_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in ["aurelio.conf", "kitty.conf"] {
                let p = dir.join(name);
                if p.exists() { return p; }
            }
        }
    }
    // aunque no exista: ahí se crea al guardar fuente/tema y es lo que abre Ctrl+Shift+F2
    home_dir().map(|h| h.join(".config").join("aurelio").join("aurelio.conf")).unwrap_or_else(|| "aurelio.conf".into())
}

/// `nombre valor...`: agrega o reemplaza la conexión con ese nombre.
pub fn upsert_named(list: &mut Vec<(String, String)>, val: &str, strip_quotes: bool) {
    let mut parts = val.splitn(2, char::is_whitespace);
    let name = parts.next().unwrap_or("").trim();
    let rest = parts.next().unwrap_or("").trim();
    let rest = if strip_quotes { rest.trim_matches('"') } else { rest };
    if name.is_empty() || rest.is_empty() { return; }
    match list.iter_mut().find(|(n, _)| n == name) {
        Some(existing) => existing.1 = rest.to_string(),
        None => list.push((name.to_string(), rest.to_string())),
    }
}

/// Carpeta del usuario: USERPROFILE en Windows, HOME en Mac/Linux.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

/// Abre un archivo con la app predeterminada del sistema.
/// Abre un archivo con su programa predeterminado. Sin `cmd /C start`: cmd interpreta `&`, `|` o `^` de la ruta.
pub fn open_path(path: &str) {
    // explorer no resuelve rutas relativas (logs_exportados\...)
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.into());
    open_url(&abs.to_string_lossy());
}

/// Abre una URL o ruta absoluta. En Windows va por explorer y no por `cmd /C start`:
/// el texto puede venir de la salida de la terminal y un `&` en él ejecutaría comandos en cmd.
pub fn open_url(url: &str) {
    let _ = if cfg!(windows) {
        std::process::Command::new("explorer").arg(url).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
}

/// Primera vez tras instalar con setup.exe o .deb: copia la config de ejemplo y los temas que trae el instalador
/// (junto al .exe en Windows, /usr/share/aurelio en Linux) a ~/.config/aurelio. install.ps1/install.sh ya lo hacen.
fn seed_user_config(cfg_path: &Path) {
    let Some(bin) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) else { return };
    let Some(src) = [bin.clone(), bin.join("../share/aurelio")].into_iter().find(|d| d.join("aurelio.conf.example").exists()) else { return };
    let Some(dst) = cfg_path.parent() else { return };
    if std::fs::create_dir_all(dst.join("themes")).is_err() { return; }
    #[cfg(unix)] // hosts, usuarios y secrets.conf: solo tu usuario
    { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(dst, std::fs::Permissions::from_mode(0o700)); }
    for e in std::fs::read_dir(src.join("themes")).into_iter().flatten().flatten() {
        let _ = std::fs::copy(e.path(), dst.join("themes").join(e.file_name()));
    }
    let _ = std::fs::copy(src.join("aurelio.conf.example"), cfg_path);
}

impl ThemeConfig {
    pub fn load() -> (Self, PathBuf) {
        let mut cfg = Self::default();
        let cfg_path = resolve_config_path();
        if !cfg_path.exists() { seed_user_config(&cfg_path); }
        if cfg_path.exists() {
            let mut kitty_mod = (true, true, false);
            cfg.parse_file(&cfg_path, 0, &mut kitty_mod);
        }
        cfg.secrets = load_secrets();
        if migrate_secrets(&cfg.secrets) { cfg.secrets.clear(); }
        (cfg, cfg_path)
    }

    pub fn parse_file(&mut self, path: &Path, depth: usize, kitty_mod: &mut (bool, bool, bool)) {
        if depth > 5 { return; }
        let Ok(content) = std::fs::read_to_string(path) else { return; };
        let base_dir = path.parent().unwrap_or_else(|| Path::new("."));

        // Los temas son de terceros: de ellos solo se aceptan colores, nunca shell/conexiones/atajos/include.
        let is_theme = path.components().any(|c| c.as_os_str().eq_ignore_ascii_case("themes"));

        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') { continue; }
            let mut parts = line.splitn(2, char::is_whitespace);
            let key = parts.next().unwrap_or("").trim();
            let val = parts.next().unwrap_or("").trim();
            if val.is_empty() { continue; }
            if is_theme && parse_hex_color(val).is_none() { continue; }

            match key {
                "include" => {
                    let inc_path = base_dir.join(val);
                    if Path::new(val).parent().is_some_and(|p| p.ends_with("themes")) {
                        self.theme_include = Some((path.to_path_buf(), val.to_string()));
                    }
                    // relativo al archivo que lo incluye (una ruta absoluta queda igual); nunca a la carpeta actual
                    if inc_path.exists() {
                        self.parse_file(&inc_path, depth + 1, kitty_mod);
                    }
                }
                "kitty_mod" => {
                    let lower = val.to_lowercase();
                    *kitty_mod = (lower.contains("ctrl"), lower.contains("shift"), lower.contains("alt"));
                }
                "map" => {
                    if let Some((bind, action)) = parse_kitty_map(val, *kitty_mod) {
                        self.keymaps.insert(bind, action);
                    }
                }
                "db_connection" => upsert_named(&mut self.db_connections, val, true),
                "ssh_connection" => upsert_named(&mut self.ssh_connections, val, false),
                "api_collection" => self.api_collections.push(base_dir.join(val.trim_matches('"'))),
                "api_environment" => self.api_environment = Some(base_dir.join(val.trim_matches('"'))),
                "font_family" => self.font_family = val.trim_matches('"').to_string(),
                "font_size" => {
                    if let Ok(sz) = val.parse::<f32>() {
                        self.font_size = sz.clamp(8.0, 48.0);
                    }
                }
                "background_opacity" => {
                    if let Ok(op) = val.parse::<f32>() {
                        self.background_opacity = op.clamp(0.15, 1.0);
                    }
                }
                "scrollback_lines" => {
                    if let Ok(lines) = val.parse::<usize>() {
                        self.scrollback_lines = lines.max(100);
                    }
                }
                "wheel_scroll_multiplier" => {
                    if let Ok(m) = val.parse::<f32>() {
                        self.wheel_scroll_multiplier = m;
                    }
                }
                "dropdown_hotkey" => self.dropdown_hotkey = val.to_string(),
                "copy_on_select" => {
                    self.copy_on_select = matches!(val.to_lowercase().as_str(), "yes" | "true" | "clipboard" | "1");
                }
                "shell" => {
                    if val != "." { self.shell = val.to_string(); }
                }
                "background" => if let Some(c) = parse_hex_color(val) { self.background = c; },
                "foreground" => if let Some(c) = parse_hex_color(val) { self.foreground = c; },
                "cursor" => if let Some(c) = parse_hex_color(val) { self.cursor = c; },
                "cursor_text_color" => if let Some(c) = parse_hex_color(val) { self.cursor_text_color = c; },
                "selection_background" => if let Some(c) = parse_hex_color(val) { self.selection_background = c; },
                "selection_foreground" => if let Some(c) = parse_hex_color(val) { self.selection_foreground = c; },
                "active_border_color" => {
                    if val.eq_ignore_ascii_case("none") {
                        self.active_border_color = None;
                    } else if let Some(c) = parse_hex_color(val) {
                        self.active_border_color = Some(c);
                    }
                }
                "inactive_border_color" => if let Some(c) = parse_hex_color(val) { self.inactive_border_color = c; },
                _ if key.starts_with("color") => {
                    if let Ok(idx) = key[5..].parse::<usize>() {
                        if idx < 16 {
                            if let Some(c) = parse_hex_color(val) {
                                self.palette[idx] = c;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}
