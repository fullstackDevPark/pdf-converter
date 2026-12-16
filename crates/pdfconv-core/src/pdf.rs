//! pdfium 접근 계층: 페이지 렌더링, 글자·괘선·이미지 원자료 추출.

use image::{DynamicImage, RgbImage};
use pdfium_render::prelude::*;

use crate::model::Rect;
use crate::Result;

/// 렌더 결과 한 변의 최대 픽셀 수 (메모리 보호)
const MAX_RENDER_PX: f32 = 12000.0;

#[derive(Debug, Clone)]
pub struct Glyph {
    pub ch: char,
    pub rect: Rect,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
}

/// 축에 평행한 괘선
#[derive(Debug, Clone, Copy)]
pub struct HLine {
    pub y: f32,
    pub x0: f32,
    pub x1: f32,
}
#[derive(Debug, Clone, Copy)]
pub struct VLine {
    pub x: f32,
    pub y0: f32,
    pub y1: f32,
}

pub struct RawImage {
    pub rect: Rect,
    pub image: DynamicImage,
}

pub struct RawPage {
    pub width: f32,
    pub height: f32,
    pub glyphs: Vec<Glyph>,
    pub h_lines: Vec<HLine>,
    pub v_lines: Vec<VLine>,
    pub images: Vec<RawImage>,
    /// 페이지에 놓인 이미지 넓이의 합(pt²). 디코딩하지 못한 이미지도 센다.
    pub image_area: f32,
}

pub fn render_page(page: &PdfPage, dpi: f32) -> Result<RgbImage> {
    let (w, h) = (page.width().value, page.height().value);
    let mut scale = dpi / 72.0;
    let longest = w.max(h) * scale;
    if longest > MAX_RENDER_PX {
        scale *= MAX_RENDER_PX / longest;
    }
    let config = PdfRenderConfig::new()
        .set_target_width(((w * scale).round() as i32).max(1))
        .set_maximum_height(((h * scale).round() as i32).max(1))
        .render_form_data(true)
        .render_annotations(true);
    let bitmap = page.render_with_config(&config)?;
    Ok(bitmap.as_image()?.into_rgb8())
}

/// PDF 좌표(왼쪽 아래 원점, 회전 전) → 화면 좌표(왼쪽 위 원점, 회전 후)
struct Mapper {
    rotation: PdfPageRenderRotation,
    /// 회전 전 페이지 크기
    w0: f32,
    h0: f32,
    /// 보이는 영역(CropBox ∩ MediaBox)의 왼쪽 아래 모서리. 글자·경로 좌표는 여기서부터 잰다.
    ox: f32,
    oy: f32,
}

impl Mapper {
    fn new(page: &PdfPage) -> Self {
        let rotation = page.rotation().unwrap_or(PdfPageRenderRotation::None);
        let (w, h) = (page.width().value, page.height().value);
        let (w0, h0) = match rotation {
            PdfPageRenderRotation::Degrees90 | PdfPageRenderRotation::Degrees270 => (h, w),
            _ => (w, h),
        };
        let (ox, oy) = page.boundaries().bounding().map(|b| (b.bounds.left().value, b.bounds.bottom().value)).unwrap_or((0.0, 0.0));
        Self { rotation, w0, h0, ox, oy }
    }

    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        let (x, y) = (x - self.ox, y - self.oy);
        match self.rotation {
            PdfPageRenderRotation::None => (x, self.h0 - y),
            PdfPageRenderRotation::Degrees90 => (y, x),
            PdfPageRenderRotation::Degrees180 => (self.w0 - x, y),
            PdfPageRenderRotation::Degrees270 => (self.h0 - y, self.w0 - x),
        }
    }

    fn rect(&self, left: f32, bottom: f32, right: f32, top: f32) -> Rect {
        let (ax, ay) = self.point(left, bottom);
        let (bx, by) = self.point(right, top);
        Rect::new(ax, ay, bx, by)
    }

    fn pdf_rect(&self, r: &PdfRect) -> Rect {
        self.rect(r.left().value, r.bottom().value, r.right().value, r.top().value)
    }
}

/// 화면에 보이는 모습 그대로 만든 `lw`×`lh` pt 크기의 쪽(왼쪽 아래 원점)을
/// 이 페이지에 정확히 겹치는 변환. 회전과 CropBox를 되돌린다. (`Mapper::point`의 역변환)
pub fn overlay_matrix(page: &PdfPage, lw: f32, lh: f32) -> PdfMatrix {
    let m = Mapper::new(page);
    let (sx, sy) = (page.width().value / lw.max(1.0), page.height().value / lh.max(1.0));
    let (a, b, c, d, e, f) = match m.rotation {
        PdfPageRenderRotation::None => (sx, 0.0, 0.0, sy, 0.0, 0.0),
        PdfPageRenderRotation::Degrees90 => (0.0, sx, -sy, 0.0, m.w0, 0.0),
        PdfPageRenderRotation::Degrees180 => (-sx, 0.0, 0.0, -sy, m.w0, m.h0),
        PdfPageRenderRotation::Degrees270 => (0.0, -sx, sy, 0.0, 0.0, m.h0),
    };
    PdfMatrix::new(a, b, c, d, e + m.ox, f + m.oy)
}

/// 디버깅용: 페이지에 쓰인 글꼴 이름과 굵기
pub fn debug_fonts(page: &PdfPage) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    if let Ok(text) = page.text() {
        for ch in text.chars().iter() {
            seen.insert(format!("{} / weight {:?} / reenforced {}", ch.font_name(), ch.font_weight().map(|w| format!("{w:?}")), ch.font_is_bold_reenforced()));
        }
    }
    seen.into_iter().collect()
}

