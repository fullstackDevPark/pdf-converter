use std::path::PathBuf;

use ::image::RgbImage;
use pdfium_render::prelude::*;
use rayon::prelude::*;

use crate::{pdf, unique_path, Format, Job, Outcome, Progress, Result};

fn save(img: &RgbImage, path: &std::path::Path, format: Format, quality: u8) -> Result<()> {
    match format {
        Format::Jpg => {
            let file = std::io::BufWriter::new(std::fs::File::create(path)?);
            ::image::codecs::jpeg::JpegEncoder::new_with_quality(file, quality.clamp(1, 100)).encode_image(img)?;
        }
        Format::Webp => img.save_with_format(path, ::image::ImageFormat::WebP)?,
        _ => img.save_with_format(path, ::image::ImageFormat::Png)?,
    }
    Ok(())
}

/// 페이지별 이미지 저장. 한 쪽이면 `<이름>.<확장자>`, 여러 쪽이면 `<이름>/<이름>_001.<확장자>`.
pub fn export(
    doc: &PdfDocument,
    pages: &[usize],
    job: &Job,
    stem: &str,
    progress: &(dyn Fn(Progress) + Sync),
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<Outcome> {
    let ext = job.format.extension();
    let total = pages.len();
    let targets: Vec<PathBuf> = if total == 1 {
        vec![unique_path(&job.output_dir.join(format!("{stem}.{ext}")))]
    } else {
        let dir = unique_path(&job.output_dir.join(stem));
        std::fs::create_dir_all(&dir)?;
        let digits = pages.iter().max().map_or(1, |p| p + 1).to_string().len().max(3);
        pages.iter().map(|p| dir.join(format!("{stem}_{:0digits$}.{ext}", p + 1))).collect()
    };

    // 렌더링은 순차(pdfium 제약), 인코딩은 묶음 단위 병렬
    let chunk = rayon::current_num_threads().clamp(1, 8);
    let mut done = 0;
    for (page_chunk, path_chunk) in pages.chunks(chunk).zip(targets.chunks(chunk)) {
        let mut rendered = Vec::with_capacity(page_chunk.len());
        for &p in page_chunk {
            check()?;
            progress(Progress { stage: "렌더링", current: done, total });
            let page = doc.pages().get(p as i32)?;
            rendered.push(pdf::render_page(&page, job.options.dpi as f32)?);
            done += 1;
        }
        rendered
            .par_iter()
            .zip(path_chunk.par_iter())
            .try_for_each(|(img, path)| save(img, path, job.format, job.options.jpeg_quality))?;
    }
    progress(Progress { stage: "렌더링", current: total, total });
    Ok(Outcome { outputs: targets, warnings: Vec::new() })
}
