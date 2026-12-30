use super::*;

/// Devuelve (x, y, ancho, alto, alto_fila, filas_visibles).
pub fn menu_rect(w: usize, h: usize, cell_w: usize, cell_h: usize, count: usize) -> (usize, usize, usize, usize, usize, usize) {
    let row_h = cell_h + 8;
    let header_h = cell_h + 12;
    let footer_h = cell_h + 8;
    let box_w = (90 * cell_w).min(w.saturating_sub(32)).max(260);
    let box_h = (header_h + count * row_h + footer_h).min(h.saturating_sub(tab_bar_height() + 24));
    let visible = (box_h.saturating_sub(header_h + footer_h) / row_h).max(1);
    let bx = (w.saturating_sub(box_w)) / 2;
    let by = tab_bar_height() + 24;
    (bx, by, box_w, box_h, row_h, visible)
}

/// Primera fila visible para que la seleccionada quede dentro del menú.
pub fn menu_scroll(idx: usize, visible: usize) -> usize {
    (idx + 1).saturating_sub(visible)
}

pub struct MenuItem {
    pub label: String,
    pub detail: String,
    pub tab_title: String,
    pub cmd: String,
    pub color_idx: usize,
    /// false = no se restaura al reabrir Aurelio (una petición HTTP no debe re-ejecutarse sola)
    pub persist: bool,
}

pub struct Menu {
    pub title: String,
    pub items: Vec<MenuItem>,
    pub idx: usize,
    /// Some = selector de temas: config a restaurar si se cancela
    pub original: Option<Box<ThemeConfig>>,
    /// true = selector de fuentes (usa `original` para regresar a la fuente previa)
    pub fonts: bool,
}

/// Atajos fijos de Aurelio (mismo texto que la tabla del README).
const SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl+Shift+H", "Este menú de atajos"),
    ("Alt+T", "Nueva pestaña"),
    ("Alt+Shift+T", "Duplicar pestaña (carpeta y comando)"),
    ("Alt+N", "Nueva ventana"),
    ("Alt+Shift+N", "Pasar la pestaña a una ventana nueva"),
    ("Alt+D / Alt+S", "Dividir panel vertical / horizontal"),
    ("Alt+W", "Cerrar panel"),
    ("Alt+G", "Balancear paneles"),
    ("Alt+R", "Renombrar pestaña (o doble clic)"),
    ("Alt+H/J/K/L", "Moverse entre paneles (o flechas)"),
    ("Alt+B / Alt+E / Alt+P", "Menú de bases de datos / SSH / peticiones"),
    ("Alt+O", "Notas (se guardan solas)"),
    ("Ctrl+Shift+B", "Sincronizar entrada en los paneles de la pestaña"),
    ("Ctrl+Shift+F", "Buscar en la salida"),
    ("Ctrl+Shift+R", "Grabar la salida del panel a un archivo"),
    ("Ctrl+Shift+E", "Exportar la pantalla a un archivo"),
    ("Ctrl+Shift+C / V", "Copiar / pegar (Ctrl+V y Win+V en Windows)"),
    ("Ctrl+Shift+T", "Selector de temas"),
    ("Ctrl+Shift+N", "Selector de Nerd Fonts"),
    ("Ctrl+Shift+F2 / F5", "Abrir / recargar la config"),
    ("Ctrl+Shift+Arriba/Abajo", "Subir / bajar opacidad"),
    ("Ctrl++ / Ctrl+- / Ctrl+rueda", "Zoom de fuente"),
    ("Ctrl+clic", "Abrir enlace"),
    ("Shift+RePág / AvPág", "Desplazar el historial"),
    ("F11", "Pantalla completa"),
];

/// Menú de atajos (Ctrl+Shift+H): los fijos y los `map` de tu aurelio.conf. Enter solo cierra.
pub fn shortcuts_menu(cfg: &ThemeConfig) -> Menu {
    let mut items: Vec<MenuItem> = SHORTCUTS.iter().map(|(k, d)| (k.to_string(), d.to_string())).collect::<Vec<_>>()
        .into_iter()
        .chain(std::iter::once((cfg.dropdown_hotkey.clone(), "Mostrar / ocultar la ventana (global)".to_string())).filter(|(k, _)| !k.eq_ignore_ascii_case("none")))
        .map(|(label, detail)| MenuItem { label, detail, tab_title: String::new(), cmd: String::new(), color_idx: 0, persist: false })
        .collect();
    let mut maps: Vec<MenuItem> = cfg.keymaps.iter().map(|(k, action)| {
        let mods = [(k.ctrl, "Ctrl+"), (k.shift, "Shift+"), (k.alt, "Alt+")].iter().filter(|(on, _)| *on).map(|(_, m)| *m).collect::<String>();
        MenuItem { label: format!("{mods}{}", k.key.to_uppercase()), detail: format!("map: {action}"), tab_title: String::new(), cmd: String::new(), color_idx: 0, persist: false }
    }).collect();
    maps.sort_by(|a, b| a.label.cmp(&b.label));
    items.extend(maps);
    Menu { title: " Atajos de teclado (Enter o Esc cierra)".into(), items, idx: 0, original: None, fonts: false }
}

