//! 글자 → 조각(같은 줄의 연속 텍스트) → 문단 묶기, 읽기 순서 정렬.

use crate::model::{Block, Line, Paragraph, Rect, Span};
use crate::pdf::Glyph;

/// 한 기준선 위에서 끊김 없이 이어지는 텍스트 조각
#[derive(Debug, Clone)]
pub struct Fragment {
    pub rect: Rect,
    pub spans: Vec<Span>,
    pub size: f32,
}

impl Fragment {
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
    fn all_bold(&self) -> bool {
        !self.spans.is_empty() && self.spans.iter().all(|s| s.bold)
    }
    fn push_char(&mut self, c: char, g: &Glyph) {
        match self.spans.last_mut() {
            Some(s) if s.bold == g.bold && s.italic == g.italic && (s.font_size - g.size).abs() < 0.5 => s.text.push(c),
            _ => self.spans.push(Span { text: c.to_string(), font_size: g.size, bold: g.bold, italic: g.italic }),
        }
    }
    fn push_space(&mut self) {
        if let Some(s) = self.spans.last_mut() {
            if !s.text.ends_with(' ') {
                s.text.push(' ');
            }
        }
    }
    fn append(&mut self, other: Fragment, with_space: bool) {
        if with_space {
            self.push_space();
        }
        self.rect = self.rect.union(&other.rect);
        self.size = self.size.max(other.size);
        for s in other.spans {
            match self.spans.last_mut() {
                Some(l) if l.bold == s.bold && l.italic == s.italic && (l.font_size - s.font_size).abs() < 0.5 => l.text.push_str(&s.text),
                _ => self.spans.push(s),
            }
        }
    }
}

/// pdfium이 준 순서대로 글자를 이어 조각을 만들고, 같은 줄에서 가까운 조각은 합친다.
pub fn fragments(glyphs: &[&Glyph]) -> Vec<Fragment> {
    let mut out: Vec<Fragment> = Vec::new();
    let mut cur: Option<(Fragment, Rect)> = None; // (조각, 마지막 글자 상자)
    let mut pending_space = false;

    for g in glyphs {
        let c = g.ch;
        if c == '\n' || c == '\r' {
            if let Some((f, _)) = cur.take() {
                out.push(f);
            }
            pending_space = false;
            continue;
        }
        if c.is_whitespace() || c.is_control() {
            pending_space = true;
            continue;
        }
        if g.rect.width() <= 0.0 && g.rect.height() <= 0.0 {
            continue;
        }
        let size = if g.size > 0.0 { g.size } else { g.rect.height().max(1.0) };
        if let Some((f, last)) = cur.as_mut() {
            let h = last.height().max(g.rect.height()).max(1.0);
            let same_line = (g.rect.center_y() - last.center_y()).abs() < 0.5 * h;
            let gap = g.rect.x0 - last.x1;
            if same_line && gap > -1.2 * size && gap < 2.0 * size {
                if pending_space || gap > 0.25 * size {
                    f.push_space();
                }
                f.push_char(c, g);
                f.rect = f.rect.union(&g.rect);
                f.size = f.size.max(size);
                *last = g.rect;
                pending_space = false;
                continue;
            }
            let (f, _) = cur.take().unwrap();
            out.push(f);
        }
        let mut f = Fragment { rect: g.rect, spans: Vec::new(), size };
        f.push_char(c, g);
        cur = Some((f, g.rect));
        pending_space = false;
    }
    if let Some((f, _)) = cur.take() {
        out.push(f);
    }
    for f in &mut out {
        if let Some(s) = f.spans.last_mut() {
            s.text = s.text.trim_end().to_string();
        }
        f.spans.retain(|s| !s.text.is_empty());
    }
    out.retain(|f| !f.spans.is_empty());
    merge_same_line(out)
}

/// 그리는 순서가 뒤섞인 PDF 대비: 같은 줄에서 바로 옆에 붙은 조각을 합친다.
fn merge_same_line(frags: Vec<Fragment>) -> Vec<Fragment> {
    let mut out: Vec<Fragment> = Vec::new();
    for row in rows_of(frags) {
        let mut it = row.into_iter();
        let Some(mut cur) = it.next() else { continue };
        for f in it {
            let gap = f.rect.x0 - cur.rect.x1;
            let size = cur.size.max(f.size);
            if gap > -0.5 * size && gap < 1.0 * size {
                cur.append(f, gap > 0.2 * size);
            } else {
                out.push(std::mem::replace(&mut cur, f));
            }
        }
        out.push(cur);
    }
    out
}

