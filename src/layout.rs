use super::*;

#[derive(Clone, Copy, PartialEq)]
pub enum SplitDir { Horizontal, Vertical }

#[derive(Clone, Copy)]
pub struct Rect { pub x: usize, pub y: usize, pub w: usize, pub h: usize }

pub enum LayoutNode {
    Leaf(usize),
    Split { dir: SplitDir, first: Box<LayoutNode>, second: Box<LayoutNode> },
}

impl LayoutNode {
    pub fn collect_rects(&self, area: Rect, out: &mut Vec<(usize, Rect)>) {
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

    pub fn collect_ids(&self, out: &mut Vec<usize>) {
        match self {
            LayoutNode::Leaf(id) => out.push(*id),
            LayoutNode::Split { first, second, .. } => {
                first.collect_ids(out);
                second.collect_ids(out);
            }
        }
    }

    pub fn build_balanced(ids: &[usize], vertical: bool) -> LayoutNode {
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

    pub fn split_leaf(&mut self, target_id: usize, dir: SplitDir, new_id: usize) -> bool {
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

    pub fn remove_leaf(self, target_id: usize) -> Option<LayoutNode> {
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

pub struct Tab {
    pub title: String,
    pub color_idx: usize,
    pub root: LayoutNode,
    pub active_pane: usize,
    /// Un comando largo terminó mientras no veías la pestaña (se marca con ● hasta que la abras).
    pub done: bool,
}

#[derive(Clone, Copy)]
pub struct Selection {
    pub pane_id: usize,
    pub start: (usize, usize),
    pub end: (usize, usize),
}

pub fn is_cell_selected(sel: Option<Selection>, pane_id: usize, r: usize, c: usize) -> bool {
    let Some(s) = sel else { return false; };
    if s.pane_id != pane_id || s.start == s.end { return false; }
    let ((r1, c1), (r2, c2)) = if s.start <= s.end { (s.start, s.end) } else { (s.end, s.start) };
    if r < r1 || r > r2 { return false; }
    if r1 == r2 { return c >= c1 && c <= c2; }
    if r == r1 { return c >= c1; }
    if r == r2 { return c <= c2; }
    true
}

pub fn hit_test_cell(tabs: &[Tab], active_tab: usize, w: usize, h: usize, cell_w: usize, cell_h: usize, mx: f64, my: f64) -> Option<(usize, usize, usize)> {
    let x = mx.max(0.0) as usize;
    let y = my.max(0.0) as usize;
    if y < tab_bar_height() || h <= tab_bar_height() { return None; }
    let mut rects = Vec::new();
    tabs[active_tab].root.collect_rects(Rect { x: 0, y: tab_bar_height(), w, h: h - tab_bar_height() }, &mut rects);
    for (pane_id, rect) in rects {
        if x >= rect.x && x < rect.x + rect.w && y >= rect.y && y < rect.y + rect.h {
            let col = x.saturating_sub(rect.x + 4) / cell_w;
            let row = y.saturating_sub(rect.y + 4) / cell_h;
            return Some((pane_id, row, col));
        }
    }
    None
}
