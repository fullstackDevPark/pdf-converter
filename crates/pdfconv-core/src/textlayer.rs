//! OCR로 찾은 글자만 담은 한 쪽짜리 PDF. 원본 페이지 위에 얹어 검색과 복사를 할 수 있게 한다.
//!
//! 구조는 Tesseract의 PDF 출력과 같다. 모양이 없는 글꼴을 보이지 않는 모드로 쓰고, 글자 코드는 UTF-16 그대로 쓴다.
//! Tesseract가 만든 PDF를 쓰지 않는 이유는 한글 단어를 음절 조각마다 띄어 써서 단어 검색이 되지 않기 때문이다.

use std::fmt::Write as _;
use std::io::Write as _;

use crate::ocr::Words;
use crate::Result;

const FONT: &[u8] = include_bytes!("../assets/glyphless.ttf");

/// 모든 코드를 같은 유니코드로 잇는 ToUnicode 표
const TO_UNICODE: &str = "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n\
1 beginbfrange\n<0000> <FFFF> <0000>\nendbfrange\n\
endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n";

/// `width`×`height` pt 페이지. 줄 좌표는 왼쪽 위 원점의 pt.
pub fn build(width: f32, height: f32, lines: &[Words]) -> Result<Vec<u8>> {
    let content = content(height, lines);
    // 모든 글자가 글꼴의 유일한 글리프(1번)를 가리킨다
    let gids: Vec<u8> = [0u8, 1].repeat(0x10000);

    let objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width:.3} {height:.3}] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>").into_bytes(),
        stream("", content.as_bytes())?,
        b"<< /Type /Font /Subtype /Type0 /BaseFont /GlyphLessFont /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 9 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /GlyphLessFont /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 7 0 R /CIDToGIDMap 8 0 R /DW 500 >>".to_vec(),
        b"<< /Type /FontDescriptor /FontName /GlyphLessFont /Flags 5 /FontBBox [0 0 500 1000] /ItalicAngle 0 /Ascent 1000 /Descent -1 /CapHeight 1000 /StemV 80 /FontFile2 10 0 R >>".to_vec(),
        stream("", &gids)?,
        stream("", TO_UNICODE.as_bytes())?,
        stream(&format!("/Length1 {} ", FONT.len()), FONT)?,
    ];

    let mut out = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        writeln!(out, "{} 0 obj", i + 1)?;
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    write!(out, "xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1)?;
    for o in &offsets {
        writeln!(out, "{o:010} 00000 n ")?;
    }
    writeln!(out, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF", objects.len() + 1)?;
    Ok(out)
}

fn stream(extra: &str, data: &[u8]) -> Result<Vec<u8>> {
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(data)?;
    let packed = enc.finish()?;
    let mut out = format!("<< {extra}/Filter /FlateDecode /Length {} >>\nstream\n", packed.len()).into_bytes();
    out.extend_from_slice(&packed);
    out.extend_from_slice(b"\nendstream");
    Ok(out)
}

fn content(page_height: f32, lines: &[Words]) -> String {
    // 3 Tr: 보이지 않는 글자
    let mut s = String::from("BT\n3 Tr\n");
    for words in lines {
        let Some((first, _)) = words.first() else { continue };
        let line = words.iter().fold(*first, |r, (w, _)| r.union(w));
        let mut heights: Vec<f32> = words.iter().map(|(w, _)| w.height()).collect();
        heights.sort_by(|a, b| a.total_cmp(b));
        let word_height = heights[heights.len() / 2];
        // 기울어진 줄은 상자가 높아지므로 단어마다 제 높이에 놓고, 아니면 줄 전체를 한 기준선에 맞춘다
        let level = line.height() <= word_height * 1.6;

        for (i, (rect, text)) in words.iter().enumerate() {
            let units: Vec<u16> = text.encode_utf16().collect();
            let (bottom, size) = if level { (line.y1, line.height()) } else { (rect.y1, rect.height()) };
            let size = size.max(1.0);
            // 글자 폭은 모두 0.5em. 단어가 제 상자를 꽉 채우도록 가로로 늘인다
            let stretch = 100.0 * rect.width().max(0.5) / (units.len() as f32 * 0.5 * size);
            let _ = write!(s, "/F1 {size:.2} Tf {stretch:.2} Tz 1 0 0 1 {:.2} {:.2} Tm <", rect.x0, page_height - bottom);
            for u in units {
                let _ = write!(s, "{u:04X}");
            }
            // 단어 사이의 공백
            s.push_str(if i + 1 < words.len() { "0020> Tj\n" } else { "> Tj\n" });
        }
    }
    s.push_str("ET\n");
    s
}