/// 조각을 줄(행)별로 묶는다. 행은 위→아래, 행 안은 왼쪽→오른쪽.
pub fn rows_of(mut frags: Vec<Fragment>) -> Vec<Vec<Fragment>> {
    frags.sort_by(|a, b| a.rect.center_y().total_cmp(&b.rect.center_y()));
    let mut rows: Vec<(f32, f32, Vec<Fragment>)> = Vec::new(); // (중심 y, 높이, 조각들)
    for f in frags {
        let cy = f.rect.center_y();
        let h = f.rect.height().max(1.0);
        match rows.last_mut() {
            Some((rcy, rh, v)) if (cy - *rcy).abs() < 0.5 * rh.min(h) => {
                v.push(f);
                *rh = rh.max(h);
            }
            _ => rows.push((cy, h, vec![f])),
        }
    }
    rows.into_iter()
        .map(|(_, _, mut v)| {
            v.sort_by(|a, b| a.rect.x0.total_cmp(&b.rect.x0));
            v
        })
        .collect()
}

fn starts_with_bullet(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some('•' | '·' | '▪' | '◦' | '‣' | '■' | '□' | '○' | '●' | '※' | '-' | '–' | '*') => chars.next().is_none_or(|c| c == ' '),
        Some(c) if c.is_ascii_digit() => {
            let rest: String = text.chars().skip_while(|c| c.is_ascii_digit()).take(2).collect();
            rest == ". " || rest == ") "
        }
        _ => false,
    }
}

/// 세로로 가깝고 가로로 겹치는 조각을 한 문단으로 묶는다.
pub fn paragraphs(mut frags: Vec<Fragment>) -> Vec<Paragraph> {
    frags.sort_by(|a, b| a.rect.y0.total_cmp(&b.rect.y0).then(a.rect.x0.total_cmp(&b.rect.x0)));

    struct Builder {
        bbox: Rect,
        last: Rect,
        size: f32,
        single_bold: bool,
        lines: Vec<Line>,
    }
    let mut paras: Vec<Builder> = Vec::new();

    for f in frags {
        let text = f.text();
        let mut best: Option<(usize, f32)> = None;
        if !starts_with_bullet(&text) {
            for (i, p) in paras.iter().enumerate().rev().take(40) {
                let h = p.last.height().max(f.rect.height()).max(1.0);
                let gap = f.rect.y0 - p.last.y1;
                if gap < -0.35 * h || gap > 0.8 * h || f.rect.center_y() <= p.last.center_y() {
                    continue;
                }
                let overlap = f.rect.x1.min(p.bbox.x1) - f.rect.x0.max(p.bbox.x0);
                if overlap < 0.5 * f.rect.width().min(p.bbox.width()) {
                    continue;
                }
                let ratio = f.size / p.size.max(0.1);
                if !(0.85..=1.18).contains(&ratio) {
                    continue;
                }
                // 굵은 한 줄(소제목) 뒤에 보통 굵기 본문이 오면 나눈다
                if p.single_bold && !f.all_bold() {
                    continue;
                }
                if best.is_none_or(|(_, g)| gap < g) {
                    best = Some((i, gap));
                }
            }
        }
        let line = Line { bbox: f.rect, spans: f.spans.clone() };
        match best {
            Some((i, _)) => {
                let p = &mut paras[i];
                p.bbox = p.bbox.union(&f.rect);
                p.last = f.rect;
                p.single_bold = false;
                p.lines.push(line);
            }
            None => paras.push(Builder { bbox: f.rect, last: f.rect, size: f.size, single_bold: f.all_bold(), lines: vec![line] }),
        }
    }

    paras.into_iter().map(|p| Paragraph { bbox: p.bbox, lines: p.lines, heading_level: None }).collect()
}

/// 재귀 XY-cut으로 읽기 순서를 정한다: 세로 여백이 있으면 단(column)을 왼쪽부터, 없으면 가로 여백으로 위에서부터.
pub fn order_blocks(blocks: Vec<Block>, column_gap: f32) -> Vec<Block> {
    let rects: Vec<Rect> = blocks.iter().map(|b| b.bbox()).collect();
    let mut order = Vec::with_capacity(blocks.len());
    xy_cut((0..blocks.len()).collect(), &rects, column_gap, &mut order, 0);
    let mut slots: Vec<Option<Block>> = blocks.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| slots[i].take()).collect()
}

