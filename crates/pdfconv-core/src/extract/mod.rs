//! PDF 페이지 → IR 변환 파이프라인.

pub mod tables;
pub mod text;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use image::RgbImage;
use pdfium_render::prelude::*;
use rayon::prelude::*;

use crate::model::{Block, DocumentIr, ImageBlock, PageIr, Paragraph};
use crate::ocr::TesseractCli;
use crate::pdf::{self, Glyph, RawImage, RawPage};
use crate::{OcrMode, Options, Progress, Result};

pub(crate) const OCR_DPI: f32 = 300.0;

/// 한 번에 묶어 처리할 쪽수. 렌더 이미지(쪽당 수십 MB)가 쌓이지 않도록 제한한다.
pub(crate) fn batch_size() -> usize {
    rayon::current_num_threads().clamp(1, 6)
}

/// 글자가 거의 없고 페이지의 상당 부분이 이미지면 스캔본으로 본다.
pub(crate) fn is_scanned(raw: &RawPage) -> bool {
    let visible = raw.glyphs.iter().filter(|g| !g.ch.is_whitespace() && !g.ch.is_control()).count();
    visible < 10 && raw.image_area >= 0.3 * (raw.width * raw.height).max(1.0)
}

pub(crate) fn missing_langs_warning(missing: &[&str]) -> String {
    format!("설치되지 않은 OCR 언어를 빼고 인식했습니다: {}", missing.join(", "))
}

pub fn build_ir(
    doc: &PdfDocument,
    pages: &[usize],
    opts: &Options,
    ocr: Option<&TesseractCli>,
    progress: &(dyn Fn(Progress) + Sync),
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<DocumentIr> {
    /// 한 페이지의 추출 결과. 큰 비트맵은 묶음 처리가 끝나면 바로 버린다.
    struct Staged {
        index: usize,
        raw: RawPage,
        images: Vec<ImageBlock>,
        scan: Option<RgbImage>,
    }

    let mut ir = DocumentIr::default();
    let total = pages.len();
    let mut ocr_missing = 0usize;
    let mut ocr_error: Option<String> = None;
    let cancelled = || check().is_err();

    // 페이지를 몇 쪽씩 묶어 "추출 → OCR → 블록 구성"을 끝낸다. 스캔 비트맵(쪽당 수십 MB)이
    // 문서 전체만큼 쌓이지 않도록 하기 위함이다.
    let mut finished = 0usize;
    for chunk in pages.chunks(batch_size()) {
        // 1단계: pdfium에서 원자료 추출 (pdfium은 동시 접근이 안 되므로 순차)
        let mut staged: Vec<Staged> = Vec::with_capacity(chunk.len());
        for (i, &p) in chunk.iter().enumerate() {
            check()?;
            progress(Progress { stage: "분석", current: finished + i, total });
            let page = doc.pages().get(p as i32)?;
            let mut raw = pdf::extract_raw(doc, &page, true)?;
            // 디코딩된 이미지는 바로 압축해 바이트만 남긴다
            let images: Vec<ImageBlock> = std::mem::take(&mut raw.images).into_iter().filter_map(encode_image).collect();
            let wants_ocr = match opts.ocr {
                OcrMode::Off => false,
                OcrMode::Force => true,
                OcrMode::Auto => is_scanned(&raw),
            };
            let scan = if wants_ocr {
                if ocr.is_some() {
                    Some(pdf::render_page(&page, OCR_DPI)?)
                } else {
                    ocr_missing += 1;
                    None
                }
            } else {
                None
            };
            staged.push(Staged { index: p, raw, images, scan });
        }

        // 2단계: OCR (묶음 안에서 병렬)
        let done = AtomicUsize::new(0);
        let ocr_results: Vec<Option<Result<Vec<Paragraph>>>> = staged
            .par_iter()
            .map(|s| {
                let (scan, cli) = (s.scan.as_ref()?, ocr?);
                if cancelled() {
                    return None;
                }
                // 렌더 크기가 상한에 걸렸을 수 있으므로 실제 배율로 dpi를 다시 계산
                let dpi = scan.width() as f32 / s.raw.width * 72.0;
                let r = cli.recognize(scan, dpi, &opts.ocr_lang, &cancelled);
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                progress(Progress { stage: "OCR", current: (finished + n).min(total), total });
                Some(r)
            })
            .collect();
        check()?;

        // 3단계: 블록 구성
        for (s, ocr_result) in staged.into_iter().zip(ocr_results) {
            let Staged { index, raw, images, .. } = s;
            let page_area = (raw.width * raw.height).max(1.0);
            let (mut blocks, ocr_used, images) = match ocr_result {
                Some(Ok(paras)) if !paras.is_empty() => {
                    // 스캔 원본(페이지를 덮는 큰 이미지)은 텍스트와 중복되므로 뺀다
                    let images: Vec<ImageBlock> = images.into_iter().filter(|im| im.bbox.width() * im.bbox.height() < 0.6 * page_area).collect();
                    (paras.into_iter().map(Block::Paragraph).collect::<Vec<_>>(), true, images)
                }
                other => {
                    if let Some(Err(e)) = other {
                        ocr_error.get_or_insert(e.to_string());
                    }
                    (text_blocks(&raw.glyphs, &raw), false, images)
                }
            };
            blocks.extend(images.into_iter().map(Block::Image));
            let column_gap = 10.0;
            ir.pages.push(PageIr { index, width: raw.width, height: raw.height, blocks: text::order_blocks(blocks, column_gap), ocr_used });
        }
        finished += chunk.len();
    }
    progress(Progress { stage: "분석", current: total, total });

    if ocr_missing > 0 {
        ir.warnings.push(format!(
            "글자 인식(OCR)이 필요한 페이지가 {ocr_missing}쪽 있지만 Tesseract를 찾지 못했습니다. 해당 페이지는 이미지로만 들어갑니다."
        ));
    }
    // 일부 언어만 빠졌을 때. 모두 없으면 아래의 인식 실패 경고로 알린다
    if let Some(cli) = ocr.filter(|_| ir.pages.iter().any(|p| p.ocr_used)) {
        let missing = cli.missing_langs(&opts.ocr_lang);
        if !missing.is_empty() {
            ir.warnings.push(missing_langs_warning(&missing));
        }
    }
    if let Some(e) = ocr_error {
        ir.warnings.push(format!("일부 페이지의 글자 인식(OCR)에 실패했습니다: {e}"));
    }

    mark_headings(&mut ir);
    Ok(ir)
}

/// 텍스트 레이어에서 표와 문단을 만든다.
fn text_blocks(glyphs: &[Glyph], raw: &RawPage) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut used = vec![false; glyphs.len()];

    for grid in tables::detect_lattice(&raw.h_lines, &raw.v_lines) {
        if let Some(t) = tables::fill_grid(&grid, glyphs, &mut used) {
            blocks.push(Block::Table(t));
        }
    }

    let rest: Vec<&Glyph> = glyphs.iter().zip(&used).filter(|(_, u)| !**u).map(|(g, _)| g).collect();
    let mut frags = text::fragments(&rest);

    let stream = tables::detect_stream(&frags, raw.width);
    if !stream.is_empty() {
        let mut drop = vec![false; frags.len()];
        for (t, idx) in stream {
            for i in idx {
                drop[i] = true;
            }
            blocks.push(Block::Table(t));
        }
        let mut i = 0;
        frags.retain(|_| {
            i += 1;
            !drop[i - 1]
        });
    }

    blocks.extend(text::paragraphs(frags).into_iter().map(Block::Paragraph));
    blocks
}

