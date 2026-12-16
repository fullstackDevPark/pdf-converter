//! 견본 PDF(tests/fixtures/sample.pdf)를 실제로 변환해 보는 통합 테스트.
//! pdfium 라이브러리가 필요하다: `scripts/fetch-pdfium.sh` 실행 후 `cargo test`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::OnceLock;

use pdfconv_core::{Engine, Format, Job, OcrMode, Options, PptxMode, TesseractCli};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sample() -> PathBuf {
    root().join("tests/fixtures/sample.pdf")
}

fn bundled_tesseract() -> PathBuf {
    root().join("src-tauri/resources/tesseract")
}

/// CI에서 OCR 테스트가 조용히 건너뛰어지지 않게 한다.
/// PDFCONV_EXPECT_OCR=bundled면 동봉한 것을, system이면 설치본을 써야 한다.
#[test]
fn expected_ocr_is_available() {
    let Ok(expected) = std::env::var("PDFCONV_EXPECT_OCR") else { return };
    let cli = TesseractCli::discover(&[bundled_tesseract()]).expect("Tesseract를 찾지 못함");
    assert_eq!(cli.exe.starts_with(bundled_tesseract()), expected == "bundled", "{:?}", cli.exe);
    assert!(cli.missing_langs("kor+eng").is_empty(), "{:?}", cli.langs);
}

/// pdfium 바인딩은 프로세스당 한 번만 만들 수 있다.
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        // 동봉용 Tesseract를 모아 두었으면 설치본보다 먼저 시험한다
        let ocr = TesseractCli::discover(&[bundled_tesseract()]);
        Engine::new(&[root().join("src-tauri/resources/pdfium")], ocr).expect("pdfium을 불러올 수 없음")
    })
}

fn convert(input: &Path, format: Format, options: Options) -> (tempfile::TempDir, pdfconv_core::Outcome) {
    let dir = tempfile::tempdir().unwrap();
    let job = Job { input: input.to_path_buf(), output_dir: dir.path().to_path_buf(), format, options };
    let outcome = engine().convert(&job, &|_| {}, &AtomicBool::new(false)).unwrap();
    (dir, outcome)
}

fn zip_entry(path: &Path, name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut s = String::new();
    zip.by_name(name).unwrap_or_else(|_| panic!("{name} 없음")).read_to_string(&mut s).unwrap();
    s
}

#[test]
fn inspect_reports_pages() {
    let info = engine().inspect(&sample(), None).unwrap();
    assert_eq!(info.page_count, 2);
    assert!((info.width - 595.0).abs() < 2.0);
}

#[test]
fn thumbnails_render_requested_pages() {
    let pngs = engine().thumbnails(&sample(), None, &[1, 9, 0], 120).unwrap();
    assert_eq!(pngs.len(), 3);
    assert!(pngs[1].is_none(), "없는 쪽만 빠져야 한다");
    assert_ne!(pngs[0], pngs[2]);
    for png in pngs.iter().flatten() {
        let img = image::load_from_memory(png).unwrap();
        assert!((118..=122).contains(&img.width()), "{}", img.width());
    }
}

#[test]
fn text_keeps_korean_and_reading_order() {
    let (_d, out) = convert(&sample(), Format::Txt, Options::default());
    let text = std::fs::read_to_string(&out.outputs[0]).unwrap();
    assert!(text.contains("분기 실적 보고서"));
    assert!(text.contains("한글과 English text가 함께"));
    assert!(text.contains("사과\t120\t1,500\t180,000"), "{text}");
    // 두 단 본문: 왼쪽 단을 다 읽은 뒤 오른쪽 단
    let pos = |s: &str| text.find(s).unwrap_or_else(|| panic!("{s} 없음"));
    assert!(pos("ALPHA") < pos("BETA") && pos("BETA") < pos("GAMMA"));
    // 단어 중간에서 줄이 바뀐 곳에 공백이 끼지 않는다
    assert!(text.contains("쳇바퀴"), "{text}");
}

#[test]
fn page_range_limits_output() {
    let (_d, out) = convert(&sample(), Format::Txt, Options { pages: Some("2".into()), ..Default::default() });
    let text = std::fs::read_to_string(&out.outputs[0]).unwrap();
    assert!(text.contains("두 단 본문") && !text.contains("분기 실적 보고서"));
}

