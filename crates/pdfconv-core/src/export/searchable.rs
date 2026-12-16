//! 검색 가능한 PDF. 원본 페이지는 그대로 두고 스캔한 페이지에만 보이지 않는 글자층을 얹는다.

use image::RgbImage;
use pdfium_render::prelude::*;
use rayon::prelude::*;

use crate::{extract, pdf, unique_path, Engine, Error, Job, Outcome, Progress, Result};

/// 스캔한 페이지. 이미지는 묶음 처리가 끝나면 바로 버린다.
struct Scan {
    index: usize,
    image: RgbImage,
    /// 화면에 보이는 페이지 폭(pt)
    width: f32,
}

pub fn export(
    engine: &Engine,
    pages: &[usize],
    job: &Job,
    stem: &str,
    progress: &(dyn Fn(Progress) + Sync),
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<Outcome> {
    let cli = engine.ocr.as_ref().ok_or_else(|| Error::Write("검색 가능한 PDF를 만들려면 Tesseract가 필요합니다".into()))?;
    let mut outcome = Outcome::default();
    let password = job.options.password.as_deref();
    let doc = engine.open(&job.input, password)?;
    let lang = &job.options.ocr_lang;
    let total = pages.len();
    let cancelled = || check().is_err();

    let mut scanned = 0usize;
    let mut failed: Vec<usize> = Vec::new();
    let mut first_error: Option<String> = None;
    // 글자층 PDF는 쪽당 수십 KB라 모두 들고 있어도 된다
    let mut texts: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut done = 0usize;
    for chunk in pages.chunks(extract::batch_size()) {
        // 1단계: 스캔한 페이지만 골라 그린다 (pdfium은 순차)
        let mut scans = Vec::new();
        for (i, &p) in chunk.iter().enumerate() {
            check()?;
            progress(Progress { stage: "분석", current: done + i, total });
            let page = doc.pages().get(p as i32)?;
            if extract::is_scanned(&pdf::extract_raw(&doc, &page, false)?) {
                scans.push(Scan { index: p, image: pdf::render_page(&page, extract::OCR_DPI)?, width: page.width().value });
            }
        }
        // 2단계: OCR (묶음 안에서 병렬)
        if !scans.is_empty() {
            progress(Progress { stage: "OCR", current: done, total });
        }
        let layers: Vec<Result<Option<Vec<u8>>>> =
            scans.par_iter().map(|s| cli.text_layer(&s.image, s.image.width() as f32 / s.width * 72.0, lang, &cancelled)).collect();
        check()?;
        for (scan, layer) in scans.iter().zip(layers) {
            scanned += 1;
            match layer {
                Ok(Some(bytes)) => texts.push((scan.index, bytes)),
                Ok(None) => {}
                Err(e) => {
                    failed.push(scan.index + 1);
                    first_error.get_or_insert(e.to_string());
                }
            }
        }
        done += chunk.len();
        progress(Progress { stage: "OCR", current: done, total });
    }

    if scanned == 0 {
        outcome.warnings.push("스캔한 페이지가 없습니다. 이미 검색할 수 있는 PDF이므로 파일을 만들지 않았습니다.".into());
        return Ok(outcome);
    }
    if let Some(e) = first_error {
        if failed.len() == scanned {
            return Err(Error::Write(format!("글자 인식(OCR)에 실패했습니다: {e}")));
        }
        let list: Vec<String> = failed.iter().map(usize::to_string).collect();
        outcome.warnings.push(format!("글자 인식(OCR)에 실패해 그대로 둔 페이지: {} ({e})", list.join(", ")));
    }
    if texts.is_empty() {
        outcome.warnings.push("스캔한 페이지에서 글자를 찾지 못해 파일을 만들지 않았습니다.".into());
        return Ok(outcome);
    }
    let missing = cli.missing_langs(lang);
    if !missing.is_empty() {
        outcome.warnings.push(extract::missing_langs_warning(&missing));
    }
    if !doc.signatures().is_empty() {
        outcome.warnings.push("전자서명이 있는 문서입니다. 내용이 바뀌었으므로 새 파일에서는 서명이 유효하지 않습니다.".into());
    }

    // 3단계: 글자층 합성. 글자층은 합칠 문서보다 오래 살아 있어야 하므로,
    // 글자층을 모두 연 다음 원본을 새로 연다.
    let layers = texts.iter().map(|(p, bytes)| Ok((*p, engine.pdfium.load_pdf_from_byte_slice(bytes, None)?))).collect::<Result<Vec<_>>>()?;
    let layers = layers.iter().map(|(p, layer)| Ok((*p, layer.pages().get(0)?))).collect::<Result<Vec<_>>>()?;
    drop(doc);
    let mut doc = engine.open(&job.input, password)?;
    for (p, layer) in &layers {
        check()?;
        add_layer(&mut doc, *p, layer)?;
    }

    // 고르지 않은 페이지는 뒤에서부터 지워 번호가 밀리지 않게 한다
    for p in (0..doc.pages().len() as usize).rev().filter(|p| pages.binary_search(p).is_err()) {
        doc.pages().get(p as i32)?.delete()?;
    }
    check()?;
    progress(Progress { stage: "저장", current: 0, total: 1 });
    let path = unique_path(&job.output_dir.join(format!("{stem}_ocr.pdf")));
    std::fs::write(&path, doc.save_to_bytes()?)?;
    outcome.outputs.push(path);
    progress(Progress { stage: "저장", current: 1, total: 1 });
    Ok(outcome)
}

/// 글자층 한 쪽을 `index`쪽 위에 얹는다.
fn add_layer<'a>(doc: &mut PdfDocument<'a>, index: usize, layer: &'a PdfPage<'_>) -> Result<()> {
    let mut object = layer.objects().copy_into_x_object_form_object(doc)?;
    let mut page = doc.pages().get(index as i32)?;
    object.apply_matrix(pdf::overlay_matrix(&page, layer.width().value, layer.height().value))?;
    page.objects_mut().add_object(object)?;
    Ok(())
}
