//! 표 검출. 괘선 기반(lattice)을 우선하고, 괘선이 없으면 열 정렬 기반(stream)으로 보조한다.

use super::text::{fragments, rows_of, Fragment};
use crate::model::{Rect, Table};
use crate::pdf::{Glyph, HLine, VLine};

const TOL: f32 = 2.5;

#[derive(Debug, Clone)]
pub struct Grid {
    pub bbox: Rect,
    pub xs: Vec<f32>,
    pub ys: Vec<f32>,
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// 가까운 값끼리 묶어 대표값(평균) 목록을 만든다.
fn cluster(mut values: Vec<f32>, tol: f32) -> Vec<f32> {
    values.sort_by(|a, b| a.total_cmp(b));
    let mut out: Vec<(f32, usize)> = Vec::new();
    for v in values {
        match out.last_mut() {
            Some((sum, n)) if v - *sum / *n as f32 <= tol => {
                *sum += v;
                *n += 1;
            }
            _ => out.push((v, 1)),
        }
    }
    out.into_iter().map(|(s, n)| s / n as f32).collect()
}

/// 서로 교차하는 수평·수직선 묶음에서 격자를 찾는다.
pub fn detect_lattice(h: &[HLine], v: &[VLine]) -> Vec<Grid> {
    if h.len() < 2 || v.len() < 2 || h.len() > 3000 || v.len() > 3000 {
        return Vec::new();
    }
    let nh = h.len();
    let mut parent: Vec<usize> = (0..nh + v.len()).collect();
    for (i, hl) in h.iter().enumerate() {
        for (j, vl) in v.iter().enumerate() {
            let crosses = vl.x >= hl.x0 - TOL && vl.x <= hl.x1 + TOL && hl.y >= vl.y0 - TOL && hl.y <= vl.y1 + TOL;
            if crosses {
                let (a, b) = (find(&mut parent, i), find(&mut parent, nh + j));
                if a != b {
                    parent[a] = b;
                }
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, (Vec<&HLine>, Vec<&VLine>)> = Default::default();
    for (i, hl) in h.iter().enumerate() {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().0.push(hl);
    }
    for (j, vl) in v.iter().enumerate() {
        let r = find(&mut parent, nh + j);
        groups.entry(r).or_default().1.push(vl);
    }

    let mut grids = Vec::new();
    for (_, (hs, vs)) in groups {
        if hs.len() < 2 || vs.len() < 2 {
            continue;
        }
        let mut xs: Vec<f32> = vs.iter().map(|l| l.x).collect();
        let mut ys: Vec<f32> = hs.iter().map(|l| l.y).collect();
        // 바깥 테두리가 한쪽 방향 선으로만 그려진 표: 선의 끝점을 경계로 추가
        xs.push(hs.iter().map(|l| l.x0).fold(f32::MAX, f32::min));
        xs.push(hs.iter().map(|l| l.x1).fold(f32::MIN, f32::max));
        ys.push(vs.iter().map(|l| l.y0).fold(f32::MAX, f32::min));
        ys.push(vs.iter().map(|l| l.y1).fold(f32::MIN, f32::max));
        let xs = cluster(xs, TOL * 2.0);
        let ys = cluster(ys, TOL * 2.0);
        // 열이 하나뿐인 격자는 표가 아니라 테두리 상자일 가능성이 높다 (본문 전체를 셀 하나로 삼키지 않도록)
        if xs.len() < 3 || ys.len() < 2 {
            continue;
        }
        let bbox = Rect::new(xs[0], ys[0], *xs.last().unwrap(), *ys.last().unwrap());
        grids.push(Grid { bbox, xs, ys });
    }
    grids.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0));
    grids
}

fn interval(edges: &[f32], v: f32) -> Option<usize> {
    if v < edges[0] - TOL || v > edges[edges.len() - 1] + TOL {
        return None;
    }
    let i = edges.partition_point(|&e| e <= v);
    Some(i.saturating_sub(1).min(edges.len() - 2))
}

fn cell_text(glyphs: &[&Glyph]) -> String {
    let rows = rows_of(fragments(glyphs));
    rows.iter()
        .map(|row| row.iter().map(|f| f.text()).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 격자에 글자를 채워 표를 만든다. `used[i]`에 표가 가져간 글자를 표시한다.
/// 내용이 거의 없는 격자(장식 테두리 등)는 None.
pub fn fill_grid(grid: &Grid, glyphs: &[Glyph], used: &mut [bool]) -> Option<Table> {
    let (ncols, nrows) = (grid.xs.len() - 1, grid.ys.len() - 1);
    let mut cells: Vec<Vec<Vec<&Glyph>>> = vec![vec![Vec::new(); ncols]; nrows];
    let mut taken = Vec::new();
    for (i, g) in glyphs.iter().enumerate() {
        if used[i] {
            continue;
        }
        let (cx, cy) = (g.rect.center_x(), g.rect.center_y());
        if g.rect.width() <= 0.0 && g.rect.height() <= 0.0 {
            continue;
        }
        if let (Some(c), Some(r)) = (interval(&grid.xs, cx), interval(&grid.ys, cy)) {
            cells[r][c].push(g);
            taken.push(i);
        }
    }
    let mut rows: Vec<Vec<String>> = cells.iter().map(|row| row.iter().map(|c| cell_text(c)).collect()).collect();
    // 완전히 빈 행·열 제거
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    if rows.is_empty() {
        return None;
    }
    let keep: Vec<bool> = (0..ncols).map(|c| rows.iter().any(|r| !r[c].is_empty())).collect();
    for r in &mut rows {
        let mut c = 0;
        r.retain(|_| {
            c += 1;
            keep[c - 1]
        });
    }
    let filled = rows.iter().flatten().filter(|c| !c.is_empty()).count();
    if filled < 2 || rows[0].len() < 2 {
        return None;
    }
    for i in taken {
        used[i] = true;
    }
    Some(Table { bbox: grid.bbox, rows })
}

/// 괘선 없는 표: 여러 조각으로 나뉜 줄이 연속되고 열 위치가 맞으면 표로 본다.
/// 반환: (표, 표에 쓰인 조각 인덱스)
pub fn detect_stream(frags: &[Fragment], page_width: f32) -> Vec<(Table, Vec<usize>)> {
    // 원래 인덱스를 유지하며 행으로 묶는다
    let mut order: Vec<usize> = (0..frags.len()).collect();
    order.sort_by(|&a, &b| frags[a].rect.center_y().total_cmp(&frags[b].rect.center_y()));
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut row_cy = 0.0f32;
    let mut row_h = 0.0f32;
    for i in order {
        let (cy, h) = (frags[i].rect.center_y(), frags[i].rect.height().max(1.0));
        if !rows.is_empty() && (cy - row_cy).abs() < 0.5 * row_h.min(h) {
            rows.last_mut().unwrap().push(i);
            row_h = row_h.max(h);
        } else {
            rows.push(vec![i]);
            row_cy = cy;
            row_h = h;
        }
    }
    for r in &mut rows {
        r.sort_by(|&a, &b| frags[a].rect.x0.total_cmp(&frags[b].rect.x0));
    }

    let mut out = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let k = rows[i].len();
        if k < 2 {
            i += 1;
            continue;
        }
        // 열 범위 (x0 최소, x1 최대)
        let mut cols: Vec<(f32, f32)> = rows[i].iter().map(|&f| (frags[f].rect.x0, frags[f].rect.x1)).collect();
        let mut assigned: Vec<Vec<Option<usize>>> = vec![rows[i].iter().map(|&f| Some(f)).collect()];
        let mut last_y1 = rows[i].iter().map(|&f| frags[f].rect.y1).fold(f32::MIN, f32::max);
        let mut j = i + 1;
        while j < rows.len() {
            let row = &rows[j];
            let h = frags[row[0]].rect.height().max(1.0);
            let y0 = row.iter().map(|&f| frags[f].rect.y0).fold(f32::MAX, f32::min);
            if row.len() < 2 || row.len() > k || y0 - last_y1 > 2.5 * h {
                break;
            }
            // 각 조각을 겹치는 열 하나에 배정
            let mut slots: Vec<Option<usize>> = vec![None; k];
            let mut ok = true;
            for &f in row {
                let r = &frags[f].rect;
                let hits: Vec<usize> = (0..k).filter(|&c| r.x0 < cols[c].1 && cols[c].0 < r.x1).collect();
                if hits.len() != 1 || slots[hits[0]].is_some() {
                    ok = false;
                    break;
                }
                slots[hits[0]] = Some(f);
            }
            if !ok {
                break;
            }
            // 열 범위를 넓혀도 이웃 열과 겹치지 않아야 한다
            let mut next = cols.clone();
            for (c, s) in slots.iter().enumerate() {
                if let Some(f) = s {
                    next[c] = (next[c].0.min(frags[*f].rect.x0), next[c].1.max(frags[*f].rect.x1));
                }
            }
            if next.windows(2).any(|w| w[0].1 >= w[1].0) {
                break;
            }
            cols = next;
            last_y1 = row.iter().map(|&f| frags[f].rect.y1).fold(f32::MIN, f32::max);
            assigned.push(slots);
            j += 1;
        }

        let n = assigned.len();
        let used: Vec<usize> = assigned.iter().flatten().flatten().copied().collect();
        let avg_len = used.iter().map(|&f| frags[f].text().chars().count()).sum::<usize>() as f32 / used.len().max(1) as f32;
        // 2열은 2단 본문과 헷갈리기 쉬우므로 더 엄격하게
        // 열 하나가 페이지 폭의 30%를 넘으면 표가 아니라 다단 본문으로 본다
        let wide = cols.iter().any(|(x0, x1)| x1 - x0 > 0.3 * page_width);
        let accept = !wide && if k >= 3 { n >= 3 && avg_len <= 40.0 } else { n >= 4 && avg_len <= 25.0 };
        if accept {
            let mut bbox = frags[used[0]].rect;
            for &f in &used {
                bbox = bbox.union(&frags[f].rect);
            }
            let table_rows = assigned
                .iter()
                .map(|slots| slots.iter().map(|s| s.map(|f| frags[f].text()).unwrap_or_default()).collect())
                .collect();
            out.push((Table { bbox, rows: table_rows }, used));
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyphs(text: &str, x: f32, y: f32) -> Vec<Glyph> {
        text.chars()
            .enumerate()
            .map(|(i, ch)| Glyph { ch, rect: Rect::new(x + i as f32 * 6.0, y, x + i as f32 * 6.0 + 6.0, y + 12.0), size: 12.0, bold: false, italic: false })
            .collect()
    }

    #[test]
    fn lattice_two_by_two() {
        let h: Vec<HLine> = [100.0, 120.0, 140.0].iter().map(|&y| HLine { y, x0: 50.0, x1: 250.0 }).collect();
        let v: Vec<VLine> = [50.0, 150.0, 250.0].iter().map(|&x| VLine { x, y0: 100.0, y1: 140.0 }).collect();
        let grids = detect_lattice(&h, &v);
        assert_eq!(grids.len(), 1);
        let mut g = Vec::new();
        g.extend(glyphs("a", 60.0, 104.0));
        g.extend(glyphs("b", 160.0, 104.0));
        g.extend(glyphs("c", 60.0, 124.0));
        g.extend(glyphs("d", 160.0, 124.0));
        g.extend(glyphs("outside", 60.0, 300.0));
        let mut used = vec![false; g.len()];
        let t = fill_grid(&grids[0], &g, &mut used).unwrap();
        assert_eq!(t.rows, vec![vec!["a", "b"], vec!["c", "d"]]);
        assert_eq!(used.iter().filter(|u| **u).count(), 4);
    }

    #[test]
    fn stream_three_columns() {
        let mut g = Vec::new();
        for (r, row) in [["name", "qty", "price"], ["apple", "3", "100"], ["pear", "12", "250"]].iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                g.extend(glyphs(cell, 50.0 + c as f32 * 150.0, 100.0 + r as f32 * 16.0));
            }
        }
        let refs: Vec<&Glyph> = g.iter().collect();
        let frags = fragments(&refs);
        let tables = detect_stream(&frags, 595.0);
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].0.rows[2], vec!["pear", "12", "250"]);
    }
}
