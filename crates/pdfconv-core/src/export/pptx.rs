//! 최소 PPTX(OOXML) 작성기. 페이지 1장 = 슬라이드 1장.
//! 필요한 요소(슬라이드, 텍스트 상자, 그림)만 직접 XML로 쓴다.

use std::io::{Seek, Write};

use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::model::{Block, DocumentIr, Rect};
use crate::{Error, Result};

/// 1pt = 12700 EMU
const EMU_PER_PT: f32 = 12700.0;

fn emu(pt: f32) -> i64 {
    (pt * EMU_PER_PT).round() as i64
}

pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // XML 1.0에서 허용되지 않는 제어 문자는 버린다
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            '\u{FFFE}' | '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// 슬라이드 배경으로 쓸 페이지 렌더 이미지 (원본 그대로 모드)
pub struct PageBackground {
    pub jpeg: Vec<u8>,
}

/// `backgrounds`가 Some이면 각 슬라이드에 페이지 이미지를 깔고 텍스트는 넣지 않는다.
pub fn write_pptx<W: Write + Seek>(w: W, doc: &DocumentIr, backgrounds: Option<&[PageBackground]>) -> Result<()> {
    let mut zip = ZipWriter::new(w);
    let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    let (mut slide_w, mut slide_h) = doc.pages.first().map_or((720.0, 540.0), |p| (p.width.max(1.0), p.height.max(1.0)));
    // PowerPoint가 받는 슬라이드 크기는 1~56인치. 벗어나면 비율을 유지한 채 맞춘다 (내용은 페이지별 배율로 따라간다)
    const MIN_PT: f32 = 72.0;
    const MAX_PT: f32 = 56.0 * 72.0;
    let mut k = 1.0f32;
    if slide_w.min(slide_h) < MIN_PT {
        k = MIN_PT / slide_w.min(slide_h);
    }
    if slide_w.max(slide_h) * k > MAX_PT {
        k = MAX_PT / slide_w.max(slide_h);
    }
    slide_w = (slide_w * k).clamp(MIN_PT, MAX_PT);
    slide_h = (slide_h * k).clamp(MIN_PT, MAX_PT);
    let n = doc.pages.len();

    let put = |zip: &mut ZipWriter<W>, name: &str, body: &str| -> Result<()> {
        zip.start_file(name, opt).map_err(Error::zip)?;
        zip.write_all(body.as_bytes())?;
        Ok(())
    };

    // [Content_Types].xml
    let mut ct = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="jpeg" ContentType="image/jpeg"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>"#,
    );
    for i in 1..=n {
        ct.push_str(&format!(
            r#"<Override PartName="/ppt/slides/slide{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>"#
        ));
    }
    ct.push_str("</Types>");
    put(&mut zip, "[Content_Types].xml", &ct)?;

    put(
        &mut zip,
        "_rels/.rels",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#,
    )?;

    // presentation.xml : rId1 = master, rId2 = theme, rId(2+i) = slide i
    let mut pres = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>"#,
    );
    for i in 1..=n {
        pres.push_str(&format!(r#"<p:sldId id="{}" r:id="rId{}"/>"#, 255 + i, 2 + i));
    }
    pres.push_str(&format!(
        r#"</p:sldIdLst><p:sldSz cx="{}" cy="{}"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#,
        emu(slide_w),
        emu(slide_h)
    ));
    put(&mut zip, "ppt/presentation.xml", &pres)?;

    let mut pres_rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>"#,
    );
    for i in 1..=n {
        pres_rels.push_str(&format!(
            r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{i}.xml"/>"#,
            2 + i
        ));
    }
    pres_rels.push_str("</Relationships>");
    put(&mut zip, "ppt/_rels/presentation.xml.rels", &pres_rels)?;

    put(&mut zip, "ppt/theme/theme1.xml", THEME)?;
    put(&mut zip, "ppt/slideMasters/slideMaster1.xml", MASTER)?;
    put(
        &mut zip,
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/></Relationships>"#,
    )?;
    put(&mut zip, "ppt/slideLayouts/slideLayout1.xml", LAYOUT)?;
    put(
        &mut zip,
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/></Relationships>"#,
    )?;

    let mut media_no = 0usize;
    for (si, page) in doc.pages.iter().enumerate() {
        let i = si + 1;
        // 페이지 크기가 첫 페이지와 다르면 슬라이드에 맞게 비율 축소
        let scale = (slide_w / page.width).min(slide_h / page.height);
        let ox = (slide_w - page.width * scale) / 2.0;
        let oy = (slide_h - page.height * scale) / 2.0;
        let place = |r: &Rect| -> (i64, i64, i64, i64) {
            (
                emu(ox + r.x0 * scale),
                emu(oy + r.y0 * scale),
                emu(r.width() * scale).max(1),
                emu(r.height() * scale).max(1),
            )
        };

        let mut st = Slide {
            shapes: String::new(),
            rels: String::from(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>"#,
            ),
            media: Vec::new(),
            shape_id: 2,
            rel_id: 2,
        };

        if let Some(bgs) = backgrounds {
            if let Some(bg) = bgs.get(si) {
                let full = Rect::new(0.0, 0.0, page.width, page.height);
                st.add_pic(&mut media_no, &bg.jpeg, "jpeg", place(&full));
            }
        } else {
            // 그림을 먼저 깔고 그 위에 텍스트
            for b in &page.blocks {
                if let Block::Image(img) = b {
                    st.add_pic(&mut media_no, &img.data, img.ext, place(&img.bbox));
                }
            }
            for b in &page.blocks {
                match b {
                    Block::Paragraph(p) => {
                        let mut runs = String::new();
                        for s in p.merged_spans() {
                            runs.push_str(&format!(
                                r#"<a:r><a:rPr lang="ko-KR" sz="{}"{}{} dirty="0"/><a:t>{}</a:t></a:r>"#,
                                ((s.font_size * scale * 100.0).round() as i64).clamp(100, 400000),
                                if s.bold || p.heading_level.is_some() { r#" b="1""# } else { "" },
                                if s.italic { r#" i="1""# } else { "" },
                                xml_escape(&s.text)
                            ));
                        }
                        if runs.is_empty() {
                            continue;
                        }
                        // 글꼴 차이로 줄이 넘치지 않도록 상자 폭에 여유를 준다
                        let mut r = p.bbox;
                        r.x1 = (r.x1 + r.width() * 0.08 + 4.0).min(page.width);
                        let pos = place(&r);
                        st.shapes.push_str(&text_box(st.shape_id, pos, &format!("<a:p>{runs}</a:p>")));
                        st.shape_id += 1;
                    }
                    Block::Table(t) => {
                        st.shapes.push_str(&table_frame(st.shape_id, place(&t.bbox), &t.rows, scale));
                        st.shape_id += 1;
                    }
                    Block::Image(_) => {}
                }
            }
        }
        st.rels.push_str("</Relationships>");
        let Slide { shapes, rels, media, .. } = st;

        let slide = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#
        );
        zip.start_file(format!("ppt/slides/slide{i}.xml"), opt).map_err(Error::zip)?;
        zip.write_all(slide.as_bytes())?;
        zip.start_file(format!("ppt/slides/_rels/slide{i}.xml.rels"), opt).map_err(Error::zip)?;
        zip.write_all(rels.as_bytes())?;
        for (name, data) in media {
            zip.start_file(format!("ppt/media/{name}"), stored).map_err(Error::zip)?;
            zip.write_all(data)?;
        }
    }

    zip.finish().map_err(Error::zip)?;
    Ok(())
}

struct Slide<'a> {
    shapes: String,
    rels: String,
    media: Vec<(String, &'a [u8])>,
    shape_id: u32,
    rel_id: u32,
}

impl<'a> Slide<'a> {
    fn add_pic(&mut self, media_no: &mut usize, data: &'a [u8], ext: &str, pos: (i64, i64, i64, i64)) {
        *media_no += 1;
        let name = format!("image{media_no}.{ext}");
        let (shape_id, rel_id) = (self.shape_id, self.rel_id);
        self.rels.push_str(&format!(
            r#"<Relationship Id="rId{rel_id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/{name}"/>"#
        ));
        self.shapes.push_str(&format!(
            r#"<p:pic><p:nvPicPr><p:cNvPr id="{shape_id}" name="Picture {shape_id}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId{rel_id}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
            pos.0, pos.1, pos.2, pos.3
        ));
        self.media.push((name, data));
        self.shape_id += 1;
        self.rel_id += 1;
    }
}

fn text_box(id: u32, pos: (i64, i64, i64, i64), paragraphs: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="TextBox {id}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap="square" lIns="0" tIns="0" rIns="0" bIns="0" rtlCol="0"><a:noAutofit/></a:bodyPr><a:lstStyle/>{paragraphs}</p:txBody></p:sp>"#,
        pos.0, pos.1, pos.2, pos.3
    )
}

