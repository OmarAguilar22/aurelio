use super::*;

pub fn session_state_path() -> PathBuf {
    if let Some(home) = home_dir() {
        let dir = home.join(".config").join("aurelio");
        let _ = std::fs::create_dir_all(&dir);
        return dir.join("session_state.txt");
    }
    PathBuf::from("aurelio_session.txt")
}

/// Las ventanas extra (Alt+N, `--window`) no tocan la sesión: es de la ventana principal.
pub fn is_extra_window() -> bool {
    std::env::args().any(|a| a == "--window")
}

/// Líneas de pantalla que se guardan por panel para mostrarlas al reabrir.
const BUFFER_LINES: usize = 1000;

/// ~/.config/aurelio/buffers: lo que había en cada panel. Solo tu usuario puede leerla (puede traer datos sensibles).
pub fn buffers_dir() -> PathBuf {
    let dir = session_state_path().with_file_name("buffers");
    #[cfg(unix)]
    { use std::os::unix::fs::DirBuilderExt; let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir); }
    #[cfg(not(unix))]
    { let _ = std::fs::create_dir_all(&dir); }
    dir
}

pub fn load_buffer(tab: usize, pane: usize) -> Option<String> {
    std::fs::read_to_string(buffers_dir().join(format!("{tab}_{pane}.txt"))).ok().filter(|t| !t.trim().is_empty())
}

/// Reescribe solo los búferes de paneles con salida nueva y borra los de paneles que ya no existen.
/// Los paneles de conexión (BD/SSH/API) no se guardan: su pantalla trae datos de servidores.
fn save_buffers(tabs: &[Tab], panes: &mut HashMap<usize, TerminalPane>) {
    let dir = buffers_dir();
    let mut keep = Vec::new();
    for (t, tab) in tabs.iter().enumerate() {
        let mut ids = Vec::new();
        tab.root.collect_ids(&mut ids);
        for (i, id) in ids.iter().enumerate() {
            let Some(pane) = panes.get_mut(id) else { continue };
            if pane.startup_cmd.is_some() { continue; }
            let name = format!("{t}_{i}.txt");
            let g = pane.grid.lock().unwrap();
            // shortcut: si las pestañas se reordenan sin salida nueva, el archivo queda con el índice viejo hasta la próxima salida
            if g.generation != pane.saved_generation {
                let text = g.dump_all_text(BUFFER_LINES);
                let generation = g.generation;
                drop(g);
                let _ = std::fs::write(dir.join(&name), text);
                pane.saved_generation = generation;
            }
            keep.push(name);
        }
    }
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if !keep.iter().any(|k| entry.file_name() == k.as_str()) { let _ = std::fs::remove_file(entry.path()); }
    }
}

pub fn save_session_state(tabs: &[Tab], active_tab: usize, panes: &mut HashMap<usize, TerminalPane>) {
    if is_extra_window() { return; }
    save_buffers(tabs, panes);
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
        // shortcut: una carpeta con '|', ';' o salto de línea no se guarda (rompería el formato); la pestaña abre en el home
        let dirs: Vec<String> = ids
            .iter()
            .map(|id| panes.get(id).and_then(|p| p.cwd()).unwrap_or_default())
            .map(|d| if d.contains(['|', ';', '\r', '\n']) { String::new() } else { d })
            .collect();
        let safe_title = tab.title.replace('|', " ").replace(['\r', '\n'], " ");
        lines.push(format!("TAB|{}|{}|{}|{}", safe_title, tab.color_idx, cmds.join(";"), dirs.join(";")));
    }
    let path = session_state_path();
    let content = lines.join("\n");
    // se llama cada 5 s: no tocar el disco si nada cambió
    if std::fs::read_to_string(&path).ok().as_deref() != Some(content.as_str()) {
        let _ = std::fs::write(path, content);
    }
}

/// Por pestaña: (título, color, [(comando, carpeta)] por panel).
pub type SavedTab = (String, usize, Vec<(Option<String>, Option<String>)>);

pub fn load_session_state() -> Option<(usize, Vec<SavedTab>)> {
    if is_extra_window() { return None; }
    parse_session_state(&std::fs::read_to_string(session_state_path()).ok()?)
}

pub fn parse_session_state(content: &str) -> Option<(usize, Vec<SavedTab>)> {
    let non_empty = |c: &str| { let t = c.trim(); if t.is_empty() { None } else { Some(t.to_string()) } };
    let mut active_tab = 0;
    let mut restored = Vec::new();
    for line in content.lines() {
        if let Some(idx_str) = line.strip_prefix("ACTIVE_TAB=") {
            active_tab = idx_str.trim().parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("TAB|") {
            // 4º campo (carpetas) opcional: los session_state.txt viejos solo tienen 3
            let parts: Vec<&str> = rest.splitn(4, '|').collect();
            if parts.len() >= 3 {
                let title = parts[0].to_string();
                let color_idx = parts[1].parse().unwrap_or(0);
                let mut dirs = parts.get(3).map(|d| d.split(';').map(non_empty).collect::<Vec<_>>()).unwrap_or_default().into_iter();
                let panes = parts[2].split(';').map(|c| (non_empty(c), dirs.next().flatten())).collect();
                restored.push((title, color_idx, panes));
            }
        }
    }
    if restored.is_empty() { None } else { Some((active_tab, restored)) }
}
