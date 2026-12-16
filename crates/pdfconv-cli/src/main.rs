//! 헤드리스 변환 도구. 엔진 검증과 일괄 처리에 쓴다.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use anyhow::{anyhow, Context};
use clap::{Parser, Subcommand};
use pdfconv_core::{Engine, Format, Job, OcrMode, Options, PptxMode, TesseractCli};

#[derive(Parser)]
#[command(name = "pdfconv", about = "PDF를 이미지·문서 형식으로 변환합니다", version)]
struct Cli {
    /// pdfium 동적 라이브러리가 있는 폴더 (기본: PDFIUM_DIR, 실행 파일 폴더, 개발용 리소스 폴더)
    #[arg(long, global = true)]
    pdfium_dir: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// PDF 변환
    Convert {
        input: PathBuf,
        /// png, jpg, webp, pdf(검색 가능한 PDF), txt, md, html, docx, hwpx, pptx, xlsx, csv
        #[arg(long = "to")]
        to: String,
        /// 출력 폴더 (기본: 입력 파일과 같은 폴더)
        #[arg(short, long)]
        out: Option<PathBuf>,
        #[arg(long, default_value_t = 150)]
        dpi: u32,
        #[arg(long, default_value_t = 90)]
        quality: u8,
        /// 예: 1-3,5,8-
        #[arg(long)]
        pages: Option<String>,
        #[arg(long)]
        password: Option<String>,
        /// auto, off, force (pdf 형식은 늘 스캔한 페이지만 인식)
        #[arg(long, default_value = "auto")]
        ocr: String,
        #[arg(long, default_value = "kor+eng")]
        ocr_lang: String,
        /// PPTX를 페이지 이미지로 채움 (모양 보존)
        #[arg(long)]
        exact: bool,
    },
    /// (디버깅) 페이지의 글자 순서를 그대로 출력
    #[command(hide = true)]
    Dump {
        input: PathBuf,
        #[arg(long, default_value_t = 1)]
        page: usize,
    },
    /// 페이지 수 등 정보 표시
    Info {
        input: PathBuf,
        #[arg(long)]
        password: Option<String>,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    #[allow(unused_mut)]
    let mut dirs: Vec<PathBuf> = cli.pdfium_dir.into_iter().collect();
    // 개발 중에는 소스 트리의 리소스 폴더도 찾는다
    #[cfg(debug_assertions)]
    dirs.push(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../src-tauri/resources/pdfium")));
    let engine = Engine::new(&dirs, TesseractCli::discover(&[]))?;

    match cli.cmd {
        Cmd::Dump { input, page } => {
            print!("{}", engine.debug_chars(&input, None, page.saturating_sub(1))?);
        }
        Cmd::Info { input, password } => {
            let info = engine.inspect(&input, password.as_deref())?;
            println!("페이지 수: {}", info.page_count);
            println!("첫 페이지 크기: {:.0} x {:.0} pt", info.width, info.height);
            println!("OCR 사용 가능: {}", if engine.ocr_available() { "예" } else { "아니오" });
        }
        Cmd::Convert { input, to, out, dpi, quality, pages, password, ocr, ocr_lang, exact } => {
            let format = Format::parse(&to).ok_or_else(|| anyhow!("지원하지 않는 형식: {to}"))?;
            let ocr = match ocr.as_str() {
                "auto" => OcrMode::Auto,
                "off" => OcrMode::Off,
                "force" => OcrMode::Force,
                other => return Err(anyhow!("--ocr 값이 올바르지 않습니다: {other}")),
            };
            let output_dir = match out {
                Some(o) => o,
                None => input.parent().map(|p| p.to_path_buf()).filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| PathBuf::from(".")),
            };
            let job = Job {
                input: input.clone(),
                output_dir,
                format,
                options: Options {
                    dpi,
                    jpeg_quality: quality,
                    pages,
                    password,
                    ocr,
                    ocr_lang,
                    pptx_mode: if exact { PptxMode::Exact } else { PptxMode::Editable },
                },
            };
            let cancel = AtomicBool::new(false);
            let outcome = engine
                .convert(&job, &|p| eprint!("\r{} {}/{}   ", p.stage, p.current, p.total), &cancel)
                .with_context(|| format!("변환 실패: {}", input.display()))?;
            eprintln!();
            for w in &outcome.warnings {
                eprintln!("경고: {w}");
            }
            for o in &outcome.outputs {
                println!("{}", o.display());
            }
        }
    }
    Ok(())
}