/// Selector de temas (Ctrl+Shift+T): lista `themes/*.conf` y arranca en el tema actual.
pub fn theme_menu(cfg: &ThemeConfig, cfg_path: &Path) -> Result<Menu, String> {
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
pub fn preview_theme(base: &ThemeConfig, theme_path: &str) -> ThemeConfig {
    let mut c = base.clone();
    c.parse_file(Path::new(theme_path), 1, &mut (true, true, false));
    c
}

/// Cambia `include .../Viejo.conf` por `include .../Nuevo.conf` conservando el resto del archivo.
pub fn replace_theme_line(content: &str, old_val: &str, new_name: &str) -> Option<String> {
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
pub fn save_theme(cfg: &mut ThemeConfig, cfg_path: &Path, theme_path: &str) -> Result<(), String> {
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
            if let Some(dir) = cfg_path.parent() { let _ = std::fs::create_dir_all(dir); } // PC nueva: ~/.config/aurelio aún no existe
            std::fs::write(cfg_path, content).map_err(|e| e.to_string())?;
            (cfg_path.to_path_buf(), theme_path.to_string())
        }
    };
    cfg.theme_include = Some((file, new_val));
    Ok(())
}

/// Cierra el selector: `Some(i)` aplica y guarda ese tema, `None` regresa al que estaba.
pub fn close_theme_menu(m: &Menu, chosen: Option<usize>, cfg: &mut ThemeConfig, cfg_path: &Path, panes: &HashMap<usize, TerminalPane>) -> String {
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
pub const NERD_FONTS: &[(&str, &str)] = &[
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
pub fn font_menu(cfg: &ThemeConfig) -> Menu {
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
pub fn preview_font(m: &Menu, renderer: &mut FontRenderer) {
    let orig = m.original.as_deref().expect("menú de fuentes");
    let family = &m.items[m.idx].label;
    let shown = if find_font_file(family).is_some() { family } else { &orig.font_family };
    *renderer = FontRenderer::new(shown, orig.font_size);
}

/// Cambia (o agrega al final) la línea `font_family` conservando el resto del archivo.
pub fn set_font_line(content: &str, family: &str) -> String {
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
pub fn apply_font(family: &str, cfg: &mut ThemeConfig, cfg_path: &Path, renderer: &mut FontRenderer) -> String {
    cfg.font_family = family.to_string();
    *renderer = FontRenderer::new(family, cfg.font_size);
    let content = std::fs::read_to_string(cfg_path).unwrap_or_default();
    if let Some(dir) = cfg_path.parent() { let _ = std::fs::create_dir_all(dir); } // PC nueva: ~/.config/aurelio aún no existe
    match std::fs::write(cfg_path, set_font_line(&content, family)) {
        Ok(()) => format!("Fuente: {family}"),
        Err(e) => format!("Fuente aplicada, pero no se pudo guardar: {e}"),
    }
}

/// Cierra el selector y da el aviso: `Some(i)` aplica y guarda (o descarga en segundo plano), `None` regresa a la original.
pub fn close_font_menu(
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

pub fn db_menu_items(cfg: &ThemeConfig) -> Vec<MenuItem> {
    cfg.db_connections.iter().map(|(name, url)| MenuItem {
        label: name.clone(),
        detail: url.split('@').nth(1).unwrap_or(url).to_string(),
        tab_title: format!("DB: {}", name),
        cmd: db_command(url, &cfg.shell),
        color_idx: 3,
        persist: true,
    }).collect()
}

pub fn ssh_menu_items(cfg: &ThemeConfig) -> Vec<MenuItem> {
    cfg.ssh_connections.iter().map(|(name, args)| MenuItem {
        label: name.clone(),
        detail: args.split_whitespace().find(|a| a.contains('@')).unwrap_or(args).to_string(),
        tab_title: format!("SSH: {}", name),
        cmd: format!("ssh {}", args),
        color_idx: 3,
        persist: true,
    }).collect()
}

pub fn api_menu_items(cfg: &ThemeConfig) -> Result<Vec<MenuItem>, String> {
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

/// Notas (Alt+O): `.md` en ~/.config/aurelio/notas, editadas con micro guardando cada segundo.
/// El título es la primera línea con texto; la más reciente sale primero.
pub fn notes_menu_items(cfg: &ThemeConfig) -> Vec<MenuItem> {
    let dir = session_state_path().with_file_name("notas");
    let _ = std::fs::create_dir_all(&dir);
    let item = |path: &Path, label: &str, detail: String| MenuItem {
        label: label.to_string(),
        detail,
        tab_title: format!("Nota: {label}"),
        cmd: format!("micro -autosave 1 {}", shell_quote(&path.to_string_lossy(), &cfg.shell)),
        color_idx: 2,
        persist: true, // al reabrir Aurelio vuelven las notas que estaban abiertas
    };
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    let mut items = vec![item(&dir.join(format!("nota-{ms}.md")), "Nota nueva", "la primera línea es el título".into())];
    let mut notes: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    notes.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in notes {
        let title = note_title(&std::fs::read_to_string(&path).unwrap_or_default());
        items.push(item(&path, &title, path.file_name().unwrap_or_default().to_string_lossy().into()));
    }
    items
}

pub fn note_title(text: &str) -> String {
    let line = text.lines().map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !l.is_empty());
    line.unwrap_or("(vacía)").chars().take(50).collect()
}

pub fn open_menu_item(
    item: &MenuItem,
    cfg: &ThemeConfig,
    proxy: &EventLoopProxy<()>,
    panes: &mut HashMap<usize, TerminalPane>,
    tabs: &mut Vec<Tab>,
    active_tab: &mut usize,
    next_pane_id: &mut usize,
) {
    let mut pane = TerminalPane::new(110, 30, cfg, proxy.clone(), Some(item.cmd.clone()), None);
    if !item.persist { pane.startup_cmd = None; } // el hilo de arranque ya copió el comando
    panes.insert(*next_pane_id, pane);
    tabs.push(Tab {
        title: item.tab_title.clone(),
        color_idx: item.color_idx,
        root: LayoutNode::Leaf(*next_pane_id),
        active_pane: *next_pane_id,
        done: false,
    });
    *active_tab = tabs.len() - 1;
    *next_pane_id += 1;
    save_session_state(tabs, *active_tab, panes);
}
