use crate::model::{Block, DocumentIr, Paragraph};

/// PDF에서 온 글자가 Markdown 서식이나 HTML 태그로 해석되지 않게 한다.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('*', "\\*").replace('_', "\\_").replace('<', "&lt;")
}

fn inline(p: &Paragraph) -> String {
    let mut out = String::new();
    for s in p.merged_spans() {
        let text = escape(&s.text);
        let core = text.trim();
        if core.is_empty() {
            out.push_str(&text);
            continue;
        }
        // 강조 기호는 공백 바깥에 붙어야 한다
        let lead = &text[..text.len() - text.trim_start().len()];
        let trail = &text[text.trim_end().len()..];
        let mark = match (s.bold, s.italic) {
            (true, true) => "***",
            (true, false) => "**",
            (false, true) => "*",
            _ => "",
        };
        out.push_str(lead);
        out.push_str(mark);
        out.push_str(core);
        out.push_str(mark);
        out.push_str(trail);
    }
    out
}

/// 반환: (Markdown 본문, 저장할 이미지 파일 목록 (이름, 데이터))
pub fn to_markdown<'a>(ir: &'a DocumentIr, image_dir: &str) -> (String, Vec<(String, &'a [u8])>) {
    let mut out = String::new();
    let mut images = Vec::new();
    for page in &ir.pages {
        let mut img_no = 0;
        for b in &page.blocks {
            match b {
                Block::Paragraph(p) => {
                    let plain = p.text();
                    if plain.is_empty() {
                        continue;
                    }
                    match p.heading_level {
                        Some(l) => out.push_str(&format!("{} {}\n\n", "#".repeat(l as usize), escape(&plain))),
                        None => {
                            let mut t = inline(p);
                            // 줄 맨 앞의 '#', '>' 등이 서식으로 해석되지 않게 한다
                            if t.starts_with(['#', '>', '+']) {
                                t.insert(0, '\\');
                            }
                            out.push_str(&t);
                            out.push_str("\n\n");
                        }
                    }
                }
                Block::Table(t) => {
                    for (i, row) in t.rows.iter().enumerate() {
                        let cells: Vec<String> = row.iter().map(|c| escape(c).replace('|', "\\|").replace('\n', "<br>")).collect();
                        out.push_str(&format!("| {} |\n", cells.join(" | ")));
                        if i == 0 {
                            out.push_str(&format!("|{}\n", " --- |".repeat(row.len())));
                        }
                    }
                    out.push('\n');
                }
                Block::Image(img) => {
                    img_no += 1;
                    let ext = if img.ext == "jpeg" { "jpg" } else { img.ext };
                    let name = format!("p{}_{}.{}", page.index + 1, img_no, ext);
                    out.push_str(&format!("![]({}/{})\n\n", image_dir.replace(' ', "%20"), name));
                    images.push((name, img.data.as_slice()));
                }
            }
        }
    }
    let mut s = out.trim_end().to_string();
    s.push('\n');
    (s, images)
}
