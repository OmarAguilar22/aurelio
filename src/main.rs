#![windows_subsystem = "windows"]
use arboard::Clipboard;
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
use winit::window::{Fullscreen, UserAttentionType, WindowBuilder};
use std::sync::atomic::{AtomicBool, Ordering};

mod postman;
mod config;
mod font;
mod layout;
mod menu;
mod pane;
mod render;
mod secrets;
mod session;
mod shell;
mod term;
use config::*;
use font::*;
use layout::*;
use menu::*;
use pane::*;
use render::*;
use secrets::*;
use session::*;
use shell::*;
use term::*;


/// Alto de la barra de pestañas en píxeles reales (30 lógicos).
fn tab_bar_height() -> usize { scaled(30) }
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

/// Un comando que tarda al menos esto avisa al terminar (ver Event::UserEvent).
const LONG_COMMAND: Duration = Duration::from_secs(10);

/// Enlace http(s) que contiene la columna `col` de la línea, sin la puntuación final.
fn url_at(line: &str, col: usize) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let ok = |c: char| c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(c);
    if !chars.get(col).is_some_and(|&c| ok(c)) { return None; }
    let start = (0..col).rev().take_while(|&i| ok(chars[i])).last().unwrap_or(col);
    let end = (col..chars.len()).take_while(|&i| ok(chars[i])).last()? + 1;
    let word: String = chars[start..end].iter().collect();
    // la palabra puede traer algo pegado antes, p. ej. "(https://..." o "url=https://..."
    let at = word.find("https://").or_else(|| word.find("http://"))?;
    if start + word[..at].chars().count() > col { return None; }
    let url = word[at..].trim_end_matches(['.', ',', ';', ':', ')', ']', '\'', '!', '?']);
    (url.len() > "https://".len()).then(|| url.to_string())
}

/// El atajo global avisa por aquí (el evento de usuario del bucle no lleva datos).
static DROPDOWN_TOGGLE: AtomicBool = AtomicBool::new(false);

/// Valor de `--nombre valor` en la línea de comandos.
fn arg_value(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

/// Otra ventana = otro proceso de Aurelio (~12 MB). Con `--window` no carga ni guarda la sesión de la principal.
fn spawn_window(title: Option<&str>, cmd: Option<&str>, cwd: Option<&str>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = std::process::Command::new(exe);
    c.arg("--window");
    for (flag, val) in [("--title", title), ("--cmd", cmd), ("--cwd", cwd)] {
        if let Some(v) = val { c.args([flag, v]); }
    }
    c.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Registra el atajo global de la ventana desplegable. El manager debe vivir mientras corra la app.
fn register_dropdown(spec: &str, proxy: &EventLoopProxy<()>) -> Option<global_hotkey::GlobalHotKeyManager> {
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
    if spec.eq_ignore_ascii_case("none") || session::is_extra_window() { return None; }
    let hotkey: HotKey = spec.parse().ok()?;
    let manager = GlobalHotKeyManager::new().ok()?;
    manager.register(hotkey).ok()?; // ocupado por otra app o Wayland: sin desplegable, todo lo demás sigue
    let proxy = Mutex::new(proxy.clone());
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.state == HotKeyState::Pressed {
            DROPDOWN_TOGGLE.store(true, Ordering::Relaxed);
            let _ = proxy.lock().unwrap().send_event(());
        }
    }));
    Some(manager)
}

