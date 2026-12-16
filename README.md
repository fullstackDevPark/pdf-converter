# PDF 변환기

PDF 문서를 이미지와 여러 문서 형식으로 바꾸는 데스크톱 앱입니다. Rust로 작성했고 macOS, Windows, Linux에서 동작합니다. 모든 변환은 사용자의 컴퓨터 안에서만 이루어집니다.

| 분류 | 형식 | 설명 |
|---|---|---|
| 이미지 | PNG, JPG, WebP | 페이지마다 한 장. 해상도(DPI)와 JPG 품질 선택 |
| 문서 | Word(DOCX) | 제목·문단·표·그림을 살린 편집 가능한 흐름형 문서 |
| | 한글(HWPX) | 제목·문단·표·그림을 살린 편집 가능한 흐름형 문서 |
| | 검색 가능한 PDF | 스캔한 페이지에 보이지 않는 글자층 추가. 원본 모양 유지, `이름_ocr.pdf`로 저장 |
| | PowerPoint(PPTX) | 페이지 한 장 = 슬라이드 한 장. 편집 가능 / 원본 그대로 모드 |
| | Excel(XLSX), CSV | 문서 안의 표를 찾아 추출 |
| 텍스트 | TXT, Markdown, HTML | 본문 추출 (Markdown·HTML은 제목·표·이미지 포함) |

파일마다 썸네일을 보고 변환할 페이지를 고를 수 있습니다.

스캔한 PDF는 Tesseract로 글자를 인식(OCR)합니다. 한국어와 영어를 기본으로 쓰며, 설치된 언어 데이터에 따라 일본어·중국어도 고를 수 있습니다.

## 구조

- `crates/pdfconv-core` — 변환 엔진. PDF → 중간 표현(IR) → 형식별 내보내기
- `crates/pdfconv-cli` — 명령줄 도구 `pdfconv`
- `src-tauri` — Tauri v2 데스크톱 앱 (엔진을 화면에 연결)
- `ui` — 화면 (Vite + TypeScript)

## 개발 환경

필요한 것: Rust(stable), Node 20 이상, pnpm, 그리고 OCR을 쓰려면 Tesseract.

```bash
# macOS 예시
brew install rustup tesseract tesseract-lang
rustup default stable

pnpm install
./scripts/fetch-pdfium.sh      # pdfium 라이브러리 내려받기 (src-tauri/resources/pdfium)
```

Windows에서는 Git Bash로 같은 스크립트를 실행합니다.

```bash
pnpm tauri dev                 # 앱 실행
cargo test -p pdfconv-core     # 엔진 테스트
pnpm test                      # 화면 로직 테스트
cargo run -p pdfconv-cli -- convert 문서.pdf --to docx   # 명령줄 변환
```

## 배포용 빌드

```bash
./scripts/bundle-tesseract.sh  # (선택) Tesseract를 앱에 동봉 — macOS는 dylibbundler 필요
pnpm tauri build
```

`v*` 태그를 올리면 `.github/workflows/release.yml`이 세 OS용 설치 파일을 만들어 초안 릴리스에 올립니다.
Linux deb 패키지는 `tesseract-ocr`, `tesseract-ocr-kor`를 의존성으로 설치하며, AppImage는 시스템에 설치된 Tesseract를 사용합니다.

## 알려진 한계

- Word·한글·PowerPoint 출력은 편집하기 쉽게 재구성한 것이라 원본 배치와 완전히 같지는 않습니다. 모양이 중요하면 PowerPoint의 "원본 그대로" 모드나 이미지 변환을 쓰세요.
- 괘선이 없는 표는 찾지 못할 수 있습니다.
- 한글은 단어 중간에서 줄이 바뀌므로, 줄을 이을 때 띄어쓰기를 어림 규칙으로 판단합니다. 일부 띄어쓰기가 원문과 다를 수 있습니다.
- 검색 가능한 PDF는 글자가 거의 없는 스캔 페이지만 처리합니다. 스캔본 위에 쪽번호나 일련번호가 글자로 10자 이상 찍혀 있으면 이미 글자가 있는 페이지로 봅니다.
- 검색 가능한 PDF로 저장하면 전자서명은 무효가 됩니다.
- 글꼴 정보가 없는 PDF(일부 브라우저 인쇄본)에서는 굵게·기울임이 유지되지 않습니다.
- 코드 서명과 공증은 설정되어 있지 않습니다.
