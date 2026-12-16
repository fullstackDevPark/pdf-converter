# PDF 변환기

PDF 문서를 이미지와 여러 문서 형식으로 바꾸는 데스크톱 앱입니다. Rust로 작성했고 macOS, Windows, Linux에서 동작합니다. 모든 변환은 사용자의 컴퓨터 안에서만 이루어집니다.

| 분류 | 형식 | 설명 |
|---|---|---|
| 이미지 | PNG, JPG, WebP | 페이지마다 한 장. 해상도(DPI)와 JPG 품질 선택 |
| 문서 | Word(DOCX) | 제목·문단·표·그림을 살린 편집 가능한 흐름형 문서 |
| | 한글(HWPX) | 제목·문단·표·그림을 살린 편집 가능한 흐름형 문서. 예전 HWP 형식은 만들지 않음 |
| | 검색 가능한 PDF | 스캔한 페이지에 보이지 않는 글자층 추가. 원본 모양 유지, `이름_ocr.pdf`로 저장 |
| | PowerPoint(PPTX) | 페이지 한 장 = 슬라이드 한 장. 편집 가능 / 원본 그대로 모드 |
| | Excel(XLSX), CSV | 문서 안의 표를 찾아 추출 |
| 텍스트 | TXT, Markdown, HTML | 본문 추출 (Markdown·HTML은 제목·표·이미지 포함) |

## 사용법

1. PDF 파일을 창에 끌어다 놓거나 "파일 추가"로 고릅니다. 여러 파일을 한 번에 변환할 수 있습니다.
2. 일부 페이지만 필요하면 파일 옆의 "페이지 선택"에서 썸네일을 보고 고르거나 `1-3, 5`처럼 범위를 입력합니다.
3. 변환 형식과 옵션을 고르고 "변환"을 누릅니다. 결과는 원본과 같은 폴더에 저장되며, 저장 위치를 바꿀 수 있습니다.

파일을 더 추가해 변환하면 같은 설정으로 이미 끝난 파일은 건너뜁니다. 모두 끝났을 때는 "다시 변환"으로 전체를 다시 만들 수 있습니다. 고른 형식과 옵션, 저장 위치는 다음에 앱을 열 때도 유지됩니다. 페이지 범위와 암호는 저장하지 않습니다.

스캔한 PDF는 Tesseract로 글자를 인식(OCR)합니다. 한국어와 영어를 기본으로 쓰며, 설치된 언어 데이터에 따라 일본어·중국어도 고를 수 있습니다.

## 구조

- `crates/pdfconv-core` — 변환 엔진. PDF → 중간 표현(IR) → 형식별 내보내기
- `crates/pdfconv-cli` — 명령줄 도구 `pdfconv`
- `src-tauri` — Tauri v2 데스크톱 앱 (엔진을 화면에 연결)
- `ui` — 화면 (Vite + TypeScript)

## 개발 환경

필요한 것: Rust(stable), Node 22.18 이상(CI는 24), pnpm 11, 그리고 OCR을 쓰려면 Tesseract.

```bash
# macOS 예시
brew install rustup tesseract tesseract-lang
rustup default stable

pnpm install
./scripts/fetch-pdfium.sh      # pdfium 라이브러리 내려받기 (src-tauri/resources/pdfium)
```

Windows에서는 Git Bash로 같은 스크립트를 실행합니다. Ubuntu에서는 다음 패키지가 먼저 필요합니다.

```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf tesseract-ocr tesseract-ocr-kor
```

자주 쓰는 명령:

```bash
pnpm tauri dev                 # 앱 실행
cargo test -p pdfconv-core     # 엔진 테스트
pnpm test                      # 화면 로직 테스트
```

### 명령줄 변환

```bash
cargo run -p pdfconv-cli -- convert 문서.pdf --to hwpx --pages 1-3,5
```

`--to`에는 `png`, `jpg`, `webp`, `pdf`(검색 가능한 PDF), `txt`, `md`, `html`, `docx`, `hwpx`, `pptx`, `xlsx`, `csv`를 쓸 수 있습니다. OCR 언어(`--ocr-lang kor+eng`)와 해상도(`--dpi`) 등 나머지 옵션은 `convert --help`로 볼 수 있습니다.

## 배포용 빌드

```bash
./scripts/bundle-tesseract.sh  # (선택) Tesseract를 앱에 동봉
pnpm tauri build               # 결과: target/release/bundle
```

| OS | 설치 파일 | Tesseract |
|---|---|---|
| macOS | dmg | 동봉. 먼저 `brew install tesseract tesseract-lang dylibbundler` |
| Windows | msi, exe | 동봉. 먼저 `choco install tesseract` |
| Linux | deb, rpm, AppImage | 시스템에 설치된 것을 사용. deb는 `tesseract-ocr`, `tesseract-ocr-kor`를 함께 설치하고, rpm과 AppImage는 직접 설치해야 함 |

Linux 패키지 이름에는 한글을 쓸 수 없어 Linux에서만 앱 이름이 "PDF Converter"입니다. OS별 설정은 `src-tauri/tauri.linux.conf.json`과 `src-tauri/tauri.windows.conf.json`에 있습니다.

### GitHub Actions

- `ci.yml` — PR과 `main` 푸시마다 세 OS에서 테스트, clippy, 설치 파일 빌드를 실행합니다. 설치 파일은 실행 결과에 7일 동안 보관됩니다.
- `release.yml` — `v*` 태그를 올리거나 수동으로 실행하면 세 OS용 설치 파일을 만들어 초안 릴리스에 올립니다.

## 알려진 한계

- Word·한글·PowerPoint 출력은 편집하기 쉽게 재구성한 것이라 원본 배치와 완전히 같지는 않습니다. 모양이 중요하면 PowerPoint의 "원본 그대로" 모드나 이미지 변환을 쓰세요.
- 괘선이 없는 표는 찾지 못할 수 있습니다.
- 한글은 단어 중간에서 줄이 바뀌므로, 줄을 이을 때 띄어쓰기를 어림 규칙으로 판단합니다. 일부 띄어쓰기가 원문과 다를 수 있습니다.
- 검색 가능한 PDF는 글자가 거의 없는 스캔 페이지만 처리합니다. 스캔본 위에 쪽번호나 일련번호가 글자로 10자 이상 찍혀 있으면 이미 글자가 있는 페이지로 봅니다.
- 검색 가능한 PDF로 저장하면 전자서명은 무효가 됩니다.
- 글꼴 정보가 없는 PDF(일부 브라우저 인쇄본)에서는 굵게·기울임이 유지되지 않습니다.
- 코드 서명과 공증은 설정되어 있지 않습니다.
