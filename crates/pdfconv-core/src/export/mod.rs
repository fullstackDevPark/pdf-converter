//! IR → 각 출력 형식.

pub mod csv;
pub mod docx;
pub mod html;
pub mod image;
pub mod markdown;
pub mod pptx;
pub mod searchable;
pub mod text;
pub mod xlsx;

use crate::model::{Block, DocumentIr, Table};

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
