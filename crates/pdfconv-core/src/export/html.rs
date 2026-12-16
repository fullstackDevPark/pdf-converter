use base64::Engine as _;

use crate::model::{Block, DocumentIr};

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// 이미지를 base64로 내장한 단일 HTML 파일
pub fn to_html(ir: &DocumentIr, title: &str) -> String {
    let mut out = String::new();
    out.push_str("<!DOCTYPE html>\n<html lang=\"ko\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    out.push_str(&format!("<title>{}</title>\n", escape(title)));
    out.push_str("<style>\nbody{max-width:820px;margin:2rem auto;padding:0 1rem;line-height:1.7;font-family:system-ui,-apple-system,\"Malgun Gothic\",\"Apple SD Gothic Neo\",sans-serif;color:#1a1a1a}\nsection.page{padding-bottom:1.5rem;margin-bottom:1.5rem;border-bottom:1px solid #ddd}\nsection.page:last-child{border-bottom:0}\ntable{border-collapse:collapse;margin:1rem 0}\ntd,th{border:1px solid #999;padding:.3rem .6rem;vertical-align:top}\nimg{max-width:100%;height:auto}\n</style>\n</head>\n<body>\n");
    for page in &ir.pages {
        out.push_str(&format!("<section class=\"page\" data-page=\"{}\">\n", page.index + 1));
        for b in &page.blocks {
            match b {
                Block::Paragraph(p) => {
                    if let Some(l) = p.heading_level {
                        out.push_str(&format!("<h{l}>{}</h{l}>\n", escape(&p.text())));
                        continue;
                    }
                    let mut body = String::new();
                    for s in p.merged_spans() {
                        let mut t = escape(&s.text);
                        if s.italic {
                            t = format!("<i>{t}</i>");
                        }
                        if s.bold {
                            t = format!("<b>{t}</b>");
                        }
                        body.push_str(&t);
                    }
                    if !body.is_empty() {
                        out.push_str(&format!("<p>{body}</p>\n"));
                    }
                }
                Block::Table(t) => {
                    out.push_str("<table>\n");
                    for row in &t.rows {
                        out.push_str("<tr>");
                        for c in row {
                            out.push_str(&format!("<td>{}</td>", escape(c).replace('\n', "<br>")));
                        }
                        out.push_str("</tr>\n");
                    }
                    out.push_str("</table>\n");
                }
                Block::Image(img) => {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&img.data);
                    out.push_str(&format!(
                        "<p><img alt=\"\" width=\"{}\" src=\"data:image/{};base64,{}\"></p>\n",
                        (img.bbox.width() * 96.0 / 72.0).round().max(1.0),
                        img.ext,
                        b64
                    ));
                }
            }
        }
        out.push_str("</section>\n");
    }
    out.push_str("</body>\n</html>\n");
    out
}
