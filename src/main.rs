#![windows_subsystem = "windows"]
use arboard::Clipboard;
use fontdue::{Font, FontSettings};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use softbuffer::{Context, Surface};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use vte::{Params, Parser, Perform};
use winit::dpi::LogicalSize;
use winit::event::{ElementState, Event, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::WindowBuilder;

mod postman;

const TAB_BAR_HEIGHT: usize = 30;
const SEARCH_MATCH_BG: u32 = 0xF9E2AF;
const SEARCH_CURRENT_BG: u32 = 0xFAB387;

const TAB_COLORS: [u32; 6] = [
    0x89B4FA, // Azul
    0xF38BA8, // Rojo (Producción / Alerta)
    0xA6E3A1, // Verde (UAT / QA)
    0xF9E2AF, // Amarillo (Túneles / DB)
    0xCBA6F7, // Morado (Logs)
    0x94E2D5, // Cian
];

#[derive(Clone, PartialEq, Eq, Hash)]
struct KeyBinding {
    ctrl: bool,
    shift: bool,
    alt: bool,
    key: String,
}

#[derive(Clone)]
struct ThemeConfig {
    font_family: String,
    font_size: f32,
    background_opacity: f32,
    scrollback_lines: usize,
    wheel_scroll_multiplier: f32,
    copy_on_select: bool,
    shell: String,
    background: u32,
    foreground: u32,
    cursor: u32,
    cursor_text_color: u32,
    selection_background: u32,
    selection_foreground: u32,
    active_border_color: Option<u32>,
    inactive_border_color: u32,
    palette: [u32; 16],
    keymaps: HashMap<KeyBinding, String>,
    db_connections: Vec<(String, String)>,
    ssh_connections: Vec<(String, String)>,
    api_collections: Vec<PathBuf>,
    api_environment: Option<PathBuf>,
    secrets: Vec<(String, String)>,
    /// archivo .conf que tiene la línea `include themes/...` y el valor de esa línea (para guardar el tema elegido)
    theme_include: Option<(PathBuf, String)>,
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

fn parse_hex_color(s: &str) -> Option<u32> {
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

fn parse_kitty_map(spec: &str, kitty_mod: (bool, bool, bool)) -> Option<(KeyBinding, String)> {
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

fn resolve_config_path() -> PathBuf {
    for name in ["aurelio.conf", "kitty.conf"] {
        if Path::new(name).exists() {
            return PathBuf::from(name);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in ["aurelio.conf", "kitty.conf"] {
                let p = dir.join(name);
                if p.exists() { return p; }
            }
        }
    }
    if let Some(home) = home_dir() {
        let user_cfg = home.join(".config").join("aurelio").join("aurelio.conf");
        if user_cfg.exists() { return user_cfg; }
    }
    PathBuf::from("aurelio.conf")
}

/// `nombre valor...`: agrega o reemplaza la conexión con ese nombre.
fn upsert_named(list: &mut Vec<(String, String)>, val: &str, strip_quotes: bool) {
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
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

/// Abre un archivo con la app predeterminada del sistema.
fn open_path(path: &str) {
    let _ = if cfg!(windows) {
        std::process::Command::new("cmd").args(["/C", "start", "", path]).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(path).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(path).spawn()
    };
}

/// Secretos fuera del repo: ~/.config/aurelio/secrets.conf con líneas `NOMBRE=valor`.
fn secrets_path() -> PathBuf {
    home_dir().unwrap_or_else(|| ".".into()).join(".config").join("aurelio").join("secrets.conf")
}

fn load_secrets() -> Vec<(String, String)> {
    std::fs::read_to_string(secrets_path())
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

/// Almacén cifrado del sistema: Administrador de credenciales (entrada "aurelio:NOMBRE") o Llavero de macOS.
#[cfg(windows)]
fn keyring_entry(name: &str) -> Option<keyring::Entry> {
    keyring::Entry::new_with_target(&format!("aurelio:{name}"), "aurelio", name).ok()
}
#[cfg(target_os = "macos")]
fn keyring_entry(name: &str) -> Option<keyring::Entry> {
    keyring::Entry::new("aurelio", name).ok()
}
#[cfg(any(windows, target_os = "macos"))]
fn keyring_get(name: &str) -> Option<String> {
    keyring_entry(name)?.get_password().ok()
}
#[cfg(not(any(windows, target_os = "macos")))]
fn keyring_get(_: &str) -> Option<String> { None }

/// Mueve secrets.conf (texto plano) al almacén cifrado. Solo borra el archivo si TODOS se guardaron y se releyeron bien.
#[cfg(any(windows, target_os = "macos"))]
fn migrate_secrets(secrets: &[(String, String)]) -> bool {
    if secrets.is_empty() { return false; }
    let all_ok = secrets.iter().all(|(k, v)| {
        keyring_entry(k).is_some_and(|e| e.set_password(v).is_ok()) && keyring_get(k).as_deref() == Some(v.as_str())
    });
    all_ok && std::fs::remove_file(secrets_path()).is_ok()
}
#[cfg(not(any(windows, target_os = "macos")))]
fn migrate_secrets(_: &[(String, String)]) -> bool { false }

/// Busca un secreto: almacén del sistema, luego secrets.conf, luego variables de entorno.
fn lookup_secret(cfg: &ThemeConfig, name: &str) -> Option<String> {
    keyring_get(name)
        .or_else(|| cfg.secrets.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()))
        .or_else(|| std::env::var(name).ok())
}

/// Nombres `${VAR}` que usa un comando.
fn env_refs(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = cmd;
    while let Some(i) = rest.find("${") {
        let Some(j) = rest[i + 2..].find('}') else { break };
        out.push(rest[i + 2..i + 2 + j].to_string());
        rest = &rest[i + 3 + j..];
    }
    out
}

/// Comilla un argumento para el shell, de forma que se pase literal (nombres de colecciones ajenas).
fn shell_quote(s: &str, shell: &str) -> String {
    let sh = shell.to_lowercase();
    if sh.contains("powershell") || sh.contains("pwsh") {
        // PowerShell también cierra la cadena con las comillas tipográficas “ ” „
        let mut out = String::from("\"");
        for c in s.chars() {
            if matches!(c, '`' | '"' | '$' | '\u{201C}' | '\u{201D}' | '\u{201E}') { out.push('`'); }
            out.push(c);
        }
        out + "\""
    } else if sh.contains("cmd") {
        format!("\"{}\"", s.replace(['"', '%'], "")) // cmd no tiene escape fiable para " ni %
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// rainfrog con la contraseña por PGPASSWORD (la lee sqlx) en vez de dentro de la URL:
/// así no aparece en la lista de procesos ni en los logs de auditoría (EDR) que guardan líneas de comando.
fn db_command(url: &str, shell: &str) -> String {
    let parsed = url.split_once("://").and_then(|(scheme, rest)| {
        let (userinfo, host) = rest.split_once('@')?;
        let (user, pass) = userinfo.split_once(':')?;
        let var = pass.strip_prefix("${")?.strip_suffix('}')?;
        Some((format!("{scheme}://{user}@{host}"), var))
    });
    let Some((clean, var)) = parsed else { return format!("rainfrog --url \"{url}\"") };
    let sh = shell.to_lowercase();
    if sh.contains("powershell") || sh.contains("pwsh") {
        format!("$env:PGPASSWORD=\"${{{var}}}\"; rainfrog --url \"{clean}\"")
    } else if sh.contains("cmd") {
        format!("set \"PGPASSWORD=${{{var}}}\" && rainfrog --url \"{clean}\"")
    } else {
        format!("PGPASSWORD=\"${{{var}}}\" rainfrog --url \"{clean}\"")
    }
}

/// `${VAR}` -> referencia de variable del shell, así el valor nunca se escribe en la línea ni en el historial.
fn shell_env_refs(cmd: &str, shell: &str) -> String {
    let sh = shell.to_lowercase();
    let (pre, post) = if sh.contains("powershell") || sh.contains("pwsh") {
        ("${env:", "}")
    } else if sh.contains("cmd") {
        ("%", "%")
    } else {
        return cmd.to_string(); // bash/sh ya entienden ${VAR}
    };
    let mut out = String::new();
    let mut rest = cmd;
    while let Some(i) = rest.find("${") {
        let Some(j) = rest[i + 2..].find('}') else { break };
        out.push_str(&rest[..i]);
        out.push_str(pre);
        out.push_str(&rest[i + 2..i + 2 + j]);
        out.push_str(post);
        rest = &rest[i + 3 + j..];
    }
    out.push_str(rest);
    out
}

impl ThemeConfig {
    fn load() -> (Self, PathBuf) {
        let mut cfg = Self::default();
        let cfg_path = resolve_config_path();
        if cfg_path.exists() {
            let mut kitty_mod = (true, true, false);
            cfg.parse_file(&cfg_path, 0, &mut kitty_mod);
        }
        cfg.secrets = load_secrets();
        if migrate_secrets(&cfg.secrets) { cfg.secrets.clear(); }
        (cfg, cfg_path)
    }

    fn parse_file(&mut self, path: &Path, depth: usize, kitty_mod: &mut (bool, bool, bool)) {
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
                    if inc_path.exists() {
                        self.parse_file(&inc_path, depth + 1, kitty_mod);
                    } else if Path::new(val).exists() {
                        self.parse_file(Path::new(val), depth + 1, kitty_mod);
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

/// Marca en un color de celda: los 4 bits bajos son un índice de la paleta, no RGB.
const PALETTE_REF: u32 = 1 << 24;

#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    fg: Option<u32>,
    bg: Option<u32>,
    inverse: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Self { ch: ' ', fg: None, bg: None, inverse: false }
    }
}

struct TermGrid {
    cols: usize,
    rows: usize,
    max_scrollback: usize,
    cells: Vec<Cell>,
    scrollback: VecDeque<Vec<Cell>>,
    scroll_offset: usize,
    alt_screen: bool,
    mouse_mode: bool,
    mouse_sgr: bool,
    bracketed_paste: bool,
    cursor_x: usize,
    cursor_y: usize,
    cur_fg: Option<u32>,
    cur_bg: Option<u32>,
    inverse: bool,
    palette: [u32; 16],
    responses: Vec<String>,
}

impl TermGrid {
    fn new(cols: usize, rows: usize, cfg: &ThemeConfig) -> Self {
        Self {
            cols,
            rows,
            max_scrollback: cfg.scrollback_lines,
            cells: vec![Cell::default(); cols * rows],
            scrollback: VecDeque::with_capacity(cfg.scrollback_lines.min(10000)),
            scroll_offset: 0,
            alt_screen: false,
            mouse_mode: false,
            mouse_sgr: false,
            bracketed_paste: false,
            cursor_x: 0,
            cursor_y: 0,
            cur_fg: None,
            cur_bg: None,
            inverse: false,
            palette: cfg.palette,
            responses: Vec::new(),
        }
    }

    /// Colores 0-15 se guardan como índice: así cambiar de tema recolorea también lo ya impreso.
    fn resolve(&self, c: u32) -> u32 {
        if c & PALETTE_REF != 0 { self.palette[(c & 0xF) as usize] } else { c }
    }

    fn apply_theme(&mut self, cfg: &ThemeConfig) {
        self.palette = cfg.palette;
        self.max_scrollback = cfg.scrollback_lines;
    }

    fn resize(&mut self, new_cols: usize, new_rows: usize) {
        if new_cols == 0 || new_rows == 0 || (new_cols == self.cols && new_rows == self.rows) { return; }
        let mut new_cells = vec![Cell::default(); new_cols * new_rows];
        for r in 0..self.rows.min(new_rows) {
            for c in 0..self.cols.min(new_cols) {
                new_cells[r * new_cols + c] = self.cells[r * self.cols + c];
            }
        }
        self.cols = new_cols;
        self.rows = new_rows;
        self.cells = new_cells;
        self.cursor_x = self.cursor_x.min(new_cols - 1);
        self.cursor_y = self.cursor_y.min(new_rows - 1);
        self.scroll_offset = self.scroll_offset.min(self.scrollback.len());
    }

    fn scroll_up(&mut self) {
        if !self.alt_screen && self.cols > 0 && self.rows > 0 {
            let top_row = self.cells[0..self.cols].to_vec();
            while self.scrollback.len() >= self.max_scrollback {
                self.scrollback.pop_front();
            }
            self.scrollback.push_back(top_row);
            if self.scroll_offset > 0 {
                self.scroll_offset = (self.scroll_offset + 1).min(self.scrollback.len());
            }
        }
        for r in 1..self.rows {
            for c in 0..self.cols {
                self.cells[(r - 1) * self.cols + c] = self.cells[r * self.cols + c];
            }
        }
        for c in 0..self.cols { self.cells[(self.rows - 1) * self.cols + c] = Cell::default(); }
    }

    fn newline(&mut self) {
        if self.cursor_y + 1 >= self.rows { self.scroll_up(); } else { self.cursor_y += 1; }
    }

    fn scroll_view(&mut self, delta_lines: isize) {
        if self.alt_screen { return; }
        if delta_lines > 0 {
            self.scroll_offset = (self.scroll_offset + delta_lines as usize).min(self.scrollback.len());
        } else {
            self.scroll_offset = self.scroll_offset.saturating_sub((-delta_lines) as usize);
        }
    }

    fn visible_to_abs_row(&self, view_r: usize) -> usize {
        let sb_len = self.scrollback.len();
        let offset = if self.alt_screen { 0 } else { self.scroll_offset.min(sb_len) };
        sb_len.saturating_sub(offset) + view_r
    }

    fn visible_cell(&self, view_r: usize, c: usize) -> Cell {
        let sb_len = self.scrollback.len();
        let total_idx = self.visible_to_abs_row(view_r);
        if total_idx < sb_len {
            let row = &self.scrollback[total_idx];
            if c < row.len() { row[c] } else { Cell::default() }
        } else {
            let grid_r = total_idx - sb_len;
            if grid_r < self.rows && c < self.cols {
                self.cells[grid_r * self.cols + c]
            } else {
                Cell::default()
            }
        }
    }

    fn extract_selection(&self, start: (usize, usize), end: (usize, usize)) -> String {
        let ((r1, c1), (r2, c2)) = if start <= end { (start, end) } else { (end, start) };
        let mut lines = Vec::new();
        for r in r1..=r2.min(self.rows.saturating_sub(1)) {
            let col_start = if r == r1 { c1 } else { 0 };
            let col_end = if r == r2 { c2 } else { self.cols.saturating_sub(1) };
            let mut line = String::new();
            for c in col_start..=col_end.min(self.cols.saturating_sub(1)) {
                line.push(self.visible_cell(r, c).ch);
            }
            lines.push(line.trim_end().to_string());
        }
        lines.join("\r\n")
    }

    fn dump_all_text(&self) -> String {
        let mut out = Vec::with_capacity(self.scrollback.len() + self.rows);
        for row in &self.scrollback {
            let line: String = row.iter().map(|c| c.ch).collect();
            out.push(line.trim_end().to_string());
        }
        for r in 0..self.rows {
            let start = r * self.cols;
            let line: String = self.cells[start..start + self.cols].iter().map(|c| c.ch).collect();
            out.push(line.trim_end().to_string());
        }
        while out.last().map(|l| l.is_empty()).unwrap_or(false) {
            out.pop();
        }
        out.join("\r\n")
    }

    fn find_matches(&self, query: &str) -> Vec<(usize, usize, usize)> {
        if query.is_empty() { return Vec::new(); }
        let q_lower = query.to_lowercase();
        let q_len = q_lower.chars().count();
        let mut matches = Vec::new();
        let total_rows = self.scrollback.len() + self.rows;

        for abs_r in 0..total_rows {
            let row_str: String = if abs_r < self.scrollback.len() {
                self.scrollback[abs_r].iter().map(|c| c.ch).collect()
            } else {
                let gr = abs_r - self.scrollback.len();
                let start = gr * self.cols;
                self.cells[start..start + self.cols].iter().map(|c| c.ch).collect()
            };
            let lower_row = row_str.to_lowercase();
            let mut search_start = 0;
            while let Some(byte_idx) = lower_row[search_start..].find(&q_lower) {
                let full_byte_idx = search_start + byte_idx;
                let char_col = lower_row[..full_byte_idx].chars().count();
                matches.push((abs_r, char_col, q_len));
                search_start = full_byte_idx + q_lower.len().max(1);
            }
        }
        matches
    }

    fn jump_to_abs_row(&mut self, abs_r: usize) {
        if self.alt_screen { return; }
        let sb_len = self.scrollback.len();
        let total_rows = sb_len + self.rows;
        let target_top = abs_r.saturating_sub(self.rows / 3).min(total_rows.saturating_sub(self.rows));
        self.scroll_offset = sb_len.saturating_sub(target_top);
    }
}

impl Perform for TermGrid {
    fn print(&mut self, c: char) {
        if self.cursor_x >= self.cols { self.cursor_x = 0; self.newline(); }
        let idx = self.cursor_y * self.cols + self.cursor_x;
        if idx < self.cells.len() {
            self.cells[idx] = Cell {
                ch: c,
                fg: self.cur_fg,
                bg: self.cur_bg,
                inverse: self.inverse,
            };
        }
        self.cursor_x += 1;
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' => self.newline(),
            b'\r' => self.cursor_x = 0,
            b'\x08' => self.cursor_x = self.cursor_x.saturating_sub(1),
            b'\t' => { self.cursor_x = ((self.cursor_x + 8) & !7).min(self.cols - 1); }
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, _intermediates: &[u8], _ignore: bool, action: char) {
        let mut iter = params.iter();
        let p1 = iter.next().and_then(|p| p.first().copied()).unwrap_or(0) as usize;
        let p2 = iter.next().and_then(|p| p.first().copied()).unwrap_or(0) as usize;

        match action {
            'H' | 'f' => {
                self.cursor_y = p1.saturating_sub(1).min(self.rows - 1);
                self.cursor_x = p2.saturating_sub(1).min(self.cols - 1);
            }
            'A' => self.cursor_y = self.cursor_y.saturating_sub(p1.max(1)),
            'B' => self.cursor_y = (self.cursor_y + p1.max(1)).min(self.rows - 1),
            'C' => self.cursor_x = (self.cursor_x + p1.max(1)).min(self.cols - 1),
            'D' => self.cursor_x = self.cursor_x.saturating_sub(p1.max(1)),
            'G' => self.cursor_x = p1.saturating_sub(1).min(self.cols - 1),
            'J' => match p1 {
                2 | 3 => {
                    if p1 == 3 {
                        self.scrollback.clear();
                        self.scroll_offset = 0;
                    }
                    self.cells.fill(Cell::default());
                }
                0 => {
                    let start = self.cursor_y * self.cols + self.cursor_x;
                    for i in start..self.cells.len() { self.cells[i] = Cell::default(); }
                }
                _ => {}
            },
            'K' => {
                let row_start = self.cursor_y * self.cols;
                match p1 {
                    0 => { for c in self.cursor_x..self.cols { self.cells[row_start + c] = Cell::default(); } }
                    1 => { for c in 0..=self.cursor_x.min(self.cols - 1) { self.cells[row_start + c] = Cell::default(); } }
                    2 => { for c in 0..self.cols { self.cells[row_start + c] = Cell::default(); } }
                    _ => {}
                }
            }
            'P' => {
                let count = p1.max(1);
                let row_start = self.cursor_y * self.cols;
                for c in self.cursor_x..self.cols {
                    self.cells[row_start + c] = if c + count < self.cols {
                        self.cells[row_start + c + count]
                    } else {
                        Cell::default()
                    };
                }
            }
            'X' => {
                let count = p1.max(1);
                let row_start = self.cursor_y * self.cols;
                for c in self.cursor_x..(self.cursor_x + count).min(self.cols) {
                    self.cells[row_start + c] = Cell::default();
                }
            }
            'm' => {
                let list: Vec<u16> = params.iter().filter_map(|p| p.first().copied()).collect();
                if list.is_empty() {
                    self.cur_fg = None; self.cur_bg = None; self.inverse = false;
                    return;
                }
                let mut i = 0;
                while i < list.len() {
                    match list[i] {
                        0 => { self.cur_fg = None; self.cur_bg = None; self.inverse = false; }
                        7 => self.inverse = true,
                        27 => self.inverse = false,
                        30..=37 => self.cur_fg = Some(PALETTE_REF | (list[i] - 30) as u32),
                        39 => self.cur_fg = None,
                        40..=47 => self.cur_bg = Some(PALETTE_REF | (list[i] - 40) as u32),
                        49 => self.cur_bg = None,
                        90..=97 => self.cur_fg = Some(PALETTE_REF | (list[i] - 90 + 8) as u32),
                        100..=107 => self.cur_bg = Some(PALETTE_REF | (list[i] - 100 + 8) as u32),
                        38 if i + 4 < list.len() && list[i + 1] == 2 => {
                            self.cur_fg = Some(((list[i + 2] as u32) << 16) | ((list[i + 3] as u32) << 8) | (list[i + 4] as u32));
                            i += 4;
                        }
                        48 if i + 4 < list.len() && list[i + 1] == 2 => {
                            self.cur_bg = Some(((list[i + 2] as u32) << 16) | ((list[i + 3] as u32) << 8) | (list[i + 4] as u32));
                            i += 4;
                        }
                        _ => {}
                    }
                    i += 1;
                }
            }
            'n' if p1 == 6 => {
                self.responses.push(format!("\x1b[{};{}R", self.cursor_y + 1, self.cursor_x + 1));
            }
            'h' => {
                for p in params.iter().filter_map(|p| p.first().copied()) {
                    match p {
                        1049 | 47 | 1047 => {
                            self.alt_screen = true;
                            self.scroll_offset = 0;
                            self.cells.fill(Cell::default());
                            self.cursor_x = 0;
                            self.cursor_y = 0;
                        }
                        1000 | 1002 | 1003 => self.mouse_mode = true,
                        1006 => self.mouse_sgr = true,
                        2004 => self.bracketed_paste = true,
                        _ => {}
                    }
                }
            }
            'l' => {
                for p in params.iter().filter_map(|p| p.first().copied()) {
                    match p {
                        1049 | 47 | 1047 => {
                            self.alt_screen = false;
                            self.mouse_mode = false;
                            self.mouse_sgr = false;
                            self.cells.fill(Cell::default());
                            self.cursor_x = 0;
                            self.cursor_y = 0;
                        }
                        1000 | 1002 | 1003 => self.mouse_mode = false,
                        1006 => self.mouse_sgr = false,
                        2004 => self.bracketed_paste = false,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

struct TerminalPane {
    grid: Arc<Mutex<TermGrid>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Box<dyn MasterPty + Send>,
    _child: Box<dyn Child + Send + Sync>,
    last_cols: u16,
    last_rows: u16,
    capture_file: Arc<Mutex<Option<(std::fs::File, String)>>>,
    startup_cmd: Option<String>,
}

impl TerminalPane {
    fn new(cols: u16, rows: u16, cfg: &ThemeConfig, proxy: EventLoopProxy<()>, startup_cmd: Option<String>) -> Self {
        let pty_system = native_pty_system();
        let pair = pty_system.openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).expect("Error ConPTY");
        let mut cmd = CommandBuilder::new(&cfg.shell);
        if cfg.shell.to_lowercase().contains("powershell") {
            // cmd.arg("-NoProfile");
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        // siempre en la carpeta del usuario, no donde se lanzó el .exe
        if let Some(home) = home_dir() { cmd.cwd(home); }
        // Solo los secretos que usa ESTE panel: los demás paneles y programas no los ven en su entorno
        for name in startup_cmd.as_deref().map(env_refs).unwrap_or_default() {
            if let Some(v) = lookup_secret(cfg, &name) { cmd.env(name, v); }
        }
        let child = pair.slave.spawn_command(cmd).expect("Error proceso");
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().unwrap();
        let writer = Arc::new(Mutex::new(pair.master.take_writer().unwrap()));
        let writer_clone = Arc::clone(&writer);
        let grid = Arc::new(Mutex::new(TermGrid::new(cols as usize, rows as usize, cfg)));
        let grid_clone = Arc::clone(&grid);
        let capture_file: Arc<Mutex<Option<(std::fs::File, String)>>> = Arc::new(Mutex::new(None));
        let capture_clone = Arc::clone(&capture_file);

        thread::spawn(move || {
            let mut parser = Parser::new();
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut g = grid_clone.lock().unwrap();
                        parser.advance(&mut *g, &buf[..n]);
                        if let Ok(mut cap) = capture_clone.lock() {
                            if let Some((ref mut file, _)) = *cap {
                                let clean = strip_ansi_bytes(&buf[..n]);
                                let _ = file.write_all(&clean);
                            }
                        }
                        for resp in g.responses.drain(..) {
                            if let Ok(mut w) = writer_clone.lock() {
                                let _ = w.write_all(resp.as_bytes());
                            }
                        }
                        drop(g);
                        let _ = proxy.send_event(());
                    }
                }
            }
        });

        if let Some(ref scmd) = startup_cmd {
            let w_bg = Arc::clone(&writer);
            let line = format!("{}\r", shell_env_refs(scmd, &cfg.shell));
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(1200));
                if let Ok(mut w) = w_bg.lock() {
                    let _ = w.write_all(line.as_bytes());
                }
            });
        }
        Self { grid, writer, master: pair.master, _child: child, last_cols: cols, last_rows: rows, capture_file, startup_cmd }
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        if cols > 0 && rows > 0 && (cols != self.last_cols || rows != self.last_rows) {
            self.last_cols = cols;
            self.last_rows = rows;
            let _ = self.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
            self.grid.lock().unwrap().resize(cols as usize, rows as usize);
        }
    }

    fn send_bytes(&mut self, data: &[u8]) {
        if let Ok(mut g) = self.grid.lock() {
            g.scroll_offset = 0;
        }
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.write_all(data);
        }
    }

    fn is_capturing(&self) -> bool {
        self.capture_file.lock().map(|c| c.is_some()).unwrap_or(false)
    }

    fn toggle_capture(&self, tab_title: &str) -> Result<String, String> {
        let mut cap = self.capture_file.lock().unwrap();
        if let Some((mut file, path)) = cap.take() {
            let _ = file.flush();
            drop(file);
            open_path(&path);
            Ok(format!("Guardado: {}", path))
        } else {
            let dir = std::path::Path::new("logs_exportados");
            let _ = std::fs::create_dir_all(dir);
            let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
            let safe_title: String = tab_title
                .chars()
                .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                .collect();
            let path = dir.join(format!("{}_completo_{}.log", safe_title, ts)).to_string_lossy().into_owned();
            match std::fs::File::create(&path) {
                Ok(f) => {
                    *cap = Some((f, path.clone()));
                    Err("REC -> Ejecuta 'cat archivo' y pulsa Ctrl+Shift+R".to_string())
                }
                Err(e) => Ok(format!("Error: {}", e)),
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SplitDir { Horizontal, Vertical }

#[derive(Clone, Copy)]
struct Rect { x: usize, y: usize, w: usize, h: usize }

enum LayoutNode {
    Leaf(usize),
    Split { dir: SplitDir, first: Box<LayoutNode>, second: Box<LayoutNode> },
}

impl LayoutNode {
    fn collect_rects(&self, area: Rect, out: &mut Vec<(usize, Rect)>) {
        match self {
            LayoutNode::Leaf(id) => out.push((*id, area)),
            LayoutNode::Split { dir, first, second } => match dir {
                SplitDir::Vertical => {
                    let half = area.w / 2;
                    first.collect_rects(Rect { x: area.x, y: area.y, w: half, h: area.h }, out);
                    second.collect_rects(Rect { x: area.x + half, y: area.y, w: area.w - half, h: area.h }, out);
                }
                SplitDir::Horizontal => {
                    let half = area.h / 2;
                    first.collect_rects(Rect { x: area.x, y: area.y, w: area.w, h: half }, out);
                    second.collect_rects(Rect { x: area.x, y: area.y + half, w: area.w, h: area.h - half }, out);
                }
            },
        }
    }

    fn collect_ids(&self, out: &mut Vec<usize>) {
        match self {
            LayoutNode::Leaf(id) => out.push(*id),
            LayoutNode::Split { first, second, .. } => {
                first.collect_ids(out);
                second.collect_ids(out);
            }
        }
    }

    fn build_balanced(ids: &[usize], vertical: bool) -> LayoutNode {
        if ids.len() == 1 {
            return LayoutNode::Leaf(ids[0]);
        }
        let mid = ids.len() / 2;
        LayoutNode::Split {
            dir: if vertical { SplitDir::Vertical } else { SplitDir::Horizontal },
            first: Box::new(Self::build_balanced(&ids[..mid], !vertical)),
            second: Box::new(Self::build_balanced(&ids[mid..], !vertical)),
        }
    }

    fn split_leaf(&mut self, target_id: usize, dir: SplitDir, new_id: usize) -> bool {
        match self {
            LayoutNode::Leaf(id) if *id == target_id => {
                *self = LayoutNode::Split {
                    dir,
                    first: Box::new(LayoutNode::Leaf(target_id)),
                    second: Box::new(LayoutNode::Leaf(new_id)),
                };
                true
            }
            LayoutNode::Split { first, second, .. } => first.split_leaf(target_id, dir, new_id) || second.split_leaf(target_id, dir, new_id),
            _ => false,
        }
    }

    fn remove_leaf(self, target_id: usize) -> Option<LayoutNode> {
        match self {
            LayoutNode::Leaf(id) => if id == target_id { None } else { Some(LayoutNode::Leaf(id)) },
            LayoutNode::Split { dir, first, second } => {
                match (first.remove_leaf(target_id), second.remove_leaf(target_id)) {
                    (None, Some(rem)) | (Some(rem), None) => Some(rem),
                    (Some(f), Some(s)) => Some(LayoutNode::Split { dir, first: Box::new(f), second: Box::new(s) }),
                    (None, None) => None,
                }
            }
        }
    }
}

struct Tab {
    title: String,
    color_idx: usize,
    root: LayoutNode,
    active_pane: usize,
}

#[derive(Clone, Copy)]
struct Selection {
    pane_id: usize,
    start: (usize, usize),
    end: (usize, usize),
}

fn is_cell_selected(sel: Option<Selection>, pane_id: usize, r: usize, c: usize) -> bool {
    let Some(s) = sel else { return false; };
    if s.pane_id != pane_id || s.start == s.end { return false; }
    let ((r1, c1), (r2, c2)) = if s.start <= s.end { (s.start, s.end) } else { (s.end, s.start) };
    if r < r1 || r > r2 { return false; }
    if r1 == r2 { return c >= c1 && c <= c2; }
    if r == r1 { return c >= c1; }
    if r == r2 { return c <= c2; }
    true
}

fn font_dirs() -> Vec<PathBuf> {
    let home = home_dir().unwrap_or_default();
    if cfg!(windows) {
        let mut dirs = vec![PathBuf::from("C:\\Windows\\Fonts")];
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join("Microsoft\\Windows\\Fonts"));
        }
        dirs
    } else if cfg!(target_os = "macos") {
        vec!["/System/Library/Fonts".into(), "/Library/Fonts".into(), home.join("Library/Fonts")]
    } else {
        vec!["/usr/share/fonts".into(), "/usr/local/share/fonts".into(), home.join(".local/share/fonts"), home.join(".fonts")]
    }
}

fn font_key(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Todos los .ttf/.otf/.ttc de las carpetas de fuentes.
fn font_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = font_dirs();
    // recursivo: en Linux/Mac las fuentes viven en subcarpetas (/usr/share/fonts/truetype/...)
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() { stack.push(path); continue; }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if matches!(ext.as_str(), "ttf" | "otf" | "ttc") { files.push(path); }
        }
    }
    files
}

fn pick_font_file(files: &[PathBuf], family: &str) -> Option<PathBuf> {
    let query = font_key(family);
    if query.is_empty() { return None; }
    let mut best: Option<PathBuf> = None;
    for path in files {
        let stem = font_key(path.file_stem().and_then(|s| s.to_str()).unwrap_or(""));
        if !stem.is_empty() && (stem.contains(&query) || query.contains(&stem)) && (stem.contains("regular") || best.is_none()) {
            best = Some(path.clone());
        }
    }
    best
}

fn find_font_file(family: &str) -> Option<PathBuf> {
    pick_font_file(&font_files(), family)
}

/// La fuente pedida o, si no está, una monoespaciada del sistema (Windows / Mac / Linux).
fn find_font_bytes(family: &str) -> Vec<u8> {
    [family, "consola", "Menlo", "DejaVuSansMono", "LiberationMono-Regular"]
        .iter()
        .filter_map(|f| find_font_file(f))
        .find_map(|p| std::fs::read(p).ok())
        .expect("No se encontró ninguna fuente monoespaciada (instala DejaVu Sans Mono)")
}

struct FontRenderer {
    font: Font,
    font_size: f32,
    cell_w: usize,
    cell_h: usize,
    cache: HashMap<char, (fontdue::Metrics, Vec<u8>)>,
}

impl FontRenderer {
    fn new(family: &str, font_size: f32) -> Self {
        let bytes = find_font_bytes(family);
        let font = Font::from_bytes(bytes, FontSettings::default())
            .unwrap_or_else(|_| {
                let fallback = find_font_bytes("");
                Font::from_bytes(fallback, FontSettings::default()).unwrap()
            });
        let (metrics, _) = font.rasterize('M', font_size);
        Self {
            font,
            font_size,
            cell_w: (metrics.advance_width.ceil() as usize).max(6),
            cell_h: ((font_size * 1.35).ceil() as usize).max(10),
            cache: HashMap::new(),
        }
    }

    fn get_glyph(&mut self, ch: char) -> &(fontdue::Metrics, Vec<u8>) {
        if !self.cache.contains_key(&ch) {
            let res = self.font.rasterize(ch, self.font_size);
            self.cache.insert(ch, res);
        }
        self.cache.get(&ch).unwrap()
    }
}

fn hit_test_cell(tabs: &[Tab], active_tab: usize, w: usize, h: usize, cell_w: usize, cell_h: usize, mx: f64, my: f64) -> Option<(usize, usize, usize)> {
    let x = mx.max(0.0) as usize;
    let y = my.max(0.0) as usize;
    if y < TAB_BAR_HEIGHT || h <= TAB_BAR_HEIGHT { return None; }
    let mut rects = Vec::new();
    tabs[active_tab].root.collect_rects(Rect { x: 0, y: TAB_BAR_HEIGHT, w, h: h - TAB_BAR_HEIGHT }, &mut rects);
    for (pane_id, rect) in rects {
        if x >= rect.x && x < rect.x + rect.w && y >= rect.y && y < rect.y + rect.h {
            let col = x.saturating_sub(rect.x + 4) / cell_w;
            let row = y.saturating_sub(rect.y + 4) / cell_h;
            return Some((pane_id, row, col));
        }
    }
    None
}

fn copy_selection(selection: Option<Selection>, panes: &HashMap<usize, TerminalPane>, clipboard: &mut Option<Clipboard>) -> bool {
    if let (Some(sel), Some(cb)) = (selection, clipboard.as_mut()) {
        if sel.start != sel.end {
            if let Some(pane) = panes.get(&sel.pane_id) {
                let text = pane.grid.lock().unwrap().extract_selection(sel.start, sel.end);
                if !text.is_empty() {
                    // fuera del historial de Win+V y de la nube: lo copiado puede ser un token o datos de clientes
                    #[cfg(windows)]
                    let _ = { use arboard::SetExtWindows; cb.set().exclude_from_history().exclude_from_cloud().text(text) };
                    #[cfg(not(windows))]
                    let _ = cb.set_text(text);
                    return true;
                }
            }
        }
    }
    false
}

/// Como Windows Terminal: saltos de línea -> `\r`, y si el shell pidió bracketed paste (modo 2004,
/// PSReadLine/bash lo hacen) el texto va envuelto para que NO se ejecute al pegarlo.
/// Sin ese modo (p.ej. cmd.exe) se quita el salto final para que pegar una línea no dé Enter.
fn paste_payload(text: &str, bracketed: bool) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        // sin ESC: evita que el texto pegado cierre el bloque con su propio \x1b[201~
        format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
    } else {
        text.trim_end_matches('\r').to_string()
    }
}

fn paste_clipboard(pane: &mut TerminalPane, clipboard: &mut Option<Clipboard>) {
    if let Some(cb) = clipboard.as_mut() {
        if let Ok(text) = cb.get_text() {
            let bracketed = pane.grid.lock().unwrap().bracketed_paste;
            let data = paste_payload(&text, bracketed);
            if !data.is_empty() {
                pane.send_bytes(data.as_bytes());
            }
        }
    }
}

fn export_pane_log(pane: &TerminalPane, tab_title: &str) -> Option<String> {
    let content = pane.grid.lock().unwrap().dump_all_text();
    let dir = std::path::Path::new("logs_exportados");
    let _ = std::fs::create_dir_all(dir);
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let safe_title: String = tab_title
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let filename = dir.join(format!("{}_{}.log", safe_title, ts)).to_string_lossy().into_owned();
    if std::fs::write(&filename, content).is_ok() {
        open_path(&filename);
        Some(filename)
    } else {
        None
    }
}

fn session_state_path() -> PathBuf {
    if let Some(home) = home_dir() {
        let dir = home.join(".config").join("aurelio");
        let _ = std::fs::create_dir_all(&dir);
        return dir.join("session_state.txt");
    }
    PathBuf::from("aurelio_session.txt")
}

fn save_session_state(tabs: &[Tab], active_tab: usize, panes: &HashMap<usize, TerminalPane>) {
    let mut lines = Vec::new();
    lines.push(format!("ACTIVE_TAB={}", active_tab));
    for tab in tabs {
        let mut ids = Vec::new();
        tab.root.collect_ids(&mut ids);
        let cmds: Vec<String> = ids
            .iter()
            .map(|id| {
                panes
                    .get(id)
                    .and_then(|p| p.startup_cmd.clone())
                    .unwrap_or_default()
                    .replace('|', " ")
                    .replace(['\r', '\n'], " ")
            })
            .collect();
        let safe_title = tab.title.replace('|', " ").replace(['\r', '\n'], " ");
        lines.push(format!("TAB|{}|{}|{}", safe_title, tab.color_idx, cmds.join(";")));
    }
    let _ = std::fs::write(session_state_path(), lines.join("\n"));
}

fn load_session_state() -> Option<(usize, Vec<(String, usize, Vec<Option<String>>)>)> {
    let content = std::fs::read_to_string(session_state_path()).ok()?;
    let mut active_tab = 0;
    let mut restored = Vec::new();
    for line in content.lines() {
        if let Some(idx_str) = line.strip_prefix("ACTIVE_TAB=") {
            active_tab = idx_str.trim().parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("TAB|") {
            let parts: Vec<&str> = rest.splitn(3, '|').collect();
            if parts.len() == 3 {
                let title = parts[0].to_string();
                let color_idx = parts[1].parse().unwrap_or(0);
                let cmds: Vec<Option<String>> = parts[2]
                    .split(';')
                    .map(|c| {
                        let t = c.trim();
                        if t.is_empty() { None } else { Some(t.to_string()) }
                    })
                    .collect();
                restored.push((title, color_idx, if cmds.is_empty() { vec![None] } else { cmds }));
            }
        }
    }
    if restored.is_empty() { None } else { Some((active_tab, restored)) }
}

/// Devuelve (x, y, ancho, alto, alto_fila, filas_visibles).
fn menu_rect(w: usize, h: usize, cell_w: usize, cell_h: usize, count: usize) -> (usize, usize, usize, usize, usize, usize) {
    let row_h = cell_h + 8;
    let header_h = cell_h + 12;
    let footer_h = cell_h + 8;
    let box_w = (90 * cell_w).min(w.saturating_sub(32)).max(260);
    let box_h = (header_h + count * row_h + footer_h).min(h.saturating_sub(TAB_BAR_HEIGHT + 24));
    let visible = (box_h.saturating_sub(header_h + footer_h) / row_h).max(1);
    let bx = (w.saturating_sub(box_w)) / 2;
    let by = TAB_BAR_HEIGHT + 24;
    (bx, by, box_w, box_h, row_h, visible)
}

/// Primera fila visible para que la seleccionada quede dentro del menú.
fn menu_scroll(idx: usize, visible: usize) -> usize {
    (idx + 1).saturating_sub(visible)
}

struct MenuItem {
    label: String,
    detail: String,
    tab_title: String,
    cmd: String,
    color_idx: usize,
    /// false = no se restaura al reabrir Aurelio (una petición HTTP no debe re-ejecutarse sola)
    persist: bool,
}

struct Menu {
    title: String,
    items: Vec<MenuItem>,
    idx: usize,
    /// Some = selector de temas: config a restaurar si se cancela
    original: Option<Box<ThemeConfig>>,
    /// true = selector de fuentes (usa `original` para regresar a la fuente previa)
    fonts: bool,
}

/// Selector de temas (Ctrl+Shift+T): lista `themes/*.conf` y arranca en el tema actual.
fn theme_menu(cfg: &ThemeConfig, cfg_path: &Path) -> Result<Menu, String> {
    let dir = match &cfg.theme_include {
        Some((file, val)) => file.parent().unwrap_or(Path::new(".")).join(val).parent().map(Path::to_path_buf),
        None => cfg_path.parent().map(|p| p.join("themes")),
    }
    .ok_or("No se encontró la carpeta themes")?;
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| format!("{}: {}", dir.display(), e))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("conf")))
        .collect();
    if paths.is_empty() { return Err(format!("No hay temas en {}", dir.display())); }
    paths.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    let current = cfg.theme_include.as_ref().and_then(|(_, v)| Path::new(v).file_name().map(|n| n.to_os_string()));
    let idx = paths.iter().position(|p| p.file_name().map(|n| n.to_os_string()) == current).unwrap_or(0);
    let items = paths.iter().map(|p| MenuItem {
        label: p.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        detail: if Some(p.file_name().unwrap_or_default().to_os_string()) == current { "actual".into() } else { String::new() },
        tab_title: String::new(),
        cmd: p.to_string_lossy().into_owned(),
        color_idx: 0,
        persist: false,
    }).collect();
    Ok(Menu { title: " Tema (flechas: probar | Enter: aplicar | Esc: cancelar)".into(), items, idx, original: Some(Box::new(cfg.clone())), fonts: false })
}

/// Config original + colores del tema (los temas solo pueden traer colores).
fn preview_theme(base: &ThemeConfig, theme_path: &str) -> ThemeConfig {
    let mut c = base.clone();
    c.parse_file(Path::new(theme_path), 1, &mut (true, true, false));
    c
}

/// Cambia `include .../Viejo.conf` por `include .../Nuevo.conf` conservando el resto del archivo.
fn replace_theme_line(content: &str, old_val: &str, new_name: &str) -> Option<String> {
    let prefix = old_val.rfind(['/', '\\']).map_or("", |i| &old_val[..=i]);
    let mut found = false;
    let lines: Vec<String> = content.lines().map(|l| {
        let mut parts = l.trim().splitn(2, char::is_whitespace);
        if !found && parts.next() == Some("include") && parts.next().map(str::trim) == Some(old_val) {
            found = true;
            format!("include {prefix}{new_name}")
        } else {
            l.to_string()
        }
    }).collect();
    found.then(|| lines.join("\n") + "\n")
}

/// Guarda el tema elegido en el .conf que tiene el `include` del tema (o lo agrega a la config principal).
fn save_theme(cfg: &mut ThemeConfig, cfg_path: &Path, theme_path: &str) -> Result<(), String> {
    let name = Path::new(theme_path).file_name().ok_or("tema inválido")?.to_string_lossy().into_owned();
    let (file, new_val) = match &cfg.theme_include {
        Some((file, val)) => {
            let content = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
            let updated = replace_theme_line(&content, val, &name).ok_or("no se encontró la línea include del tema")?;
            std::fs::write(file, updated).map_err(|e| e.to_string())?;
            let prefix = val.rfind(['/', '\\']).map_or("", |i| &val[..=i]);
            (file.clone(), format!("{prefix}{name}"))
        }
        None => {
            let mut content = std::fs::read_to_string(cfg_path).unwrap_or_default();
            if !content.is_empty() && !content.ends_with('\n') { content.push('\n'); }
            content += &format!("include {theme_path}\n");
            std::fs::write(cfg_path, content).map_err(|e| e.to_string())?;
            (cfg_path.to_path_buf(), theme_path.to_string())
        }
    };
    cfg.theme_include = Some((file, new_val));
    Ok(())
}

/// Cierra el selector: `Some(i)` aplica y guarda ese tema, `None` regresa al que estaba.
fn close_theme_menu(m: &Menu, chosen: Option<usize>, cfg: &mut ThemeConfig, cfg_path: &Path, panes: &HashMap<usize, TerminalPane>) -> String {
    let orig = m.original.as_deref().expect("menú de temas");
    let msg = match chosen {
        Some(i) => {
            *cfg = preview_theme(orig, &m.items[i].cmd);
            match save_theme(cfg, cfg_path, &m.items[i].cmd) {
                Ok(()) => format!("Tema: {}", m.items[i].label),
                Err(e) => format!("Tema aplicado, pero no se pudo guardar: {e}"),
            }
        }
        None => {
            *cfg = orig.clone();
            "Tema sin cambios".into()
        }
    };
    for p in panes.values() { p.grid.lock().unwrap().apply_theme(cfg); }
    msg
}

/// (archivo del release de Nerd Fonts, familia). Se usa la variante "Mono": los íconos ocupan una celda.
// shortcut: lista fija de las más usadas; si hace falta el catálogo completo, leerlo de la API de GitHub.
const NERD_FONTS: &[(&str, &str)] = &[
    ("0xProto", "0xProto Nerd Font Mono"),
    ("AnonymousPro", "AnonymicePro Nerd Font Mono"),
    ("CascadiaCode", "CaskaydiaCove Nerd Font Mono"),
    ("CommitMono", "CommitMono Nerd Font Mono"),
    ("DejaVuSansMono", "DejaVuSansM Nerd Font Mono"),
    ("FiraCode", "FiraCode Nerd Font Mono"),
    ("FiraMono", "FiraMono Nerd Font Mono"),
    ("GeistMono", "GeistMono Nerd Font Mono"),
    ("Go-Mono", "GoMono Nerd Font Mono"),
    ("Hack", "Hack Nerd Font Mono"),
    ("Hasklig", "Hasklug Nerd Font Mono"),
    ("IBMPlexMono", "BlexMono Nerd Font Mono"),
    ("Inconsolata", "Inconsolata Nerd Font Mono"),
    ("Iosevka", "Iosevka Nerd Font Mono"),
    ("JetBrainsMono", "JetBrainsMono Nerd Font Mono"),
    ("Lilex", "Lilex Nerd Font Mono"),
    ("Meslo", "MesloLGS Nerd Font Mono"),
    ("Mononoki", "Mononoki Nerd Font Mono"),
    ("RobotoMono", "RobotoMono Nerd Font Mono"),
    ("SourceCodePro", "SauceCodePro Nerd Font Mono"),
    ("SpaceMono", "SpaceMono Nerd Font Mono"),
    ("Terminus", "Terminess Nerd Font Mono"),
    ("UbuntuMono", "UbuntuMono Nerd Font Mono"),
    ("VictorMono", "VictorMono Nerd Font Mono"),
    ("ZedMono", "ZedMono Nerd Font Mono"),
];

/// Selector de fuentes: las Nerd Fonts de la lista (instaladas o por descargar) y la fuente actual.
fn font_menu(cfg: &ThemeConfig) -> Menu {
    let files = font_files();
    let item = |family: &str, asset: &str| MenuItem {
        label: family.to_string(),
        detail: if family.eq_ignore_ascii_case(&cfg.font_family) { "actual".into() }
            else if pick_font_file(&files, family).is_some() { "instalada".into() }
            else { "se descarga".into() },
        tab_title: String::new(),
        cmd: asset.to_string(),
        color_idx: 0,
        persist: false,
    };
    let mut items: Vec<MenuItem> = NERD_FONTS.iter().map(|(asset, family)| item(family, asset)).collect();
    if !items.iter().any(|i| i.detail == "actual") { items.insert(0, item(&cfg.font_family, "")); }
    let idx = items.iter().position(|i| i.detail == "actual").unwrap_or(0);
    Menu {
        title: " Fuente (flechas: probar | Enter: aplicar o descargar | Esc: cancelar)".into(),
        items, idx, original: Some(Box::new(cfg.clone())), fonts: true,
    }
}

/// Vista previa: la fuente resaltada si está instalada; si no, la original.
fn preview_font(m: &Menu, renderer: &mut FontRenderer) {
    let orig = m.original.as_deref().expect("menú de fuentes");
    let family = &m.items[m.idx].label;
    let shown = if find_font_file(family).is_some() { family } else { &orig.font_family };
    *renderer = FontRenderer::new(shown, orig.font_size);
}

/// Cambia (o agrega al final) la línea `font_family` conservando el resto del archivo.
fn set_font_line(content: &str, family: &str) -> String {
    let mut found = false;
    let mut lines: Vec<String> = content.lines().map(|l| {
        if !found && l.split_whitespace().next() == Some("font_family") {
            found = true;
            format!("font_family {family}")
        } else {
            l.to_string()
        }
    }).collect();
    if !found { lines.push(format!("font_family {family}")); }
    lines.join("\n") + "\n"
}

/// Usa la fuente y la guarda en la config principal.
fn apply_font(family: &str, cfg: &mut ThemeConfig, cfg_path: &Path, renderer: &mut FontRenderer) -> String {
    cfg.font_family = family.to_string();
    *renderer = FontRenderer::new(family, cfg.font_size);
    let content = std::fs::read_to_string(cfg_path).unwrap_or_default();
    match std::fs::write(cfg_path, set_font_line(&content, family)) {
        Ok(()) => format!("Fuente: {family}"),
        Err(e) => format!("Fuente aplicada, pero no se pudo guardar: {e}"),
    }
}

/// Cierra el selector y da el aviso: `Some(i)` aplica y guarda (o descarga en segundo plano), `None` regresa a la original.
fn close_font_menu(
    m: &Menu, chosen: Option<usize>, cfg: &mut ThemeConfig, cfg_path: &Path, renderer: &mut FontRenderer,
    font_tx: &std::sync::mpsc::Sender<Result<String, String>>, proxy: &EventLoopProxy<()>,
) -> (String, Instant) {
    let banner = |msg: String| (msg, Instant::now() + Duration::from_secs(3));
    let orig = m.original.as_deref().expect("menú de fuentes");
    let Some(i) = chosen else {
        *renderer = FontRenderer::new(&orig.font_family, orig.font_size);
        return banner("Fuente sin cambios".into());
    };
    let (family, asset) = (m.items[i].label.clone(), m.items[i].cmd.clone());
    if find_font_file(&family).is_some() {
        return banner(apply_font(&family, cfg, cfg_path, renderer));
    }
    *renderer = FontRenderer::new(&orig.font_family, orig.font_size);
    if asset.is_empty() { return banner(format!("No se encontró la fuente {family}")); }
    let (tx, proxy) = (font_tx.clone(), proxy.clone());
    // se queda visible hasta que termine: el aviso de "listo" o del error lo reemplaza
    let msg = (format!("Descargando {family}…"), Instant::now() + Duration::from_secs(600));
    thread::spawn(move || {
        let res = install_nerd_font(&asset).and_then(|()| match find_font_file(&family) {
            Some(_) => Ok(family.clone()),
            None => Err(format!("se instaló {asset} pero no aparece {family}")),
        });
        let _ = tx.send(res);
        let _ = proxy.send_event(());
    });
    msg
}

/// Carpeta de fuentes del usuario (no pide permisos de administrador).
fn user_font_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Microsoft\\Windows\\Fonts"))
    } else if cfg!(target_os = "macos") {
        home_dir().map(|h| h.join("Library/Fonts"))
    } else {
        home_dir().map(|h| h.join(".local/share/fonts"))
    }
}

/// Corre un programa de consola sin abrir ventana (Aurelio no tiene consola en Windows).
fn run_quiet(cmd: &mut std::process::Command) -> Result<(), String> {
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); } // CREATE_NO_WINDOW
    let name = cmd.get_program().to_string_lossy().into_owned();
    match cmd.output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!("{name}: {}", String::from_utf8_lossy(&o.stderr).trim())),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