#[test]
fn markdown_and_html_have_structure() {
    let (_d, out) = convert(&sample(), Format::Markdown, Options::default());
    let md = std::fs::read_to_string(&out.outputs[0]).unwrap();
    assert!(md.contains("# 분기 실적 보고서"));
    assert!(md.contains("| 제품 | 수량 | 단가 | 금액 |"));
    assert!(md.contains("**bold words**") && md.contains("*italic words*"), "{md}");

    let (_d, out) = convert(&sample(), Format::Html, Options::default());
    let html = std::fs::read_to_string(&out.outputs[0]).unwrap();
    assert!(html.contains("<h1>분기 실적 보고서</h1>"));
    assert!(html.contains("<td>포도</td>"));
}

#[test]
fn images_one_file_per_page() {
    for (format, dpi) in [(Format::Png, 72), (Format::Jpg, 100), (Format::Webp, 72)] {
        let (_d, out) = convert(&sample(), format, Options { dpi, ..Default::default() });
        assert_eq!(out.outputs.len(), 2);
        let img = image::open(&out.outputs[0]).unwrap();
        let expected = (595.0 * dpi as f32 / 72.0).round() as i64;
        assert!((img.width() as i64 - expected).abs() <= 2, "{} vs {expected}", img.width());
    }
}

#[test]
fn csv_and_xlsx_contain_table() {
    let (_d, out) = convert(&sample(), Format::Csv, Options::default());
    assert_eq!(out.outputs.len(), 1);
    let csv = std::fs::read_to_string(&out.outputs[0]).unwrap();
    assert!(csv.contains("배,45,\"3,200\",\"144,000\""), "{csv}");

    let (_d, out) = convert(&sample(), Format::Xlsx, Options::default());
    let sheet = zip_entry(&out.outputs[0], "xl/worksheets/sheet1.xml");
    // 숫자는 수로 저장된다
    assert!(sheet.contains("<v>180000</v>"), "{sheet}");
    assert!(zip_entry(&out.outputs[0], "xl/workbook.xml").contains("p1_표1"));
}

#[test]
fn docx_and_pptx_are_valid_packages() {
    let (_d, out) = convert(&sample(), Format::Docx, Options::default());
    let doc = zip_entry(&out.outputs[0], "word/document.xml");
    assert!(doc.contains("분기 실적 보고서") && doc.contains("<w:tbl>"));

    let (_d, out) = convert(&sample(), Format::Pptx, Options::default());
    assert!(zip_entry(&out.outputs[0], "ppt/slides/slide1.xml").contains("분기 실적 보고서"));
    assert!(zip_entry(&out.outputs[0], "ppt/slides/slide2.xml").contains("GAMMA"));
    assert!(zip_entry(&out.outputs[0], "[Content_Types].xml").contains("slide2.xml"));

    let (_d, out) = convert(&sample(), Format::Pptx, Options { pptx_mode: PptxMode::Exact, dpi: 72, ..Default::default() });
    assert!(zip_entry(&out.outputs[0], "ppt/slides/_rels/slide1.xml.rels").contains("media/image1.jpeg"));
}

#[test]
fn existing_output_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let job = Job { input: sample(), output_dir: dir.path().to_path_buf(), format: Format::Txt, options: Options::default() };
    let a = engine().convert(&job, &|_| {}, &AtomicBool::new(false)).unwrap();
    let b = engine().convert(&job, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert_ne!(a.outputs[0], b.outputs[0]);
    assert!(b.outputs[0].to_string_lossy().contains("(1)"));
}

#[test]
fn cancel_stops_conversion() {
    let dir = tempfile::tempdir().unwrap();
    let job = Job { input: sample(), output_dir: dir.path().to_path_buf(), format: Format::Png, options: Options::default() };
    let err = engine().convert(&job, &|_| {}, &AtomicBool::new(true)).unwrap_err();
    assert!(matches!(err, pdfconv_core::Error::Cancelled));
}

