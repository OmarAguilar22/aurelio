use super::*;

/// Segunda mitad de un carácter ancho (emoji, CJK): la celda la ocupa el glifo de la izquierda.
pub const WIDE_TAIL: char = '\0';

/// Marca en un color de celda: los 4 bits bajos son un índice de la paleta, no RGB.
pub const PALETTE_REF: u32 = 1 << 24;

#[derive(Clone, Copy)]
pub struct Cell {
    pub ch: char,
    pub fg: Option<u32>,
    pub bg: Option<u32>,
    pub inverse: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Self { ch: ' ', fg: None, bg: None, inverse: false }
    }
}

pub struct TermGrid {
    pub cols: usize,
    pub rows: usize,
    pub max_scrollback: usize,
    pub cells: Vec<Cell>,
    pub scrollback: VecDeque<Vec<Cell>>,
    pub scroll_offset: usize,
    pub alt_screen: bool,
    pub mouse_mode: bool,
    pub mouse_sgr: bool,
    pub bracketed_paste: bool,
    pub cursor_x: usize,
    pub cursor_y: usize,
    pub cur_fg: Option<u32>,
    pub cur_bg: Option<u32>,
    pub inverse: bool,
    pub palette: [u32; 16],
    pub responses: Vec<String>,
    /// Última carpeta que avisó el shell con OSC 7 (se guarda en la sesión).
    pub cwd: Option<String>,
    /// Cuándo llegó el último OSC 7, o sea el último prompt: marca el fin de un comando.
    pub prompt_at: Option<Instant>,
    /// Pantalla de la sesión anterior; se mete al historial en el primer prompt (después del Clear-Host del perfil).
    pub pending_restore: Option<String>,
    /// Sube con cada salida del shell: la sesión solo reescribe el búfer de un panel si cambió.
    pub generation: u64,
}

impl TermGrid {
    pub fn new(cols: usize, rows: usize, cfg: &ThemeConfig) -> Self {
        Self {
            cols,
            rows,
            max_scrollback: cfg.scrollback_lines,
            cells: vec![Cell::default(); cols * rows],
            scrollback: VecDeque::new(),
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
            cwd: None,
            prompt_at: None,
            pending_restore: None,
            generation: 0,
        }
    }

    /// Colores 0-15 se guardan como índice: así cambiar de tema recolorea también lo ya impreso.
    pub fn resolve(&self, c: u32) -> u32 {
        if c & PALETTE_REF != 0 { self.palette[(c & 0xF) as usize] } else { c }
    }

    pub fn apply_theme(&mut self, cfg: &ThemeConfig) {
        self.palette = cfg.palette;
        self.max_scrollback = cfg.scrollback_lines;
    }

