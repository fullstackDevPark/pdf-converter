use std::path::Path;

use docx_rs::*;

use crate::model::{Block, DocumentIr, Paragraph as IrParagraph};
use crate::{Error, Result};

const TWIPS_PER_PT: f32 = 20.0;
const EMU_PER_PT: f32 = 12700.0;

fn runs(p: &IrParagraph, force_bold: bool) -> Vec<Run> {
    p.merged_spans()
        .into_iter()
        .map(|s| {
            // 글꼴 크기 단위는 half-point
            let mut r = Run::new().add_text(s.text).size(((s.font_size * 2.0).round() as usize).clamp(8, 400));
            if s.bold || force_bold {
                r = r.bold();
            }
            if s.italic {
                r = r.italic();
            }
            r
        })
        .collect()
}

/// 흐름형(편집하기 쉬운) Word 문서. 페이지 크기와 여백은 첫 페이지 기준.
pub fn write_docx(path: &Path, ir: &DocumentIr) -> Result<()> {
    let (pw, ph) = ir.pages.first().map_or((595.0, 842.0), |p| (p.width, p.height));
    // 내용이 차지하는 영역에서 여백을 어림한다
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
    let (left, right) = (m(left, pw / 3.0), m(right, pw / 3.0));
    let (top, bottom) = (m(top, ph / 4.0), m(bottom, ph / 4.0));
    let content_w = (pw - left - right).max(72.0);

    let tw = |pt: f32| (pt * TWIPS_PER_PT).round() as i32;
    let mut docx = Docx::new()
        .page_size(tw(pw) as u32, tw(ph) as u32)
        .page_margin(PageMargin::new().left(tw(left)).right(tw(right)).top(tw(top)).bottom(tw(bottom)).header(tw(top / 2.0)).footer(tw(bottom / 2.0)));
    if pw > ph {
        docx = docx.page_orient(PageOrientationType::Landscape);
    }
    for l in 1..=3 {
        docx = docx.add_style(Style::new(format!("Heading{l}"), StyleType::Paragraph).name(format!("heading {l}")));
    }

    for (pi, page) in ir.pages.iter().enumerate() {
        let mut break_pending = pi > 0;
        for b in &page.blocks {
            match b {
                Block::Paragraph(p) => {
                    let rs = runs(p, p.heading_level.is_some());
                    if rs.is_empty() {
                        continue;
                    }
                    let mut para = Paragraph::new();
                    if let Some(l) = p.heading_level {
                        para = para.style(&format!("Heading{l}")).outline_lvl(l as usize - 1);
                    }
                    if break_pending {
                        para = para.page_break_before(true);
                        break_pending = false;
                    }
                    for r in rs {
                        para = para.add_run(r);
                    }
                    docx = docx.add_paragraph(para);
                }
                Block::Table(t) => {
                    if break_pending {
                        docx = docx.add_paragraph(Paragraph::new().add_run(Run::new().add_break(BreakType::Page)));
                        break_pending = false;
                    }
                    let cols = t.cols().max(1);
                    let table_w = t.bbox.width().clamp(72.0, content_w);
                    let col_w = (table_w / cols as f32 * TWIPS_PER_PT) as usize;
                    let rows: Vec<TableRow> = t
                        .rows
                        .iter()
                        .map(|row| {
                            TableRow::new(
                                row.iter()
                                    .map(|c| {
                                        let mut cell = TableCell::new().width(col_w, WidthType::Dxa);
                                        for line in c.split('\n') {
                                            cell = cell.add_paragraph(Paragraph::new().add_run(Run::new().add_text(line).size(18)));
                                        }
                                        cell
                                    })
                                    .collect(),
                            )
                        })
                        .collect();
                    docx = docx.add_table(Table::new(rows).set_grid(vec![col_w; cols]));
                    docx = docx.add_paragraph(Paragraph::new());
                }
                Block::Image(img) => {
                    // 본문 폭을 넘지 않게 비율 축소
                    let scale = (content_w / img.bbox.width().max(1.0)).min(1.0);
                    let (w, h) = (img.bbox.width() * scale, img.bbox.height() * scale);
                    let pic = Pic::new(&img.data).size((w * EMU_PER_PT) as u32, (h * EMU_PER_PT) as u32);
                    let mut para = Paragraph::new().add_run(Run::new().add_image(pic));
                    if break_pending {
                        para = para.page_break_before(true);
                        break_pending = false;
                    }
                    docx = docx.add_paragraph(para);
                }
            }
        }
        // 내용이 없는 페이지도 쪽 수를 유지한다
        if break_pending {
            docx = docx.add_paragraph(Paragraph::new().add_run(Run::new().add_break(BreakType::Page)));
        }
    }

    let file = std::fs::File::create(path)?;
    docx.build().pack(file).map_err(Error::zip)?;
    Ok(())
}
