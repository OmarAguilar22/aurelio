use super::*;

pub struct TerminalPane {
    pub grid: Arc<Mutex<TermGrid>>,
    pub writer: Arc<Mutex<Box<dyn Write + Send>>>,
    pub master: Box<dyn MasterPty + Send>,
    pub _child: Box<dyn Child + Send + Sync>,
    pub last_cols: u16,
    pub last_rows: u16,
    pub capture_file: Arc<Mutex<Option<(std::fs::File, String)>>>,
    pub startup_cmd: Option<String>,
    /// Último envío del usuario (Enter incluido): inicio del comando en curso.
    pub last_input: Instant,
    /// Prompt que ya se avisó, para no marcar la pestaña dos veces por el mismo comando.
    pub notified_prompt: Option<Instant>,
    /// Paneles que reciben una copia de lo que se teclea aquí (sincronización de entrada, Ctrl+Shift+B).
    pub mirrors: Vec<Arc<Mutex<Box<dyn Write + Send>>>>,
    /// `generation` del grid la última vez que se guardó su búfer en la sesión.
    pub saved_generation: u64,
}

/// Envuelve el prompt de PowerShell para que avise su carpeta (OSC 7) aunque no se haya corrido install.ps1.
/// Corre después del perfil y respeta un prompt ya envuelto por el bloque de install.ps1.
/// Sin comillas dobles: pasa por la línea de comandos de Windows.
const PS_OSC7_HOOK: &str = "if (-not $global:__aurelioHooked) { $global:__aurelioHooked = $true; \
$global:__aurelioPrompt = $function:prompt; function global:prompt { & $global:__aurelioPrompt; \
$p = $executionContext.SessionState.Path.CurrentLocation; if ($p.Provider.Name -eq 'FileSystem') { \
[Console]::Write([char]27 + ']7;file://' + $env:COMPUTERNAME + '/' + ($p.ProviderPath -replace '\\\\', '/') + [char]27 + '\\') } } }";

impl TerminalPane {
    pub fn new(cols: u16, rows: u16, cfg: &ThemeConfig, proxy: EventLoopProxy<()>, startup_cmd: Option<String>, cwd: Option<String>) -> Self {
        let pty_system = native_pty_system();
        let pair = pty_system.openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).expect("Error ConPTY");
        let mut cmd = CommandBuilder::new(&cfg.shell);
        let shell = cfg.shell.to_lowercase();
        if shell.contains("powershell") || shell.contains("pwsh") {
            cmd.args(["-NoLogo", "-NoExit", "-Command", PS_OSC7_HOOK]);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        // el perfil de PowerShell (install.ps1) omite fastfetch en pestañas que abren una conexión
        if startup_cmd.is_some() { cmd.env("AURELIO_STARTUP_CMD", "1"); }
        // la carpeta restaurada de la sesión si aún existe; si no, la del usuario (no donde se lanzó el .exe)
        // nunca una ruta de red en Windows: is_dir() ya conectaría por SMB (ver parse_osc7)
        let network = |d: &str| cfg!(windows) && d.starts_with(['\\', '/']);
        match cwd.filter(|d| !network(d) && Path::new(d).is_dir()) {
            Some(dir) => cmd.cwd(dir),
            None => if let Some(home) = home_dir() { cmd.cwd(home); },
        }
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
                        g.generation += 1;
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
        Self { grid, writer, master: pair.master, _child: child, last_cols: cols, last_rows: rows, capture_file, startup_cmd, last_input: Instant::now(), notified_prompt: None, mirrors: Vec::new(), saved_generation: 0 }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        if cols > 0 && rows > 0 && (cols != self.last_cols || rows != self.last_rows) {
            self.last_cols = cols;
            self.last_rows = rows;
            let _ = self.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
            self.grid.lock().unwrap().resize(cols as usize, rows as usize);
        }
    }

    pub fn send_bytes(&mut self, data: &[u8]) {
        self.last_input = Instant::now();
        if let Ok(mut g) = self.grid.lock() {
            g.scroll_offset = 0;
            g.apply_restore(); // shells sin aviso de prompt: la sesión anterior aparece al primer tecleo
        }
        for w in std::iter::once(&self.writer).chain(&self.mirrors) {
            if let Ok(mut w) = w.lock() { let _ = w.write_all(data); }
        }
    }

    /// Carpeta actual: la que avisó el shell (OSC 7) o, en Linux, la del proceso del shell.
    pub fn cwd(&self) -> Option<String> {
        let reported = self.grid.lock().unwrap().cwd.clone();
        #[cfg(target_os = "linux")]
        let reported = reported.or_else(|| {
            let pid = self._child.process_id()?;
            std::fs::read_link(format!("/proc/{pid}/cwd")).ok().map(|p| p.to_string_lossy().into_owned())
        });
        reported
    }

    pub fn is_capturing(&self) -> bool {
        self.capture_file.lock().map(|c| c.is_some()).unwrap_or(false)
    }

    pub fn toggle_capture(&self, tab_title: &str) -> Result<String, String> {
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

pub fn copy_selection(selection: Option<Selection>, panes: &HashMap<usize, TerminalPane>, clipboard: &mut Option<Clipboard>) -> bool {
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
pub fn paste_payload(text: &str, bracketed: bool) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        // sin ESC: evita que el texto pegado cierre el bloque con su propio \x1b[201~
        format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
    } else {
        text.trim_end_matches('\r').to_string()
    }
}

pub fn paste_clipboard(pane: &mut TerminalPane, clipboard: &mut Option<Clipboard>) {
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

pub fn export_pane_log(pane: &TerminalPane, tab_title: &str) -> Option<String> {
    let content = pane.grid.lock().unwrap().dump_all_text(usize::MAX);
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

pub fn send_sgr_mouse(pane: &mut TerminalPane, btn_code: u8, col: usize, row: usize, pressed: bool) {
    let suffix = if pressed { 'M' } else { 'm' };
    let seq = format!("\x1b[<{};{};{}{}", btn_code, col + 1, row + 1, suffix);
    pane.send_bytes(seq.as_bytes());
}
