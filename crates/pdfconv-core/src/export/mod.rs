//! IR → 각 출력 형식.

pub mod csv;
pub mod docx;
pub mod html;
pub mod hwpx;
pub mod image;
pub mod markdown;
pub mod pptx;
pub mod searchable;
pub mod text;
pub mod xlsx;

use crate::model::{Block, DocumentIr, Table};

/// 흐름형 문서의 용지와 여백(pt)
#[derive(Debug, Clone, Copy)]
pub(crate) struct PageLayout {
    pub width: f32,
    pub height: f32,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl PageLayout {
    pub fn content_width(&self) -> f32 {
        (self.width - self.left - self.right).max(72.0)
    }
    pub fn content_height(&self) -> f32 {
        (self.height - self.top - self.bottom).max(72.0)
    }
}

/// 용지는 첫 페이지 크기를 쓰고, 여백은 내용이 차지하는 영역에서 어림한다.
pub(crate) fn page_layout(ir: &DocumentIr) -> PageLayout {
    let (width, height) = ir.pages.first().map_or((595.0, 842.0), |p| (p.width, p.height));
    let (mut left, mut right, mut top, mut bottom) = (f32::MAX, f32::MAX, f32::MAX, f32::MAX);
    for page in &ir.pages {
        for b in &page.blocks {
            let r = b.bbox();
            left = left.min(r.x0);
            right = right.min(page.width - r.x1);
            top = top.min(r.y0);
            bottom = bottom.min(page.height - r.y1);
        }
    }
    // 아주 작은 페이지에서는 하한이 상한보다 클 수 있으므로 clamp 대신 순서대로 자른다
    let m = |v: f32, max: f32| if v == f32::MAX { 72.0f32.min(max) } else { v.max(28.0).min(max) };
    PageLayout { width, height, left: m(left, width / 3.0), right: m(right, width / 3.0), top: m(top, height / 4.0), bottom: m(bottom, height / 4.0) }
}

/// 문서의 모든 표: (1부터 시작하는 페이지 번호, 페이지 안 표 번호, 표)
pub fn tables_of(ir: &DocumentIr) -> Vec<(usize, usize, &Table)> {
    let mut out = Vec::new();
    for page in &ir.pages {
        let mut n = 0;
        for b in &page.blocks {
            if let Block::Table(t) = b {
                n += 1;
                out.push((page.index + 1, n, t));
            }
        }
    }
    out
}