pub fn extract_raw(doc: &PdfDocument, page: &PdfPage, with_images: bool) -> Result<RawPage> {
    let m = Mapper::new(page);
    let (width, height) = (page.width().value, page.height().value);

    // 글자
    let mut glyphs = Vec::new();
    if let Ok(text) = page.text() {
        for ch in text.chars().iter() {
            let Some(c) = ch.unicode_char() else { continue };
            if c == '\u{0}' || c == '\u{fffe}' || c == '\u{ffff}' {
                continue;
            }
            let rect = match ch.loose_bounds() {
                Ok(r) => m.pdf_rect(&r),
                Err(_) => Rect::default(),
            };
            // 보이는 영역 밖에 숨은 글자는 버린다
            if rect.x1 < -1.0 || rect.y1 < -1.0 || rect.x0 > width + 1.0 || rect.y0 > height + 1.0 {
                continue;
            }
            let size = ch.scaled_font_size().value.abs();
            let name = ch.font_name().to_ascii_lowercase();
            let weight_bold = matches!(
                ch.font_weight(),
                Some(PdfFontWeight::Weight600 | PdfFontWeight::Weight700Bold | PdfFontWeight::Weight800 | PdfFontWeight::Weight900)
            );
            glyphs.push(Glyph {
                ch: c,
                rect,
                size: if size > 0.0 { size } else { rect.height() },
                bold: weight_bold || name.contains("bold") || name.contains("black") || name.contains("heavy"),
                italic: ch.font_is_italic() || name.contains("italic") || name.contains("oblique"),
            });
        }
    }

    // 괘선과 이미지
    let mut h_lines = Vec::new();
    let mut v_lines = Vec::new();
    let mut images = Vec::new();
    let mut image_area = 0.0f32;
    for object in page.objects().iter() {
        if let Some(path) = object.as_path_object() {
            collect_lines(path, &object, &m, &mut h_lines, &mut v_lines);
        } else if let Some(form) = object.as_x_object_form_object() {
            // 스캔 이미지를 폼 객체로 한 번 감싼 PDF도 있다
            let Ok(matrix) = object.matrix() else { continue };
            let scale = (matrix.a() * matrix.d() - matrix.b() * matrix.c()).abs();
            for child in form.iter().filter(|c| c.as_image_object().is_some()) {
                if let Ok(q) = child.bounds() {
                    let r = q.to_rect();
                    image_area += (r.width().value * r.height().value).abs() * scale;
                }
            }
        } else if let Some(img) = object.as_image_object() {
            let Ok(q) = object.bounds() else { continue };
            let rect = m.pdf_rect(&q.to_rect());
            image_area += rect.width() * rect.height();
            if with_images {
                // 너무 작은 장식 이미지는 건너뛴다
                if rect.width() < 6.0 || rect.height() < 6.0 || images.len() >= 200 {
                    continue;
                }
                let decoded = img.get_processed_image(doc).or_else(|_| img.get_raw_image());
                if let Ok(image) = decoded {
                    if image.width() > 0 && image.height() > 0 {
                        images.push(RawImage { rect, image });
                    }
                }
            }
        }
    }

    Ok(RawPage { width, height, glyphs, h_lines, v_lines, images, image_area })
}

/// 경로 객체에서 수평·수직 선분을 모은다. 얇은 사각형(채워진 선)과 사각형 테두리도 선으로 취급한다.
fn collect_lines(path: &PdfPagePathObject, object: &PdfPageObject, m: &Mapper, h: &mut Vec<HLine>, v: &mut Vec<VLine>) {
    const THIN: f32 = 3.0;
    const MIN_LEN: f32 = 6.0;

    let Ok(q) = object.bounds() else { return };
    let b = m.pdf_rect(&q.to_rect());
    // 객체 전체가 얇으면 선 하나로 본다
    if b.height() <= THIN && b.width() >= MIN_LEN {
        h.push(HLine { y: b.center_y(), x0: b.x0, x1: b.x1 });
        return;
    }
    if b.width() <= THIN && b.height() >= MIN_LEN {
        v.push(VLine { x: b.center_x(), y0: b.y0, y1: b.y1 });
        return;
    }

    let Ok(matrix) = object.matrix() else { return };
    let segments = path.segments();
    let n = segments.len();
    if n == 0 || n > 4000 {
        return;
    }
    let tp = |x: PdfPoints, y: PdfPoints| -> (f32, f32) {
        let (px, py) = matrix.apply_to_points(x, y);
        m.point(px.value, py.value)
    };
    let mut push = |a: (f32, f32), c: (f32, f32)| {
        let (dx, dy) = ((a.0 - c.0).abs(), (a.1 - c.1).abs());
        if dy <= 1.0 && dx >= MIN_LEN {
            h.push(HLine { y: (a.1 + c.1) / 2.0, x0: a.0.min(c.0), x1: a.0.max(c.0) });
        } else if dx <= 1.0 && dy >= MIN_LEN {
            v.push(VLine { x: (a.0 + c.0) / 2.0, y0: a.1.min(c.1), y1: a.1.max(c.1) });
        }
    };
    let mut start: Option<(f32, f32)> = None;
    let mut prev: Option<(f32, f32)> = None;
    for seg in segments.iter() {
        let p = tp(seg.x(), seg.y());
        match seg.segment_type() {
            PdfPathSegmentType::MoveTo => {
                start = Some(p);
                prev = Some(p);
            }
            PdfPathSegmentType::LineTo => {
                if let Some(a) = prev {
                    push(a, p);
                }
                prev = Some(p);
                if seg.is_close() {
                    if let Some(s) = start {
                        push(p, s);
                    }
                    prev = start;
                }
            }
            _ => {
                prev = Some(p);
            }
        }
    }
}
