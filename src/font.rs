use super::*;
use ab_glyph::{Font as _, FontArc, FontRef, FontVec, PxScale, ScaleFont as _};

pub fn font_dirs() -> Vec<PathBuf> {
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

pub fn font_key(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Todos los .ttf/.otf/.ttc de las carpetas de fuentes.
pub fn font_files() -> Vec<PathBuf> {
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

pub fn pick_font_file(files: &[PathBuf], family: &str) -> Option<PathBuf> {
    let query = font_key(family);
    if query.is_empty() { return None; }
    // exacto > variante Regular > el nombre empieza igual > nombre más corto contenido en el pedido.
    // Sin este orden "DejaVuSansMono" elegía DejaVuSans.ttf (proporcional) y las letras salían separadas.
    let score = |path: &PathBuf| -> u8 {
        let stem = font_key(path.file_stem().and_then(|s| s.to_str()).unwrap_or(""));
        if stem.is_empty() { 0 }
        else if stem == query || stem == format!("{query}regular") { 4 }
        else if stem.contains(&query) && stem.contains("regular") { 3 }
        else if stem.contains(&query) { 2 }
        else if query.contains(&stem) { 1 }
        else { 0 }
    };
    let best = files.iter().max_by_key(|p| (score(p), std::cmp::Reverse(p.as_os_str().len())))?;
    (score(best) > 0).then(|| best.clone())
}

pub fn find_font_file(family: &str) -> Option<PathBuf> {
    pick_font_file(&font_files(), family)
}

/// La fuente pedida o, si no está, una monoespaciada del sistema (Windows / Mac / Linux).
pub fn find_font_bytes(family: &str) -> Vec<u8> {
    let files = font_files(); // un solo escaneo de las carpetas de fuentes (cientos de archivos en Windows)
    [family, "consola", "Menlo", "DejaVuSansMono", "LiberationMono-Regular"]
        .iter()
        .filter_map(|f| pick_font_file(&files, f))
        .find_map(|p| std::fs::read(p).ok())
        .expect("No se encontró ninguna fuente monoespaciada (instala DejaVu Sans Mono)")
}

/// Medidas del glifo, en el mismo sentido que usaba fontdue: ymin = borde inferior respecto a la base, hacia arriba.
pub struct GlyphMetrics {
    pub width: usize,
    pub height: usize,
    pub xmin: i32,
    pub ymin: i32,
}

/// ab_glyph lee cada glifo del archivo solo cuando se dibuja. fontdue procesaba todos al cargar:
/// con una Nerd Font (~10k íconos) eran ~58 MB de RAM extra.
pub struct FontRenderer {
    pub font: FontArc,
    pub font_size: f32,
    pub cell_w: usize,
    pub cell_h: usize,
    pub cache: HashMap<char, (GlyphMetrics, Vec<u8>)>,
    /// Fuentes de respaldo ya cargadas, para emoji y otros idiomas que la fuente principal no trae.
    fallbacks: Vec<FontArc>,
    /// Archivos de respaldo aún sin cargar; None = no se han buscado. Se cargan de uno en uno y solo
    /// cuando aparece un carácter que falta: si nunca imprimes CJK o emoji, no gastan RAM.
    pending: Option<Vec<PathBuf>>,
}

/// Respaldo por sistema, en orden. Emoji: solo monocromo (ab_glyph no pinta los emoji a color de Mac/Linux).
const FALLBACK_FONTS: &[&str] = if cfg!(windows) {
    &["seguiemj", "seguisym", "msgothic", "malgun", "msyh"]
} else if cfg!(target_os = "macos") {
    &["Apple Symbols", "Arial Unicode", "STHeiti", "AppleSDGothicNeo"]
} else {
    &["DejaVuSans", "NotoSansSymbols2", "NotoSansCJK", "NotoEmoji", "Symbola", "DroidSansFallback"]
};

/// Fuente de respaldo mapeada desde el disco en vez de copiada a RAM: las de CJK/emoji pesan 5-20 MB
/// y el sistema solo trae a memoria las páginas de los glifos usados (y las puede soltar).
/// shortcut: el mapeo se queda vivo hasta cerrar (se filtra uno por fuente al cambiar de fuente); irrelevante salvo cientos de cambios.
fn map_font(path: &Path) -> Option<FontArc> {
    let file = std::fs::File::open(path).ok()?;
    // SAFETY: archivos de las carpetas de fuentes del sistema/usuario, que no se reescriben mientras están instalados
    let map: &'static memmap2::Mmap = Box::leak(Box::new(unsafe { memmap2::Mmap::map(&file) }.ok()?));
    FontRef::try_from_slice_and_index(map, 0).ok().map(FontArc::new)
}

/// Escala de la pantalla (2.0 en HiDPI/Retina). font_size en la config es lógico; aquí se pasa a píxeles reales.
static UI_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3F80_0000); // 1.0

pub fn ui_scale() -> f32 {
    f32::from_bits(UI_SCALE.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn set_ui_scale(scale: f64) {
    UI_SCALE.store((scale.clamp(0.5, 4.0) as f32).to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// Medida lógica (px a escala 1) -> píxeles reales de la ventana.
pub fn scaled(px: usize) -> usize {
    (px as f32 * ui_scale()).round() as usize
}

/// font_size es px por em (como fontdue); ab_glyph escala por alto ascender-descender.
fn scale_for(font: &FontArc, font_size: f32) -> PxScale {
    PxScale::from(font_size * font.height_unscaled() / font.units_per_em().unwrap_or(1000.0))
}

impl FontRenderer {
    pub fn new(family: &str, font_size: f32) -> Self {
        let font = FontArc::new(FontVec::try_from_vec(find_font_bytes(family))
            .unwrap_or_else(|_| FontVec::try_from_vec(find_font_bytes("")).expect("fuente de respaldo inválida")));
        let mut r = Self { font, font_size: 0.0, cell_w: 0, cell_h: 0, cache: HashMap::new(), fallbacks: Vec::new(), pending: None };
        r.set_size(font_size);
        r
    }

    fn scale(&self) -> PxScale {
        scale_for(&self.font, self.font_size * ui_scale())
    }

    /// La fuente que trae `ch`: la principal o un respaldo (cargando más si hace falta).
    fn font_for(&mut self, ch: char) -> &FontArc {
        if self.font.glyph_id(ch).0 != 0 { return &self.font; }
        if let Some(i) = self.fallbacks.iter().position(|f| f.glyph_id(ch).0 != 0) { return &self.fallbacks[i]; }
        let pending = self.pending.get_or_insert_with(|| {
            let files = font_files();
            let mut found: Vec<PathBuf> = FALLBACK_FONTS.iter().filter_map(|f| pick_font_file(&files, f)).collect();
            found.dedup();
            found.reverse(); // se sacan con pop(): el primero de la lista primero
            found
        });
        while let Some(path) = pending.pop() {
            let Some(font) = map_font(&path) else { continue };
            let has = font.glyph_id(ch).0 != 0;
            self.fallbacks.push(font);
            if has { return self.fallbacks.last().unwrap(); }
        }
        &self.font // nadie lo trae: el cuadro de "glifo faltante" de la principal
    }

    /// Cambia el tamaño sin volver a leer la fuente del disco (zoom). Devuelve el tamaño aplicado.
    pub fn set_size(&mut self, font_size: f32) -> f32 {
        self.font_size = font_size.clamp(8.0, 48.0); // mismo rango que font_size en aurelio.conf
        let sf = self.font.as_scaled(self.scale());
        self.cell_w = (sf.h_advance(sf.glyph_id('M')).ceil() as usize).max(6);
        self.cell_h = ((self.font_size * ui_scale() * 1.35).ceil() as usize).max(10);
        self.cache.clear();
        self.font_size
    }

    pub fn get_glyph(&mut self, ch: char) -> &(GlyphMetrics, Vec<u8>) {
        if !self.cache.contains_key(&ch) {
            let size = self.font_size * ui_scale();
            let font = self.font_for(ch);
            let glyph = font.as_scaled(scale_for(font, size)).scaled_glyph(ch);
            let res = match font.outline_glyph(glyph) {
                Some(outlined) => {
                    let b = outlined.px_bounds();
                    let (w, h) = (b.width() as usize, b.height() as usize);
                    let mut bitmap = vec![0u8; w * h];
                    outlined.draw(|x, y, c| {
                        if let Some(px) = bitmap.get_mut(y as usize * w + x as usize) { *px = (c.min(1.0) * 255.0) as u8; }
                    });
                    (GlyphMetrics { width: w, height: h, xmin: b.min.x as i32, ymin: -(b.max.y as i32) }, bitmap)
                }
                None => (GlyphMetrics { width: 0, height: 0, xmin: 0, ymin: 0 }, Vec::new()), // espacio o glifo sin trazo
            };
            self.cache.insert(ch, res);
        }
        self.cache.get(&ch).unwrap()
    }
}

/// Carpeta de fuentes del usuario (no pide permisos de administrador).
pub fn user_font_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Microsoft\\Windows\\Fonts"))
    } else if cfg!(target_os = "macos") {
        home_dir().map(|h| h.join("Library/Fonts"))
    } else {
        home_dir().map(|h| h.join(".local/share/fonts"))
    }
}

/// Corre un programa de consola sin abrir ventana (Aurelio no tiene consola en Windows).
pub fn run_quiet(cmd: &mut std::process::Command) -> Result<(), String> {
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
pub fn install_nerd_font(asset: &str) -> Result<(), String> {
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
