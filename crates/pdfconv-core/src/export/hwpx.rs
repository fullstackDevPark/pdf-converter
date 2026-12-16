//! IR → HWPX(한글). OWPML(KS X 6101) 패키지를 직접 쓴다.
//! 길이 단위는 HWPUNIT(1/100pt).

use std::fmt::Write as _;
use std::io::{Seek, Write};

use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use super::pptx::xml_escape;
use super::{page_layout, PageLayout};
use crate::model::{Block, DocumentIr, ImageBlock, Paragraph, Table};
use crate::{Error, Result};

const DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?>"#;
const NS: &str = r#"xmlns:ha="http://www.hancom.co.kr/hwpml/2011/app" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core" xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hpf="http://www.hancom.co.kr/schema/2011/hpf" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf/""#;

const LANGS: [&str; 7] = ["HANGUL", "LATIN", "HANJA", "JAPANESE", "OTHER", "SYMBOL", "USER"];
/// 글꼴 번호 (`fontfaces`에 넣는 순서)
const FONT_BODY: usize = 0;
const FONT_HEADING: usize = 1;

/// 문단 모양 번호. 0은 본문, 1~3은 개요 1~3이며 같은 번호의 스타일과 짝을 이룬다.
/// 4는 표 칸과 그림용으로, 앞뒤 간격이 없고 줄 간격이 그림 높이에 곱해지지 않는다.
const PARA_TIGHT: u8 = 4;

/// 표 안쪽 글자 크기(1/100pt)
const CELL_TEXT: u32 = 900;

fn hu(pt: f32) -> i64 {
    (pt * 100.0).round() as i64
}

/// 글자 모양. 본문에서 번호로 참조하므로 나온 순서대로 모아 `header.xml`에 쓴다.
#[derive(Clone, Copy, PartialEq)]
struct CharStyle {
    size: u32,
    bold: bool,
    italic: bool,
    font: usize,
}

struct CharStyles(Vec<CharStyle>);

impl CharStyles {
    fn new() -> Self {
        // 0번은 "바탕글" 스타일이 쓰는 기본 모양
        Self(vec![CharStyle { size: 1000, bold: false, italic: false, font: FONT_BODY }])
    }

    fn id(&mut self, style: CharStyle) -> usize {
        self.0.iter().position(|s| *s == style).unwrap_or_else(|| {
            self.0.push(style);
            self.0.len() - 1
        })
    }
}

struct Picture<'a> {
    name: String,
    image: &'a ImageBlock,
}

struct Body<'a> {
    xml: String,
    styles: CharStyles,
    pictures: Vec<Picture<'a>>,
    layout: PageLayout,
    /// 다음 문단 앞에서 쪽을 나눈다
    page_break: bool,
    /// 구역 설정은 첫 문단의 첫 run에 들어가야 한다
    section: Option<String>,
    next_id: u32,
}

impl<'a> Body<'a> {
    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    fn paragraph(&mut self, shape: u8, style: u8, runs: &str) {
        let id = self.id();
        let brk = u8::from(std::mem::take(&mut self.page_break));
        let section = self.section.take().unwrap_or_default();
        let _ = write!(
            self.xml,
            r#"<hp:p id="{id}" paraPrIDRef="{shape}" styleIDRef="{style}" pageBreak="{brk}" columnBreak="0" merged="0">{section}{runs}</hp:p>"#
        );
    }

