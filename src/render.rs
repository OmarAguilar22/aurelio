use super::*;

pub fn with_alpha(rgb: u32, opacity: f32) -> u32 {
    let a = ((opacity.clamp(0.0, 1.0) * 255.0).round() as u32) & 0xFF;
    (a << 24) | (rgb & 0x00FF_FFFF)
}

pub fn darken_color(c: u32) -> u32 {
    let r = (((c >> 16) & 0xFF) * 35) / 100;
    let g = (((c >> 8) & 0xFF) * 35) / 100;
    let b = ((c & 0xFF) * 35) / 100;
    (r << 16) | (g << 8) | b
}

pub fn draw_text(buffer: &mut [u32], buf_w: usize, buf_h: usize, renderer: &mut FontRenderer, text: &str, x: usize, y: usize, fg: u32, bg: u32) {
    for (i, ch) in text.chars().enumerate() {
        draw_cell(buffer, buf_w, buf_h, renderer, ch, x + i * renderer.cell_w, y, fg, bg);
    }
}

pub fn draw_cell(buffer: &mut [u32], buf_w: usize, buf_h: usize, renderer: &mut FontRenderer, ch: char, px: usize, py: usize, fg: u32, bg: u32) {
    // emoji y CJK ocupan dos celdas; la segunda (WIDE_TAIL) no se dibuja
    let cw = renderer.cell_w * if unicode_width::UnicodeWidthChar::width(ch) == Some(2) { 2 } else { 1 };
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

pub fn blend(bg: u32, fg: u32, alpha: u32) -> u32 {
    let inv = 255 - alpha;
    let r = (((fg >> 16) & 0xFF) * alpha + ((bg >> 16) & 0xFF) * inv) / 255;
    let g = (((fg >> 8) & 0xFF) * alpha + ((bg >> 8) & 0xFF) * inv) / 255;
    let b = ((fg & 0xFF) * alpha + (bg & 0xFF) * inv) / 255;
    (r << 16) | (g << 8) | b
}