/// `send_text` de un `map`: `\r` (Enter), `\n`, `\t`, `\e` (Esc) y `\\`.
fn unescape_macro(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' { out.push(c); continue; }
        match chars.next() {
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('e') => out.push('\x1b'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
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
    set_ui_scale(window.scale_factor());
    let mut renderer = FontRenderer::new(&cfg.font_family, cfg.font_size);
    let mut clipboard = Clipboard::new().ok();

    let mut next_pane_id = 1;
    let mut panes: HashMap<usize, TerminalPane> = HashMap::new();
    let mut tabs: Vec<Tab> = Vec::new();
    let mut active_tab = 0;

    if let Some((saved_active, saved_tabs)) = load_session_state() {
        for (t, (title, color_idx, cmds)) in saved_tabs.into_iter().enumerate() {
            let mut pane_ids = Vec::new();
            for (i, (cmd, cwd)) in cmds.into_iter().enumerate() {
                let pane = TerminalPane::new(110, 30, &cfg, proxy.clone(), cmd, cwd);
                if pane.startup_cmd.is_none() { pane.grid.lock().unwrap().pending_restore = load_buffer(t, i); }
                panes.insert(next_pane_id, pane);
                pane_ids.push(next_pane_id);
                next_pane_id += 1;
            }
            let first_pane = pane_ids[0];
            let root = LayoutNode::build_balanced(&pane_ids, true);
            tabs.push(Tab { title, color_idx, root, active_pane: first_pane, done: false });
        }
        active_tab = saved_active.min(tabs.len().saturating_sub(1));
    }

    if tabs.is_empty() {
        panes.insert(next_pane_id, TerminalPane::new(110, 30, &cfg, proxy.clone(), arg_value("--cmd"), arg_value("--cwd")));
        tabs.push(Tab {
            title: arg_value("--title").unwrap_or_else(|| "Server 1".into()),
            color_idx: 0,
            root: LayoutNode::Leaf(next_pane_id),
            active_pane: next_pane_id,
            done: false,
        });
        next_pane_id += 1;
    }
    let mut last_session_save = Instant::now();
    let _dropdown = register_dropdown(&cfg.dropdown_hotkey, &proxy);
    let mut broadcast = false;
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
        // Sin sondeo: solo despierta por eventos, para guardar la sesión o para quitar el aviso.
        let mut wake = last_session_save + Duration::from_secs(5);
        if let Some((_, expiry)) = &status_banner { wake = wake.min(*expiry); }
        if panes.values().any(|p| p.grid.lock().unwrap().pending_restore.is_some()) {
            wake = wake.min(Instant::now() + Duration::from_millis(500));
        }
        elwt.set_control_flow(ControlFlow::WaitUntil(wake));

        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => { save_session_state(&tabs, active_tab, &mut panes); elwt.exit(); }
            // Ventana movida a otro monitor o cambió la escala del sistema
            Event::WindowEvent { event: WindowEvent::ScaleFactorChanged { scale_factor, .. }, .. } => {
                set_ui_scale(scale_factor);
                renderer.set_size(renderer.font_size);
                window.request_redraw();
            }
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

                // Ctrl + rueda: zoom de fuente
                if modifiers.control_key() {
                    let up = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y > 0.0,
                        MouseScrollDelta::PixelDelta(pos) => pos.y > 0.0,
                    };
                    cfg.font_size = renderer.set_size(renderer.font_size + if up { 1.0 } else { -1.0 });
                    status_banner = Some((format!("Fuente: {} pt", cfg.font_size), Instant::now() + Duration::from_secs(2)));
                    window.request_redraw();
                    return;
                }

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
                                    } else if !m.items[clicked].cmd.is_empty() {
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
                        if (mouse_pos.1 as usize) < tab_bar_height() {
                            let idx = (mouse_pos.0 as usize).saturating_sub(6) / (scaled(150) + 4);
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
                            // Ctrl + clic sobre un enlace http(s): lo abre en el navegador
                            if modifiers.control_key() {
                                let line: String = panes.get(&pane_id).map(|p| {
                                    let g = p.grid.lock().unwrap();
                                    (0..g.cols).map(|c| g.visible_cell(row, c).ch).collect()
                                }).unwrap_or_default();
                                if let Some(url) = url_at(&line, col) {
                                    open_url(&url);
                                    status_banner = Some((format!("Abriendo {url}"), Instant::now() + Duration::from_secs(2)));
                                    window.request_redraw();
                                    return;
                                }
                            }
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
                // Sincronización de entrada: lo que va al panel activo se copia a los demás paneles de la pestaña
                let mut ids = Vec::new();
                if broadcast { tabs[active_tab].root.collect_ids(&mut ids); }
                let active_id = tabs[active_tab].active_pane;
                let mirrors = ids.iter().filter(|&&id| id != active_id).filter_map(|id| panes.get(id)).map(|p| Arc::clone(&p.writer)).collect();
                if let Some(p) = panes.get_mut(&active_id) { p.mirrors = mirrors; }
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
                        if !m.items[i].cmd.is_empty() { open_menu_item(&m.items[i], &cfg, &proxy, &mut panes, &mut tabs, &mut active_tab, &mut next_pane_id); }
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
                    Key::Named(NamedKey::F1) => Some("f1".into()),
                    Key::Named(NamedKey::F2) => Some("f2".into()),
                    Key::Named(NamedKey::F3) => Some("f3".into()),
                    Key::Named(NamedKey::F4) => Some("f4".into()),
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
                            act if act.starts_with("send_text ") => {
                                let text = unescape_macro(&act["send_text ".len()..]);
                                if let Some(pane) = panes.get_mut(&tabs[active_tab].active_pane) { pane.send_bytes(text.as_bytes()); }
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

                if logical_key == Key::Named(NamedKey::F11) && modifiers.is_empty() {
                    window.set_fullscreen(if window.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(None)) });
                    return;
                }

                // Ctrl + "+" / Ctrl + "-": zoom de fuente ("=" cubre el teclado US, donde "+" pide Shift)
                if modifiers.control_key() && !modifiers.alt_key() {
                    if let Key::Character(c) = &logical_key {
                        let step = match c.as_str() { "+" | "=" => 1.0, "-" | "_" => -1.0, _ => 0.0 };
                        if step != 0.0 {
                            cfg.font_size = renderer.set_size(renderer.font_size + step);
                            status_banner = Some((format!("Fuente: {} pt", cfg.font_size), Instant::now() + Duration::from_secs(2)));
                            window.request_redraw();
                            return;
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
                        Key::Character(c) if c.eq_ignore_ascii_case("h") => {
                            menu = Some(shortcuts_menu(&cfg));
                            search_active = false;
                            renaming_tab = false;
                            window.request_redraw();
                            return;
                        }
                        Key::Character(c) if c.eq_ignore_ascii_case("b") => {
                            broadcast = !broadcast;
                            let msg = if broadcast { "Sincronización ON: escribes en todos los paneles de la pestaña" } else { "Sincronización OFF" };
                            status_banner = Some((msg.into(), Instant::now() + Duration::from_secs(3)));
                            window.request_redraw();
                            return;
                        }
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
                        // Alt+N: ventana nueva. Alt+Shift+N: la pestaña pasa a su propia ventana
                        // (el shell se reinicia allá en la misma carpeta y con el mismo comando).
                        Key::Character(c) if c.eq_ignore_ascii_case("n") => {
                            let res = if modifiers.shift_key() {
                                let tab = &tabs[active_tab];
                                let p = panes.get(&tab.active_pane);
                                let (cmd, cwd) = (p.and_then(|p| p.startup_cmd.clone()), p.and_then(|p| p.cwd()));
                                spawn_window(Some(&tab.title), cmd.as_deref(), cwd.as_deref()).map(|()| {
                                    let mut ids = Vec::new();
                                    tabs[active_tab].root.collect_ids(&mut ids);
                                    for id in ids { panes.remove(&id); }
                                    tabs.remove(active_tab);
                                })
                            } else {
                                spawn_window(None, None, None)
                            };
                            if let Err(e) = res { status_banner = Some((format!("No se pudo abrir la ventana: {e}"), Instant::now() + Duration::from_secs(4))); }
                            if tabs.is_empty() { save_session_state(&tabs, active_tab, &mut panes); elwt.exit(); return; }
                            active_tab = active_tab.min(tabs.len() - 1);
                            selection = None;
                            window.request_redraw();
                            return;
                        }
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
                            // Alt+Shift+T duplica: mismo título, carpeta y comando (BD/SSH) del panel activo
                            let (title, cmd, cwd) = match panes.get(&tabs[active_tab].active_pane) {
                                Some(p) if modifiers.shift_key() => (tabs[active_tab].title.clone(), p.startup_cmd.clone(), p.cwd()),
                                _ => (format!("Server {}", tabs.len() + 1), None, None),
                            };
                            panes.insert(next_pane_id, TerminalPane::new(110, 30, &cfg, proxy.clone(), cmd, cwd));
                            tabs.push(Tab {
                                title,
                                color_idx: next_color,
                                root: LayoutNode::Leaf(next_pane_id),
                                active_pane: next_pane_id,
            done: false,
                            });
                            active_tab = tabs.len() - 1;
                            next_pane_id += 1;
                            selection = None;
                            window.request_redraw();
                            return;
                        }
                        Key::Character(c) if c.eq_ignore_ascii_case("d") => {
                            let tab = &mut tabs[active_tab];
                            panes.insert(next_pane_id, TerminalPane::new(55, 30, &cfg, proxy.clone(), None, None));
                            tab.root.split_leaf(tab.active_pane, SplitDir::Vertical, next_pane_id);
                            tab.active_pane = next_pane_id;
                            next_pane_id += 1;
                            selection = None;
                            window.request_redraw();
                            return;
                        }
                        Key::Character(c) if c.eq_ignore_ascii_case("s") => {
                            let tab = &mut tabs[active_tab];
                            panes.insert(next_pane_id, TerminalPane::new(110, 15, &cfg, proxy.clone(), None, None));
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
                                if tabs.is_empty() { save_session_state(&tabs, active_tab, &mut panes); elwt.exit(); return; }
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
                            // Windows: Ctrl+V pega, como en Windows Terminal. El historial (Win+V) pega enviando
                            // un Ctrl+V sintético, así que sin esto llegaba ^V al shell. En Mac/Linux ^V es "literal next".
                            if cfg!(windows) && c.eq_ignore_ascii_case("v") {
                                paste_clipboard(pane, &mut clipboard);
                                window.request_redraw();
                                return;
                            }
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
            Event::AboutToWait => {
                // Shells que no avisan su prompt (bash sin el hook): la sesión anterior aparece a los 2 s
                for p in panes.values() {
                    let mut g = p.grid.lock().unwrap();
                    if g.pending_restore.is_some() && p.last_input.elapsed() >= Duration::from_secs(2) {
                        g.apply_restore();
                        window.request_redraw();
                    }
                }
                if last_session_save.elapsed() >= Duration::from_secs(5) {
                    save_session_state(&tabs, active_tab, &mut panes);
                    last_session_save = Instant::now();
                }
                if status_banner.as_ref().is_some_and(|(_, expiry)| Instant::now() >= *expiry) {
                    status_banner = None;
                    window.request_redraw();
                }
            }
            Event::UserEvent(()) if DROPDOWN_TOGGLE.swap(false, Ordering::Relaxed) => {
                // Oculta sin cerrar nada: los shells siguen corriendo
                if window.is_visible() == Some(true) && window.has_focus() {
                    window.set_visible(false);
                } else {
                    window.set_visible(true);
                    window.set_minimized(false);
                    window.focus_window();
                    window.request_redraw();
                }
            }
            Event::UserEvent(()) => {
                if last_session_save.elapsed() >= Duration::from_secs(5) {
                    save_session_state(&tabs, active_tab, &mut panes);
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
                // Comando largo terminado (volvió el prompt) en una pestaña que no estás viendo
                // o con la ventana en segundo plano: marca la pestaña y hace parpadear la barra de tareas.
                let focused = window.has_focus();
                for (i, tab) in tabs.iter_mut().enumerate() {
                    let mut ids = Vec::new();
                    tab.root.collect_ids(&mut ids);
                    for id in ids {
                        let Some(pane) = panes.get_mut(&id) else { continue };
                        let Some(prompt) = pane.grid.lock().unwrap().prompt_at else { continue };
                        if pane.notified_prompt == Some(prompt) || prompt.saturating_duration_since(pane.last_input) < LONG_COMMAND { continue; }
                        pane.notified_prompt = Some(prompt);
                        if i != active_tab { tab.done = true; }
                        if i != active_tab || !focused { window.request_user_attention(Some(UserAttentionType::Informational)); }
                    }
                }
                window.request_redraw();
            }
            Event::WindowEvent { event: WindowEvent::RedrawRequested, .. } => {
                let size = window.inner_size();
                let w = size.width as usize;
                let h = size.height as usize;
                if w == 0 || h <= tab_bar_height() { return; }

                tabs[active_tab].done = false; // ya la estás viendo
                let mut buffer = surface.buffer_mut().unwrap();
                let bg_argb = with_alpha(cfg.background, cfg.background_opacity);
                buffer.fill(bg_argb);

                for (idx, tab) in tabs.iter().enumerate() {
                    let tab_w = scaled(150);
                    let tx = idx * (tab_w + 4) + 6;
                    let base_color = TAB_COLORS[tab.color_idx % TAB_COLORS.len()];
                    let is_curr = idx == active_tab;
                    let bg_col = if is_curr { base_color } else { darken_color(base_color) };
                    let fg_col = if is_curr { 0x11111B } else { 0xCDD6F4 };

                    for py in 4..(tab_bar_height() - 4) {
                        for px in tx..(tx + tab_w).min(w) { buffer[py * w + px] = 0xFF00_0000 | bg_col; }
                    }

                    let label = if is_curr && renaming_tab {
                        format!("{}|", rename_buffer)
                    } else if tab.done {
                        format!("● {}", tab.title)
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
                    for py in 4..(tab_bar_height() - 4) {
                        for px in bx..(bx + box_w).min(w) { buffer[py * w + px] = 0xFF31_3244; }
                    }
                    draw_text(&mut buffer, w, h, &mut renderer, &info, bx + 8, 6, 0xF9E2AF, 0x313244);
                } else if capturing {
                    let msg = "REC -> Ejecuta 'cat archivo' y pulsa Ctrl+Shift+R";
                    let box_w = (msg.chars().count() * renderer.cell_w + 16).min(w / 2);
                    let bx = w.saturating_sub(box_w + 8);
                    for py in 4..(tab_bar_height() - 4) {
                        for px in bx..(bx + box_w).min(w) { buffer[py * w + px] = 0xFFF3_8BA8; }
                    }
                    draw_text(&mut buffer, w, h, &mut renderer, msg, bx + 8, 6, 0x11111B, 0xF38BA8);
                } else if let Some((msg, expiry)) = &status_banner {
                    if Instant::now() < *expiry {
                        let box_w = (msg.chars().count() * renderer.cell_w + 16).min(w / 2);
                        let bx = w.saturating_sub(box_w + 8);
                        for py in 4..(tab_bar_height() - 4) {
                            for px in bx..(bx + box_w).min(w) { buffer[py * w + px] = 0xFFA6_E3A1; }
                        }
                        draw_text(&mut buffer, w, h, &mut renderer, msg, bx + 8, 6, 0x11111B, 0xA6E3A1);
                    }
                }

                let tab = &tabs[active_tab];
                let tab_accent = cfg.active_border_color.unwrap_or(TAB_COLORS[tab.color_idx % TAB_COLORS.len()]);
                let mut rects = Vec::new();
                tab.root.collect_rects(Rect { x: 0, y: tab_bar_height(), w, h: h - tab_bar_height() }, &mut rects);

                for (pane_id, rect) in rects {
                    let is_active = pane_id == tab.active_pane;
                    let border_col = if broadcast { 0xF38B_A8 } else if is_active { tab_accent } else { cfg.inactive_border_color };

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
                                if cell.ch == WIDE_TAIL { continue; }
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
                        let pad = m.items.iter().map(|it| it.label.chars().count()).max().unwrap_or(0).clamp(16, 30);
                        let line = format!("{} [{:>2}] {:<pad$}{}", marker, i + 1, item.label, detail);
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

#[cfg(test)]
mod tests {
    #[test]
    fn macros_y_caracteres_anchos() {
        use super::*;
        assert_eq!(unescape_macro(r"git status\r\e\\x"), "git status\r\x1b\\x");
        let mut g = TermGrid::new(4, 2, &ThemeConfig::default());
        let mut parser = Parser::new();
        parser.advance(&mut g, "a日本".as_bytes()); // 'a' + 2 + 2 celdas: el segundo kanji salta de línea
        assert_eq!((g.cells[1].ch, g.cells[2].ch, g.cells[4].ch, g.cells[5].ch), ('日', WIDE_TAIL, '本', WIDE_TAIL));
        assert_eq!(g.dump_all_text(10), "a日\r\n本");
        assert_eq!(g.dump_all_text(1), "本");
        // la sesión anterior entra al principio del historial, con separador
        g.pending_restore = Some("viejo".into());
        g.apply_restore();
        assert_eq!(g.dump_all_text(10), "viejo\r\n──── sesión anterior ────\r\na日\r\n本"); // la pantalla anterior queda arriba del prompt
        assert_eq!((g.cursor_y, g.scrollback.len()), (1, 2));
    }

    #[test]
    fn elige_la_fuente_correcta() {
        use super::pick_font_file;
        use std::path::PathBuf;
        let files: Vec<PathBuf> = ["DejaVuSans.ttf", "DejaVuSansMono-Bold.ttf", "DejaVuSansMono.ttf", "JetBrainsMonoNerdFontMono-Bold.ttf", "JetBrainsMonoNerdFontMono-Regular.ttf"]
            .iter().map(PathBuf::from).collect();
        let pick = |f: &str| pick_font_file(&files, f).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(pick("DejaVuSansMono").as_deref(), Some("DejaVuSansMono.ttf"));
        assert_eq!(pick("DejaVu Sans").as_deref(), Some("DejaVuSans.ttf"));
        assert_eq!(pick("JetBrainsMono Nerd Font Mono").as_deref(), Some("JetBrainsMonoNerdFontMono-Regular.ttf"));
        assert_eq!(pick("Consolas"), None);
    }

    #[test]
    fn enlace_bajo_el_cursor() {
        use super::url_at;
        let l = "ver (https://x.com/a?b=1&c=2). listo";
        assert_eq!(url_at(l, 10).as_deref(), Some("https://x.com/a?b=1&c=2"));
        assert_eq!(url_at(l, 5).as_deref(), Some("https://x.com/a?b=1&c=2")); // sobre la 'h'
        assert_eq!(url_at(l, 4), None); // sobre el '('
        assert_eq!(url_at(l, 33), None); // "listo"
        assert_eq!(url_at("http://", 2), None);
    }

    #[test]
    fn osc7_a_ruta_local() {
        use super::parse_osc7;
        assert_eq!(parse_osc7("http://x/y"), None);
        assert_eq!(parse_osc7("file:///tmp/a%0Ab"), None); // caracteres de control
        if cfg!(windows) {
            assert_eq!(parse_osc7("file://localhost/C:/Users/Ana%20Lopez/git").as_deref(), Some("C:\\Users\\Ana Lopez\\git"));
            assert_eq!(parse_osc7("file:///D:/repo").as_deref(), Some("D:\\repo"));
            // rutas de red (fuga de hash NTLM al restaurar) y hosts ajenos: rechazadas
            assert_eq!(parse_osc7("file://x//evil/share"), None);
            assert_eq!(parse_osc7("file:///%5C%5Cevil%5Cshare"), None);
            assert_eq!(parse_osc7("file:///C://evil/share"), None);
            assert_eq!(parse_osc7("file:///C:/x%5C..%5C%5Cevil"), None);
            assert_eq!(parse_osc7("file://evilhost/C:/Users"), None);
            assert_eq!(parse_osc7("file:///C:"), None);
        } else {
            assert_eq!(parse_osc7("file://mac/Users/ana/mi%20repo").as_deref(), Some("/Users/ana/mi repo"));
            assert_eq!(parse_osc7("file:///home/u").as_deref(), Some("/home/u"));
        }
    }

    #[test]
    fn sesion_guarda_carpeta_por_panel_y_lee_formato_viejo() {
        use super::parse_session_state;
        let (_, tabs) = parse_session_state("ACTIVE_TAB=0\nTAB|a|1|;psql x|C:\\repo;\nTAB|b|0|").unwrap();
        assert_eq!(tabs[0].2, vec![(None, Some("C:\\repo".into())), (Some("psql x".into()), None)]);
        assert_eq!(tabs[1].2, vec![(None, None)]); // formato viejo, sin carpetas
    }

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
