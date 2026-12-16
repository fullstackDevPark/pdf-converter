//! OCR. Tesseract 실행 파일을 호출해 TSV 결과를 IR 문단으로 바꾼다.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use image::{ImageEncoder, RgbImage};

use crate::model::{Line, Paragraph, Rect, Span};
use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct TesseractCli {
    pub exe: PathBuf,
    pub tessdata: Option<PathBuf>,
    pub langs: Vec<String>,
}

fn command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

impl TesseractCli {
    /// `bundled_dirs`(앱에 동봉된 위치) → PATH → 흔한 설치 위치 순으로 찾는다.
    pub fn discover(bundled_dirs: &[PathBuf]) -> Option<Self> {
        let exe_name = if cfg!(windows) { "tesseract.exe" } else { "tesseract" };
        let mut candidates: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
        for dir in bundled_dirs {
            let tessdata = dir.join("tessdata");
            candidates.push((dir.join(exe_name), tessdata.is_dir().then_some(tessdata)));
        }
        if let Some(path) = std::env::var_os("PATH") {
            // 빈 항목이나 상대 경로는 현재 폴더의 실행 파일을 가리킬 수 있으므로 쓰지 않는다
            candidates.extend(std::env::split_paths(&path).filter(|d| d.is_absolute()).map(|d| (d.join(exe_name), None)));
        }
        // GUI 앱은 셸 PATH를 물려받지 않으므로 흔한 설치 위치도 확인
        let mut common: Vec<PathBuf> = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/usr/bin", r"C:\Program Files\Tesseract-OCR", r"C:\Program Files (x86)\Tesseract-OCR"]
            .iter()
            .map(PathBuf::from)
            .collect();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            common.push(Path::new(&local).join("Programs").join("Tesseract-OCR"));
        }
        candidates.extend(common.into_iter().map(|d| (d.join(exe_name), None)));
        for (exe, tessdata) in candidates {
            if !exe.is_file() {
                continue;
            }
            let mut cli = TesseractCli { exe, tessdata, langs: Vec::new() };
            // 인식에 쓸 언어 데이터가 하나도 없으면 쓸 수 없는 설치로 본다
            if let Some(langs) = cli.list_langs().filter(|l| !l.is_empty()) {
                cli.langs = langs;
                return Some(cli);
            }
        }
        None
    }

    fn base_command(&self) -> Command {
        let mut cmd = command(&self.exe);
        if let Some(dir) = &self.tessdata {
            cmd.arg("--tessdata-dir").arg(dir);
        }
        cmd
    }

    fn list_langs(&self) -> Option<Vec<String>> {
        let out = self.base_command().arg("--list-langs").output().ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        Some(text.lines().skip(1).map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && l != "osd").collect())
    }

    fn is_installed(&self, lang: &str) -> bool {
        self.langs.iter().any(|l| l == lang)
    }

    /// 요청 언어 중 설치된 것만 남긴다. (예: "kor+eng")
    pub fn usable_langs(&self, requested: &str) -> Option<String> {
        let v: Vec<&str> = split_langs(requested).filter(|l| self.is_installed(l)).collect();
        (!v.is_empty()).then(|| v.join("+"))
    }

    /// 요청 언어 중 설치되지 않아 쓰지 못하는 것
    pub fn missing_langs<'a>(&self, requested: &'a str) -> Vec<&'a str> {
        split_langs(requested).filter(|l| !self.is_installed(l)).collect()
    }

    /// 페이지 이미지를 인식해 문단 목록(좌표 단위 pt)을 돌려준다.
    /// `cancelled`가 참이 되면 실행 중인 Tesseract를 종료하고 `Error::Cancelled`를 돌려준다.
    pub fn recognize(&self, image: &RgbImage, dpi: f32, lang: &str, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<Vec<Paragraph>> {
        let lang = self
            .usable_langs(lang)
            .ok_or_else(|| Error::Write(format!("OCR 언어 데이터가 설치되어 있지 않습니다: {lang}")))?;
        // 임시 파일 없이 표준 입력으로 이미지를 넘긴다
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new_with_quality(&mut png, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::NoFilter)
            .write_image(image.as_raw(), image.width(), image.height(), image::ExtendedColorType::Rgb8)?;
        let mut child = self
            .base_command()
            .args(["stdin", "stdout", "-l", &lang, "--dpi", &format!("{}", dpi.round() as u32), "--psm", "3", "tsv"])
            // 페이지 단위로 이미 병렬 실행하므로 Tesseract 내부 스레드는 하나로 제한
            .env("OMP_THREAD_LIMIT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("stdin은 piped로 열었다");
        let mut stdout = child.stdout.take().expect("stdout은 piped로 열었다");
        let mut stderr = child.stderr.take().expect("stderr는 piped로 열었다");

        // 파이프가 차서 서로 기다리는 일이 없도록 입출력은 각각 별도 스레드에서 처리하고,
        // 이 스레드는 종료와 취소만 지켜본다.
        let (status, out, err) = std::thread::scope(|scope| -> std::io::Result<_> {
            scope.spawn(move || {
                let _ = stdin.write_all(&png);
            });
            let out = scope.spawn(move || {
                let mut buf = Vec::new();
                let _ = stdout.read_to_end(&mut buf);
                buf
            });
            let err = scope.spawn(move || {
                let mut buf = Vec::new();
                let _ = stderr.read_to_end(&mut buf);
                buf
            });
            let status = loop {
                if let Some(status) = child.try_wait()? {
                    break Some(status);
                }
                if cancelled() {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
            };
            Ok((status, out.join().unwrap_or_default(), err.join().unwrap_or_default()))
        })?;

        let Some(status) = status else { return Err(Error::Cancelled) };
        if !status.success() {
            return Err(Error::Write(format!("Tesseract 실행 실패: {}", String::from_utf8_lossy(&err).trim())));
        }
        Ok(parse_tsv(&String::from_utf8_lossy(&out), 72.0 / dpi))
    }
}

fn split_langs(spec: &str) -> impl Iterator<Item = &str> {
    spec.split('+').map(str::trim).filter(|l| !l.is_empty())
}

/// 한 줄을 이루는 단어와 그 위치
type Words = Vec<(Rect, String)>;

/// Tesseract TSV → 문단. `scale`: 픽셀 → pt 배율.
pub fn parse_tsv(tsv: &str, scale: f32) -> Vec<Paragraph> {
    // (block, par) → line → 단어들
    let mut paras: BTreeMap<(u32, u32), BTreeMap<u32, Words>> = BTreeMap::new();
    for row in tsv.lines().skip(1) {
        let cols: Vec<&str> = row.splitn(12, '\t').collect();
        if cols.len() < 12 || cols[0] != "5" {
            continue;
        }
        let text = cols[11].trim();
        let conf: f32 = cols[10].parse().unwrap_or(-1.0);
        if text.is_empty() || conf < 0.0 {
            continue;
        }
        let n = |i: usize| cols[i].parse::<f32>().unwrap_or(0.0);
        let id = |i: usize| cols[i].parse::<u32>().unwrap_or(0);
        let (l, t, w, h) = (n(6), n(7), n(8), n(9));
        let rect = Rect::new(l * scale, t * scale, (l + w) * scale, (t + h) * scale);
        paras.entry((id(2), id(3))).or_default().entry(id(4)).or_default().push((rect, text.to_string()));
    }

    let mut out = Vec::new();
    for (_, lines) in paras {
        let mut plines = Vec::new();
        for (_, words) in lines {
            let mut bbox = words[0].0;
            for (r, _) in &words {
                bbox = bbox.union(r);
            }
            let text = words.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(" ");
            // 줄 높이(글자 상자)에서 글꼴 크기를 어림한다
            let font_size = (bbox.height() * 0.85).clamp(5.0, 72.0);
            plines.push(Line { bbox, spans: vec![Span { text, font_size, bold: false, italic: false }] });
        }
        if plines.is_empty() {
            continue;
        }
        // 한 문단 안에서는 글꼴 크기를 중앙값으로 통일 (줄마다 흔들리지 않게)
        let mut sizes: Vec<f32> = plines.iter().map(|l| l.spans[0].font_size).collect();
        sizes.sort_by(|a, b| a.total_cmp(b));
        let median = (sizes[sizes.len() / 2] * 2.0).round() / 2.0;
        let mut bbox = plines[0].bbox;
        for l in &mut plines {
            l.spans[0].font_size = median;
            bbox = bbox.union(&l.bbox);
        }
        out.push(Paragraph { bbox, lines: plines, heading_level: None });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_requested_langs_by_availability() {
        let cli = TesseractCli { exe: PathBuf::new(), tessdata: None, langs: vec!["eng".into(), "kor".into()] };
        assert_eq!(cli.usable_langs("kor+jpn+eng").as_deref(), Some("kor+eng"));
        assert_eq!(cli.missing_langs("kor+jpn+eng"), ["jpn"]);
        assert_eq!(cli.usable_langs("jpn"), None);
        assert!(cli.missing_langs("kor+eng").is_empty());
    }

    #[test]
    fn parses_words_into_lines_and_paragraphs() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
1\t1\t0\t0\t0\t0\t0\t0\t2480\t3508\t-1\t\n\
5\t1\t1\t1\t1\t1\t300\t300\t200\t50\t96.1\t안녕하세요\n\
5\t1\t1\t1\t1\t2\t520\t300\t150\t50\t95.0\tPDF\n\
5\t1\t1\t1\t2\t1\t300\t370\t180\t50\t91.0\t둘째\n\
5\t1\t2\t1\t1\t1\t300\t600\t180\t50\t91.0\t다음\n";
        let paras = parse_tsv(tsv, 72.0 / 300.0);
        assert_eq!(paras.len(), 2);
        assert_eq!(paras[0].lines.len(), 2);
        assert_eq!(paras[0].lines[0].text(), "안녕하세요 PDF");
        assert!((paras[0].bbox.x0 - 72.0).abs() < 0.01);
        assert_eq!(paras[1].text(), "다음");
    }
}