    fn text(&mut self, p: &Paragraph) {
        let level = p.heading_level.unwrap_or(0).min(3);
        let mut runs = String::new();
        for s in p.merged_spans() {
            let style = CharStyle {
                size: ((s.font_size * 2.0).round() as u32 * 50).clamp(400, 20000),
                bold: s.bold || level > 0,
                italic: s.italic,
                font: if level > 0 { FONT_HEADING } else { FONT_BODY },
            };
            let _ = write!(runs, r#"<hp:run charPrIDRef="{}"><hp:t>{}</hp:t></hp:run>"#, self.styles.id(style), plain(&s.text));
        }
        if !runs.is_empty() {
            self.paragraph(level, level, &runs);
        }
    }

    fn table(&mut self, t: &Table) {
        let (rows, cols) = (t.rows.len(), t.cols());
        if rows == 0 || cols == 0 {
            return;
        }
        let width = hu(t.bbox.width().clamp(72.0, self.layout.content_width()));
        let cell_w = width / cols as i64;
        let cell_style = self.styles.id(CharStyle { size: CELL_TEXT, bold: false, italic: false, font: FONT_BODY });
        // 높이는 최솟값이며 한글이 내용에 맞춰 늘린다
        let heights: Vec<i64> =
            t.rows.iter().map(|r| r.iter().map(|c| c.split('\n').count()).max().unwrap_or(1) as i64 * i64::from(CELL_TEXT) * 14 / 10 + 282).collect();
        let total_h: i64 = heights.iter().sum();
        let id = self.id();
        let mut x = format!(
            r#"<hp:run charPrIDRef="0"><hp:tbl id="{id}" zOrder="{id}" numberingType="TABLE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="CELL" repeatHeader="0" rowCnt="{rows}" colCnt="{cols}" cellSpacing="0" borderFillIDRef="3" noAdjust="0"><hp:sz width="{}" widthRelTo="ABSOLUTE" height="{total_h}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="0" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="COLUMN" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="283" bottom="283"/><hp:inMargin left="510" right="510" top="141" bottom="141"/>"#,
            cell_w * cols as i64
        );
        for (r, row) in t.rows.iter().enumerate() {
            x.push_str("<hp:tr>");
            for (c, cell) in row.iter().enumerate() {
                x.push_str(r#"<hp:tc name="" header="0" hasMargin="0" protect="0" editable="0" dirty="0" borderFillIDRef="3"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="CENTER" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">"#);
                for line in cell.split('\n') {
                    let _ = write!(
                        x,
                        r#"<hp:p id="{}" paraPrIDRef="{PARA_TIGHT}" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="{cell_style}"><hp:t>{}</hp:t></hp:run></hp:p>"#,
                        self.id(),
                        plain(line)
                    );
                }
                let _ = write!(
                    x,
                    r#"</hp:subList><hp:cellAddr colAddr="{c}" rowAddr="{r}"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="{cell_w}" height="{}"/><hp:cellMargin left="510" right="510" top="141" bottom="141"/></hp:tc>"#,
                    heights[r]
                );
            }
            x.push_str("</hp:tr>");
        }
        x.push_str("</hp:tbl><hp:t/></hp:run>");
        self.paragraph(0, 0, &x);
    }

    fn image(&mut self, image: &'a ImageBlock) {
        let name = format!("image{}", self.pictures.len() + 1);
        let (bw, bh) = (image.bbox.width().max(1.0), image.bbox.height().max(1.0));
        // 본문 영역을 넘지 않게 비율 축소
        let scale = (self.layout.content_width() / bw).min(self.layout.content_height() * 0.98 / bh).min(1.0);
        let (w, h) = (hu(bw * scale).max(1), hu(bh * scale).max(1));
        // 원본 크기는 96DPI 기준 (1px = 75)
        let (pw, ph) = (i64::from(image.width_px) * 75, i64::from(image.height_px) * 75);
        let id = self.id();
        const UNIT: &str = r#"e1="1" e2="0" e3="0" e4="0" e5="1" e6="0""#;
        let run = format!(
            r#"<hp:run charPrIDRef="0"><hp:pic id="{id}" zOrder="{id}" numberingType="PICTURE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" href="" groupLevel="0" instid="{id}" reverse="0"><hp:offset x="0" y="0"/><hp:orgSz width="{w}" height="{h}"/><hp:curSz width="{w}" height="{h}"/><hp:flip horizontal="0" vertical="0"/><hp:rotationInfo angle="0" centerX="{}" centerY="{}" rotateimage="1"/><hp:renderingInfo><hc:transMatrix {UNIT}/><hc:scaMatrix {UNIT}/><hc:rotMatrix {UNIT}/></hp:renderingInfo><hc:img binaryItemIDRef="{name}" bright="0" contrast="0" effect="REAL_PIC" alpha="0"/><hp:imgRect><hc:pt0 x="0" y="0"/><hc:pt1 x="{w}" y="0"/><hc:pt2 x="{w}" y="{h}"/><hc:pt3 x="0" y="{h}"/></hp:imgRect><hp:imgClip left="0" right="{pw}" top="0" bottom="{ph}"/><hp:inMargin left="0" right="0" top="0" bottom="0"/><hp:imgDim dimwidth="{pw}" dimheight="{ph}"/><hp:effects/><hp:sz width="{w}" widthRelTo="ABSOLUTE" height="{h}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="COLUMN" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/></hp:pic><hp:t/></hp:run>"#,
            w / 2,
            h / 2
        );
        self.pictures.push(Picture { name, image });
        self.paragraph(PARA_TIGHT, 0, &run);
    }
}

/// `hp:t` 안에서는 탭과 줄바꿈이 별도 요소이므로 공백으로 바꾼다.
fn plain(s: &str) -> String {
    xml_escape(&s.replace(['\t', '\n', '\r'], " "))
}

/// 흐름형(편집하기 쉬운) 한글 문서. 페이지 크기와 여백은 첫 페이지 기준.
pub fn write_hwpx<W: Write + Seek>(w: W, ir: &DocumentIr) -> Result<()> {
    let layout = page_layout(ir);
    let mut body = Body {
        xml: String::new(),
        styles: CharStyles::new(),
        pictures: Vec::new(),
        layout,
        page_break: false,
        section: Some(section_run(&layout)),
        next_id: 0,
    };
    for (i, page) in ir.pages.iter().enumerate() {
        // 내용이 없는 페이지도 쪽 수를 유지한다
        if body.page_break || (i > 0 && body.section.is_some()) {
            body.paragraph(0, 0, EMPTY_RUN);
        }
        body.page_break = i > 0;
        for b in &page.blocks {
            match b {
                Block::Paragraph(p) => body.text(p),
                Block::Table(t) => body.table(t),
                Block::Image(im) => body.image(im),
            }
        }
    }
    if body.page_break || body.section.is_some() {
        body.paragraph(0, 0, EMPTY_RUN);
    }

    let mut zip = ZipWriter::new(w);
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut put = |name: &str, data: &[u8], opt: SimpleFileOptions| -> Result<()> {
        zip.start_file(name, opt).map_err(Error::zip)?;
        zip.write_all(data)?;
        Ok(())
    };
    // 형식을 알아볼 수 있도록 mimetype은 맨 앞에 압축 없이 둔다
    put("mimetype", b"application/hwp+zip", stored)?;
    put("version.xml", format!(r#"{DECL}<hv:HCFVersion xmlns:hv="http://www.hancom.co.kr/hwpml/2011/version" tagetApplication="WORDPROCESSOR" major="5" minor="1" micro="1" buildNumber="0" os="10" xmlVersion="1.5" application="pdf-converter" appVersion="{}"/>"#, env!("CARGO_PKG_VERSION")).as_bytes(), deflated)?;
    put("Contents/header.xml", header_xml(&body.styles).as_bytes(), deflated)?;
    put("Contents/section0.xml", format!("{DECL}<hs:sec {NS}>{}</hs:sec>", body.xml).as_bytes(), deflated)?;
    for p in &body.pictures {
        put(&format!("BinData/{}.{}", p.name, ext(p.image)), &p.image.data, stored)?;
    }
    put("Preview/PrvText.txt", preview(ir).as_bytes(), deflated)?;
    put("settings.xml", format!(r#"{DECL}<ha:HWPApplicationSetting xmlns:ha="http://www.hancom.co.kr/hwpml/2011/app"><ha:CaretPosition listIDRef="0" paraIDRef="0" pos="0"/></ha:HWPApplicationSetting>"#).as_bytes(), deflated)?;
    put("Contents/content.hpf", content_hpf(&body.pictures).as_bytes(), deflated)?;
    put("META-INF/container.xml", format!(r#"{DECL}<ocf:container xmlns:ocf="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:hpf="http://www.hancom.co.kr/schema/2011/hpf"><ocf:rootfiles><ocf:rootfile full-path="Contents/content.hpf" media-type="application/hwpml-package+xml"/><ocf:rootfile full-path="Preview/PrvText.txt" media-type="text/plain"/></ocf:rootfiles></ocf:container>"#).as_bytes(), deflated)?;
    put("META-INF/manifest.xml", format!(r#"{DECL}<odf:manifest xmlns:odf="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"/>"#).as_bytes(), deflated)?;
    zip.finish().map_err(Error::zip)?;
    Ok(())
}

const EMPTY_RUN: &str = r#"<hp:run charPrIDRef="0"><hp:t/></hp:run>"#;

/// 한글은 JPEG의 확장자로 jpg를 쓴다
fn ext(image: &ImageBlock) -> &'static str {
    if image.ext == "jpeg" {
        "jpg"
    } else {
        image.ext
    }
}

/// 파일 탐색기 등에서 보여 주는 앞부분 글
fn preview(ir: &DocumentIr) -> String {
    let mut out = String::new();
    for block in ir.pages.iter().flat_map(|p| &p.blocks) {
        match block {
            Block::Paragraph(p) => out.push_str(&p.text()),
            Block::Table(t) => out.push_str(&t.rows.iter().map(|r| r.join(" ").replace('\n', " ")).collect::<Vec<_>>().join("\r\n")),
            Block::Image(_) => continue,
        }
        out.push_str("\r\n");
        if out.chars().count() > 1000 {
            break;
        }
    }
    out.chars().take(1000).collect()
}

fn content_hpf(pictures: &[Picture]) -> String {
    let mut items = String::new();
    for p in pictures {
        let e = ext(p.image);
        let _ = write!(items, r#"<opf:item id="{0}" href="BinData/{0}.{e}" media-type="image/{e}" isEmbeded="1"/>"#, p.name);
    }
    format!(
        r#"{DECL}<opf:package {NS} version="" unique-identifier="" id=""><opf:metadata><opf:title/><opf:language>ko</opf:language></opf:metadata><opf:manifest><opf:item id="header" href="Contents/header.xml" media-type="application/xml"/>{items}<opf:item id="section0" href="Contents/section0.xml" media-type="application/xml"/><opf:item id="settings" href="settings.xml" media-type="application/xml"/></opf:manifest><opf:spine><opf:itemref idref="header" linear="yes"/><opf:itemref idref="section0" linear="yes"/></opf:spine></opf:package>"#
    )
}

/// 용지와 여백을 담은 구역 설정. 한글의 본문 위치는 "위쪽 여백 + 머리말 여백"이므로 머리말·꼬리말은 0으로 둔다.
fn section_run(l: &PageLayout) -> String {
    let note = |kind: &str, length: &str, between: u32, place: &str| {
        format!(
            r##"<hp:{kind}><hp:autoNumFormat type="DIGIT" userChar="" prefixChar="" suffixChar=")" supscript="0"/><hp:noteLine length="{length}" type="SOLID" width="0.12 mm" color="#000000"/><hp:noteSpacing betweenNotes="{between}" belowLine="567" aboveLine="850"/><hp:numbering type="CONTINUOUS" newNum="1"/><hp:placement place="{place}" beneathText="0"/></hp:{kind}>"##
        )
    };
    // 이름과 달리 WIDELY가 세로, NARROWLY가 가로다. 가로 용지도 크기는 세로로 놓은 값을 쓰고 한글이 돌린다
    let orient = if l.width > l.height { "NARROWLY" } else { "WIDELY" };
    let mut fills = String::new();
    for kind in ["BOTH", "EVEN", "ODD"] {
        let _ = write!(
            fills,
            r#"<hp:pageBorderFill type="{kind}" borderFillIDRef="1" textBorder="PAPER" headerInside="0" footerInside="0" fillArea="PAPER"><hp:offset left="1417" right="1417" top="1417" bottom="1417"/></hp:pageBorderFill>"#
        );
    }
    format!(
        r#"<hp:run charPrIDRef="0"><hp:secPr id="" textDirection="HORIZONTAL" spaceColumns="1134" tabStop="8000" tabStopVal="4000" tabStopUnit="HWPUNIT" outlineShapeIDRef="1" memoShapeIDRef="0" textVerticalWidthHead="0" masterPageCnt="0"><hp:grid lineGrid="0" charGrid="0" wonggojiFormat="0"/><hp:startNum pageStartsOn="BOTH" page="0" pic="0" tbl="0" equation="0"/><hp:visibility hideFirstHeader="0" hideFirstFooter="0" hideFirstMasterPage="0" border="SHOW_ALL" fill="SHOW_ALL" hideFirstPageNum="0" hideFirstEmptyLine="0" showLineNumber="0"/><hp:lineNumberShape restartType="0" countBy="0" distance="0" startNumber="0"/><hp:pagePr landscape="{orient}" width="{}" height="{}" gutterType="LEFT_ONLY"><hp:margin header="0" footer="0" gutter="0" left="{}" right="{}" top="{}" bottom="{}"/></hp:pagePr>{}{}{fills}</hp:secPr><hp:ctrl><hp:colPr id="" type="NEWSPAPER" layout="LEFT" colCount="1" sameSz="1" sameGap="0"/></hp:ctrl></hp:run>"#,
        hu(l.width.min(l.height)),
        hu(l.width.max(l.height)),
        hu(l.left),
        hu(l.right),
        hu(l.top),
        hu(l.bottom),
        note("footNotePr", "-1", 283, "EACH_COLUMN"),
        note("endNotePr", "14692344", 0, "END_OF_DOCUMENT"),
    )
}

/// 일곱 가지 문자 종류에 같은 값을 주는 속성
fn per_lang(value: impl std::fmt::Display) -> String {
    ["hangul", "latin", "hanja", "japanese", "other", "symbol", "user"].map(|l| format!(r#"{l}="{value}""#)).join(" ")
}

fn header_xml(styles: &CharStyles) -> String {
    let mut x = format!(r#"{DECL}<hh:head {NS} version="1.5" secCnt="1"><hh:beginNum page="1" footnote="1" endnote="1" pic="1" tbl="1" equation="1"/><hh:refList>"#);

    x.push_str(r#"<hh:fontfaces itemCnt="7">"#);
    for lang in LANGS {
        let _ = write!(x, r#"<hh:fontface lang="{lang}" fontCnt="2"><hh:font id="{FONT_BODY}" face="함초롬바탕" type="TTF" isEmbedded="0"/><hh:font id="{FONT_HEADING}" face="함초롬돋움" type="TTF" isEmbedded="0"/></hh:fontface>"#);
    }
    x.push_str("</hh:fontfaces>");

    // 1: 쪽 테두리(없음), 2: 글자·문단 배경(없음), 3: 표 실선
    x.push_str(r#"<hh:borderFills itemCnt="3">"#);
    for id in 1..=3 {
        let (kind, width) = if id == 3 { ("SOLID", "0.12 mm") } else { ("NONE", "0.1 mm") };
        let _ = write!(x, r#"<hh:borderFill id="{id}" threeD="0" shadow="0" centerLine="NONE" breakCellSeparateLine="0"><hh:slash type="NONE" Crooked="0" isCounter="0"/><hh:backSlash type="NONE" Crooked="0" isCounter="0"/>"#);
        for side in ["left", "right", "top", "bottom"] {
            let _ = write!(x, r##"<hh:{side}Border type="{kind}" width="{width}" color="#000000"/>"##);
        }
        x.push_str(r##"<hh:diagonal type="SOLID" width="0.1 mm" color="#000000"/>"##);
        if id == 2 {
            x.push_str(r##"<hc:fillBrush><hc:winBrush faceColor="none" hatchColor="#999999" alpha="0"/></hc:fillBrush>"##);
        }
        x.push_str("</hh:borderFill>");
    }
    x.push_str("</hh:borderFills>");

    let _ = write!(x, r#"<hh:charProperties itemCnt="{}">"#, styles.0.len());
    for (id, s) in styles.0.iter().enumerate() {
        let _ = write!(
            x,
            r##"<hh:charPr id="{id}" height="{}" textColor="#000000" shadeColor="none" useFontSpace="0" useKerning="0" symMark="NONE" borderFillIDRef="2"><hh:fontRef {}/><hh:ratio {}/><hh:spacing {}/><hh:relSz {}/><hh:offset {}/>{}{}<hh:underline type="NONE" shape="SOLID" color="#000000"/><hh:strikeout shape="NONE" color="#000000"/><hh:outline type="NONE"/><hh:shadow type="NONE" color="#C0C0C0" offsetX="10" offsetY="10"/></hh:charPr>"##,
            s.size,
            per_lang(s.font),
            per_lang(100),
            per_lang(0),
            per_lang(100),
            per_lang(0),
            if s.italic { "<hh:italic/>" } else { "" },
            if s.bold { "<hh:bold/>" } else { "" },
        );
    }
    x.push_str("</hh:charProperties>");

    x.push_str(r#"<hh:tabProperties itemCnt="1"><hh:tabPr id="0" autoTabLeft="0" autoTabRight="0"/></hh:tabProperties>"#);

    // 개요 번호는 원문에 이미 들어 있으므로 아무 글자도 붙이지 않는다
    x.push_str(r#"<hh:numberings itemCnt="1"><hh:numbering id="1" start="0">"#);
    for level in 1..=10 {
        let _ = write!(x, r#"<hh:paraHead start="1" level="{level}" align="LEFT" useInstWidth="1" autoIndent="1" widthAdjust="0" textOffsetType="PERCENT" textOffset="0" numFormat="DIGIT" charPrIDRef="4294967295" checkable="0"/>"#);
    }
    x.push_str("</hh:numbering></hh:numberings>");

    x.push_str(r#"<hh:paraProperties itemCnt="5">"#);
    for id in 0..=PARA_TIGHT {
        let heading = if (1..=3).contains(&id) { format!(r#"<hh:heading type="OUTLINE" idRef="0" level="{}"/>"#, id - 1) } else { r#"<hh:heading type="NONE" idRef="0" level="0"/>"#.into() };
        let (align, prev, next, spacing) = match id {
            0 => ("JUSTIFY", 0, 300, 140),
            PARA_TIGHT => ("LEFT", 0, 0, 100),
            _ => ("LEFT", 300, 300, 130),
        };
        // 옛 방식(default)은 간격을 두 배 값으로 적는다
        let margin = |k: u32| {
            format!(
                r#"<hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="{}" unit="HWPUNIT"/><hc:next value="{}" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="{spacing}" unit="HWPUNIT"/>"#,
                prev * k,
                next * k
            )
        };
        // 이름과 달리 breakNonLatinWord는 BREAK_WORD가 어절 단위, KEEP_WORD가 글자 단위다 (한글 Viewer에서 확인)
        let _ = write!(
            x,
            r#"<hh:paraPr id="{id}" tabPrIDRef="0" condense="0" fontLineHeight="0" snapToGrid="1" suppressLineNumbers="0" checked="0"><hh:align horizontal="{align}" vertical="BASELINE"/>{heading}<hh:breakSetting breakLatinWord="KEEP_WORD" breakNonLatinWord="BREAK_WORD" widowOrphan="0" keepWithNext="0" keepLines="0" pageBreakBefore="0" lineWrap="BREAK"/><hh:autoSpacing eAsianEng="0" eAsianNum="0"/><hp:switch><hp:case hp:required-namespace="http://www.hancom.co.kr/hwpml/2016/HwpUnitChar">{}</hp:case><hp:default>{}</hp:default></hp:switch><hh:border borderFillIDRef="2" offsetLeft="0" offsetRight="0" offsetTop="0" offsetBottom="0" connect="0" ignoreMargin="0"/></hh:paraPr>"#,
            margin(1),
            margin(2)
        );
    }
    x.push_str("</hh:paraProperties>");

    x.push_str(r#"<hh:styles itemCnt="4">"#);
    for (id, name, eng) in [(0, "바탕글", "Normal"), (1, "개요 1", "Outline 1"), (2, "개요 2", "Outline 2"), (3, "개요 3", "Outline 3")] {
        let _ = write!(x, r#"<hh:style id="{id}" type="PARA" name="{name}" engName="{eng}" paraPrIDRef="{id}" charPrIDRef="0" nextStyleIDRef="0" langID="1042" lockForm="0"/>"#);
    }
    x.push_str(r#"</hh:styles></hh:refList><hh:compatibleDocument targetProgram="HWP201X"><hh:layoutCompatibility/></hh:compatibleDocument><hh:docOption><hh:linkinfo path="" pageInherit="0" footnoteInherit="0"/></hh:docOption></hh:head>"#);
    x
}
