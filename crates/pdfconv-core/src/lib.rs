//! PDF 변환 엔진. UI와 무관하며 CLI와 Tauri 앱이 함께 쓴다.

pub mod export;
pub mod extract;
pub mod model;
pub mod ocr;
pub mod pdf;
mod textlayer;

use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

pub use ocr::TesseractCli;

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("PDF 라이브러리(pdfium)를 불러오지 못했습니다: {0}")]
    PdfiumLoad(String),
    #[error("암호가 필요하거나 암호가 올바르지 않습니다")]
    Password,
    #[error("PDF 처리 오류: {0}")]
    Pdf(String),
    #[error("파일 입출력 오류: {0}")]
    Io(#[from] std::io::Error),
    #[error("이미지 처리 오류: {0}")]
    Image(#[from] image::ImageError),
    #[error("문서 작성 오류: {0}")]
    Write(String),
    #[error("페이지 범위가 올바르지 않습니다: {0}")]
    PageRange(String),
    #[error("변환이 취소되었습니다")]
    Cancelled,
}

impl Error {
    pub fn zip(e: impl Display) -> Self {
        Error::Write(e.to_string())
    }
}

impl From<PdfiumError> for Error {
    fn from(e: PdfiumError) -> Self {
        match e {
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => Error::Password,
            other => Error::Pdf(format!("{other:?}")),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Png,
    Jpg,
    Webp,
    /// 스캔본에 글자층을 넣은 검색 가능한 PDF
    Pdf,
    Txt,
    Markdown,
    Html,
    Docx,
    Hwpx,
    Pptx,
    Xlsx,
    Csv,
}

impl Format {
    pub fn extension(&self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpg => "jpg",
            Format::Webp => "webp",
            Format::Pdf => "pdf",
            Format::Txt => "txt",
            Format::Markdown => "md",
            Format::Html => "html",
            Format::Docx => "docx",
            Format::Hwpx => "hwpx",
            Format::Pptx => "pptx",
            Format::Xlsx => "xlsx",
            Format::Csv => "csv",
        }
    }

    pub fn is_image(&self) -> bool {
        matches!(self, Format::Png | Format::Jpg | Format::Webp)
    }

    pub fn parse(s: &str) -> Option<Format> {
        Some(match s.to_ascii_lowercase().as_str() {
            "png" => Format::Png,
            "jpg" | "jpeg" => Format::Jpg,
            "webp" => Format::Webp,
            "pdf" => Format::Pdf,
            "txt" | "text" => Format::Txt,
            "md" | "markdown" => Format::Markdown,
            "html" | "htm" => Format::Html,
            "docx" | "word" => Format::Docx,
            "hwpx" | "hwp" => Format::Hwpx,
            "pptx" | "ppt" => Format::Pptx,
            "xlsx" | "excel" => Format::Xlsx,
            "csv" => Format::Csv,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OcrMode {
    /// 텍스트 레이어가 없는 페이지에만 OCR
    #[default]
    Auto,
    Off,
    /// 모든 페이지를 OCR (텍스트 레이어 무시)
    Force,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PptxMode {
    /// 텍스트 상자와 그림으로 재구성 (편집 가능)
    #[default]
    Editable,
    /// 페이지 이미지를 그대로 슬라이드에 넣음 (모양 보존)
    Exact,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    /// 이미지 변환·원본 그대로 PPTX의 해상도
    pub dpi: u32,
    pub jpeg_quality: u8,
    /// "1-3,5,8-" 형식. None이면 전체
    pub pages: Option<String>,
    pub password: Option<String>,
    pub ocr: OcrMode,
    /// Tesseract 언어 (예: "kor+eng")
    pub ocr_lang: String,
    pub pptx_mode: PptxMode,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            dpi: 150,
            jpeg_quality: 90,
            pages: None,
            password: None,
            ocr: OcrMode::Auto,
            ocr_lang: "kor+eng".into(),
            pptx_mode: PptxMode::Editable,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Job {
    pub input: PathBuf,
    pub output_dir: PathBuf,
    pub format: Format,
    pub options: Options,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// "분석", "OCR", "렌더링", "저장"
    pub stage: &'static str,
    pub current: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub outputs: Vec<PathBuf>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfInfo {
    pub page_count: usize,
    /// 첫 페이지 크기(pt)
    pub width: f32,
    pub height: f32,
}

pub struct Engine {
    pdfium: Pdfium,
    ocr: Option<TesseractCli>,
}

impl Engine {
    /// `pdfium_dirs`: pdfium 동적 라이브러리를 찾을 폴더 후보(앞에서부터 시도). 모두 실패하면 시스템 라이브러리.
    /// 프로세스당 한 번만 만들어 재사용해야 한다.
    pub fn new(pdfium_dirs: &[PathBuf], ocr: Option<TesseractCli>) -> Result<Self> {
        let mut last_err = String::from("라이브러리를 찾을 수 없음");
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(dir) = std::env::var_os("PDFIUM_DIR") {
            candidates.push(PathBuf::from(dir));
        }
        candidates.extend(pdfium_dirs.iter().cloned());
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.to_path_buf());
            }
        }
        for dir in candidates {
            let lib = Pdfium::pdfium_platform_library_name_at_path(&dir);
            if !Path::new(&lib).exists() {
                continue;
            }
            match Pdfium::bind_to_library(&lib) {
                Ok(b) => return Ok(Self { pdfium: Pdfium::new(b), ocr }),
                Err(e) => last_err = format!("{}: {e:?}", Path::new(&lib).display()),
            }
        }
        match Pdfium::bind_to_system_library() {
            Ok(b) => Ok(Self { pdfium: Pdfium::new(b), ocr }),
            Err(_) => Err(Error::PdfiumLoad(last_err)),
        }
    }

    pub fn ocr_available(&self) -> bool {
        self.ocr.is_some()
    }

    /// 설치된 OCR 언어 코드 (Tesseract가 없으면 빈 목록)
    pub fn ocr_langs(&self) -> &[String] {
        self.ocr.as_ref().map_or(&[], |t| &t.langs)
    }

    fn open<'a>(&'a self, path: &Path, password: Option<&'a str>) -> Result<PdfDocument<'a>> {
        let password = password.filter(|p| !p.is_empty());
        // 한글 경로 등에서 안전하도록 파일을 직접 읽어 넘긴다
        let bytes = std::fs::read(path)?;
        Ok(self.pdfium.load_pdf_from_byte_vec(bytes, password)?)
    }

    pub fn inspect(&self, path: &Path, password: Option<&str>) -> Result<PdfInfo> {
        let doc = self.open(path, password)?;
        let n = doc.pages().len() as usize;
        let (width, height) = if n > 0 {
            let p = doc.pages().get(0)?;
            (p.width().value, p.height().value)
        } else {
            (0.0, 0.0)
        };
        Ok(PdfInfo { page_count: n, width, height })
    }

    /// 미리보기용 PNG (가로 `width_px`). 여러 쪽을 한 번에 요청하면 문서를 한 번만 연다.
    /// 그리지 못한 쪽은 None이라 나머지 쪽에 영향을 주지 않는다.
    pub fn thumbnails(&self, path: &Path, password: Option<&str>, pages: &[usize], width_px: u32) -> Result<Vec<Option<Vec<u8>>>> {
        let doc = self.open(path, password)?;
        let render = |p: usize| -> Result<Vec<u8>> {
            let page = doc.pages().get(p as i32)?;
            let dpi = (width_px as f32 / page.width().value * 72.0).clamp(8.0, 300.0);
            let img = pdf::render_page(&page, dpi)?;
            let mut out = Vec::new();
            image::DynamicImage::ImageRgb8(img).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)?;
            Ok(out)
        };
        Ok(pages.iter().map(|&p| render(p).ok()).collect())
    }

    /// 테스트용: 한 페이지를 이미지로만 이루어진(스캔본 같은) PDF로 저장한다.
    /// 보이는 모습은 같게 두고 내부적으로 `rotation`도 회전시키고, 바깥에 `margin` pt를 덧붙인 뒤 CropBox로 잘라 낸다.
    #[doc(hidden)]
    pub fn make_scanned_copy(&self, src: &Path, page: usize, dpi: f32, rotation: u16, margin: f32, dest: &Path) -> Result<()> {
        let doc = self.open(src, None)?;
        let page = doc.pages().get(page as i32)?;
        let img = image::DynamicImage::ImageRgb8(pdf::render_page(&page, dpi)?);
        let (w, h) = (page.width().value, page.height().value);
        // 페이지를 시계 방향으로 돌려 보여 주므로 이미지는 반대로 돌려 둔다
        let (img, rotation, w, h) = match rotation {
            90 => (img.rotate270(), PdfPageRenderRotation::Degrees90, h, w),
            180 => (img.rotate180(), PdfPageRenderRotation::Degrees180, w, h),
            270 => (img.rotate90(), PdfPageRenderRotation::Degrees270, h, w),
            _ => (img, PdfPageRenderRotation::None, w, h),
        };
        let pt = PdfPoints::new;
        let mut out = self.pdfium.create_new_pdf()?;
        let mut new_page = out.pages_mut().create_page_at_end(PdfPagePaperSize::Custom(pt(w + 2.0 * margin), pt(h + 2.0 * margin)))?;
        new_page.objects_mut().create_image_object(pt(margin), pt(margin), &img, Some(pt(w)), Some(pt(h)))?;
        new_page.set_rotation(rotation);
        if margin > 0.0 {
            new_page.boundaries_mut().set_crop(PdfRect::new(pt(margin), pt(margin), pt(margin + h), pt(margin + w)))?;
        }
        out.save_to_file(dest)?;
        Ok(())
    }

    /// 테스트용: 흰 이미지 한 장으로 된 PDF
    #[doc(hidden)]
    pub fn make_blank_scan(&self, dest: &Path) -> Result<()> {
        let (w, h) = (PdfPoints::new(300.0), PdfPoints::new(400.0));
        let white = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(600, 800, image::Rgb([255; 3])));
        let mut out = self.pdfium.create_new_pdf()?;
        let mut page = out.pages_mut().create_page_at_end(PdfPagePaperSize::Custom(w, h))?;
        page.objects_mut().create_image_object(PdfPoints::ZERO, PdfPoints::ZERO, &white, Some(w), Some(h))?;
        out.save_to_file(dest)?;
        Ok(())
    }

    /// 테스트용: 페이지에서 `needle`의 글자들이 차지하는 영역
    #[doc(hidden)]
    pub fn find_text(&self, path: &Path, page: usize, needle: &str) -> Result<Option<model::Rect>> {
        let doc = self.open(path, None)?;
        let page = doc.pages().get(page as i32)?;
        let glyphs: Vec<_> = pdf::extract_raw(&doc, &page, false)?.glyphs.into_iter().filter(|g| !g.ch.is_whitespace()).collect();
        let needle: Vec<char> = needle.chars().collect();
        let hit = glyphs.windows(needle.len()).find(|w| w.iter().map(|g| g.ch).eq(needle.iter().copied()));
        Ok(hit.map(|w| w.iter().skip(1).fold(w[0].rect, |r, g| r.union(&g.rect))))
    }

    /// 디버깅용: 페이지의 글자를 pdfium 순서 그대로 보여 준다 (공백·줄바꿈은 기호로 표시).
    pub fn debug_chars(&self, path: &Path, password: Option<&str>, page: usize) -> Result<String> {
        let doc = self.open(path, password)?;
        let page = doc.pages().get(page as i32)?;
        let raw = pdf::extract_raw(&doc, &page, false)?;
        let mut out = String::new();
        for g in &raw.glyphs {
            match g.ch {
                ' ' => out.push('␣'),
                '\r' => out.push('␍'),
                '\n' => out.push_str("␊\n"),
                c if c.is_whitespace() || c.is_control() => out.push_str(&format!("<U+{:04X}>", c as u32)),
                c => out.push(c),
            }
        }
        for f in pdf::debug_fonts(&page) {
            out.push_str(&format!("\n-- 글꼴: {f}"));
        }
        let bold: String = raw.glyphs.iter().filter(|g| g.bold).map(|g| g.ch).collect();
        out.push_str(&format!("\n-- 굵게: {bold}"));
        out.push_str(&format!("\n-- 수평선 {} / 수직선 {}\n", raw.h_lines.len(), raw.v_lines.len()));
        Ok(out)
    }

    pub fn convert(&self, job: &Job, progress: &(dyn Fn(Progress) + Sync), cancel: &AtomicBool) -> Result<Outcome> {
        let doc = self.open(&job.input, job.options.password.as_deref())?;
        let total = doc.pages().len() as usize;
        let pages = parse_page_range(job.options.pages.as_deref(), total)?;
        if pages.is_empty() {
            return Err(Error::PageRange("변환할 페이지가 없습니다".into()));
        }
        std::fs::create_dir_all(&job.output_dir)?;
        let stem = job.input.file_stem().and_then(|s| s.to_str()).unwrap_or("output").to_string();
        let check = || if cancel.load(Ordering::Relaxed) { Err(Error::Cancelled) } else { Ok(()) };
        let check: &(dyn Fn() -> Result<()> + Sync) = &check;

        if job.format.is_image() {
            return export::image::export(&doc, &pages, job, &stem, progress, check);
        }

        if job.format == Format::Pdf {
            drop(doc);
            return export::searchable::export(self, &pages, job, &stem, progress, check);
        }

        // "원본 그대로" PPTX는 페이지 이미지만 쓰므로 텍스트 추출과 OCR을 건너뛴다
        let exact_pptx = job.format == Format::Pptx && job.options.pptx_mode == PptxMode::Exact;
        let ir = if exact_pptx {
            let mut ir = model::DocumentIr::default();
            for &p in &pages {
                let page = doc.pages().get(p as i32)?;
                ir.pages.push(model::PageIr { index: p, width: page.width().value, height: page.height().value, blocks: Vec::new(), ocr_used: false });
            }
            ir
        } else {
            extract::build_ir(&doc, &pages, &job.options, self.ocr.as_ref(), progress, check)?
        };
        check()?;
        progress(Progress { stage: "저장", current: 0, total: 1 });
        let mut outcome = Outcome { outputs: Vec::new(), warnings: ir.warnings.clone() };
        let single = |ext: &str| unique_path(&job.output_dir.join(format!("{stem}.{ext}")));

        match job.format {
            Format::Txt => {
                let path = single("txt");
                std::fs::write(&path, export::text::to_text(&ir))?;
                outcome.outputs.push(path);
            }
            Format::Markdown => {
                let path = single("md");
                let image_dir_name = format!("{}_images", path.file_stem().and_then(|s| s.to_str()).unwrap_or(&stem));
                let (md, images) = export::markdown::to_markdown(&ir, &image_dir_name);
                if !images.is_empty() {
                    let dir = job.output_dir.join(&image_dir_name);
                    std::fs::create_dir_all(&dir)?;
                    for (name, data) in images {
                        std::fs::write(dir.join(name), data)?;
                    }
                }
                std::fs::write(&path, md)?;
                outcome.outputs.push(path);
            }
            Format::Html => {
                let path = single("html");
                std::fs::write(&path, export::html::to_html(&ir, &stem))?;
                outcome.outputs.push(path);
            }
            Format::Docx => {
                let path = single("docx");
                export::docx::write_docx(&path, &ir)?;
                outcome.outputs.push(path);
            }
            Format::Hwpx => {
                let path = single("hwpx");
                export::hwpx::write_hwpx(std::fs::File::create(&path)?, &ir)?;
                outcome.outputs.push(path);
            }
            Format::Pptx => {
                let path = single("pptx");
                let backgrounds = if job.options.pptx_mode == PptxMode::Exact {
                    let mut v = Vec::with_capacity(pages.len());
                    for (i, &p) in pages.iter().enumerate() {
                        check()?;
                        progress(Progress { stage: "렌더링", current: i, total: pages.len() });
                        let page = doc.pages().get(p as i32)?;
                        let img = pdf::render_page(&page, job.options.dpi as f32)?;
                        let mut jpeg = Vec::new();
                        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, job.options.jpeg_quality.clamp(1, 100))
                            .encode_image(&img)?;
                        v.push(export::pptx::PageBackground { jpeg });
                    }
                    Some(v)
                } else {
                    None
                };
                let file = std::io::BufWriter::new(std::fs::File::create(&path)?);
                export::pptx::write_pptx(file, &ir, backgrounds.as_deref())?;
                outcome.outputs.push(path);
            }
            Format::Xlsx => {
                if export::tables_of(&ir).is_empty() {
                    outcome.warnings.push("표를 찾지 못했습니다. 페이지 텍스트를 줄 단위로 시트에 넣었습니다.".into());
                }
                let path = single("xlsx");
                export::xlsx::write_xlsx(&path, &ir)?;
                outcome.outputs.push(path);
            }
            Format::Csv => {
                let tables = export::tables_of(&ir);
                if tables.is_empty() {
                    outcome.warnings.push("표를 찾지 못해 CSV 파일을 만들지 않았습니다.".into());
                }
                for (page_no, table_no, table) in tables {
                    let path = unique_path(&job.output_dir.join(format!("{stem}_p{page_no}_t{table_no}.csv")));
                    export::csv::write_csv(&path, table)?;
                    outcome.outputs.push(path);
                }
            }
            Format::Png | Format::Jpg | Format::Webp | Format::Pdf => unreachable!(),
        }
        progress(Progress { stage: "저장", current: 1, total: 1 });
        Ok(outcome)
    }
}

/// "1-3,5,8-" → 0부터 시작하는 페이지 번호 목록(오름차순, 중복 제거)
pub fn parse_page_range(spec: Option<&str>, total: usize) -> Result<Vec<usize>> {
    let spec = match spec.map(str::trim) {
        None | Some("") => return Ok((0..total).collect()),
        Some(s) => s,
    };
    let bad = || Error::PageRange(spec.to_string());
    let mut set = std::collections::BTreeSet::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => {
                let a = if a.trim().is_empty() { 1 } else { a.trim().parse::<usize>().map_err(|_| bad())? };
                if b.trim().is_empty() {
                    // "5-"처럼 끝이 열린 범위가 문서보다 뒤에서 시작하면 오류가 아니라 빈 범위
                    if a == 0 {
                        return Err(bad());
                    }
                    if a > total {
                        continue;
                    }
                    (a, total)
                } else {
                    (a, b.trim().parse::<usize>().map_err(|_| bad())?)
                }
            }
            None => {
                let n = part.parse::<usize>().map_err(|_| bad())?;
                (n, n)
            }
        };
        if a == 0 || a > b {
            return Err(bad());
        }
        for p in a..=b.min(total) {
            set.insert(p - 1);
        }
    }
    Ok(set.into_iter().collect())
}

/// 이미 있는 파일을 덮어쓰지 않도록 "이름 (1).ext" 형태의 빈 경로를 찾는다.
pub fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    let ext = path.extension().and_then(|s| s.to_str());
    for i in 1.. {
        let name = match ext {
            Some(ext) => format!("{stem} ({i}).{ext}"),
            None => format!("{stem} ({i})"),
        };
        let candidate = path.with_file_name(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_range() {
        assert_eq!(parse_page_range(None, 3).unwrap(), vec![0, 1, 2]);
        assert_eq!(parse_page_range(Some("1-2,5"), 6).unwrap(), vec![0, 1, 4]);
        assert_eq!(parse_page_range(Some("4-"), 6).unwrap(), vec![3, 4, 5]);
        assert_eq!(parse_page_range(Some("-2"), 6).unwrap(), vec![0, 1]);
        assert_eq!(parse_page_range(Some("2-99"), 3).unwrap(), vec![1, 2]);
        assert_eq!(parse_page_range(Some("5-"), 3).unwrap(), Vec::<usize>::new());
        assert!(parse_page_range(Some("0-"), 3).is_err());
        assert!(parse_page_range(Some("0"), 3).is_err());
        assert!(parse_page_range(Some("3-1"), 3).is_err());
        assert!(parse_page_range(Some("a"), 3).is_err());
    }
}
