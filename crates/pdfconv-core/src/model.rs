//! 중간 표현(IR). 모든 문서형 출력은 PDF → IR → exporter 경로를 탄다.
//! 좌표 단위는 포인트(1/72인치), 원점은 페이지 왼쪽 위.

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self { x0: x0.min(x1), y0: y0.min(y1), x1: x0.max(x1), y1: y0.max(y1) }
    }
    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }
    pub fn center_x(&self) -> f32 {
        (self.x0 + self.x1) / 2.0
    }
    pub fn center_y(&self) -> f32 {
        (self.y0 + self.y1) / 2.0
    }
    pub fn union(&self, o: &Rect) -> Rect {
        Rect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }
}

#[derive(Debug, Clone, Default)]
pub struct DocumentIr {
    pub pages: Vec<PageIr>,
    /// 사용자에게 보여 줄 경고 (OCR 불가, 표 없음 등)
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PageIr {
    /// 0부터 시작하는 원본 페이지 번호
    pub index: usize,
    pub width: f32,
    pub height: f32,
    /// 읽기 순서로 정렬된 블록
    pub blocks: Vec<Block>,
    pub ocr_used: bool,
}

#[derive(Debug, Clone)]
pub enum Block {
    Paragraph(Paragraph),
    Image(ImageBlock),
    Table(Table),
}

impl Block {
    pub fn bbox(&self) -> Rect {
        match self {
            Block::Paragraph(p) => p.bbox,
            Block::Image(i) => i.bbox,
            Block::Table(t) => t.bbox,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Paragraph {
    pub bbox: Rect,
    pub lines: Vec<Line>,
    /// 1~3: 제목 수준, None: 본문
    pub heading_level: Option<u8>,
}

impl Paragraph {
    /// `i`번째 줄과 다음 줄을 이을 때 공백을 넣을지 판단한다.
    /// 한글·한자는 단어 중간에서도 줄이 바뀌므로 줄 끝만으로는 띄어쓰기를 알 수 없다. 그래서
    /// - 줄이 오른쪽 끝까지 차지 않았으면(다음 글자가 들어갈 자리가 있었으면) 띄어쓰기에서 끊긴 것으로 보고,
    /// - 끝까지 찬 줄은 마지막 글자가 조사·어미처럼 어절 끝에 흔한 글자일 때만 공백을 넣는다. (어림 규칙)
    fn space_between(&self, i: usize) -> bool {
        let (Some(a), Some(b)) = (self.lines.get(i), self.lines.get(i + 1)) else { return false };
        let last = a.text().trim_end().chars().last();
        let first = b.text().trim_start().chars().next();
        let (Some(last), Some(first)) = (last, first) else { return false };
        if !(is_cjk(last) && is_cjk(first)) {
            return true;
        }
        let size = self.font_size().max(1.0);
        let right = self.lines[..self.lines.len() - 1].iter().map(|l| l.bbox.x1).fold(f32::MIN, f32::max);
        if right - a.bbox.x1 > 0.9 * size {
            return true;
        }
        "은는이가을를에의로와과도만다요서고며면지게들등및더또수것때".contains(last)
    }

    /// 줄바꿈을 이어 붙인 문단 텍스트.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            let t = line.text();
            let t = t.trim();
            if t.is_empty() {
                continue;
            }
            if !out.is_empty() {
                if out.ends_with('-') && out.chars().rev().nth(1).is_some_and(|c| c.is_ascii_alphabetic()) && t.starts_with(|c: char| c.is_ascii_lowercase()) {
                    out.pop();
                } else if i > 0 && self.space_between(i - 1) {
                    out.push(' ');
                }
            }
            out.push_str(t);
        }
        out
    }

    /// 서식(굵게/기울임/크기)이 같은 구간으로 합친 span 목록.
    pub fn merged_spans(&self) -> Vec<Span> {
        let mut out: Vec<Span> = Vec::new();
        for (i, line) in self.lines.iter().enumerate() {
            for (j, s) in line.spans.iter().enumerate() {
                let mut text = s.text.clone();
                if j == 0 {
                    text = text.trim_start().to_string();
                    if i > 0 && self.space_between(i - 1) {
                        text.insert(0, ' ');
                    }
                }
                if j + 1 == line.spans.len() {
                    text = text.trim_end().to_string();
                }
                match out.last_mut() {
                    Some(last) if last.bold == s.bold && last.italic == s.italic && (last.font_size - s.font_size).abs() < 0.5 => {
                        last.text.push_str(&text)
                    }
                    _ => out.push(Span { text, ..s.clone() }),
                }
            }
        }
        if let Some(first) = out.first_mut() {
            first.text = first.text.trim_start().to_string();
        }
        if let Some(last) = out.last_mut() {
            last.text = last.text.trim_end().to_string();
        }
        out.retain(|s| !s.text.is_empty());
        out
    }

    pub fn font_size(&self) -> f32 {
        self.lines.iter().flat_map(|l| l.spans.iter()).map(|s| s.font_size).fold(0.0, f32::max)
    }
}

#[derive(Debug, Clone)]
pub struct Line {
    pub bbox: Rect,
    pub spans: Vec<Span>,
}

impl Line {
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

#[derive(Debug, Clone)]
pub struct Span {
    pub text: String,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Debug, Clone)]
pub struct ImageBlock {
    pub bbox: Rect,
    /// 인코딩된 이미지 데이터
    pub data: Vec<u8>,
    /// "png" 또는 "jpeg"
    pub ext: &'static str,
    pub width_px: u32,
    pub height_px: u32,
}

#[derive(Debug, Clone)]
pub struct Table {
    pub bbox: Rect,
    /// 행 × 열 셀 텍스트 (모든 행의 열 수가 같다)
    pub rows: Vec<Vec<String>>,
}

impl Table {
    pub fn cols(&self) -> usize {
        self.rows.first().map_or(0, |r| r.len())
    }
}

/// 한글·한자·가나처럼 띄어쓰기 없이 줄이 바뀔 수 있는 문자
pub fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x11FF | 0x3040..=0x30FF | 0x3130..=0x318F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF)
}