fn encode_image(raw: RawImage) -> Option<ImageBlock> {
    let img = raw.image;
    let (w, h) = (img.width(), img.height());
    let mut data = Vec::new();
    // 큰 불투명 이미지는 JPEG로 (사진·스캔), 나머지는 PNG
    let opaque = !img.color().has_alpha();
    let ext = if opaque && (w as u64 * h as u64) > 400_000 {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 88).encode_image(&img.to_rgb8()).ok()?;
        "jpeg"
    } else {
        img.write_to(&mut std::io::Cursor::new(&mut data), image::ImageFormat::Png).ok()?;
        "png"
    };
    Some(ImageBlock { bbox: raw.rect, data, ext, width_px: w, height_px: h })
}

/// 문서 전체에서 가장 흔한 글꼴 크기를 본문으로 보고, 그보다 큰 짧은 문단을 제목으로 표시한다.
fn mark_headings(ir: &mut DocumentIr) {
    let mut hist: HashMap<i32, usize> = HashMap::new();
    for page in &ir.pages {
        for b in &page.blocks {
            if let Block::Paragraph(p) = b {
                for s in p.lines.iter().flat_map(|l| l.spans.iter()) {
                    *hist.entry((s.font_size * 2.0).round() as i32).or_default() += s.text.chars().count();
                }
            }
        }
    }
    let Some((&body2, _)) = hist.iter().max_by_key(|(k, v)| (**v, -**k)) else { return };
    let body = body2 as f32 / 2.0;
    if body <= 0.0 {
        return;
    }
    for page in &mut ir.pages {
        // OCR 페이지는 글꼴 크기가 어림값이라 기준을 높인다
        let slack = if page.ocr_used { 1.25 } else { 1.0 };
        for b in &mut page.blocks {
            if let Block::Paragraph(p) = b {
                let chars = p.text().chars().count();
                if p.lines.len() > 2 || chars == 0 || chars > 150 {
                    continue;
                }
                let ratio = p.font_size() / body;
                let all_bold = p.lines.iter().flat_map(|l| l.spans.iter()).all(|s| s.bold);
                p.heading_level = if ratio >= 1.7 * slack {
                    Some(1)
                } else if ratio >= 1.35 * slack {
                    Some(2)
                } else if ratio >= 1.15 * slack || (all_bold && ratio >= 1.05 && p.lines.len() == 1 && chars <= 80 && !page.ocr_used) {
                    Some(3)
                } else {
                    None
                };
            }
        }
    }
}
