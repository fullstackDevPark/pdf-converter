#!/usr/bin/env bash
# 앱에 동봉할 Tesseract(실행 파일 + 한국어·영어 데이터)를 src-tauri/resources/tesseract 에 모은다.
# - macOS: Homebrew의 tesseract를 복사하고 dylibbundler로 의존 라이브러리를 함께 넣는다.
#          (사전 설치: brew install tesseract tesseract-lang dylibbundler)
# - Windows(Git Bash): 설치된 Tesseract-OCR 폴더를 복사한다. (사전 설치: choco install tesseract)
# - Linux: 동봉하지 않는다. deb 패키지는 tesseract-ocr, tesseract-ocr-kor 에 의존한다.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
dest="$root/src-tauri/resources/tesseract"
langs=(eng kor osd)
data_url="https://github.com/tesseract-ocr/tessdata_fast/raw/main"

mkdir -p "$dest/tessdata"

case "$(uname -s)" in
  Darwin)
    exe="$(command -v tesseract)"
    prefix="$(brew --prefix)"
    cp -f "$exe" "$dest/tesseract"
    chmod u+w "$dest/tesseract"
    rm -rf "$dest/libs"
    dylibbundler -od -b -x "$dest/tesseract" -d "$dest/libs" -p @executable_path/libs
    for l in "${langs[@]}"; do
      cp -f "$prefix/share/tessdata/$l.traineddata" "$dest/tessdata/"
    done
    ;;
  MINGW*|MSYS*)
    src="${TESSERACT_DIR:-/c/Program Files/Tesseract-OCR}"
    cp -f "$src"/*.exe "$src"/*.dll "$dest/"
    for l in "${langs[@]}"; do
      if [ -f "$src/tessdata/$l.traineddata" ]; then
        cp -f "$src/tessdata/$l.traineddata" "$dest/tessdata/"
      else
        curl -fsSL "$data_url/$l.traineddata" -o "$dest/tessdata/$l.traineddata"
      fi
    done
    ;;
  *)
    echo "이 플랫폼에서는 Tesseract를 동봉하지 않습니다 (시스템 설치본 사용)."
    exit 0
    ;;
esac

echo "완료: $dest"
ls "$dest" "$dest/tessdata"
