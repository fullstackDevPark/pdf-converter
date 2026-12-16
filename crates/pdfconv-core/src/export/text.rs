use crate::model::{Block, DocumentIr};

pub fn to_text(ir: &DocumentIr) -> String {
    let mut out = String::new();
    for page in &ir.pages {
        for b in &page.blocks {
            match b {
                Block::Paragraph(p) => {
                    let t = p.text();
                    if !t.is_empty() {
                        out.push_str(&t);
                        out.push_str("\n\n");
                    }
                }
                Block::Table(t) => {
                    for row in &t.rows {
                        let cells: Vec<String> = row.iter().map(|c| c.replace('\n', " ")).collect();
                        out.push_str(&cells.join("\t"));
                        out.push('\n');
                    }
                    out.push('\n');
                }
                Block::Image(_) => {}
            }
        }
    }
    let trimmed = out.trim_end();
    let mut s = trimmed.to_string();
    s.push('\n');
    s
}