fn xy_cut(mut idx: Vec<usize>, rects: &[Rect], column_gap: f32, out: &mut Vec<usize>, depth: usize) {
    if idx.len() <= 1 || depth > 24 {
        idx.sort_by(|&a, &b| rects[a].y0.total_cmp(&rects[b].y0).then(rects[a].x0.total_cmp(&rects[b].x0)));
        out.extend(idx);
        return;
    }
    // 세로 여백(단 구분)
    idx.sort_by(|&a, &b| rects[a].x0.total_cmp(&rects[b].x0));
    let groups = split_by_gap(&idx, |i| (rects[i].x0, rects[i].x1), column_gap);
    if groups.len() > 1 {
        for g in groups {
            xy_cut(g, rects, column_gap, out, depth + 1);
        }
        return;
    }
    // 가로 여백
    idx.sort_by(|&a, &b| rects[a].y0.total_cmp(&rects[b].y0));
    let groups = split_by_gap(&idx, |i| (rects[i].y0, rects[i].y1), 0.5);
    if groups.len() > 1 {
        for g in groups {
            xy_cut(g, rects, column_gap, out, depth + 1);
        }
        return;
    }
    idx.sort_by(|&a, &b| rects[a].y0.total_cmp(&rects[b].y0).then(rects[a].x0.total_cmp(&rects[b].x0)));
    out.extend(idx);
}

/// 시작점 기준으로 정렬된 구간들을, 빈틈이 `min_gap` 이상인 곳에서 나눈다.
fn split_by_gap(sorted: &[usize], span: impl Fn(usize) -> (f32, f32), min_gap: f32) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut end = f32::MIN;
    for &i in sorted {
        let (a, b) = span(i);
        if groups.is_empty() || a - end >= min_gap {
            groups.push(vec![i]);
            end = b;
        } else {
            groups.last_mut().unwrap().push(i);
            end = end.max(b);
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyph(ch: char, x: f32, y: f32) -> Glyph {
        Glyph { ch, rect: Rect::new(x, y, x + 6.0, y + 12.0), size: 12.0, bold: false, italic: false }
    }

    fn line(text: &str, x: f32, y: f32) -> Vec<Glyph> {
        text.chars().enumerate().map(|(i, c)| glyph(c, x + i as f32 * 6.0, y)).collect()
    }

    #[test]
    fn groups_lines_into_paragraphs_and_columns() {
        let mut g = Vec::new();
        g.extend(line("left one", 50.0, 100.0));
        g.extend(line("left two", 50.0, 114.0));
        g.extend(line("right one", 320.0, 100.0));
        g.extend(line("right two", 320.0, 114.0));
        g.extend(line("separate", 50.0, 180.0));
        let refs: Vec<&Glyph> = g.iter().collect();
        let frags = fragments(&refs);
        assert_eq!(frags.len(), 5);
        let paras = paragraphs(frags);
        let texts: Vec<String> = paras.iter().map(|p| p.text()).collect();
        assert!(texts.contains(&"left one left two".to_string()), "{texts:?}");
        assert!(texts.contains(&"right one right two".to_string()), "{texts:?}");
        assert!(texts.contains(&"separate".to_string()));

        let blocks: Vec<Block> = paras.into_iter().map(Block::Paragraph).collect();
        let ordered = order_blocks(blocks, 10.0);
        let order: Vec<String> = ordered
            .iter()
            .map(|b| match b {
                Block::Paragraph(p) => p.text(),
                _ => String::new(),
            })
            .collect();
        // "separate"가 왼쪽 단 아래에 있으므로 왼쪽 단 → 오른쪽 단 순서
        assert_eq!(order, vec!["left one left two", "separate", "right one right two"]);
    }

    #[test]
    fn bullets_start_new_paragraphs() {
        let mut g = Vec::new();
        g.extend(line("- first", 50.0, 100.0));
        g.extend(line("- second", 50.0, 114.0));
        let refs: Vec<&Glyph> = g.iter().collect();
        assert_eq!(paragraphs(fragments(&refs)).len(), 2);
    }
}