#[test]
fn scanned_page_goes_through_ocr() {
    let dir = tempfile::tempdir().unwrap();
    let scanned = dir.path().join("scanned.pdf");
    engine().make_scanned_copy(&sample(), 0, 200.0, 0, 0.0, &scanned).unwrap();

    let (_d, out) = convert(&scanned, Format::Txt, Options::default());
    let text = std::fs::read_to_string(&out.outputs[0]).unwrap();
    if !engine().ocr_available() {
        eprintln!("Tesseract가 없어 OCR 검증을 건너뜀");
        assert!(!out.warnings.is_empty());
        return;
    }
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    assert!(text.contains("보고서"), "{text}");
    assert!(text.contains("English"), "{text}");

    // 설치되지 않은 언어는 빼고 인식하되 사용자에게 알린다
    assert!(engine().ocr_langs().iter().any(|l| l == "kor"));
    let (_d, out) = convert(&scanned, Format::Txt, Options { ocr_lang: "kor+xxx".into(), ..Default::default() });
    assert!(out.warnings.iter().any(|w| w.contains("xxx")), "{:?}", out.warnings);
}

#[test]
fn searchable_pdf_keeps_look_and_places_text() {
    if !engine().ocr_langs().iter().any(|l| l == "kor") || !engine().ocr_langs().iter().any(|l| l == "eng") {
        eprintln!("Tesseract 한국어·영어 데이터가 없어 검증을 건너뜀");
        return;
    }
    let original = engine().find_text(&sample(), 0, "보고서").unwrap().expect("견본에 보고서가 있어야 한다");
    for (rotation, margin) in [(0, 0.0), (90, 0.0), (180, 40.0), (270, 40.0)] {
        let dir = tempfile::tempdir().unwrap();
        let scanned = dir.path().join("스캔.pdf");
        engine().make_scanned_copy(&sample(), 0, 200.0, rotation, margin, &scanned).unwrap();
        assert!(engine().find_text(&scanned, 0, "보고서").unwrap().is_none());

        let (_d, out) = convert(&scanned, Format::Pdf, Options::default());
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        assert!(out.outputs[0].ends_with("스캔_ocr.pdf"));

        // 글자가 원래 보이는 자리에 놓인다
        let found = engine().find_text(&out.outputs[0], 0, "보고서").unwrap().unwrap_or_else(|| panic!("{rotation}도: 글자층 없음"));
        assert!(
            (found.center_x() - original.center_x()).abs() < 8.0 && (found.center_y() - original.center_y()).abs() < 8.0,
            "{rotation}도: {found:?} / {original:?}"
        );
        // 조각난 음절이 아니라 온전한 단어로 들어간다
        let (_d, txt) = convert(&out.outputs[0], Format::Txt, Options { ocr: OcrMode::Off, ..Options::default() });
        let txt = std::fs::read_to_string(&txt.outputs[0]).unwrap();
        for word in ["보고서", "변환기를 시험하기 위한 견본 문서입니다", "올바르게 하나로 묶이는지 확인합니다"] {
            assert!(txt.contains(word), "{rotation}도: '{word}' 없음\n{txt}");
        }
        // 보이는 모습은 그대로다
        let look = |p: &Path| engine().thumbnails(p, None, &[0], 600).unwrap().remove(0).unwrap();
        assert!(look(&scanned) == look(&out.outputs[0]), "{rotation}도: 모양이 바뀜");

        // 다시 변환하면 할 일이 없다
        let (_d, again) = convert(&out.outputs[0], Format::Pdf, Options::default());
        assert!(again.outputs.is_empty() && again.warnings.len() == 1, "{again:?}");
    }
}

#[test]
fn searchable_pdf_of_blank_scan_makes_no_file() {
    if !engine().ocr_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let blank = dir.path().join("빈 쪽.pdf");
    engine().make_blank_scan(&blank).unwrap();
    let (_d, out) = convert(&blank, Format::Pdf, Options::default());
    assert!(out.outputs.is_empty());
    assert!(out.warnings[0].contains("글자를 찾지 못해"), "{:?}", out.warnings);
}

#[test]
fn searchable_pdf_skips_text_documents() {
    if !engine().ocr_available() {
        return;
    }
    let (_d, out) = convert(&sample(), Format::Pdf, Options::default());
    assert!(out.outputs.is_empty());
    assert!(out.warnings[0].contains("이미 검색할 수 있는"), "{:?}", out.warnings);
}

// ── 합성 IR로 확인하는 회귀 테스트 (pdfium 불필요) ─────────────────

use pdfconv_core::model::{Block, DocumentIr, ImageBlock, Line, PageIr, Paragraph, Rect, Span, Table};

