//! Tauri 앱: 변환 엔진(pdfconv-core)을 화면에 연결한다.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use base64::Engine as _;
use pdfconv_core::{Engine, Error, Format, Job, Options, TesseractCli};
use serde::{Deserialize, Serialize};
use tauri::path::BaseDirectory;
use tauri::{AppHandle, Emitter, Manager, State};

struct AppState {
    /// pdfium을 불러오지 못하면 오류 메시지를 담아 두고 명령마다 돌려준다
    engine: Result<Arc<Engine>, String>,
    cancel: Arc<AtomicBool>,
    busy: AtomicBool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CmdError {
    /// "password" | "cancelled" | "busy" | "other"
    kind: &'static str,
    message: String,
}

impl From<Error> for CmdError {
    fn from(e: Error) -> Self {
        let kind = match e {
            Error::Password => "password",
            Error::Cancelled => "cancelled",
            _ => "other",
        };
        CmdError { kind, message: e.to_string() }
    }
}

fn other(message: impl Into<String>) -> CmdError {
    CmdError { kind: "other", message: message.into() }
}

fn engine(state: &State<AppState>) -> Result<Arc<Engine>, CmdError> {
    state.engine.clone().map_err(other)
}

/// 엔진 호출은 오래 걸릴 수 있으므로 별도 스레드에서 실행한다.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, CmdError> + Send + 'static) -> Result<T, CmdError> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| other(format!("내부 오류: {e}")))?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EngineStatus {
    ready: bool,
    error: Option<String>,
    ocr_available: bool,
    /// 설치된 OCR 언어 (예: "kor", "eng")
    ocr_langs: Vec<String>,
}

#[tauri::command]
fn engine_status(state: State<AppState>) -> EngineStatus {
    match &state.engine {
        Ok(e) => EngineStatus { ready: true, error: None, ocr_available: e.ocr_available(), ocr_langs: e.ocr_langs().to_vec() },
        Err(msg) => EngineStatus { ready: false, error: Some(msg.clone()), ocr_available: false, ocr_langs: Vec::new() },
    }
}

#[tauri::command]
async fn inspect_pdf(state: State<'_, AppState>, path: String, password: Option<String>) -> Result<pdfconv_core::PdfInfo, CmdError> {
    let engine = engine(&state)?;
    blocking(move || Ok(engine.inspect(&PathBuf::from(path), password.as_deref())?)).await
}

/// 한 번에 그릴 수 있는 미리보기 수
const MAX_THUMBNAILS: usize = 12;

/// 미리보기 이미지들을 data URL로 돌려준다. `pages`는 0부터 시작하고, 그리지 못한 쪽은 null이다.
#[tauri::command]
async fn render_thumbnails(state: State<'_, AppState>, path: String, password: Option<String>, pages: Vec<usize>, width: u32) -> Result<Vec<Option<String>>, CmdError> {
    if pages.len() > MAX_THUMBNAILS {
        return Err(other(format!("미리보기는 한 번에 {MAX_THUMBNAILS}쪽까지 요청할 수 있습니다")));
    }
    let engine = engine(&state)?;
    blocking(move || {
        let images = engine.thumbnails(&PathBuf::from(path), password.as_deref(), &pages, width.clamp(32, 1200))?;
        let to_url = |png: Vec<u8>| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png));
        Ok(images.into_iter().map(|png| png.map(to_url)).collect())
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileRequest {
    path: String,
    password: Option<String>,
    /// 변환할 페이지 범위. None이면 전체
    pages: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConvertRequest {
    files: Vec<FileRequest>,
    format: Format,
    options: Options,
    /// None이면 각 원본 파일과 같은 폴더
    output_dir: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FileResult {
    input: String,
    outputs: Vec<String>,
    warnings: Vec<String>,
    error: Option<CmdError>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    file_index: usize,
    stage: &'static str,
    current: usize,
    total: usize,
}

/// 파일들을 차례로 변환한다. 진행 상황은 "convert-progress" 이벤트로 보낸다.
#[tauri::command]
async fn start_convert(app: AppHandle, state: State<'_, AppState>, request: ConvertRequest) -> Result<Vec<FileResult>, CmdError> {
    let engine = engine(&state)?;
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err(CmdError { kind: "busy", message: "이미 변환이 진행 중입니다".into() });
    }
    let cancel = state.cancel.clone();
    cancel.store(false, Ordering::SeqCst);

    let result = blocking(move || {
        let mut results = Vec::with_capacity(request.files.len());
        for (file_index, file) in request.files.into_iter().enumerate() {
            let input = PathBuf::from(&file.path);
            let output_dir = match &request.output_dir {
                Some(dir) => PathBuf::from(dir),
                None => input.parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")),
            };
            let mut options = request.options.clone();
            options.password = file.password;
            options.pages = file.pages;
            let job = Job { input, output_dir, format: request.format, options };
            let app = app.clone();
            let progress = move |p: pdfconv_core::Progress| {
                let _ = app.emit("convert-progress", ProgressEvent { file_index, stage: p.stage, current: p.current, total: p.total });
            };
            let cancelled = cancel.load(Ordering::SeqCst);
            // 한 파일에서 예기치 못한 오류(패닉)가 나도 나머지 파일의 결과는 지킨다
            let outcome = if cancelled {
                Err(Error::Cancelled)
            } else {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.convert(&job, &progress, &cancel)))
                    .unwrap_or_else(|_| Err(Error::Pdf("변환 중 예기치 못한 오류가 발생했습니다".into())))
            };
            results.push(match outcome {
                Ok(o) => FileResult {
                    input: file.path,
                    outputs: o.outputs.iter().map(|p| p.to_string_lossy().into_owned()).collect(),
                    warnings: o.warnings,
                    error: None,
                },
                Err(e) => FileResult { input: file.path, outputs: Vec::new(), warnings: Vec::new(), error: Some(e.into()) },
            });
        }
        Ok(results)
    })
    .await;

    state.busy.store(false, Ordering::SeqCst);
    result
}

#[tauri::command]
fn cancel_convert(state: State<AppState>) {
    state.cancel.store(true, Ordering::SeqCst);
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let resource = |rel: &str| app.path().resolve(rel, BaseDirectory::Resource).ok();
            // 앱에 동봉된 위치 → 개발 중인 소스 트리 순으로 찾는다
            #[allow(unused_mut)]
            let mut pdfium_dirs: Vec<PathBuf> = resource("resources/pdfium").into_iter().collect();
            #[cfg(debug_assertions)]
            pdfium_dirs.push(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/resources/pdfium")));
            let tesseract_dirs: Vec<PathBuf> = resource("resources/tesseract").into_iter().collect();

            let engine = Engine::new(&pdfium_dirs, TesseractCli::discover(&tesseract_dirs)).map(Arc::new).map_err(|e| e.to_string());
            app.manage(AppState { engine, cancel: Arc::new(AtomicBool::new(false)), busy: AtomicBool::new(false) });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![engine_status, inspect_pdf, render_thumbnails, start_convert, cancel_convert])
        .run(tauri::generate_context!())
        .expect("앱을 시작하지 못했습니다");
}