/// Descarga la Nerd Font del último release con curl + tar (vienen en Windows 10+, macOS y Linux)
/// y copia sus .ttf/.otf a la carpeta de fuentes del usuario.
fn install_nerd_font(asset: &str) -> Result<(), String> {
    use std::process::Command;
    let dest = user_font_dir().ok_or("no se encontró la carpeta de fuentes del usuario")?;
    // el tar de Windows abre .zip; en Linux el tar de GNU no, por eso allá .tar.xz
    let ext = if cfg!(windows) { "zip" } else { "tar.xz" };
    let tmp = std::env::temp_dir().join(format!("aurelio-font-{asset}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let archive = tmp.join(format!("{asset}.{ext}"));
    let url = format!("https://github.com/ryanoasis/nerd-fonts/releases/latest/download/{asset}.{ext}");
    let res = (|| {
        run_quiet(Command::new("curl").args(["-fsSL", "--proto", "=https"]).arg("-o").arg(&archive).arg(&url))?;
        run_quiet(Command::new("tar").arg("-xf").arg(&archive).arg("-C").arg(&tmp))?;
        std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
        let mut copied = 0;
        for entry in std::fs::read_dir(&tmp).map_err(|e| e.to_string())?.flatten() {
            let path = entry.path();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if !matches!(ext.as_str(), "ttf" | "otf") { continue; }
            let to = dest.join(entry.file_name());
            std::fs::copy(&path, &to).map_err(|e| format!("{}: {e}", to.display()))?;
            // Windows solo carga fuentes por usuario si están registradas; las demás apps también las ven así
            #[cfg(windows)]
            run_quiet(Command::new("reg").args(["add", r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Fonts", "/v"])
                .arg(format!("{} (TrueType)", path.file_stem().unwrap_or_default().to_string_lossy()))
                .args(["/t", "REG_SZ", "/d"]).arg(&to).arg("/f"))?;
            copied += 1;
        }
        if copied == 0 { return Err(format!("{asset}.{ext} no trae fuentes")); }
        #[cfg(all(unix, not(target_os = "macos")))]
        let _ = run_quiet(Command::new("fc-cache").arg("-f").arg(&dest)); // para las demás apps; Aurelio no lo necesita
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    res
}


fn db_menu_items(cfg: &ThemeConfig) -> Vec<MenuItem> {
    cfg.db_connections.iter().map(|(name, url)| MenuItem {
        label: name.clone(),
        detail: url.split('@').nth(1).unwrap_or(url).to_string(),
        tab_title: format!("DB: {}", name),
        cmd: db_command(url, &cfg.shell),
        color_idx: 3,
        persist: true,
    }).collect()
}

fn ssh_menu_items(cfg: &ThemeConfig) -> Vec<MenuItem> {
    cfg.ssh_connections.iter().map(|(name, args)| MenuItem {
        label: name.clone(),
        detail: args.split_whitespace().find(|a| a.contains('@')).unwrap_or(args).to_string(),
        tab_title: format!("SSH: {}", name),
        cmd: format!("ssh {}", args),
        color_idx: 3,
        persist: true,
    }).collect()
}

fn api_menu_items(cfg: &ThemeConfig) -> Result<Vec<MenuItem>, String> {
    let q = |s: &str| shell_quote(s, &cfg.shell);
    let mut items = Vec::new();
    for coll in &cfg.api_collections {
        let mut base = format!("newman run {}", q(&coll.to_string_lossy()));
        if let Some(env) = &cfg.api_environment {
            base += &format!(" -e {}", q(&env.to_string_lossy()));
        }
        // ${N} lo expande el shell desde el entorno del panel: el valor no queda en la línea ni en el historial
        for n in postman::secret_names(cfg.api_environment.as_deref())? {
            if lookup_secret(cfg, &n).is_some() { base += &format!(" --env-var \"{n}=${{{n}}}\""); }
        }
        for e in postman::load(coll)? {
            // shortcut: --folder busca por nombre; si dos items se llaman igual corre ambos. Usar ids si molesta.
            let cmd = match &e.folder {
                Some(f) => format!("{base} --folder {}", q(f)),
                None => base.clone(),
            };
            items.push(MenuItem {
                tab_title: format!("API: {}", e.label.rsplit(" / ").next().unwrap_or(&e.label)),
                label: e.label,
                detail: e.detail,
                cmd,
                color_idx: 0,
                persist: false,
            });
        }
    }
    Ok(items)
}

fn open_menu_item(
    item: &MenuItem,
    cfg: &ThemeConfig,
    proxy: &EventLoopProxy<()>,
    panes: &mut HashMap<usize, TerminalPane>,
    tabs: &mut Vec<Tab>,
    active_tab: &mut usize,
    next_pane_id: &mut usize,
) {
    let mut pane = TerminalPane::new(110, 30, cfg, proxy.clone(), Some(item.cmd.clone()));
    if !item.persist { pane.startup_cmd = None; } // el hilo de arranque ya copió el comando
    panes.insert(*next_pane_id, pane);
    tabs.push(Tab {
        title: item.tab_title.clone(),
        color_idx: item.color_idx,
        root: LayoutNode::Leaf(*next_pane_id),
        active_pane: *next_pane_id,
    });
    *active_tab = tabs.len() - 1;
    *next_pane_id += 1;
    save_session_state(tabs, *active_tab, panes);
}

fn send_sgr_mouse(pane: &mut TerminalPane, btn_code: u8, col: usize, row: usize, pressed: bool) {
    let suffix = if pressed { 'M' } else { 'm' };
    let seq = format!("\x1b[<{};{};{}{}", btn_code, col + 1, row + 1, suffix);
    pane.send_bytes(seq.as_bytes());
}

fn main() {
    let (mut cfg, cfg_path) = ThemeConfig::load();
    let event_loop = EventLoopBuilder::<()>::with_user_event().build().unwrap();
    let proxy = event_loop.create_proxy();

    let window = Rc::new(
        WindowBuilder::new()
            .with_title("Aurelio").with_transparent(true)
            .with_inner_size(LogicalSize::new(1150.0, 720.0))
            .build(&event_loop)
            .unwrap(),
    );
    window.focus_window();
    window.set_ime_allowed(true);

    let context = Context::new(window.clone()).unwrap();
    let mut surface = Surface::new(&context, window.clone()).unwrap();
    let init_size = window.inner_size();
    if init_size.width > 0 && init_size.height > 0 {
        surface.resize(NonZeroU32::new(init_size.width).unwrap(), NonZeroU32::new(init_size.height).unwrap()).unwrap();
    }
    let mut renderer = FontRenderer::new(&cfg.font_family, cfg.font_size);
    let mut clipboard = Clipboard::new().ok();

    let mut next_pane_id = 1;
    let mut panes: HashMap<usize, TerminalPane> = HashMap::new();
    let mut tabs: Vec<Tab> = Vec::new();
    let mut active_tab = 0;

    if let Some((saved_active, saved_tabs)) = load_session_state() {
        for (title, color_idx, cmds) in saved_tabs {
            let mut pane_ids = Vec::new();
            for cmd in cmds {
                panes.insert(next_pane_id, TerminalPane::new(110, 30, &cfg, proxy.clone(), cmd));
                pane_ids.push(next_pane_id);
                next_pane_id += 1;
            }
            let first_pane = pane_ids[0];
            let root = LayoutNode::build_balanced(&pane_ids, true);
            tabs.push(Tab { title, color_idx, root, active_pane: first_pane });
        }
        active_tab = saved_active.min(tabs.len().saturating_sub(1));
    }

    if tabs.is_empty() {
        panes.insert(next_pane_id, TerminalPane::new(110, 30, &cfg, proxy.clone(), None));
        tabs.push(Tab {
            title: "Server 1".into(),
            color_idx: 0,
            root: LayoutNode::Leaf(next_pane_id),
            active_pane: next_pane_id,
        });
        next_pane_id += 1;
    }
    let mut last_session_save = Instant::now();
    let mut modifiers = ModifiersState::empty();

    let mut mouse_pos = (0.0, 0.0);
    let mut dragging = false;
    let mut selection: Option<Selection> = None;

    let mut renaming_tab = false;
    let mut rename_buffer = String::new();
    let mut search_active = false;
    let mut search_query = String::new();
    let mut search_matches: Vec<(usize, usize, usize)> = Vec::new();
    let mut search_idx: usize = 0;
    let mut menu: Option<Menu> = None;
    let mut status_banner: Option<(String, Instant)> = None;
    let (font_tx, font_rx) = std::sync::mpsc::channel::<Result<String, String>>();
    let mut last_tab_click: Option<(usize, Instant)> = None;

    let _ = event_loop.run(move |event, elwt| {
        elwt.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(30)));

        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => { save_session_state(&tabs, active_tab, &panes); elwt.exit(); }
            Event::WindowEvent { event: WindowEvent::Resized(new_size), .. } => {
                if new_size.width > 0 && new_size.height > 0 {
                    surface.resize(NonZeroU32::new(new_size.width).unwrap(), NonZeroU32::new(new_size.height).unwrap()).unwrap();
                }
            }
            Event::WindowEvent { event: WindowEvent::ModifiersChanged(m), .. } => { modifiers = m.state(); }
            // winit emite un DroppedFile por cada archivo soltado; como Windows Terminal, comillas si hay espacios
            Event::WindowEvent { event: WindowEvent::DroppedFile(path), .. } => {
                let p = path.to_string_lossy();
                let text = if p.contains(' ') { format!("\"{}\" ", p) } else { format!("{} ", p) };
                if let Some(pane) = panes.get_mut(&tabs[active_tab].active_pane) {
                    pane.send_bytes(text.as_bytes());
                    window.request_redraw();
                }
            }
            Event::WindowEvent { event: WindowEvent::CursorMoved { position, .. }, .. } => {
                mouse_pos = (position.x, position.y);
                if dragging {
                    let size = window.inner_size();
                    if let Some((pane_id, row, col)) = hit_test_cell(&tabs, active_tab, size.width as usize, size.height as usize, renderer.cell_w, renderer.cell_h, mouse_pos.0, mouse_pos.1) {
                        if let Some(sel) = &mut selection {
                            if sel.pane_id == pane_id {
                                sel.end = (row, col);
                                window.request_redraw();
                            }
                        }
                    }
                }
            }
            Event::WindowEvent { event: WindowEvent::MouseWheel { delta, .. }, .. } => {
                let size = window.inner_size();
                let target_pane = hit_test_cell(
                    &tabs,
                    active_tab,
                    size.width as usize,
                    size.height as usize,
                    renderer.cell_w,
                    renderer.cell_h,
                    mouse_pos.0,
                    mouse_pos.1,
                )
                .map(|(id, _, _)| id)
                .unwrap_or(tabs[active_tab].active_pane);

                let lines: isize = match delta {
                    MouseScrollDelta::LineDelta(_, y) => (y * cfg.wheel_scroll_multiplier).round() as isize,
                    MouseScrollDelta::PixelDelta(pos) => (pos.y / renderer.cell_h as f64).round() as isize,
                };

                if lines != 0 {
                    if let Some(pane) = panes.get_mut(&target_pane) {
                        let mouse_active = pane.grid.lock().unwrap().mouse_mode;
                        if mouse_active && !modifiers.shift_key() {
                            let (btn, steps) = if lines > 0 { (64u8, lines.min(5) as usize) } else { (65u8, (-lines).min(5) as usize) };
                            let (_, row, col) = hit_test_cell(&tabs, active_tab, size.width as usize, size.height as usize, renderer.cell_w, renderer.cell_h, mouse_pos.0, mouse_pos.1)
                                .unwrap_or((target_pane, 0, 0));
                            for _ in 0..steps {
                                send_sgr_mouse(pane, btn, col, row, true);
                            }
                        } else {
                            pane.grid.lock().unwrap().scroll_view(lines);
                            selection = None;
                        }
                        window.request_redraw();
                    }
                }
            }
            Event::WindowEvent { event: WindowEvent::MouseInput { state, button, .. }, .. } => {
                let size = window.inner_size();
                let w = size.width as usize;
                let h = size.height as usize;

                if button == MouseButton::Left {
                    if state == ElementState::Pressed {
                        if let Some(m) = menu.as_ref() {
                            let count = m.items.len();
                            let (bx, by, bw, bh, row_h, visible) = menu_rect(w, h, renderer.cell_w, renderer.cell_h, count);
                            let header_h = renderer.cell_h + 12;
                            let mx = mouse_pos.0 as usize;
                            let my = mouse_pos.1 as usize;
                            if mx >= bx && mx < bx + bw && my >= by + header_h && my < by + bh {
                                let clicked = menu_scroll(m.idx, visible) + (my - (by + header_h)) / row_h;
                                if clicked < count {
                                    if m.fonts {
                                        status_banner = Some(close_font_menu(m, Some(clicked), &mut cfg, &cfg_path, &mut renderer, &font_tx, &proxy));
                                    } else if m.original.is_some() {
                                        let msg = close_theme_menu(m, Some(clicked), &mut cfg, &cfg_path, &panes);
                                        status_banner = Some((msg, Instant::now() + Duration::from_secs(3)));
                                    } else {
                                        open_menu_item(&m.items[clicked], &cfg, &proxy, &mut panes, &mut tabs, &mut active_tab, &mut next_pane_id);
                                    }
                                    menu = None;
                                }
                                window.request_redraw();
                                return;
                            } else {
                                if m.fonts {
                                    status_banner = Some(close_font_menu(m, None, &mut cfg, &cfg_path, &mut renderer, &font_tx, &proxy));
                                } else if m.original.is_some() {
                                    let msg = close_theme_menu(m, None, &mut cfg, &cfg_path, &panes);
                                    status_banner = Some((msg, Instant::now() + Duration::from_secs(3)));
                                }
                                menu = None;
                                window.request_redraw();
                                return;
                            }
                        }
                        if (mouse_pos.1 as usize) < TAB_BAR_HEIGHT {
                            let idx = (mouse_pos.0 as usize).saturating_sub(6) / 154;
                            if idx < tabs.len() {
                                let now = Instant::now();
                                let is_double = last_tab_click
                                    .map(|(prev_idx, t)| prev_idx == idx && now.duration_since(t) < Duration::from_millis(400))
                                    .unwrap_or(false);
                                last_tab_click = Some((idx, now));
                                active_tab = idx;
                                selection = None;
                                if is_double {
                                    renaming_tab = true;
                                    rename_buffer = tabs[active_tab].title.clone();
                                    search_active = false;
                                }
                                window.request_redraw();
                            }
                        } else if let Some((pane_id, row, col)) = hit_test_cell(&tabs, active_tab, w, h, renderer.cell_w, renderer.cell_h, mouse_pos.0, mouse_pos.1) {
                            tabs[active_tab].active_pane = pane_id;
                            // Arrastrar siempre selecciona (aunque la app pida el mouse); un clic sin mover se le pasa a la app al soltar
                            dragging = true;
                            selection = Some(Selection { pane_id, start: (row, col), end: (row, col) });
                            window.request_redraw();
                        }
                    } else if dragging {
                        dragging = false;
                        let active_id = tabs[active_tab].active_pane;
                        let mouse_active = panes.get(&active_id).map(|p| p.grid.lock().unwrap().mouse_mode).unwrap_or(false);
                        match selection {
                            Some(sel) if sel.start == sel.end && mouse_active => {
                                if let Some(pane) = panes.get_mut(&sel.pane_id) {
                                    send_sgr_mouse(pane, 0, sel.start.1, sel.start.0, true);
                                    send_sgr_mouse(pane, 0, sel.start.1, sel.start.0, false);
                                }
                                selection = None;
                            }
                            _ => { if cfg.copy_on_select { copy_selection(selection, &panes, &mut clipboard); } }
                        }
                        window.request_redraw();
                    }
                } else if button == MouseButton::Right {
                    let active_id = tabs[active_tab].active_pane;
                    let mouse_active = panes.get(&active_id).map(|p| p.grid.lock().unwrap().mouse_mode).unwrap_or(false);
                    if mouse_active && !modifiers.shift_key() {
                        if let Some((_, row, col)) = hit_test_cell(&tabs, active_tab, w, h, renderer.cell_w, renderer.cell_h, mouse_pos.0, mouse_pos.1) {
                            if let Some(pane) = panes.get_mut(&active_id) {
                                send_sgr_mouse(pane, 2, col, row, state == ElementState::Pressed);
                            }
                            window.request_redraw();
                        }
                    } else if state == ElementState::Pressed {
                        if copy_selection(selection, &panes, &mut clipboard) {
                            selection = None;
                            window.request_redraw();
                        } else if let Some(pane) = panes.get_mut(&active_id) {
                            paste_clipboard(pane, &mut clipboard);
                            window.request_redraw();
                        }
                    }
                }
            }
            Event::WindowEvent {
                event: WindowEvent::KeyboardInput { event: KeyEvent { logical_key, state: ElementState::Pressed, text, repeat, .. }, .. },
                ..
            } => {
                // Shift/Ctrl/Alt solos no escriben nada: no deben borrar la selección (Shift+arrastrar, Ctrl+Shift+C)
                if matches!(logical_key, Key::Named(NamedKey::Shift | NamedKey::Control | NamedKey::Alt | NamedKey::Super)) {
                    return;
                }
                if let Some(m) = menu.as_mut() {
                    let count = m.items.len();
                    let mut chosen = None;
                    let mut menu_close = false;
                    match &logical_key {
                        Key::Named(NamedKey::Escape) => menu_close = true,
                        Key::Named(NamedKey::ArrowRight) | Key::Named(NamedKey::ArrowDown) => m.idx = (m.idx + 1) % count,
                        Key::Named(NamedKey::ArrowLeft) | Key::Named(NamedKey::ArrowUp) => m.idx = (m.idx + count - 1) % count,
                        Key::Character(c) if c.eq_ignore_ascii_case("l") || c.eq_ignore_ascii_case("j") => m.idx = (m.idx + 1) % count,
                        Key::Character(c) if c.eq_ignore_ascii_case("h") || c.eq_ignore_ascii_case("k") => m.idx = (m.idx + count - 1) % count,
                        Key::Character(c) => {
                            if let Ok(num) = c.parse::<usize>() {
                                if num >= 1 && num <= count { chosen = Some(num - 1); }
                            }
                        }
                        Key::Named(NamedKey::Enter) => chosen = Some(m.idx),
                        _ => {}
                    }
                    if m.fonts {
                        if chosen.is_some() || menu_close {
                            status_banner = Some(close_font_menu(m, chosen, &mut cfg, &cfg_path, &mut renderer, &font_tx, &proxy));
                            menu_close = true;
                        } else {
                            // vista previa: la fuente resaltada se ve en vivo, sin guardarse
                            preview_font(m, &mut renderer);
                        }
                    } else if m.original.is_some() {
                        if chosen.is_some() || menu_close {
                            let msg = close_theme_menu(m, chosen, &mut cfg, &cfg_path, &panes);
                            status_banner = Some((msg, Instant::now() + Duration::from_secs(3)));
                            menu_close = true;
                        } else {
                            // vista previa: el tema resaltado se ve en vivo, sin guardarse
                            cfg = preview_theme(m.original.as_deref().unwrap(), &m.items[m.idx].cmd);
                            for p in panes.values() { p.grid.lock().unwrap().apply_theme(&cfg); }
                        }
                    } else if let Some(i) = chosen {
                        open_menu_item(&m.items[i], &cfg, &proxy, &mut panes, &mut tabs, &mut active_tab, &mut next_pane_id);
                        menu_close = true;
                    }
                    if menu_close { menu = None; }
                    window.request_redraw();
                    return;
                }

                if renaming_tab {
                    match &logical_key {
                        Key::Named(NamedKey::Enter) => {
                            if !rename_buffer.trim().is_empty() {
                                tabs[active_tab].title = rename_buffer.trim().to_string();
                            }
                            renaming_tab = false;
                        }
                        Key::Named(NamedKey::Escape) => { renaming_tab = false; }
                        Key::Named(NamedKey::Backspace) => { rename_buffer.pop(); }
                        Key::Named(NamedKey::Space) => {
                            if rename_buffer.chars().count() < 16 { rename_buffer.push(' '); }
                        }
                        Key::Character(c) => {
                            if rename_buffer.chars().count() < 16 {
                                if let Some(t) = &text { rename_buffer.push_str(t); } else { rename_buffer.push_str(c); }
                            }
                        }
                        _ => {}
                    }
                    window.request_redraw();
                    return;
                }

                if search_active {
                    let active_id = tabs[active_tab].active_pane;
                    match &logical_key {
                        Key::Named(NamedKey::Escape) => {
                            search_active = false;
                            search_matches.clear();
                        }
                        Key::Named(NamedKey::Enter) => {
                            if !search_matches.is_empty() {
                                if modifiers.shift_key() {
                                    search_idx = if search_idx == 0 { search_matches.len() - 1 } else { search_idx - 1 };
                                } else {
                                    search_idx = (search_idx + 1) % search_matches.len();
                                }
                                if let Some(pane) = panes.get(&active_id) {
                                    pane.grid.lock().unwrap().jump_to_abs_row(search_matches[search_idx].0);
                                }
                            }
                        }
                        Key::Named(NamedKey::Backspace) => {
                            search_query.pop();
                            if let Some(pane) = panes.get(&active_id) {
                                let mut g = pane.grid.lock().unwrap();
                                search_matches = g.find_matches(&search_query);
                                search_idx = search_matches.len().saturating_sub(1);
                                if let Some(&(r, _, _)) = search_matches.get(search_idx) { g.jump_to_abs_row(r); }
                            }
                        }
                        Key::Named(NamedKey::Space) => {
                            search_query.push(' ');
                            if let Some(pane) = panes.get(&active_id) {
                                let mut g = pane.grid.lock().unwrap();
                                search_matches = g.find_matches(&search_query);
                                search_idx = search_matches.len().saturating_sub(1);
                                if let Some(&(r, _, _)) = search_matches.get(search_idx) { g.jump_to_abs_row(r); }
                            }
                        }
                        Key::Character(c) => {
                            if modifiers.control_key() && c.eq_ignore_ascii_case("f") {
                                search_active = false;
                                search_matches.clear();
                            } else if !modifiers.control_key() && !modifiers.alt_key() {
                                if let Some(t) = &text { search_query.push_str(t); } else { search_query.push_str(c); }
                                if let Some(pane) = panes.get(&active_id) {
                                    let mut g = pane.grid.lock().unwrap();
                                    search_matches = g.find_matches(&search_query);
                                    search_idx = search_matches.len().saturating_sub(1);
                                    if let Some(&(r, _, _)) = search_matches.get(search_idx) { g.jump_to_abs_row(r); }
                                }
                            }
                        }
                        _ => {}
                    }
                    window.request_redraw();
                    return;
                }

                // Evaluar mapeos personalizados de aurelio.conf (ej. map ctrl+shift+0 next_window)
                let key_name = match &logical_key {
                    Key::Character(c) => Some(c.to_lowercase()),
                    Key::Named(NamedKey::Enter) => Some("enter".into()),
                    Key::Named(NamedKey::Tab) => Some("tab".into()),
                    Key::Named(NamedKey::F2) => Some("f2".into()),
                    Key::Named(NamedKey::F5) => Some("f5".into()),
                    Key::Named(NamedKey::F6) => Some("f6".into()),
                    Key::Named(NamedKey::F7) => Some("f7".into()),
                    Key::Named(NamedKey::F8) => Some("f8".into()),
                    Key::Named(NamedKey::F9) => Some("f9".into()),
                    Key::Named(NamedKey::F10) => Some("f10".into()),
                    Key::Named(NamedKey::F11) => Some("f11".into()),
                    Key::Named(NamedKey::F12) => Some("f12".into()),
                    Key::Named(NamedKey::ArrowRight) => Some("right".into()),
                    Key::Named(NamedKey::ArrowLeft) => Some("left".into()),
                    Key::Named(NamedKey::ArrowUp) => Some("up".into()),
                    Key::Named(NamedKey::ArrowDown) => Some("down".into()),
                    _ => None,
                };
                if let Some(kn) = key_name {
                    let bind = KeyBinding {
                        ctrl: modifiers.control_key(),
                        shift: modifiers.shift_key(),
                        alt: modifiers.alt_key(),
                        key: kn,
                    };
                    if let Some(action) = cfg.keymaps.get(&bind).cloned() {
                        match action.as_str() {
                            "next_window" => {
                                let tab = &mut tabs[active_tab];
                                let mut rects = Vec::new();
                                tab.root.collect_rects(Rect { x: 0, y: 0, w: 100, h: 100 }, &mut rects);
                                if let Some(pos) = rects.iter().position(|(id, _)| *id == tab.active_pane) {
                                    tab.active_pane = rects[(pos + 1) % rects.len()].0;
                                }
                                window.request_redraw();
                                return;
                            }
                            "previous_window" => {
                                let tab = &mut tabs[active_tab];
                                let mut rects = Vec::new();
                                tab.root.collect_rects(Rect { x: 0, y: 0, w: 100, h: 100 }, &mut rects);
                                if let Some(pos) = rects.iter().position(|(id, _)| *id == tab.active_pane) {
                                    let prev = if pos == 0 { rects.len() - 1 } else { pos - 1 };
                                    tab.active_pane = rects[prev].0;
                                }
                                window.request_redraw();
                                return;
                            }
                            "next_tab" => {
                                active_tab = (active_tab + 1) % tabs.len();
                                selection = None;
                                window.request_redraw();
                                return;
                            }
                            "previous_tab" => {
                                active_tab = if active_tab == 0 { tabs.len() - 1 } else { active_tab - 1 };
                                selection = None;
                                window.request_redraw();
                                return;
                            }
                            "edit_config_file" => {
                                open_path(&cfg_path.to_string_lossy());
                                return;
                            }
                            "reload_config" => {
                                let (new_cfg, _) = ThemeConfig::load();
                                cfg = new_cfg;
                                renderer = FontRenderer::new(&cfg.font_family, cfg.font_size);
                                for pane in panes.values() {
                                    pane.grid.lock().unwrap().apply_theme(&cfg);
                                }
                                status_banner = Some(("Tema y config recargados".into(), Instant::now() + Duration::from_secs(3)));
                                window.request_redraw();
                                return;
                            }
                            act if act.starts_with("open_db ") || act.starts_with("open_ssh ") => {
                                let (kind, target_name) = act.split_once(' ').unwrap();
                                let items = if kind == "open_db" { db_menu_items(&cfg) } else { ssh_menu_items(&cfg) };
                                if let Some(item) = items.iter().find(|i| i.label.eq_ignore_ascii_case(target_name.trim())) {
                                    open_menu_item(item, &cfg, &proxy, &mut panes, &mut tabs, &mut active_tab, &mut next_pane_id);
                                    window.request_redraw();
                                    return;
                                }
                            }
                            _ => {}
                        }
                    }
                }

                // Shift + PageUp / PageDown para historial
                if modifiers.shift_key() && !modifiers.alt_key() && !modifiers.control_key() {
                    match &logical_key {
                        Key::Named(NamedKey::PageUp) => {
                            let active_id = tabs[active_tab].active_pane;
                            if let Some(pane) = panes.get(&active_id) {
                                let mut g = pane.grid.lock().unwrap();
                                let step = (g.rows / 2).max(1) as isize;
                                g.scroll_view(step);
                                selection = None;
                                window.request_redraw();
                            }
                            return;
                        }
                        Key::Named(NamedKey::PageDown) => {
                            let active_id = tabs[active_tab].active_pane;
                            if let Some(pane) = panes.get(&active_id) {
                                let mut g = pane.grid.lock().unwrap();
                                let step = (g.rows / 2).max(1) as isize;
                                g.scroll_view(-step);
                                selection = None;
                                window.request_redraw();
                            }
                            return;
                        }
                        _ => {}
                    }
                }

                // Atajos Ctrl + Shift + (C / V / F / E / R / F2 / F5)
                if modifiers.control_key() && modifiers.shift_key() && !modifiers.alt_key() {
                    match &logical_key {
                        Key::Named(NamedKey::F2) => {
                            open_path(&cfg_path.to_string_lossy());
                            return;
                        }
                        Key::Character(c) if c.eq_ignore_ascii_case("t") => {
                            match theme_menu(&cfg, &cfg_path) {
                                Ok(m) => { menu = Some(m); search_active = false; renaming_tab = false; }
                                Err(e) => status_banner = Some((e, Instant::now() + Duration::from_secs(4))),
                            }
                            window.request_redraw();
                            return;
                        }
                        Key::Character(c) if c.eq_ignore_ascii_case("n") => {
                            menu = Some(font_menu(&cfg));
                            search_active = false;
                            renaming_tab = false;
                            window.request_redraw();
                            return;
                        }
                        Key::Named(NamedKey::F5) => {
                            let (new_cfg, _) = ThemeConfig::load();
                            cfg = new_cfg;
                            renderer = FontRenderer::new(&cfg.font_family, cfg.font_size);
                            for pane in panes.values() {
                                pane.grid.lock().unwrap().apply_theme(&cfg);
                            }
                            status_banner = Some(("Tema y config recargados".into(), Instant::now() + Duration::from_secs(3)));
                            window.request_redraw();
                            return;
                        }
                        Key::Named(NamedKey::ArrowUp) => {
                            cfg.background_opacity = (cfg.background_opacity + 0.05).min(1.0);
                            status_banner = Some((format!("Opacidad: {}%", (cfg.background_opacity * 100.0).round() as u32), Instant::now() + Duration::from_secs(2)));
                            window.request_redraw();
                            return;
                        }
                        Key::Named(NamedKey::ArrowDown) => {
                            cfg.background_opacity = (cfg.background_opacity - 0.05).max(0.20);
                            status_banner = Some((format!("Opacidad: {}%", (cfg.background_opacity * 100.0).round() as u32), Instant::now() + Duration::from_secs(2)));
                            window.request_redraw();
                            return;
                        }
                        Key::Character(c) => {
                            if c.eq_ignore_ascii_case("c") {
                                copy_selection(selection, &panes, &mut clipboard);
                                selection = None;
                                window.request_redraw();
                                return;
                            } else if c.eq_ignore_ascii_case("v") {
                                let active_id = tabs[active_tab].active_pane;
                                if let Some(pane) = panes.get_mut(&active_id) {
                                    paste_clipboard(pane, &mut clipboard);
                                    window.request_redraw();
                                }
                                return;
                            } else if c.eq_ignore_ascii_case("f") {
                                search_active = true;
                                search_query.clear();
                                search_matches.clear();
                                window.request_redraw();
                                return;
                            } else if c.eq_ignore_ascii_case("e") {
                                let active_id = tabs[active_tab].active_pane;
                                if let Some(pane) = panes.get(&active_id) {
                                    if let Some(path) = export_pane_log(pane, &tabs[active_tab].title) {
                                        status_banner = Some((format!("Exportado: {}", path), Instant::now() + Duration::from_secs(4)));
                                        window.request_redraw();
                                    }
                                }
                                return;
                            } else if c.eq_ignore_ascii_case("r") {
                                let active_id = tabs[active_tab].active_pane;
                                if let Some(pane) = panes.get(&active_id) {
                                    match pane.toggle_capture(&tabs[active_tab].title) {
                                        Ok(msg) => status_banner = Some((msg, Instant::now() + Duration::from_secs(5))),
                                        Err(msg) => status_banner = Some((msg, Instant::now() + Duration::from_secs(600))),
                                    }
                                    window.request_redraw();
                                }
                                return;
                            }
                        }
                        _ => {}
                    }
                }

                // Detectar si el panel activo corre una TUI en pantalla alternativa (rainfrog, nvim, etc.)
                let in_alt_screen = panes
                    .get(&tabs[active_tab].active_pane)
                    .map(|p| p.grid.lock().unwrap().alt_screen)
                    .unwrap_or(false);

                // Atajos Alt + ...
                if modifiers.alt_key() && !modifiers.control_key() {
                    match &logical_key {
                        Key::Character(c) if c.eq_ignore_ascii_case("r") => {
                            renaming_tab = true;
                            rename_buffer = tabs[active_tab].title.clone();
                            window.request_redraw();
                            return;
                        }
                        Key::Character(c) if c.eq_ignore_ascii_case("c") => {
                            tabs[active_tab].color_idx = (tabs[active_tab].color_idx + 1) % TAB_COLORS.len();
                            window.request_redraw();
                            return;
                        }
                        Key::Character(c) if c.eq_ignore_ascii_case("g") => {
                            let tab = &mut tabs[active_tab];
                            let mut ids = Vec::new();
                            tab.root.collect_ids(&mut ids);
                            if ids.len() > 1 {
                                tab.root = LayoutNode::build_balanced(&ids, true);
                                window.request_redraw();
                            }
                            return;
                        }
                        Key::Character(c) if !in_alt_screen && ["b", "e", "p"].iter().any(|k| c.eq_ignore_ascii_case(k)) => {
                            let k = c.to_ascii_lowercase();
                            let (title, items, hint) = match k.as_str() {
                                "b" => (" Seleccionar Base de Datos (PostgreSQL)", Ok(db_menu_items(&cfg)), "db_connection nombre url"),
                                "e" => (" Conectar por SSH", Ok(ssh_menu_items(&cfg)), "ssh_connection nombre argumentos-ssh"),
                                _ => (" Ejecutar petición (colección Postman)", api_menu_items(&cfg), "api_collection ruta.postman_collection.json"),
                            };
                            match items {
                                Ok(items) if !items.is_empty() => {
                                    menu = Some(Menu { title: title.into(), items, idx: 0, original: None, fonts: false });
                                    search_active = false;
                                    renaming_tab = false;
                                }
                                Ok(_) => status_banner = Some((format!("Agrega '{}' en aurelio.conf", hint), Instant::now() + Duration::from_secs(4))),
                                Err(e) => status_banner = Some((e, Instant::now() + Duration::from_secs(6))),
                            }
                            window.request_redraw();
                            return;
                        }
                        Key::Character(c) if c.eq_ignore_ascii_case("t") => {
                            let next_color = tabs.len() % TAB_COLORS.len();
                            panes.insert(next_pane_id, TerminalPane::new(110, 30, &cfg, proxy.clone(), None));
                            tabs.push(Tab {
                                title: format!("Server {}", tabs.len() + 1),
                                color_idx: next_color,
                                root: LayoutNode::Leaf(next_pane_id),
                                active_pane: next_pane_id,
                            });
                            active_tab = tabs.len() - 1;
                            next_pane_id += 1;
                            selection = None;
                            window.request_redraw();
                            return;
                        }
                        Key::Character(c) if c.eq_ignore_ascii_case("d") => {
                            let tab = &mut tabs[active_tab];
                            panes.insert(next_pane_id, TerminalPane::new(55, 30, &cfg, proxy.clone(), None));
                            tab.root.split_leaf(tab.active_pane, SplitDir::Vertical, next_pane_id);
                            tab.active_pane = next_pane_id;
                            next_pane_id += 1;
                            selection = None;
                            window.request_redraw();
                            return;
                        }
                        Key::Character(c) if c.eq_ignore_ascii_case("s") => {
                            let tab = &mut tabs[active_tab];
                            panes.insert(next_pane_id, TerminalPane::new(110, 15, &cfg, proxy.clone(), None));
                            tab.root.split_leaf(tab.active_pane, SplitDir::Horizontal, next_pane_id);
                            tab.active_pane = next_pane_id;
                            next_pane_id += 1;
                            selection = None;
                            window.request_redraw();
                            return;
                        }
                        Key::Character(c) if c.eq_ignore_ascii_case("w") => {
                            let tab = &mut tabs[active_tab];
                            let target = tab.active_pane;
                            panes.remove(&target);
                            let old_root = std::mem::replace(&mut tab.root, LayoutNode::Leaf(0));
                            if let Some(new_root) = old_root.remove_leaf(target) {
                                let mut rects = Vec::new();
                                new_root.collect_rects(Rect { x: 0, y: 0, w: 100, h: 100 }, &mut rects);
                                tab.active_pane = rects[0].0;
                                tab.root = new_root;
                            } else {
                                tabs.remove(active_tab);
                                if tabs.is_empty() { save_session_state(&tabs, active_tab, &panes); elwt.exit(); return; }
                                active_tab = active_tab.min(tabs.len() - 1);
                            }
                            selection = None;
                            window.request_redraw();
                            return;
                        }
                        _ => {
                            let is_nav = matches!(logical_key, Key::Named(NamedKey::ArrowRight | NamedKey::ArrowDown | NamedKey::ArrowLeft | NamedKey::ArrowUp))
                                || matches!(&logical_key, Key::Character(s) if ["h","j","k","l"].contains(&s.to_lowercase().as_str()));
                            if is_nav && !in_alt_screen {
                                let tab = &mut tabs[active_tab];
                                let mut rects = Vec::new();
                                tab.root.collect_rects(Rect { x: 0, y: 0, w: 100, h: 100 }, &mut rects);
                                if let Some(pos) = rects.iter().position(|(id, _)| *id == tab.active_pane) {
                                    tab.active_pane = rects[(pos + 1) % rects.len()].0;
                                }
                                window.request_redraw();
                                return;
                            }
                            if !in_alt_screen {
                                if let Key::Character(s) = &logical_key {
                                    if let Ok(num) = s.parse::<usize>() {
                                        if num >= 1 && num <= tabs.len() {
                                            active_tab = num - 1;
                                            selection = None;
                                            window.request_redraw();
                                            return;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                selection = None;

                let active_id = tabs[active_tab].active_pane;
                if let Some(pane) = panes.get_mut(&active_id) {
                    // Enviar secuencias Alt + tecla (\x1b + byte) para TUI como rainfrog (Alt+1, Alt+2, Alt+3, Alt+Enter)
                    if modifiers.alt_key() && !modifiers.control_key() {
                        match &logical_key {
                            Key::Named(NamedKey::Enter) => {
                                pane.send_bytes(b"\x1b\r");
                                window.request_redraw();
                                return;
                            }
                            Key::Character(c) => {
                                let mut seq = vec![0x1b];
                                if let Some(t) = &text { seq.extend_from_slice(t.as_bytes()); } else { seq.extend_from_slice(c.as_bytes()); }
                                pane.send_bytes(&seq);
                                window.request_redraw();
                                return;
                            }
                            _ => {}
                        }
                    }

                    if modifiers.control_key() && !modifiers.alt_key() {
                        if let Key::Character(c) = &logical_key {
                            if let Some(ch) = c.chars().next() {
                                let lower = ch.to_ascii_lowercase();
                                if lower.is_ascii_lowercase() {
                                    pane.send_bytes(&[(lower as u8) - b'a' + 1]);
                                    window.request_redraw();
                                    return;
                                }
                            }
                        }
                    }

                    match &logical_key {
                        Key::Named(NamedKey::Enter) => pane.send_bytes(b"\r"),
                        Key::Named(NamedKey::Backspace) => pane.send_bytes(b"\x7f"),
                        Key::Named(NamedKey::Tab) => pane.send_bytes(b"\t"),
                        Key::Named(NamedKey::Escape) => pane.send_bytes(b"\x1b"),
                        Key::Named(NamedKey::Space) => pane.send_bytes(b" "),
                        Key::Named(NamedKey::ArrowUp) => pane.send_bytes(b"\x1b[A"),
                        Key::Named(NamedKey::ArrowDown) => pane.send_bytes(b"\x1b[B"),
                        Key::Named(NamedKey::ArrowRight) => pane.send_bytes(b"\x1b[C"),
                        Key::Named(NamedKey::ArrowLeft) => pane.send_bytes(b"\x1b[D"),
                        Key::Character(c) => {
                            if !repeat {
                                if let Some(t) = &text {
                                    if !t.is_empty() { pane.send_bytes(t.as_bytes()); }
                                } else {
                                    pane.send_bytes(c.as_bytes());
                                }
                            }
                        }
                        _ => { if let Some(t) = &text { pane.send_bytes(t.as_bytes()); } }
                    }
                    window.request_redraw();
                }
            }
            Event::UserEvent(()) | Event::AboutToWait => {
                if last_session_save.elapsed() >= Duration::from_secs(5) {
                    save_session_state(&tabs, active_tab, &panes);
                    last_session_save = Instant::now();
                }
                // terminó una descarga de fuente del selector (Ctrl+Shift+N)
                while let Ok(res) = font_rx.try_recv() {
                    let msg = match res {
                        Ok(family) => apply_font(&family, &mut cfg, &cfg_path, &mut renderer),
                        Err(e) => format!("No se pudo instalar la fuente: {e}"),
                    };
                    status_banner = Some((msg, Instant::now() + Duration::from_secs(5)));
                }
                window.request_redraw();
            }
            Event::WindowEvent { event: WindowEvent::RedrawRequested, .. } => {
                let size = window.inner_size();
                let w = size.width as usize;
                let h = size.height as usize;
                if w == 0 || h <= TAB_BAR_HEIGHT { return; }

                let mut buffer = surface.buffer_mut().unwrap();
                let bg_argb = with_alpha(cfg.background, cfg.background_opacity);
                buffer.fill(bg_argb);

                for (idx, tab) in tabs.iter().enumerate() {
                    let tab_w = 150;
                    let tx = idx * (tab_w + 4) + 6;
                    let base_color = TAB_COLORS[tab.color_idx % TAB_COLORS.len()];
                    let is_curr = idx == active_tab;
                    let bg_col = if is_curr { base_color } else { darken_color(base_color) };
                    let fg_col = if is_curr { 0x11111B } else { 0xCDD6F4 };

                    for py in 4..(TAB_BAR_HEIGHT - 4) {
                        for px in tx..(tx + tab_w).min(w) { buffer[py * w + px] = 0xFF00_0000 | bg_col; }
                    }

                    let label = if is_curr && renaming_tab {
                        format!("{}|", rename_buffer)
                    } else {
                        tab.title.clone()
                    };
                    let clipped: String = label.chars().take(15).collect();
                    draw_text(&mut buffer, w, h, &mut renderer, &clipped, tx + 8, 6, fg_col, bg_col);
                }

                let active_id = tabs[active_tab].active_pane;
                let capturing = panes.get(&active_id).map(|p| p.is_capturing()).unwrap_or(false);

                if search_active {
                    let info = if search_matches.is_empty() {
                        format!("Buscar: {}_ (0)", search_query)
                    } else {
                        format!("Buscar: {}_ ({}/{})", search_query, search_idx + 1, search_matches.len())
                    };
                    let box_w = (info.chars().count() * renderer.cell_w + 16).min(w / 2);
                    let bx = w.saturating_sub(box_w + 8);
                    for py in 4..(TAB_BAR_HEIGHT - 4) {
                        for px in bx..(bx + box_w).min(w) { buffer[py * w + px] = 0xFF31_3244; }
                    }
                    draw_text(&mut buffer, w, h, &mut renderer, &info, bx + 8, 6, 0xF9E2AF, 0x313244);
                } else if capturing {
                    let msg = "REC -> Ejecuta 'cat archivo' y pulsa Ctrl+Shift+R";
                    let box_w = (msg.chars().count() * renderer.cell_w + 16).min(w / 2);
                    let bx = w.saturating_sub(box_w + 8);
                    for py in 4..(TAB_BAR_HEIGHT - 4) {
                        for px in bx..(bx + box_w).min(w) { buffer[py * w + px] = 0xFFF3_8BA8; }
                    }
                    draw_text(&mut buffer, w, h, &mut renderer, msg, bx + 8, 6, 0x11111B, 0xF38BA8);
                } else if let Some((msg, expiry)) = &status_banner {
                    if Instant::now() < *expiry {
                        let box_w = (msg.chars().count() * renderer.cell_w + 16).min(w / 2);
                        let bx = w.saturating_sub(box_w + 8);
                        for py in 4..(TAB_BAR_HEIGHT - 4) {
                            for px in bx..(bx + box_w).min(w) { buffer[py * w + px] = 0xFFA6_E3A1; }
                        }
                        draw_text(&mut buffer, w, h, &mut renderer, msg, bx + 8, 6, 0x11111B, 0xA6E3A1);
                    }
                }

                let tab = &tabs[active_tab];
                let tab_accent = cfg.active_border_color.unwrap_or(TAB_COLORS[tab.color_idx % TAB_COLORS.len()]);
                let mut rects = Vec::new();
                tab.root.collect_rects(Rect { x: 0, y: TAB_BAR_HEIGHT, w, h: h - TAB_BAR_HEIGHT }, &mut rects);

                for (pane_id, rect) in rects {
                    let is_active = pane_id == tab.active_pane;
                    let border_col = if is_active { tab_accent } else { cfg.inactive_border_color };

                    for px in rect.x..(rect.x + rect.w).min(w) {
                        buffer[rect.y * w + px] = border_col;
                        buffer[(rect.y + rect.h - 1).min(h - 1) * w + px] = border_col;
                    }
                    for py in rect.y..(rect.y + rect.h).min(h) {
                        buffer[py * w + rect.x] = border_col;
                        buffer[py * w + (rect.x + rect.w - 1).min(w - 1)] = border_col;
                    }

                    let inner_x = rect.x + 4;
                    let inner_y = rect.y + 4;
                    let cols = (rect.w.saturating_sub(8) / renderer.cell_w).max(1) as u16;
                    let rows = (rect.h.saturating_sub(8) / renderer.cell_h).max(1) as u16;

                    if let Some(pane) = panes.get_mut(&pane_id) {
                        pane.resize(cols, rows);
                        let g = pane.grid.lock().unwrap();
                        let (cw, ch_h) = (renderer.cell_w, renderer.cell_h);
                        let sb_len = g.scrollback.len();

                        for r in 0..g.rows {
                            let abs_r = g.visible_to_abs_row(r);
                            for c in 0..g.cols {
                                let cell = g.visible_cell(r, c);
                                let raw_fg = cell.fg.map_or(cfg.foreground, |c| g.resolve(c));
                                let raw_bg = cell.bg.map_or(cfg.background, |c| g.resolve(c));
                                let (cell_fg, cell_bg) = if cell.inverse { (raw_bg, raw_fg) } else { (raw_fg, raw_bg) };

                                let is_cursor = is_active && g.scroll_offset == 0 && r == g.cursor_y && c == g.cursor_x;
                                let selected = is_cell_selected(selection, pane_id, r, c);

                                let mut search_hit = 0;
                                if is_active && search_active && !search_matches.is_empty() {
                                    for (m_idx, &(mr, mc, mlen)) in search_matches.iter().enumerate() {
                                        if mr == abs_r && c >= mc && c < mc + mlen {
                                            search_hit = if m_idx == search_idx { 2 } else { 1 };
                                            if search_hit == 2 { break; }
                                        }
                                    }
                                }

                                let (fg, bg) = if is_cursor {
                                    (cfg.cursor_text_color, cfg.cursor)
                                } else if search_hit == 2 {
                                    (0x11111B, SEARCH_CURRENT_BG)
                                } else if search_hit == 1 {
                                    (0x11111B, SEARCH_MATCH_BG)
                                } else if selected {
                                    (cfg.selection_foreground, cfg.selection_background)
                                } else {
                                    (cell_fg, cell_bg)
                                };
                                let final_bg = if bg == cfg.background { bg_argb } else { 0xFF00_0000 | bg };
                                draw_cell(&mut buffer, w, h, &mut renderer, cell.ch, inner_x + c * cw, inner_y + r * ch_h, fg, final_bg);
                            }
                        }

                        if !g.alt_screen && sb_len > 0 && g.scroll_offset > 0 {
                            let track_h = rect.h.saturating_sub(8);
                            let total_lines = sb_len + g.rows;
                            let thumb_h = ((g.rows * track_h) / total_lines).max(12).min(track_h);
                            let max_offset = sb_len;
                            let top_ratio = (max_offset - g.scroll_offset) as f32 / max_offset as f32;
                            let thumb_y = inner_y + ((track_h - thumb_h) as f32 * top_ratio) as usize;
                            let bar_x = (rect.x + rect.w).saturating_sub(5);
                            for py in thumb_y..(thumb_y + thumb_h).min(rect.y + rect.h - 2) {
                                for px in bar_x..(bar_x + 3).min(w) {
                                    buffer[py * w + px] = 0xFF00_0000 | tab_accent;
                                }
                            }
                        }
                    }
                }
                if let Some(m) = menu.as_ref() {
                    let count = m.items.len();
                    let (bx, by, bw, bh, row_h, visible) = menu_rect(w, h, renderer.cell_w, renderer.cell_h, count);
                    let header_h = renderer.cell_h + 12;

                    // Fondo y borde del modal tipo <select>
                    for py in by..(by + bh).min(h) {
                        for px in bx..(bx + bw).min(w) {
                            let is_border = py < by + 2 || py >= by + bh - 2 || px < bx + 2 || px >= bx + bw - 2;
                            buffer[py * w + px] = if is_border { 0xFFF9_E2AF } else { 0xFF1E_1E2E };
                        }
                    }

                    // Encabezado
                    for py in (by + 2)..(by + header_h).min(h) {
                        for px in (bx + 2)..(bx + bw - 2).min(w) {
                            buffer[py * w + px] = 0xFF31_3244;
                        }
                    }
                    draw_text(&mut buffer, w, h, &mut renderer, &m.title, bx + 10, by + 6, 0xF9E2AF, 0x313244);

                    // Lista de opciones con número, nombre y detalle (host, método+url...)
                    let first = menu_scroll(m.idx, visible);
                    for (i, item) in m.items.iter().enumerate().skip(first).take(visible) {
                        let ry = by + header_h + (i - first) * row_h;
                        let is_sel = i == m.idx;
                        let r_bg = if is_sel { 0xF9E2AF } else { 0x1E1E2E };
                        let r_fg = if is_sel { 0x11111B } else { 0xCDD6F4 };
                        for py in ry..(ry + row_h - 1).min(h) {
                            for px in (bx + 4)..(bx + bw - 4).min(w) {
                                buffer[py * w + px] = 0xFF00_0000 | r_bg;
                            }
                        }
                        let marker = if is_sel { ">" } else { " " };
                        let max_chars = (bw.saturating_sub(24)) / renderer.cell_w;
                        let detail = if item.detail.is_empty() { String::new() } else { format!("  ({})", item.detail) };
                        let line = format!("{} [{}] {:<16}{}", marker, i + 1, item.label, detail);
                        let clipped: String = line.chars().take(max_chars).collect();
                        draw_text(&mut buffer, w, h, &mut renderer, &clipped, bx + 10, ry + 4, r_fg, r_bg);
                    }

                    // Pie con controles
                    let fy = (by + bh).saturating_sub(renderer.cell_h + 6);
                    draw_text(&mut buffer, w, h, &mut renderer, " Flechas / Clic / 1-9: Abrir  |  Esc: Cerrar", bx + 10, fy, 0xA6ADC8, 0x1E1E2E);
                }

                buffer.present().unwrap();
            }
            _ => {}
        }
    });
}

fn with_alpha(rgb: u32, opacity: f32) -> u32 {
    let a = ((opacity.clamp(0.0, 1.0) * 255.0).round() as u32) & 0xFF;
    (a << 24) | (rgb & 0x00FF_FFFF)
}

fn darken_color(c: u32) -> u32 {
    let r = (((c >> 16) & 0xFF) * 35) / 100;
    let g = (((c >> 8) & 0xFF) * 35) / 100;
    let b = ((c & 0xFF) * 35) / 100;
    (r << 16) | (g << 8) | b
}

fn draw_text(buffer: &mut [u32], buf_w: usize, buf_h: usize, renderer: &mut FontRenderer, text: &str, x: usize, y: usize, fg: u32, bg: u32) {
    for (i, ch) in text.chars().enumerate() {
        draw_cell(buffer, buf_w, buf_h, renderer, ch, x + i * renderer.cell_w, y, fg, bg);
    }
}

fn draw_cell(buffer: &mut [u32], buf_w: usize, buf_h: usize, renderer: &mut FontRenderer, ch: char, px: usize, py: usize, fg: u32, bg: u32) {
    let cw = renderer.cell_w;
    let ch_h = renderer.cell_h;
    let cell_bg = if (bg >> 24) == 0 { 0xFF00_0000 | bg } else { bg };
    for dy in 0..ch_h {
        if py + dy >= buf_h { break; }
        for dx in 0..cw {
            if px + dx >= buf_w { break; }
            buffer[(py + dy) * buf_w + (px + dx)] = cell_bg;
        }
    }
    if ch == ' ' { return; }

    let (metrics, bitmap) = renderer.get_glyph(ch);
    let offset_y = (ch_h as i32 - metrics.height as i32 - metrics.ymin - 3).max(0) as usize;
    let offset_x = metrics.xmin.max(0) as usize;

    for row in 0..metrics.height {
        let dest_y = py + offset_y + row;
        if dest_y >= buf_h { break; }
        for col in 0..metrics.width {
            let dest_x = px + offset_x + col;
            if dest_x >= buf_w { break; }
            let alpha = bitmap[row * metrics.width + col] as u32;
            if alpha > 0 { buffer[dest_y * buf_w + dest_x] = 0xFF00_0000 | blend(bg & 0x00FF_FFFF, fg, alpha); }
        }
    }
}

fn blend(bg: u32, fg: u32, alpha: u32) -> u32 {
    let inv = 255 - alpha;
    let r = (((fg >> 16) & 0xFF) * alpha + ((bg >> 16) & 0xFF) * inv) / 255;
    let g = (((fg >> 8) & 0xFF) * alpha + ((bg >> 8) & 0xFF) * inv) / 255;
    let b = ((fg & 0xFF) * alpha + (bg & 0xFF) * inv) / 255;
    (r << 16) | (g << 8) | b
}

fn strip_ansi_bytes(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == 0x1b {
            i += 1;
            if i < input.len() && input[i] == b'[' {
                i += 1;
                while i < input.len() && !(0x40..=0x7E).contains(&input[i]) {
                    i += 1;
                }
                if i < input.len() { i += 1; }
            } else if i < input.len() && input[i] == b']' {
                i += 1;
                while i < input.len() && input[i] != 0x07 {
                    i += 1;
                }
                if i < input.len() { i += 1; }
            } else if i < input.len() {
                i += 1;
            }
        } else if input[i] != 0x08 {
            out.push(input[i]);
            i += 1;
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn pegar_no_da_enter() {
        assert_eq!(super::paste_payload("ls -la\r\n", false), "ls -la");
        assert_eq!(super::paste_payload("a\nb\n", true), "\x1b[200~a\rb\r\x1b[201~");
        assert_eq!(super::paste_payload("x\x1b[201~y", true), "\x1b[200~x[201~y\x1b[201~");
    }

    #[test]
    fn secretos_fuera_de_la_linea_de_comandos() {
        use super::*;
        let url = "postgres://app_user:${APP_DB_PASS}@localhost:5432/app_db";
        assert_eq!(db_command(url, "powershell.exe"), "$env:PGPASSWORD=\"${APP_DB_PASS}\"; rainfrog --url \"postgres://app_user@localhost:5432/app_db\"");
        assert_eq!(db_command(url, "/bin/zsh"), "PGPASSWORD=\"${APP_DB_PASS}\" rainfrog --url \"postgres://app_user@localhost:5432/app_db\"");
        assert_eq!(db_command("postgres://u:literal@h/d", "pwsh"), "rainfrog --url \"postgres://u:literal@h/d\"");
        assert_eq!(env_refs("a ${X} b ${Y_2} ${roto"), ["X", "Y_2"]);
    }

    #[test]
    fn cambiar_tema_reescribe_solo_su_include() {
        use super::replace_theme_line;
        let conf = "font_size 14\ninclude themes/Dracula.conf\nmap alt+x foo\n";
        assert_eq!(replace_theme_line(conf, "themes/Dracula.conf", "Nord.conf").unwrap(), "font_size 14\ninclude themes/Nord.conf\nmap alt+x foo\n");
        assert!(replace_theme_line(conf, "themes/Otro.conf", "Nord.conf").is_none());
    }

    #[test]
    fn cambiar_fuente_reescribe_o_agrega_su_linea() {
        use super::set_font_line;
        let conf = "font_family             CaskaydiaCove Nerd Font\nfont_size 14\n";
        assert_eq!(set_font_line(conf, "Hack Nerd Font Mono"), "font_family Hack Nerd Font Mono\nfont_size 14\n");
        assert_eq!(set_font_line("font_size 14", "Hack Nerd Font Mono"), "font_size 14\nfont_family Hack Nerd Font Mono\n");
        // un comentario que la menciona no es la línea
        assert_eq!(set_font_line("# font_family X\n", "Y"), "# font_family X\nfont_family Y\n");
    }

    #[test]
    fn nombres_ajenos_no_inyectan_comandos() {
        use super::shell_quote;
        assert_eq!(shell_quote("a$(calc)`\"", "powershell.exe"), "\"a`$(calc)```\"\"");
        assert_eq!(shell_quote("x\u{201C}; calc; \u{201D}", "pwsh"), "\"x`\u{201C}; calc; `\u{201D}\"");
        assert_eq!(shell_quote("it's $(rm -rf ~)", "/bin/bash"), "'it'\\''s $(rm -rf ~)'");
        assert_eq!(shell_quote("a%PATH%\"b", "cmd.exe"), "\"aPATHb\"");
    }
}