fn tiny_doc(width: f32, height: f32, text: &str) -> DocumentIr {
    let bbox = Rect::new(2.0, 2.0, width - 2.0, 12.0);
    let para = Paragraph {
        bbox,
        lines: vec![Line { bbox, spans: vec![Span { text: text.into(), font_size: 8.0, bold: false, italic: false }] }],
        heading_level: Some(1),
    };
    let table = Table { bbox, rows: vec![vec!["<표 1>".into(), "a|b".into()], vec!["=1+1".into(), "-5".into()]] };
    DocumentIr { pages: vec![PageIr { index: 0, width, height, blocks: vec![Block::Paragraph(para), Block::Table(table)], ocr_used: false }], warnings: vec![] }
}

#[test]
fn tiny_pages_do_not_panic_and_stay_in_range() {
    // 라벨 크기(60×40pt) 페이지: 여백 계산이 패닉하지 않고, 슬라이드는 최소 1인치
    let dir = tempfile::tempdir().unwrap();
    let doc = tiny_doc(60.0, 40.0, "라벨");
    pdfconv_core::export::docx::write_docx(&dir.path().join("t.docx"), &doc).unwrap();
    let pptx = dir.path().join("t.pptx");
    pdfconv_core::export::pptx::write_pptx(std::fs::File::create(&pptx).unwrap(), &doc, None).unwrap();
    let pres = zip_entry(&pptx, "ppt/presentation.xml");
    assert!(pres.contains(r#"cy="914400""#), "{pres}");

    // 아주 큰 도면(6000pt)은 56인치로 줄인다
    let big = dir.path().join("big.pptx");
    pdfconv_core::export::pptx::write_pptx(std::fs::File::create(&big).unwrap(), &tiny_doc(6000.0, 3000.0, "도면"), None).unwrap();
    assert!(zip_entry(&big, "ppt/presentation.xml").contains(r#"cx="51206400""#));
}

#[test]
fn markdown_and_csv_neutralise_markup() {
    let doc = tiny_doc(300.0, 300.0, "<제1장> 개요");
    let (md, _) = pdfconv_core::export::markdown::to_markdown(&doc, "img");
    assert!(md.contains("# &lt;제1장> 개요"), "{md}");
    assert!(md.contains("&lt;표 1>") && md.contains("a\\|b"), "{md}");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.csv");
    let Block::Table(t) = &doc.pages[0].blocks[1] else { unreachable!() };
    pdfconv_core::export::csv::write_csv(&path, t).unwrap();
    let csv = std::fs::read_to_string(&path).unwrap();
    // 수식처럼 보이는 셀은 무력화하고, 음수는 그대로 둔다
    assert!(csv.contains("'=1+1,-5"), "{csv}");
}

/// 요소 이름(접두어 포함)과 속성 목록. XML이 올바르지 않으면 패닉한다.
fn xml_elements(xml: &str) -> Vec<(String, std::collections::HashMap<String, String>)> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut out = Vec::new();
    loop {
        match reader.read_event().unwrap_or_else(|e| panic!("잘못된 XML: {e}")) {
            Event::Eof => return out,
            Event::Start(e) | Event::Empty(e) => {
                let attrs = e.attributes().map(|a| a.unwrap()).map(|a| (a.key.as_ref().to_string(), a.value.to_string())).collect();
                out.push((e.name().as_ref().to_string(), attrs));
            }
            _ => {}
        }
    }
}

fn check_hwpx(path: &Path) -> String {
    // mimetype은 첫 항목이고 압축하지 않아야 한다
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(&bytes[30..38], b"mimetype");
    assert_eq!(&bytes[38..57], b"application/hwp+zip");

    for name in ["version.xml", "settings.xml", "META-INF/container.xml", "META-INF/manifest.xml"] {
        assert!(!xml_elements(&zip_entry(path, name)).is_empty());
    }
    let header = xml_elements(&zip_entry(path, "Contents/header.xml"));
    let section_xml = zip_entry(path, "Contents/section0.xml");
    let section = xml_elements(&section_xml);
    let package = xml_elements(&zip_entry(path, "Contents/content.hpf"));
    let ids = |list: &[(String, std::collections::HashMap<String, String>)], tag: &str| -> Vec<String> {
        list.iter().filter(|(n, _)| n == tag).map(|(_, a)| a["id"].clone()).collect()
    };

    // 본문이 참조하는 번호는 모두 header.xml에 있고, 목록 개수가 맞아야 한다
    for (attr, tag, list) in [
        ("charPrIDRef", "hh:charPr", "hh:charProperties"),
        ("paraPrIDRef", "hh:paraPr", "hh:paraProperties"),
        ("styleIDRef", "hh:style", "hh:styles"),
        ("borderFillIDRef", "hh:borderFill", "hh:borderFills"),
    ] {
        let known = ids(&header, tag);
        assert_eq!(header.iter().find(|(n, _)| n == list).unwrap().1["itemCnt"], known.len().to_string(), "{list}");
        for (name, attrs) in section.iter().chain(header.iter().filter(|(n, _)| n == "hh:style" || n == "hh:charPr")) {
            if let Some(id) = attrs.get(attr) {
                assert!(known.contains(id), "{name}의 {attr}={id}가 header.xml에 없음");
            }
        }
    }
    // 그림은 목록에 등록되어 있고 파일도 있어야 한다
    for (_, img) in section.iter().filter(|(n, _)| n == "hc:img") {
        let item = &package.iter().find(|(n, a)| n == "opf:item" && a["id"] == img["binaryItemIDRef"]).expect("등록되지 않은 그림").1;
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        assert!(zip.by_name(&item["href"]).unwrap().size() > 0);
    }
    // 구역 설정은 첫 문단의 첫 run에 한 번만
    assert_eq!(section.iter().filter(|(n, _)| n == "hp:secPr").count(), 1);
    assert_eq!(section[1].0, "hp:p");
    assert_eq!(section[3].0, "hp:secPr");
    section_xml
}

#[test]
fn hwpx_from_sample_is_consistent() {
    let (_d, out) = convert(&sample(), Format::Hwpx, Options::default());
    let section = check_hwpx(&out.outputs[0]);
    assert!(section.contains("분기 실적 보고서") && section.contains("<hp:tbl "));
    assert_eq!(section.matches(r#"pageBreak="1""#).count(), 1, "두 쪽이면 쪽 나눔은 한 번");
}

#[test]
fn hwpx_covers_blocks_escapes_and_blank_pages() {
    let mut png = Vec::new();
    image::DynamicImage::new_rgb8(40, 20).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let mut doc = tiny_doc(300.0, 300.0, "<제1장> A&B\u{1}\u{FFFF}");
    let image = |ext| Block::Image(ImageBlock { bbox: Rect::new(10.0, 100.0, 900.0, 500.0), data: png.clone(), ext, width_px: 40, height_px: 20 });
    doc.pages[0].blocks.extend([image("png"), image("jpeg")]);
    let blank = PageIr { index: 1, blocks: vec![], ..doc.pages[0].clone() };
    let last = PageIr { index: 3, ..doc.pages[0].clone() };
    doc.pages.extend([blank.clone(), blank.clone(), last, blank]);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.hwpx");
    pdfconv_core::export::hwpx::write_hwpx(std::fs::File::create(&path).unwrap(), &doc).unwrap();
    let section = check_hwpx(&path);
    assert!(section.contains("&lt;제1장&gt; A&amp;B<") && section.contains("&lt;표 1&gt;"));
    assert_eq!(section.matches(r#"pageBreak="1""#).count(), 4, "다섯 쪽이면 쪽 나눔은 네 번");
    assert_eq!(section.matches("<hp:pic ").count(), 4);

    assert!(section.contains(r#"landscape="WIDELY" width="30000" height="30000""#));

    // 어절 단위 줄바꿈
    assert!(!zip_entry(&path, "Contents/header.xml").contains(r#"breakNonLatinWord="KEEP_WORD""#));

    // 가로 용지
    pdfconv_core::export::hwpx::write_hwpx(std::fs::File::create(&path).unwrap(), &tiny_doc(842.0, 595.0, "가로")).unwrap();
    assert!(check_hwpx(&path).contains(r#"landscape="NARROWLY" width="59500" height="84200""#));

    // 빈 문서와 빈 첫 쪽
    for n in [0, 2] {
        let empty = DocumentIr { pages: doc.pages[1..1 + n].to_vec(), warnings: vec![] };
        pdfconv_core::export::hwpx::write_hwpx(std::fs::File::create(&path).unwrap(), &empty).unwrap();
        assert_eq!(check_hwpx(&path).matches(r#"pageBreak="1""#).count(), n.saturating_sub(1));
    }
}