    pub fn resize(&mut self, new_cols: usize, new_rows: usize) {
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

    pub fn scroll_up(&mut self) {
        if !self.alt_screen && self.cols > 0 && self.rows > 0 {
            // sin las celdas vacías del final: casi todas las líneas son cortas y visible_cell ya rellena
            let used = self.cells[..self.cols].iter().rposition(|c| c.ch != ' ' || c.bg.is_some() || c.inverse).map_or(0, |i| i + 1);
            let top_row = self.cells[..used].to_vec();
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

    pub fn newline(&mut self) {
        if self.cursor_y + 1 >= self.rows { self.scroll_up(); } else { self.cursor_y += 1; }
    }

    pub fn scroll_view(&mut self, delta_lines: isize) {
        if self.alt_screen { return; }
        if delta_lines > 0 {
            self.scroll_offset = (self.scroll_offset + delta_lines as usize).min(self.scrollback.len());
        } else {
            self.scroll_offset = self.scroll_offset.saturating_sub((-delta_lines) as usize);
        }
    }

    pub fn visible_to_abs_row(&self, view_r: usize) -> usize {
        let sb_len = self.scrollback.len();
        let offset = if self.alt_screen { 0 } else { self.scroll_offset.min(sb_len) };
        sb_len.saturating_sub(offset) + view_r
    }

    pub fn visible_cell(&self, view_r: usize, c: usize) -> Cell {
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

    pub fn extract_selection(&self, start: (usize, usize), end: (usize, usize)) -> String {
        let ((r1, c1), (r2, c2)) = if start <= end { (start, end) } else { (end, start) };
        let mut lines = Vec::new();
        for r in r1..=r2.min(self.rows.saturating_sub(1)) {
            let col_start = if r == r1 { c1 } else { 0 };
            let col_end = if r == r2 { c2 } else { self.cols.saturating_sub(1) };
            let mut line = String::new();
            for c in col_start..=col_end.min(self.cols.saturating_sub(1)) {
                let ch = self.visible_cell(r, c).ch;
                if ch != WIDE_TAIL { line.push(ch); }
            }
            lines.push(line.trim_end().to_string());
        }
        lines.join("\r\n")
    }

    /// Las últimas `max_lines` líneas (historial + pantalla) como texto, sin las líneas vacías del final.
    pub fn dump_all_text(&self, max_lines: usize) -> String {
        let text = |row: &[Cell]| -> String {
            let line: String = row.iter().map(|c| c.ch).filter(|&c| c != WIDE_TAIL).collect();
            line.trim_end().to_string()
        };
        let mut out: Vec<String> = self.scrollback.iter().map(|r| text(r))
            .chain((0..self.rows).map(|r| text(&self.cells[r * self.cols..(r + 1) * self.cols])))
            .collect();
        while out.last().is_some_and(|l| l.is_empty()) { out.pop(); }
        out.drain(..out.len().saturating_sub(max_lines));
        out.join("\r\n")
    }

    /// Pone la pantalla de la sesión anterior arriba de lo que ya hay (como si se hubiera impreso antes),
    /// separada con una línea; lo que no cabe en pantalla sube al historial.
    pub fn apply_restore(&mut self) {
        let Some(text) = self.pending_restore.take() else { return };
        if self.alt_screen { return; }
        let cols = self.cols;
        let row = |s: &str| -> Vec<Cell> {
            s.chars().flat_map(|ch| {
                let tail = (unicode_width::UnicodeWidthChar::width(ch) == Some(2)).then_some(WIDE_TAIL);
                std::iter::once(ch).chain(tail).map(|ch| Cell { ch, ..Cell::default() })
            }).collect()
        };
        // orden: sesión anterior, separador, historial actual, pantalla hasta el cursor
        let mut all: Vec<Vec<Cell>> = text.lines().map(row).collect();
        all.push(row("──── sesión anterior ────"));
        all.extend(self.scrollback.drain(..));
        all.extend((0..=self.cursor_y).map(|r| self.cells[r * cols..(r + 1) * cols].to_vec()));
        let on_screen = all.len().min(self.rows);
        let screen = all.split_off(all.len() - on_screen);
        all.drain(..all.len().saturating_sub(self.max_scrollback));
        self.scrollback = all.into();
        self.cells.fill(Cell::default());
        for (r, mut line) in screen.into_iter().enumerate() {
            line.resize(cols, Cell::default()); // en pantalla, ancho exacto; en el historial la línea queda completa
            self.cells[r * cols..(r + 1) * cols].copy_from_slice(&line);
        }
        self.cursor_y = on_screen - 1;
        self.scroll_offset = 0;
    }

    pub fn find_matches(&self, query: &str) -> Vec<(usize, usize, usize)> {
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

    pub fn jump_to_abs_row(&mut self, abs_r: usize) {
        if self.alt_screen { return; }
        let sb_len = self.scrollback.len();
        let total_rows = sb_len + self.rows;
        let target_top = abs_r.saturating_sub(self.rows / 3).min(total_rows.saturating_sub(self.rows));
        self.scroll_offset = sb_len.saturating_sub(target_top);
    }
}

/// `file://host/ruta` (OSC 7) -> ruta local. Decodifica %XX; en Windows `/C:/x` -> `C:\x`.
/// Seguridad: el OSC 7 lo puede imprimir cualquier cosa (un `cat`, un servidor SSH). En Windows solo se acepta
/// una ruta con letra de unidad de ESTA PC: una ruta UNC (`//host/share`) haría que, al restaurar la sesión,
/// Windows se conecte por SMB al host del atacante y le entregue el hash NTLM del usuario.
pub fn parse_osc7(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let (host, path) = rest.split_at(rest.find('/')?);
    if cfg!(windows) {
        let local = host.is_empty() || host.eq_ignore_ascii_case("localhost")
            || std::env::var("COMPUTERNAME").is_ok_and(|h| h.eq_ignore_ascii_case(host));
        if !local { return None; }
    }
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => { out.push(b); i += 3; }
            (b, _) => { out.push(b); i += 1; }
        }
    }
    let path = String::from_utf8(out).ok()?;
    if path.chars().any(char::is_control) { return None; }
    let b = path.as_bytes();
    if cfg!(windows) {
        // solo `/X:/...`, y sin otra ruta UNC escondida después de la letra
        let drive = b.len() >= 4 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' && b[3] == b'/';
        return (drive && !path[3..].starts_with("//") && !path.contains('\\')).then(|| path[1..].replace('/', "\\"));
    }
    Some(path)
}

impl Perform for TermGrid {
    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        if params.first() == Some(&&b"7"[..]) {
            // la ruta puede traer ';', que vte usa como separador: se vuelve a unir
            let uri = params[1..].iter().map(|p| String::from_utf8_lossy(p)).collect::<Vec<_>>().join(";");
            if let Some(dir) = parse_osc7(&uri) { self.cwd = Some(dir); }
            self.prompt_at = Some(Instant::now());
            self.apply_restore();
        }
    }

    fn print(&mut self, c: char) {
        // shortcut: los de ancho 0 (acentos combinados, ZWJ, selector de variante) se descartan; secuencias de emoji compuestas se ven por partes
        let width = unicode_width::UnicodeWidthChar::width(c).unwrap_or(1);
        if width == 0 { return; }
        if self.cursor_x + width > self.cols { self.cursor_x = 0; self.newline(); }
        let idx = self.cursor_y * self.cols + self.cursor_x;
        let cell = Cell { ch: c, fg: self.cur_fg, bg: self.cur_bg, inverse: self.inverse };
        if idx < self.cells.len() { self.cells[idx] = cell; }
        if width == 2 && idx + 1 < self.cells.len() { self.cells[idx + 1] = Cell { ch: WIDE_TAIL, ..cell }; }
        self.cursor_x += width;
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

pub fn strip_ansi_bytes(input: &[u8]) -> Vec<u8> {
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