fn table_frame(id: u32, pos: (i64, i64, i64, i64), rows: &[Vec<String>], scale: f32) -> String {
    let cols = rows.first().map_or(0, |r| r.len()).max(1);
    let nrows = rows.len().max(1);
    let row_h = pos.3 / nrows as i64;
    // 열 폭은 내용 길이에 비례 (한글·한자는 2칸으로 계산)
    let weight = |s: &str| s.split('\n').map(|l| l.chars().map(|c| if crate::model::is_cjk(c) { 2 } else { 1 }).sum::<usize>()).max().unwrap_or(0);
    let weights: Vec<f32> = (0..cols).map(|c| rows.iter().map(|r| r.get(c).map_or(0, |s| weight(s))).max().unwrap_or(0) as f32 + 2.0).collect();
    let total: f32 = weights.iter().sum();
    let widths: Vec<i64> = weights.iter().map(|w| (pos.2 as f32 * w / total) as i64).collect();
    // 글자 크기: 행 높이와 가장 빽빽한 열에 맞춘다 (5~11pt)
    let by_height = (row_h as f32 / EMU_PER_PT) * 0.5;
    let by_width = (pos.2 as f32 / EMU_PER_PT - 6.0 * cols as f32) / total.max(1.0) / 0.55;
    let sz = (((by_height.min(by_width).clamp(5.0, 11.0) * scale.min(1.0)) * 100.0).round() as i64).clamp(100, 400000);
    let mut grid = String::new();
    for w in &widths {
        grid.push_str(&format!(r#"<a:gridCol w="{w}"/>"#));
    }
    let mut body = String::new();
    for row in rows {
        body.push_str(&format!(r#"<a:tr h="{row_h}">"#));
        for cell in row {
            let paras: String = cell
                .split('\n')
                .map(|l| format!(r#"<a:p><a:r><a:rPr lang="ko-KR" sz="{sz}" dirty="0"/><a:t>{}</a:t></a:r></a:p>"#, xml_escape(l)))
                .collect();
            body.push_str(&format!(
                r#"<a:tc><a:txBody><a:bodyPr/><a:lstStyle/>{paras}</a:txBody><a:tcPr marL="25400" marR="25400" marT="6350" marB="6350">{b}</a:tcPr></a:tc>"#,
                b = CELL_BORDERS
            ));
        }
        body.push_str("</a:tr>");
    }
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="Table {id}"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr/><a:tblGrid>{grid}</a:tblGrid>{body}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#,
        pos.0, pos.1, pos.2, pos.3
    )
}

const CELL_BORDERS: &str = r#"<a:lnL w="6350"><a:solidFill><a:srgbClr val="808080"/></a:solidFill></a:lnL><a:lnR w="6350"><a:solidFill><a:srgbClr val="808080"/></a:solidFill></a:lnR><a:lnT w="6350"><a:solidFill><a:srgbClr val="808080"/></a:solidFill></a:lnT><a:lnB w="6350"><a:solidFill><a:srgbClr val="808080"/></a:solidFill></a:lnB><a:noFill/>"#;

const MASTER: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr></p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#;

const LAYOUT: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" type="blank" preserve="1"><p:cSld name="Blank"><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#;

const THEME: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Office"><a:themeElements><a:clrScheme name="Office"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="44546A"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2><a:accent3><a:srgbClr val="A5A5A5"/></a:accent3><a:accent4><a:srgbClr val="FFC000"/></a:accent4><a:accent5><a:srgbClr val="5B9BD5"/></a:accent5><a:accent6><a:srgbClr val="70AD47"/></a:accent6><a:hlink><a:srgbClr val="0563C1"/></a:hlink><a:folHlink><a:srgbClr val="954F72"/></a:folHlink></a:clrScheme><a:fontScheme name="Office"><a:majorFont><a:latin typeface="Calibri"/><a:ea typeface="맑은 고딕"/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:ea typeface="맑은 고딕"/><a:cs typeface=""/></a:minorFont></a:fontScheme><a:fmtScheme name="Office"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln w="6350"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="12700"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="19050"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#;
